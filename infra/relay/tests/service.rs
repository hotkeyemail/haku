//! Exercise Relay over HTTP with a real listener and scripted external services.

use std::{
    future::{Future, ready},
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use haku_relay::{
    destination::{
        DnsName, Settings,
        dns::{Answer, HickoryResolver, MxRecord, Resolver, Unavailable},
        random::System,
    },
    service::{Concurrency, Relay},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
    time::{Duration, timeout},
};

const WAIT: Duration = Duration::from_secs(5);
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct Server {
    address: SocketAddr,
    task: JoinHandle<io::Result<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start(settings: Settings, concurrency: Concurrency) -> anyhow::Result<Server> {
    start_with_dns(HickoryResolver::from_system()?, settings, concurrency).await
}

async fn start_with_dns(
    dns: impl Resolver + 'static,
    settings: Settings,
    concurrency: Concurrency,
) -> anyhow::Result<Server> {
    let relay = Relay::new(
        dns,
        System,
        settings,
        concurrency,
        1024,
        SECRET.into(),
        "relay.example.test".to_owned(),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(async move { axum::serve(listener, Arc::new(relay).router()).await });
    Ok(Server { address, task })
}

#[tokio::test]
async fn status_requires_the_worker_credential_and_lists_only_public_settings() -> anyhow::Result<()>
{
    let settings = Settings::new(
        Settings::default().max_mx_hosts(),
        Settings::default().max_addresses(),
        "ipv6".parse()?,
        "recipient.test=[::1]:2525".parse()?,
    );
    let server = start(settings, Concurrency::default()).await?;
    let status_url = format!("http://{}/status", server.address);
    let client = reqwest::Client::new();

    let denied = client.get(&status_url).bearer_auth("wrong").send().await?;
    assert_eq!(denied.status(), 401);
    let status: Value = client
        .get(&status_url)
        .bearer_auth(SECRET)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        status,
        json!({
            "global_concurrency": 16,
            "per_domain_concurrency": 2,
            "address_families": "ipv6",
            "static_routes": {"recipient.test": {"host": "::1", "port": 2525}}
        })
    );
    Ok(())
}

const ATTEMPT_ID: &str = "attempt-72";
const MESSAGE: &[u8] = b"Subject: synthetic\r\n\r\n.first\r\n.\r\n";

fn delivery_request(
    server: &Server,
    domain: &str,
    recipients: &str,
) -> anyhow::Result<reqwest::RequestBuilder> {
    let client = reqwest::Client::builder().timeout(WAIT).build()?;
    Ok(client
        .post(format!("http://{}/deliver", server.address))
        .bearer_auth(SECRET)
        .header("x-haku-envelope-sender", "sender@example.test")
        .header("x-haku-destination-domain", domain)
        .header("x-haku-recipients", recipients)
        .header("x-haku-8bit-body", "false")
        .header("x-haku-submission-id", "submission-42")
        .header("x-haku-job-id", "job-31")
        .header("x-haku-attempt-id", ATTEMPT_ID))
}

fn local_route(address: SocketAddr) -> anyhow::Result<Settings> {
    Ok(Settings::new(
        Settings::default().max_mx_hosts(),
        Settings::default().max_addresses(),
        "both".parse()?,
        format!("recipient.test={address},other.test={address},spare.test={address}").parse()?,
    ))
}

async fn smtp_command<S: tokio::io::AsyncBufRead + Unpin>(
    stream: &mut S,
    expected: &str,
) -> anyhow::Result<()> {
    let mut command = String::new();
    stream.read_line(&mut command).await?;
    assert_eq!(command, expected);
    Ok(())
}

#[tokio::test]
async fn smtp_outcomes_are_ordered_and_data_preserves_the_prepared_bytes() -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let relay = start(local_route(listener.local_addr()?)?, Concurrency::default()).await?;
    let smtp = async {
        let (socket, _) = listener.accept().await?;
        let mut stream = BufReader::new(socket);
        stream.write_all(b"220 receiver.test\r\n").await?;
        smtp_command(&mut stream, "EHLO relay.example.test\r\n").await?;
        stream.write_all(b"250 receiver.test\r\n").await?;
        smtp_command(&mut stream, "MAIL FROM:<sender@example.test>\r\n").await?;
        stream.write_all(b"250 sender OK\r\n").await?;
        smtp_command(&mut stream, "RCPT TO:<reject-sentinel@recipient.test>\r\n").await?;
        stream
            .write_all(b"550 5.1.1 <reject-sentinel@recipient.test>\r\n")
            .await?;
        smtp_command(&mut stream, "RCPT TO:<pass@recipient.test>\r\n").await?;
        stream.write_all(b"250 recipient OK\r\n").await?;
        smtp_command(&mut stream, "DATA\r\n").await?;
        stream.write_all(b"354 go ahead\r\n").await?;
        let expected = b"Subject: synthetic\r\n\r\n..first\r\n..\r\n.\r\n";
        let mut wire = vec![0; expected.len()];
        stream.read_exact(&mut wire).await?;
        assert_eq!(wire, expected);
        stream.write_all(b"250 accepted\r\n").await?;
        smtp_command(&mut stream, "QUIT\r\n").await?;
        stream.write_all(b"221 bye\r\n").await?;
        anyhow::Ok(())
    };
    let request = delivery_request(
        &relay,
        "RECIPIENT.TEST.",
        "reject-sentinel@recipient.test,pass@recipient.test",
    )?
    .body(MESSAGE);
    let send = async {
        let response = request.send().await?.error_for_status()?;
        let outcome: Value = response.json().await?;
        assert_eq!(
            outcome,
            json!({
                "attempt_id": ATTEMPT_ID,
                "outcomes": [
                    {
                        "outcome": "permanent", "stage": "rcpt", "reason": "rejected",
                        "smtp_code": 550, "enhanced_status": [5, 1, 1],
                        "smtp_reply_summary": "[redacted]@recipient.test"
                    },
                    {"outcome": "accepted"}
                ]
            })
        );
        anyhow::Ok(())
    };
    tokio::try_join!(smtp, send)?;
    Ok(())
}

#[tokio::test]
async fn saturation_is_immediate_at_both_limits_and_releases_capacity() -> anyhow::Result<()> {
    use std::num::NonZeroUsize;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let concurrency = Concurrency {
        global: NonZeroUsize::new(2).expect("positive global test limit"),
        per_domain: NonZeroUsize::MIN,
    };
    let relay = start(local_route(listener.local_addr()?)?, concurrency).await?;

    let first = tokio::spawn(
        delivery_request(&relay, "recipient.test", "r@recipient.test")?
            .body(MESSAGE)
            .send(),
    );
    let (first_smtp, _) = tokio::time::timeout(WAIT, listener.accept()).await??;

    let response = delivery_request(&relay, "RECIPIENT.TEST.", "r@recipient.test")?
        .body(MESSAGE)
        .send()
        .await?;
    assert_eq!(response.status(), 429);
    assert!(response.bytes().await?.is_empty());

    let stalled_upload = raw_delivery(&relay, "Content-Length: 100\r\n", b"").await?;
    let mut status_line = String::new();
    timeout(
        WAIT,
        BufReader::new(stalled_upload).read_line(&mut status_line),
    )
    .await??;
    assert!(status_line.starts_with("HTTP/1.1 429 "), "{status_line}");

    let second = tokio::spawn(
        delivery_request(&relay, "other.test", "r@other.test")?
            .body(MESSAGE)
            .send(),
    );
    let (second_smtp, _) = tokio::time::timeout(WAIT, listener.accept()).await??;
    let response = delivery_request(&relay, "spare.test", "r@spare.test")?
        .body(MESSAGE)
        .send()
        .await?;
    assert_eq!(response.status(), 429);

    drop(first_smtp);
    let completed = first.await??.error_for_status()?;
    assert_eq!(
        completed.json::<Value>().await?["outcomes"][0]["reason"],
        "all_candidates_failed"
    );

    let admitted = tokio::spawn(
        delivery_request(&relay, "recipient.test", "r@recipient.test")?
            .body(MESSAGE)
            .send(),
    );
    let (admitted_smtp, _) = tokio::time::timeout(WAIT, listener.accept()).await??;
    drop((second_smtp, admitted_smtp));
    second.await??.error_for_status()?;
    admitted.await??.error_for_status()?;
    Ok(())
}

async fn raw_delivery(server: &Server, framing: &str, body: &[u8]) -> anyhow::Result<TcpStream> {
    let mut socket = TcpStream::connect(server.address).await?;
    let headers = format!(
        "POST /deliver HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {SECRET}\r\n\
         Connection: close\r\nX-Haku-Envelope-Sender: sender@example.test\r\n\
         X-Haku-Destination-Domain: recipient.test\r\nX-Haku-Recipients: r@recipient.test\r\n\
         X-Haku-8bit-Body: false\r\nX-Haku-Submission-Id: submission-42\r\n\
         X-Haku-Job-Id: job-31\r\nX-Haku-Attempt-Id: {ATTEMPT_ID}\r\n{framing}\r\n"
    );
    socket.write_all(headers.as_bytes()).await?;
    socket.write_all(body).await?;
    Ok(socket)
}

#[tokio::test]
async fn invalid_envelopes_and_framing_are_refused_before_smtp() -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let relay = start(local_route(listener.local_addr()?)?, Concurrency::default()).await?;

    let unauthorized = reqwest::Client::new()
        .post(format!("http://{}/deliver", relay.address))
        .send()
        .await?;
    assert_eq!(unauthorized.status(), 401);

    let too_many = vec!["r@recipient.test"; 101].join(",");
    let too_large = "r".repeat(32 * 1024);
    for (recipients, message, status) in [
        (too_many.as_str(), MESSAGE, 413),
        (too_large.as_str(), MESSAGE, 413),
        ("r@recipient.test", &[b'x'; 1025], 413),
        ("r@other.test", MESSAGE, 400),
        ("", MESSAGE, 400),
    ] {
        let response = delivery_request(&relay, "recipient.test", recipients)?
            .body(message)
            .send()
            .await?;
        assert_eq!(response.status(), status);
    }
    for (framing, body) in [
        ("", b"".as_slice()),
        ("Transfer-Encoding: chunked\r\n", b"0\r\n\r\n"),
    ] {
        let mut socket = raw_delivery(&relay, framing, body).await?;
        let mut response = String::new();
        timeout(WAIT, socket.read_to_string(&mut response)).await??;
        assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
    }
    assert!(
        timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
    Ok(())
}

async fn open_data<S: AsyncBufRead + AsyncWrite + Unpin>(
    stream: &mut S,
    mail: &str,
) -> anyhow::Result<()> {
    smtp_command(stream, mail).await?;
    stream.write_all(b"250 sender OK\r\n").await?;
    smtp_command(stream, "RCPT TO:<r@recipient.test>\r\n").await?;
    stream.write_all(b"250 recipient OK\r\n").await?;
    smtp_command(stream, "DATA\r\n").await?;
    stream.write_all(b"354 go ahead\r\n").await?;
    Ok(())
}

async fn plain_greeting<S: AsyncBufRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> anyhow::Result<()> {
    stream.write_all(b"220 receiver.test\r\n").await?;
    smtp_command(stream, "EHLO relay.example.test\r\n").await?;
    stream.write_all(b"250 receiver.test\r\n").await?;
    Ok(())
}

#[tokio::test]
async fn closing_an_incomplete_upload_never_terminates_data() -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let relay = start(local_route(listener.local_addr()?)?, Concurrency::default()).await?;
    let request = raw_delivery(&relay, "Content-Length: 100\r\n", MESSAGE).await?;
    let (smtp, _) = timeout(WAIT, listener.accept()).await??;
    let mut smtp = BufReader::new(smtp);
    timeout(WAIT, plain_greeting(&mut smtp)).await??;
    timeout(
        WAIT,
        open_data(&mut smtp, "MAIL FROM:<sender@example.test>\r\n"),
    )
    .await??;
    let expected = b"Subject: synthetic\r\n\r\n..first\r\n..\r\n";
    let mut prefix = vec![0; expected.len()];
    timeout(WAIT, smtp.read_exact(&mut prefix)).await??;
    assert_eq!(prefix, expected);
    drop(request);

    let mut remaining = Vec::new();
    timeout(WAIT, smtp.read_to_end(&mut remaining)).await??;
    assert!(
        remaining.is_empty(),
        "SMTP received bytes after the upload stopped: {remaining:?}"
    );
    Ok(())
}

