use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Instant,
};

use hickory_proto::{
    op::{Message, MessageType, ResponseCode},
    rr::{Name, RData, Record, RecordType, rdata::TXT},
};
use tokio::net::UdpSocket;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

use super::{Authenticator, CHECK_TIMEOUT, Envelope};

const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));

const MESSAGE: &[u8] = b"From: sender@outside.example\r\nTo: mail@example.test\r\n\
    Subject: hi\r\nMessage-ID: <1@outside.example>\r\n\r\nbody\r\n";

/// Answers TXT queries from `records` and everything else with NXDOMAIN.
async fn fake_dns(records: &[(&str, &str)]) -> Result<SocketAddr> {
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
                .and_then(|query| answer(query, &records))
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

fn answer(query: &[u8], records: &HashMap<String, String>) -> Option<Vec<u8>> {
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
            reply.add_answer(Record::from_rdata(
                Name::from_ascii(&name).ok()?,
                60,
                RData::TXT(TXT::try_new(std::iter::once(value.as_bytes().to_vec())).ok()?),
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
