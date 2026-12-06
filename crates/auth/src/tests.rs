use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use hickory_proto::{
    op::{Message, MessageType, ResponseCode},
    rr::{
        Name, RData, Record, RecordType,
        rdata::{A, PTR, TXT},
    },
};
use tokio::net::UdpSocket;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

use super::{Authenticator, CHECK_TIMEOUT, Envelope};

const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));

const MESSAGE: &[u8] = b"From: sender@outside.example\r\nTo: mail@example.test\r\n\
    Subject: hi\r\nMessage-ID: <1@outside.example>\r\n\r\nbody\r\n";

const SEED: [u8; 32] = [
    157, 97, 177, 157, 239, 253, 90, 96, 186, 132, 74, 244, 146, 236, 44, 196, 68, 73, 197, 105,
    123, 50, 105, 25, 112, 59, 172, 3, 28, 174, 127, 96,
];
const PUBLIC: [u8; 32] = [
    215, 90, 152, 1, 130, 177, 10, 183, 213, 75, 254, 211, 201, 100, 7, 58, 14, 225, 114, 243, 218,
    166, 35, 37, 175, 2, 26, 104, 247, 7, 81, 26,
];
const ED25519_DNS: &str = "v=DKIM1; k=ed25519; p=11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=";

/// Answers TXT, PTR and A queries from `records`.
async fn fake_dns(records: &[(&str, &str)]) -> Result<SocketAddr> {
    fake_dns_counted(records, 60, Arc::new(AtomicUsize::new(0))).await
}

async fn fake_dns_counted(
    records: &[(&str, &str)],
    ttl: u32,
    count: Arc<AtomicUsize>,
) -> Result<SocketAddr> {
    let records: Arc<HashMap<String, String>> = Arc::new(
        records
            .iter()
            .map(|(name, value)| (format!("{name}."), (*value).to_owned()))
            .collect(),
    );
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let address = socket.local_addr()?;
    tokio::spawn(async move {
        let mut buffer = vec![0; 4096];
        while let Ok((length, peer)) = socket.recv_from(&mut buffer).await {
            let Some(reply) = buffer
                .get(..length)
                .and_then(|query| answer(query, &records, ttl, &count))
            else {
                continue;
            };
            if socket.send_to(&reply, peer).await.is_err() {
                break;
            }
        }
    });
    Ok(address)
}

fn answer(
    query: &[u8],
    records: &HashMap<String, String>,
    ttl: u32,
    count: &AtomicUsize,
) -> Option<Vec<u8>> {
    let query = Message::from_vec(query).ok()?;
    let question = query.queries.first()?.clone();
    let mut reply = Message::new(
        query.metadata.id,
        MessageType::Response,
        query.metadata.op_code,
    );
    reply.metadata.recursion_desired = query.metadata.recursion_desired;
    reply.metadata.recursion_available = true;
    reply.add_query(question.clone());
    let name = question.name().to_lowercase().to_ascii();
    match records.get(&name) {
        Some(value) if question.query_type() == RecordType::TXT => {
            count.fetch_add(1, Ordering::SeqCst);
            reply.add_answer(Record::from_rdata(
                Name::from_ascii(&name).ok()?,
                ttl,
                RData::TXT(TXT::try_new(std::iter::once(value.as_bytes().to_vec())).ok()?),
            ));
        }
        Some(value) if question.query_type() == RecordType::PTR => {
            reply.add_answer(Record::from_rdata(
                Name::from_ascii(&name).ok()?,
                ttl,
                RData::PTR(PTR(Name::from_ascii(value).ok()?)),
            ));
        }
        Some(value) if question.query_type() == RecordType::A => {
            reply.add_answer(Record::from_rdata(
                Name::from_ascii(&name).ok()?,
                ttl,
                RData::A(A(value.parse().ok()?)),
            ));
        }
        Some(_) => {}
        None => reply.metadata.response_code = ResponseCode::NXDomain,
    }
    reply.to_vec().ok()
}

fn envelope(mail_from: &str) -> Envelope<'_> {
    Envelope {
        client_ip: CLIENT,
        helo: "mail.outside.example",
        mail_from,
    }
}

#[tokio::test]
async fn aligned_spf_pass_passes_dmarc_without_dkim() -> Result<()> {
    let dns = fake_dns(&[
        ("outside.example", "v=spf1 ip4:192.0.2.1 -all"),
        ("_dmarc.outside.example", "v=DMARC1; p=reject"),
    ])
    .await?;
    let authenticator = Authenticator::with_name_servers(&[dns])?;
    let header = authenticator
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            MESSAGE,
        )
        .await;
    assert!(
        header.starts_with("Authentication-Results: mx.example.test;"),
        "{header}"
    );
    assert!(header.contains("spf=pass"), "{header}");
    assert!(header.contains("dkim=none"), "{header}");
    assert!(header.contains("dmarc=pass"), "{header}");
    assert!(header.ends_with("\r\n"), "{header}");
    Ok(())
}