struct TwoAddresses;
impl Resolver for TwoAddresses {
    fn mx_records(
        &self,
        _domain: &DnsName,
    ) -> impl Future<Output = Result<Answer<MxRecord>, Unavailable>> + Send {
        ready(Err(Unavailable))
    }

    fn ipv4_addresses(
        &self,
        _host: &DnsName,
    ) -> impl Future<Output = Result<Answer<Ipv4Addr>, Unavailable>> + Send {
        ready(Ok(Answer::Records(vec![Ipv4Addr::LOCALHOST])))
    }

    fn ipv6_addresses(
        &self,
        _host: &DnsName,
    ) -> impl Future<Output = Result<Answer<Ipv6Addr>, Unavailable>> + Send {
        ready(Ok(Answer::Records(vec![Ipv6Addr::LOCALHOST])))
    }
}

async fn two_candidates() -> anyhow::Result<(Server, TcpListener, TcpListener)> {
    let first = TcpListener::bind("127.0.0.1:0").await?;
    let port = first.local_addr()?.port();
    let second = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await?;
    let settings = Settings::new(
        Settings::default().max_mx_hosts(),
        Settings::default().max_addresses(),
        "both".parse()?,
        format!("recipient.test=receiver.test:{port}").parse()?,
    );
    let relay = start_with_dns(TwoAddresses, settings, Concurrency::default()).await?;
    Ok((relay, first, second))
}

