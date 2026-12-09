//! The production DNS adapter against a local name server, so each answer and failure
//! reaches the policy as the DNS server sent it.

use std::{
    collections::{HashMap, HashSet},
    error::Error,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use haku_relay::destination::{
    DnsName,
    dns::{Answer, HickoryResolver, MxExchange, MxRecord, Resolver, Unavailable},
};
use hickory_resolver::proto::{
    op::{Message, MessageType, ResponseCode},
    rr::{
        Name, RData, Record, RecordType,
        rdata::{A, AAAA, MX},
    },
};
use tokio::net::UdpSocket;

type TestResult = Result<(), Box<dyn Error>>;

/// What the fake server knows: records by name and type, and names that misbehave.
#[derive(Default)]
struct Zone {
    records: HashMap<(String, RecordType), Vec<RData>>,
    names: HashSet<String>,
    servfail: HashSet<String>,
    silent: HashSet<String>,
}

impl Zone {
    fn add(&mut self, name: &str, data: RData) {
        self.names.insert(name.to_owned());
        self.records
            .entry((name.to_owned(), data.record_type()))
            .or_default()
            .push(data);
    }
}

/// Starts a name server on localhost that answers from `zone`, and returns its address.
async fn name_server(zone: Zone) -> Result<SocketAddr, Box<dyn Error>> {
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let address = socket.local_addr()?;
    let zone = Arc::new(zone);
    tokio::spawn(async move {
        let mut buffer = vec![0; 4096];
        while let Ok((length, peer)) = socket.recv_from(&mut buffer).await {
            let Some(reply) = buffer.get(..length).and_then(|query| answer(query, &zone)) else {
                continue;
            };
            if socket.send_to(&reply, peer).await.is_err() {
                break;
            }
        }
    });
    Ok(address)
}

fn answer(query: &[u8], zone: &Zone) -> Option<Vec<u8>> {
    let query = Message::from_vec(query).ok()?;
    let question = query.queries.first()?.clone();
    let name = question.name().to_ascii().trim_end_matches('.').to_owned();
    if zone.silent.contains(&name) {
        return None;
    }
    let mut reply = Message::new(
        query.metadata.id,
        MessageType::Response,
        query.metadata.op_code,
    );
    reply.add_query(question.clone());
    if zone.servfail.contains(&name) {
        reply.metadata.response_code = ResponseCode::ServFail;
    } else if let Some(data) = zone.records.get(&(name.clone(), question.query_type())) {
        for rdata in data {
            reply.add_answer(Record::from_rdata(
                question.name().clone(),
                60,
                rdata.clone(),
            ));
        }
    } else if !zone.names.contains(&name) {
        reply.metadata.response_code = ResponseCode::NXDomain;
    }
    reply.to_vec().ok()
}

fn name(text: &str) -> Result<DnsName, Box<dyn Error>> {
    Ok(DnsName::new(text)?)
}

fn wire_name(text: &str) -> Result<Name, Box<dyn Error>> {
    Ok(Name::from_ascii(text)?)
}

async fn resolver_for(zone: Zone) -> Result<HickoryResolver, Box<dyn Error>> {
    let address = name_server(zone).await?;
    Ok(HickoryResolver::with_name_servers(&[address])?)
}

#[tokio::test]
async fn mx_records_come_back_with_preference_and_name_without_trailing_dot() -> TestResult {
    // Catches: MX targets keeping their trailing dot, which would miss every canonical lookup.
    let mut zone = Zone::default();
    zone.add(
        "mx.test",
        RData::MX(MX::new(10, wire_name("mail.mx.test.")?)),
    );
    let resolver = resolver_for(zone).await?;

    let answer = resolver.mx_records(&name("mx.test")?).await?;

    assert_eq!(
        answer,
        Answer::Records(vec![MxRecord {
            preference: 10,
            exchange: MxExchange::Name("mail.mx.test".to_owned()),
        }])
    );
    Ok(())
}

#[tokio::test]
async fn a_null_mx_comes_back_as_null() -> TestResult {
    // Catches: a null MX (root target) read as a host name, which would try to resolve "".
    let mut zone = Zone::default();
    zone.add("null.test", RData::MX(MX::new(0, Name::root())));
    let resolver = resolver_for(zone).await?;

    let answer = resolver.mx_records(&name("null.test")?).await?;

    assert_eq!(
        answer,
        Answer::Records(vec![MxRecord {
            preference: 0,
            exchange: MxExchange::Null,
        }])
    );
    Ok(())
}

#[tokio::test]
async fn nxdomain_on_mx_is_name_not_found_and_nodata_is_no_records() -> TestResult {
    // Catches: a domain with no MX records but addresses failing instead of falling back to
    // its own address records, and a missing domain treated as a fallback.
    let mut zone = Zone::default();
    zone.add("host.test", RData::A(A(Ipv4Addr::new(9, 9, 9, 9))));
    let resolver = resolver_for(zone).await?;

    assert_eq!(
        resolver.mx_records(&name("host.test")?).await?,
        Answer::NoRecords
    );
    assert_eq!(
        resolver.mx_records(&name("missing.test")?).await?,
        Answer::NameNotFound
    );
    Ok(())
}

#[tokio::test]
async fn addresses_combine_ipv4_and_ipv6_records() -> TestResult {
    // Catches: one address family silently dropped, which would hide every IPv6 candidate.
    let mut zone = Zone::default();
    zone.add("host.test", RData::A(A(Ipv4Addr::new(9, 9, 9, 9))));
    zone.add(
        "host.test",
        RData::AAAA(AAAA("2620:fe::fe".parse::<Ipv6Addr>()?)),
    );
    let resolver = resolver_for(zone).await?;

    let answer = resolver.addresses(&name("host.test")?).await?;

    let Answer::Records(addresses) = answer else {
        return Err("expected address records".into());
    };
    assert!(addresses.contains(&IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9))));
    assert!(addresses.contains(&"2620:fe::fe".parse::<IpAddr>()?));
    assert_eq!(addresses.len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_name_with_no_addresses_is_no_records_not_unavailable() -> TestResult {
    // Catches: a missing host failing the whole destination as a DNS outage.
    let mut zone = Zone::default();
    zone.add("v4only.test", RData::A(A(Ipv4Addr::new(9, 9, 9, 9))));
    let resolver = resolver_for(zone).await?;

    let answer = resolver.addresses(&name("missing.test")?).await?;

    assert_eq!(answer, Answer::NoRecords);
    Ok(())
}

#[tokio::test]
async fn servfail_is_unavailable_not_a_permanent_answer() -> TestResult {
    // Catches: a server failure read as NXDOMAIN, which would permanently fail mail that
    // a later retry could deliver.
    let mut zone = Zone::default();
    zone.servfail.insert("broken.test".to_owned());
    zone.names.insert("broken.test".to_owned());
    let resolver = resolver_for(zone).await?;

    assert_eq!(
        resolver.mx_records(&name("broken.test")?).await,
        Err(Unavailable)
    );
    Ok(())
}

#[tokio::test]
async fn a_silent_server_is_unavailable_within_the_timeout() -> TestResult {
    // Catches: a timed-out lookup reported as an empty answer.
    let mut zone = Zone::default();
    zone.silent.insert("silent.test".to_owned());
    zone.names.insert("silent.test".to_owned());
    let resolver = resolver_for(zone).await?;

    assert_eq!(
        resolver.mx_records(&name("silent.test")?).await,
        Err(Unavailable)
    );
    Ok(())
}