#[tokio::test]
async fn unauthorized_client_fails_spf_and_dmarc() -> Result<()> {
    let dns = fake_dns(&[
        ("outside.example", "v=spf1 ip4:198.51.100.7 -all"),
        ("_dmarc.outside.example", "v=DMARC1; p=reject"),
    ])
    .await?;
    let authenticator = Authenticator::with_name_servers(&[dns])?;
    let header = authenticator
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            MESSAGE,
        )
        .await;
    assert!(header.contains("spf=fail"), "{header}");
    assert!(header.contains("dmarc=fail"), "{header}");
    Ok(())
}

#[tokio::test]
async fn silent_dns_is_a_bounded_temporary_error() -> Result<()> {
    // A socket that never answers.
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    let authenticator = Authenticator::with_name_servers(&[silent.local_addr()?])?;
    let started = Instant::now();
    let header = authenticator
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            MESSAGE,
        )
        .await;
    assert!(started.elapsed() <= CHECK_TIMEOUT + std::time::Duration::from_secs(1));
    assert!(header.contains("spf=temperror"), "{header}");
    assert!(header.contains("dmarc=temperror"), "{header}");
    Ok(())
}

#[test]
fn header_values_cannot_inject_lines() {
    assert_eq!(super::sanitize("evil\r\nX: y"), "evilX:y");
}

#[test]
fn strips_matching_authserv_id_case_insensitively_and_keeps_others() {
    let message = b"Authentication-Results: MX.Example.Test; spf=pass\r\n\
        authentication-results: relay.other.example; dkim=pass\r\n\
        Authentication-Results: mx.example.test.attacker.invalid; dmarc=pass\r\n\
        From: sender@outside.example\r\n\
        Subject: hi\r\n\r\n\
        Authentication-Results: mx.example.test; spf=pass\r\n";

    let stripped = super::strip_authentication_results(message, "mx.example.test");
    assert_eq!(
        String::from_utf8_lossy(&stripped),
        "authentication-results: relay.other.example; dkim=pass\r\n\
         Authentication-Results: mx.example.test.attacker.invalid; dmarc=pass\r\n\
         From: sender@outside.example\r\n\
         Subject: hi\r\n\r\n\
         Authentication-Results: mx.example.test; spf=pass\r\n"
    );
}

#[test]
fn strips_folded_and_versioned_matching_headers() {
    let message = b"Authentication-Results:\r\n\
        \tmx.example.test 1;\r\n\
        \tspf=pass smtp.mailfrom=outside.example;\r\n\
        \tdkim=pass\r\n\
        Authentication-Results: upstream.example\r\n\
        \t1; arc=none\r\n\
        Subject: folded\r\n\r\nbody\r\n";

    let stripped = super::strip_authentication_results(message, "MX.EXAMPLE.TEST");
    assert_eq!(
        String::from_utf8_lossy(&stripped),
        "Authentication-Results: upstream.example\r\n\
         \t1; arc=none\r\n\
         Subject: folded\r\n\r\nbody\r\n"
    );
}

#[test]
fn strips_matching_headers_with_comments_and_quoted_authserv_id() {
    let message =
        b"Authentication-Results: (outer (inner \\) ; fake)) mx.example.test; spf=pass\r\n\
        Authentication-Results:(c)mx.example.test(trailing); dkim=pass\r\n\
        Authentication-Results: \"MX.\\example.Test\"; dmarc=pass\r\n\
        Authentication-Results: (mx.example.test) other.example; spf=pass\r\n\
        Authentication-Results: (unclosed comment mx.example.test; spf=pass\r\n\
        Subject: comments\r\n\r\nbody\r\n";

    let stripped = super::strip_authentication_results(message, "mx.example.test");
    assert_eq!(
        String::from_utf8_lossy(&stripped),
        "Authentication-Results: (mx.example.test) other.example; spf=pass\r\n\
         Authentication-Results: (unclosed comment mx.example.test; spf=pass\r\n\
         Subject: comments\r\n\r\nbody\r\n"
    );
}

#[test]
fn strips_multiple_matching_headers_with_lf_line_endings() {
    let message = b"Authentication-Results: mx.example.test; spf=pass\n\
        Authentication-Results: other.example; dkim=pass\n\
        Authentication-Results: (folded\n comment) MX.EXAMPLE.TEST;\n dmarc=pass\n\
        Subject: lf\n\nbody\n";

    let stripped = super::strip_authentication_results(message, "mx.example.test");
    assert_eq!(
        String::from_utf8_lossy(&stripped),
        "Authentication-Results: other.example; dkim=pass\n\
         Subject: lf\n\nbody\n"
    );
}