#[tokio::test]
async fn tries_the_second_checked_address_after_the_first_refuses() -> anyhow::Result<()> {
    let (relay, refused, receiver) = two_candidates().await?;
    drop(refused);
    let response = tokio::spawn(
        delivery_request(&relay, "recipient.test", "r@recipient.test")?
            .body(MESSAGE)
            .send(),
    );
    let (socket, _) = timeout(WAIT, receiver.accept()).await??;
    let mut receiver = BufReader::new(socket);
    timeout(WAIT, plain_greeting(&mut receiver)).await??;
    smtp_command(&mut receiver, "MAIL FROM:<sender@example.test>\r\n").await?;
    receiver.write_all(b"550 5.1.0 sender rejected\r\n").await?;
    smtp_command(&mut receiver, "QUIT\r\n").await?;
    receiver.write_all(b"221 bye\r\n").await?;

    let result: Value = response.await??.error_for_status()?.json().await?;
    assert_eq!(result["outcomes"][0]["stage"], "mail");
    assert_eq!(result["outcomes"][0]["outcome"], "permanent");
    Ok(())
}

#[tokio::test]
async fn a_lost_final_reply_is_unconfirmed_and_never_tries_another_address() -> anyhow::Result<()> {
    let (relay, receiver, fallback) = two_candidates().await?;
    let response = tokio::spawn(
        delivery_request(&relay, "recipient.test", "r@recipient.test")?
            .body(MESSAGE)
            .send(),
    );
    let (smtp, _) = timeout(WAIT, receiver.accept()).await??;
    let mut smtp = BufReader::new(smtp);
    timeout(WAIT, plain_greeting(&mut smtp)).await??;
    timeout(
        WAIT,
        open_data(&mut smtp, "MAIL FROM:<sender@example.test>\r\n"),
    )
    .await??;
    let mut wire = vec![0; b"Subject: synthetic\r\n\r\n..first\r\n..\r\n.\r\n".len()];
    timeout(WAIT, smtp.read_exact(&mut wire)).await??;
    assert!(wire.ends_with(b"\r\n.\r\n"));
    drop(smtp);
    let result: Value = response.await??.error_for_status()?.json().await?;
    assert_eq!(result["outcomes"][0]["outcome"], "unconfirmed");
    assert_eq!(result["outcomes"][0]["stage"], "final_reply");
    assert!(
        timeout(Duration::from_millis(100), fallback.accept())
            .await
            .is_err()
    );
    Ok(())
}

