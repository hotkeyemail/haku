//! Verifies the Message captured by the Compose SMTP receiver using the Compose DNS fixture.

use std::{env, error::Error, fs, net::SocketAddr};

use mail_auth::{
    AuthenticatedMessage, DkimResult, MessageAuthenticator,
    dkim::Canonicalization,
    hickory_resolver::config::{NameServerConfig, ResolverConfig, ResolverOpts},
};

#[tokio::test]
#[ignore = "run by deploy/docker/test.sh with its SMTP capture and DNS fixture"]
async fn verifies_the_signature_after_smtp() -> Result<(), Box<dyn Error>> {
    let bytes = fs::read(env::var("HAKU_DKIM_TEST_MESSAGE")?)?;
    let address: SocketAddr = env::var("HAKU_DKIM_TEST_DNS_ADDRESS")?.parse()?;
    let mut server = NameServerConfig::udp(address.ip());
    for connection in &mut server.connections {
        connection.port = address.port();
    }
    let verifier = MessageAuthenticator::new(
        ResolverConfig::from_name_servers(vec![server]),
        ResolverOpts::default(),
    )?;
    let message = AuthenticatedMessage::parse(&bytes).ok_or("invalid captured Message")?;
    let results = verifier.verify_dkim(&message).await;
    let [result] = results.as_slice() else {
        return Err("expected exactly one signature on the Test Send".into());
    };
    assert_eq!(result.result(), &DkimResult::Pass);
    let signature = result.signature().ok_or("missing verified signature")?;
    assert_eq!(signature.d, "example.test");
    assert_eq!(signature.s, "mail-2026");
    assert_eq!(signature.ch, Canonicalization::Relaxed);
    assert_eq!(signature.cb, Canonicalization::Relaxed);
    assert!(signature.t > 0);
    assert_eq!(signature.x, 0);
    assert_eq!(signature.l, 0);
    let submission = env::var_os("HAKU_DKIM_TEST_SUBMISSION").is_some();
    for name in ["From", "Subject", "Date", "Message-ID"] {
        assert_eq!(
            signature
                .h
                .iter()
                .filter(|h| h.eq_ignore_ascii_case(name))
                .count(),
            if submission && matches!(name, "Date" | "Message-ID") {
                1
            } else {
                2
            }
        );
    }
    assert!(signature.h.iter().all(|h| !h.eq_ignore_ascii_case("Bcc")));
    if submission {
        assert!(bytes.ends_with(b".Synthetic relay delivery.\r\n"));
    } else {
        assert!(bytes.ends_with(b"This is a Haku Test Send.\r\n.No reply is needed.\r\n"));
    }

    let modified = [b"Subject: added in transit\r\n".as_slice(), &bytes].concat();
    let modified = AuthenticatedMessage::parse(&modified).ok_or("invalid modified Message")?;
    let results = verifier.verify_dkim(&modified).await;
    assert!(matches!(results[0].result(), DkimResult::Fail(_)));
    Ok(())
}