#[tokio::test]
async fn spf_dkim_and_dmarc_dns_answers_are_reused_until_their_ttl() -> Result<()> {
    use mail_auth::{crypto::Ed25519Key, dkim::DkimSigner, headers::HeaderWriter};

    let signature = DkimSigner::from_key(Ed25519Key::from_seed_and_public_key(&SEED, &PUBLIC)?)
        .domain("outside.example")
        .selector("ed")
        .headers(["From", "To", "Subject"])
        .sign(MESSAGE)?;
    let signed = format!("{}{}", signature.to_header(), std::str::from_utf8(MESSAGE)?);
    let records = [
        ("outside.example", "v=spf1 ip4:192.0.2.1 -all"),
        ("ed._domainkey.outside.example", ED25519_DNS),
        ("_dmarc.outside.example", "v=DMARC1; p=reject"),
    ];
    for (ttl, expected_queries) in [(60, 3), (0, 6)] {
        let count = Arc::new(AtomicUsize::new(0));
        let dns = fake_dns_counted(&records, ttl, Arc::clone(&count)).await?;
        let auth = Authenticator::with_name_servers(&[dns])?;
        for resolver in [&auth, &auth.clone()] {
            let results = resolver
                .authentication_results(
                    "mx.example.test",
                    envelope("sender@outside.example"),
                    signed.as_bytes(),
                )
                .await;
            for expected in ["spf=pass", "dkim=pass", "dmarc=pass"] {
                assert!(results.contains(expected), "{results}");
            }
        }
        assert_eq!(count.load(Ordering::SeqCst), expected_queries);
    }
    Ok(())
}

#[tokio::test]
async fn iprev_pass_fail_and_missing_are_reported() -> Result<()> {
    for (forward, expected) in [("192.0.2.1", "iprev=pass"), ("192.0.2.2", "iprev=fail")] {
        let dns = fake_dns(&[
            ("1.2.0.192.in-addr.arpa", "client.example"),
            ("client.example", forward),
        ])
        .await?;
        let auth = Authenticator::with_name_servers(&[dns])?;
        let header = auth
            .authentication_results(
                "mx.example.test",
                envelope("sender@outside.example"),
                MESSAGE,
            )
            .await;
        assert!(header.contains(expected), "{header}");
        assert!(header.contains("arc=none"), "{header}");
    }
    let dns = fake_dns(&[]).await?;
    let auth = Authenticator::with_name_servers(&[dns])?;
    let header = auth
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            MESSAGE,
        )
        .await;
    assert!(header.contains("iprev=permerror"), "{header}");
    Ok(())
}

#[tokio::test]
async fn arc_chain_passes_then_fails_when_broken() -> Result<()> {
    use mail_auth::{
        AuthenticatedMessage, AuthenticationResults, arc::ArcSealer, crypto::Ed25519Key,
        headers::HeaderWriter,
    };
    let dns = fake_dns(&[("ed._domainkey.example.test", ED25519_DNS)]).await?;
    let auth = Authenticator::with_name_servers(&[dns])?;
    let message = AuthenticatedMessage::parse(MESSAGE).ok_or("invalid fixture")?;
    let arc = auth.inner.verify_arc(&message).await;
    let results = AuthenticationResults::new("mx.example.test");
    let seal = ArcSealer::from_key(Ed25519Key::from_seed_and_public_key(&SEED, &PUBLIC)?)
        .domain("example.test")
        .selector("ed")
        .headers(["From", "To", "Subject"])
        .seal(&message, &results, &arc)?;
    let signed = format!(
        "{}{}{}",
        seal.to_header(),
        results.to_header(),
        std::str::from_utf8(MESSAGE)?
    );
    let header = auth
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            signed.as_bytes(),
        )
        .await;
    assert!(header.contains("arc=pass"), "{header}");
    let broken = signed.replace("ARC-Seal: i=1", "ARC-Seal: i=2");
    let header = auth
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            broken.as_bytes(),
        )
        .await;
    assert!(header.contains("arc=fail"), "{header}");
    let missing_dns = fake_dns(&[]).await?;
    let missing_auth = Authenticator::with_name_servers(&[missing_dns])?;
    let header = missing_auth
        .authentication_results(
            "mx.example.test",
            envelope("sender@outside.example"),
            signed.as_bytes(),
        )
        .await;
    assert!(header.contains("arc=permerror"), "{header}");
    Ok(())
}