async fn advertise_starttls<S: AsyncBufRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> anyhow::Result<()> {
    stream.write_all(b"220 receiver.test\r\n").await?;
    smtp_command(stream, "EHLO relay.example.test\r\n").await?;
    stream
        .write_all(b"250-receiver.test\r\n250 STARTTLS\r\n")
        .await?;
    smtp_command(stream, "STARTTLS\r\n").await
}

#[tokio::test]
async fn starttls_accepts_an_untrusted_certificate_and_uses_encrypted_capabilities()
-> anyhow::Result<()> {
    use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
    use tokio_rustls::TlsAcceptor;

    let (relay, receiver, _fallback) = two_candidates().await?;
    let identity = rcgen::generate_simple_self_signed(vec!["other-host.test".to_owned()])?;
    let tls = TlsAcceptor::from(Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![identity.cert.der().clone()],
                PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der()).into(),
            )?,
    ));
    let mut request = delivery_request(&relay, "recipient.test", "r@recipient.test")?
        .body(MESSAGE)
        .build()?;
    request.headers_mut().insert(
        "x-haku-8bit-body",
        reqwest::header::HeaderValue::from_static("true"),
    );
    let response = tokio::spawn(async { reqwest::Client::new().execute(request).await });
    let (smtp, _) = timeout(WAIT, receiver.accept()).await??;
    let mut cleartext = BufReader::new(smtp);
    timeout(WAIT, advertise_starttls(&mut cleartext)).await??;
    cleartext.write_all(b"220 start TLS\r\n").await?;
    let encrypted = timeout(WAIT, tls.accept(cleartext.into_inner())).await??;
    assert_eq!(encrypted.get_ref().1.server_name(), Some("receiver.test"));
    let mut smtp = BufReader::new(encrypted);
    timeout(WAIT, smtp_command(&mut smtp, "EHLO relay.example.test\r\n")).await??;
    smtp.write_all(b"250-receiver.test\r\n250 8BITMIME\r\n")
        .await?;
    timeout(
        WAIT,
        open_data(
            &mut smtp,
            "MAIL FROM:<sender@example.test> BODY=8BITMIME\r\n",
        ),
    )
    .await??;
    let expected = b"Subject: synthetic\r\n\r\n..first\r\n..\r\n.\r\n";
    let mut wire = vec![0; expected.len()];
    timeout(WAIT, smtp.read_exact(&mut wire)).await??;
    assert_eq!(wire, expected);
    smtp.write_all(b"250 accepted\r\n").await?;
    timeout(WAIT, smtp_command(&mut smtp, "QUIT\r\n")).await??;
    smtp.write_all(b"221 bye\r\n").await?;

    let result: Value = timeout(WAIT, response)
        .await???
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(result["outcomes"][0], json!({"outcome": "accepted"}));
    Ok(())
}

#[tokio::test]
async fn a_refused_starttls_is_temporary_without_plaintext_mail() -> anyhow::Result<()> {
    let receiver = TcpListener::bind("127.0.0.1:0").await?;
    let relay = start(local_route(receiver.local_addr()?)?, Concurrency::default()).await?;
    let response = tokio::spawn(
        delivery_request(&relay, "recipient.test", "r@recipient.test")?
            .body(MESSAGE)
            .send(),
    );
    let (socket, _) = timeout(WAIT, receiver.accept()).await??;
    let mut cleartext = BufReader::new(socket);
    timeout(WAIT, advertise_starttls(&mut cleartext)).await??;
    cleartext.write_all(b"554 5.7.0 TLS refused\r\n").await?;
    timeout(WAIT, smtp_command(&mut cleartext, "QUIT\r\n")).await??;
    cleartext.write_all(b"221 bye\r\n").await?;

    let result: Value = response.await??.error_for_status()?.json().await?;
    assert_eq!(result["outcomes"][0]["stage"], "tls");
    assert_eq!(result["outcomes"][0]["outcome"], "temporary");
    assert_eq!(result["outcomes"][0]["smtp_code"], 554);
    assert_eq!(result["outcomes"][0]["enhanced_status"], json!([4, 7, 0]));
    Ok(())
}

async fn advertise_small_size(listener: &TcpListener) -> anyhow::Result<()> {
    let (smtp, _) = timeout(WAIT, listener.accept()).await??;
    let mut smtp = BufReader::new(smtp);
    smtp.write_all(b"220 receiver.test\r\n").await?;
    timeout(WAIT, smtp_command(&mut smtp, "EHLO relay.example.test\r\n")).await??;
    smtp.write_all(b"250-receiver.test\r\n250 SIZE 10\r\n")
        .await?;
    timeout(WAIT, smtp_command(&mut smtp, "QUIT\r\n")).await??;
    smtp.write_all(b"221 bye\r\n").await?;
    Ok(())
}

#[tokio::test]
async fn size_is_permanent_when_both_candidates_cannot_accept_the_message() -> anyhow::Result<()> {
    let (relay, first, second) = two_candidates().await?;
    let request = delivery_request(&relay, "recipient.test", "r@recipient.test")?.body(MESSAGE);
    let response = async {
        let result: Value = request.send().await?.error_for_status()?.json().await?;
        assert_eq!(result["outcomes"][0]["outcome"], "permanent");
        assert_eq!(result["outcomes"][0]["reason"], json!({"size_limit": 10}));
        anyhow::Ok(())
    };
    tokio::try_join!(
        advertise_small_size(&first),
        advertise_small_size(&second),
        response
    )?;
    Ok(())
}
