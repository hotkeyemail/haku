//! Inbound SMTP connections, driven by the portable session.

use std::{net::IpAddr, time::Duration};

use haku_protocol::smtp::{Event, Session, SessionConfig};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

use crate::compute::{Compute, Envelope, Upload};

/// How long Edge waits for the client between reads; RFC 5321 section 4.5.3.2.7 suggests 5 minutes.
const READ_TIMEOUT: Duration = Duration::from_mins(5);

/// Size of each read from the connection.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// What the session asks of the connection after an event.
enum Next {
    Continue,
    Close,
    StartTls,
}

/// Serves one SMTP connection until the client quits, disconnects or times out.
///
/// # Errors
///
/// Returns an error if writing to or reading from the connection fails, or if
/// the TLS handshake the client asked for fails.
pub(crate) async fn serve<S>(
    mut stream: S,
    client_ip: IpAddr,
    config: SessionConfig,
    compute: &Compute,
    tls: &TlsAcceptor,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let received_by = config.hostname.clone();
    let connection = Connection {
        client_ip,
        received_by: &received_by,
        compute,
    };
    let mut session = Session::new(config);
    stream.write_all(session.greeting().as_bytes()).await?;
    stream.flush().await?;
    if matches!(
        converse(&mut stream, &mut session, &connection).await?,
        Next::StartTls
    ) {
        let mut stream = tls.accept(stream).await?;
        session.tls_started();
        // The session never asks for TLS twice.
        converse(&mut stream, &mut session, &connection).await?;
    }
    Ok(())
}

/// Runs the session over `stream` until it closes or asks for TLS.
async fn converse<S>(
    stream: &mut S,
    session: &mut Session,
    connection: &Connection<'_>,
) -> std::io::Result<Next>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut upload: Option<Upload> = None;
    let mut buffer = vec![0; READ_BUFFER_SIZE];
    loop {
        while let Some(event) = session.next_event() {
            match handle(event, stream, session, &mut upload, connection).await? {
                Next::Continue => {}
                next @ (Next::Close | Next::StartTls) => {
                    stream.flush().await?;
                    return Ok(next);
                }
            }
        }
        stream.flush().await?;
        let read = match timeout(READ_TIMEOUT, stream.read(&mut buffer)).await {
            Ok(read) => read?,
            Err(_elapsed) => {
                stream
                    .write_all(b"421 4.4.2 Idle too long, closing connection\r\n")
                    .await?;
                stream.flush().await?;
                return Ok(Next::Close);
            }
        };
        if read == 0 {
            if let Some(upload) = upload.take() {
                upload.abort().await;
            }
            return Ok(Next::Close);
        }
        session.receive(&buffer[..read]);
    }
}

/// What a connection knows beyond its session.
struct Connection<'a> {
    client_ip: IpAddr,
    received_by: &'a str,
    compute: &'a Compute,
}

/// Acts on one session event.
async fn handle<S>(
    event: Event,
    stream: &mut S,
    session: &mut Session,
    upload: &mut Option<Upload>,
    connection: &Connection<'_>,
) -> std::io::Result<Next>
where
    S: AsyncWrite + Unpin,
{
    match event {
        Event::Reply(reply) => stream.write_all(&reply).await?,
        Event::CheckRecipient(address) => {
            stream.flush().await?;
            session.recipient_checked(connection.compute.check_recipient(&address).await);
        }
        Event::MessageStarted {
            helo,
            mail_from,
            recipients,
        } => {
            stream.flush().await?;
            *upload = Some(connection.compute.upload(&Envelope {
                client_ip: connection.client_ip,
                received_by: connection.received_by,
                helo: &helo,
                mail_from: &mail_from,
                recipients: &recipients,
            }));
        }
        Event::MessageData(part) => {
            if let Some(upload) = upload {
                upload.send(part).await;
            }
        }
        Event::MessageEnded => {
            let stored = match upload.take() {
                Some(upload) => upload.finish().await,
                None => false,
            };
            session.message_stored(stored);
        }
        Event::MessageAborted => {
            if let Some(upload) = upload.take() {
                upload.abort().await;
            }
        }
        Event::StartTls => return Ok(Next::StartTls),
        Event::Close => return Ok(Next::Close),
    }
    Ok(Next::Continue)
}

#[cfg(test)]
mod tests {
    use std::{
        net::Ipv4Addr,
        sync::{Arc, Mutex},
    };

    use axum::{
        Json, Router,
        body::Bytes,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use haku_contract::{
        CHECK_RECIPIENT_PATH, CLIENT_IP_HEADER, CheckRecipientRequest, CheckRecipientResponse,
        DELIVER_MESSAGE_PATH, HELO_HEADER, MAIL_FROM_HEADER, RECEIVED_BY_HEADER, RECIPIENTS_HEADER,
        RecipientCheck,
    };
    use haku_protocol::smtp::SessionConfig;
    use secrecy::SecretString;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    use super::serve;
    use crate::{
        compute::Compute,
        tls::{
            Certificates,
            testing::{HOSTNAME, TestCertificate, connect},
        },
    };

    /// Each delivery's SMTP details, in the order the headers are listed, and its body.
    type Deliveries = Arc<Mutex<Vec<(Vec<String>, Vec<u8>)>>>;

    const DETAIL_HEADERS: [&str; 5] = [
        RECIPIENTS_HEADER,
        CLIENT_IP_HEADER,
        RECEIVED_BY_HEADER,
        HELO_HEADER,
        MAIL_FROM_HEADER,
    ];

    const LIMIT: u64 = 1024;

    /// Starts a stand-in for Compute that knows one mail account.
    async fn fake_compute(store_status: StatusCode) -> anyhow::Result<(Compute, Deliveries)> {
        let deliveries = Deliveries::default();
        let recorded = Arc::clone(&deliveries);
        let application = Router::new()
            .route(
                CHECK_RECIPIENT_PATH,
                post(|Json(request): Json<CheckRecipientRequest>| async move {
                    let recipient = match request.address.as_str() {
                        "mail@example.test" => RecipientCheck::Accepted,
                        address if address.ends_with("@example.test") => {
                            RecipientCheck::UnknownMailAccount
                        }
                        _ => RecipientCheck::NotRouted,
                    };
                    Json(CheckRecipientResponse { recipient })
                }),
            )
            .route(
                DELIVER_MESSAGE_PATH,
                post(move |headers: HeaderMap, body: Bytes| async move {
                    let details = DETAIL_HEADERS
                        .iter()
                        .map(|name| {
                            headers
                                .get(*name)
                                .and_then(|value| value.to_str().ok())
                                .unwrap_or("(missing)")
                                .to_owned()
                        })
                        .collect();
                    recorded
                        .lock()
                        .expect("test lock is not poisoned")
                        .push((details, body.to_vec()));
                    store_status
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?).parse()?;
        tokio::spawn(async move { axum::serve(listener, application).await });
        Ok((
            Compute::new(url, SecretString::from("0".repeat(64))),
            deliveries,
        ))
    }

    fn config() -> SessionConfig {
        SessionConfig {
            hostname: HOSTNAME.to_owned(),
            max_message_size: LIMIT,
        }
    }

    /// Runs a client script against Edge and returns the reply codes in order.
    async fn converse(compute: &Compute, script: &[&str]) -> anyhow::Result<Vec<String>> {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let directory = tempfile::tempdir()?;
        let acceptor = Certificates::load(TestCertificate::generate()?.write(directory.path())?)?
            .acceptor()?;
        let compute = compute.clone();
        let edge = tokio::spawn(async move {
            serve(
                server,
                Ipv4Addr::new(192, 0, 2, 1).into(),
                config(),
                &compute,
                &acceptor,
            )
            .await
        });
        let (reader, mut writer) = tokio::io::split(client);
        let mut lines = BufReader::new(reader).lines();
        let mut codes = Vec::new();
        let mut next_code = async || -> anyhow::Result<String> {
            loop {
                let line = lines.next_line().await?.ok_or(anyhow::anyhow!("closed"))?;
                if line.as_bytes().get(3) != Some(&b'-') {
                    return Ok(line[..3].to_owned());
                }
            }
        };
        codes.push(next_code().await?);
        for command in script {
            writer.write_all(command.as_bytes()).await?;
            codes.push(next_code().await?);
        }
        drop(writer);
        edge.await??;
        Ok(codes)
    }

    #[tokio::test]
    async fn message_is_streamed_to_compute_and_acknowledged_once_stored() -> anyhow::Result<()> {
        let (compute, deliveries) = fake_compute(StatusCode::NO_CONTENT).await?;
        let codes = converse(
            &compute,
            &[
                "EHLO client.example\r\n",
                "MAIL FROM:<sender@outside.example>\r\n",
                "RCPT TO:<mail@example.test>\r\n",
                "DATA\r\n",
                "Subject: hi\r\n\r\n..dot\r\n.\r\n",
                "QUIT\r\n",
            ],
        )
        .await?;
        assert_eq!(codes, ["220", "250", "250", "250", "354", "250", "221"]);
        let deliveries = deliveries.lock().expect("test lock is not poisoned");
        assert_eq!(
            *deliveries,
            [(
                vec![
                    "mail@example.test".to_owned(),
                    "192.0.2.1".to_owned(),
                    "mx.example.test".to_owned(),
                    "client.example".to_owned(),
                    "sender@outside.example".to_owned(),
                ],
                b"Subject: hi\r\n\r\n.dot\r\n".to_vec()
            )]
        );
        Ok(())
    }

    #[tokio::test]
    async fn storage_failure_in_compute_is_a_temporary_error() -> anyhow::Result<()> {
        let (compute, _deliveries) = fake_compute(StatusCode::INTERNAL_SERVER_ERROR).await?;
        let codes = converse(
            &compute,
            &[
                "EHLO client.example\r\n",
                "MAIL FROM:<>\r\n",
                "RCPT TO:<mail@example.test>\r\n",
                "DATA\r\n",
                "x\r\n.\r\n",
                "QUIT\r\n",
            ],
        )
        .await?;
        assert_eq!(codes[5], "451");
        Ok(())
    }

    #[tokio::test]
    async fn unknown_and_foreign_recipients_are_refused() -> anyhow::Result<()> {
        let (compute, _deliveries) = fake_compute(StatusCode::NO_CONTENT).await?;
        let codes = converse(
            &compute,
            &[
                "EHLO client.example\r\n",
                "MAIL FROM:<sender@outside.example>\r\n",
                "RCPT TO:<nobody@example.test>\r\n",
                "RCPT TO:<someone@elsewhere.example>\r\n",
                "QUIT\r\n",
            ],
        )
        .await?;
        assert_eq!(codes[3..5], ["550", "550"]);
        Ok(())
    }

    #[tokio::test]
    async fn oversized_message_never_reaches_storage() -> anyhow::Result<()> {
        let (compute, deliveries) = fake_compute(StatusCode::NO_CONTENT).await?;
        let body = format!("{}\r\n.\r\n", "x".repeat(2 * usize::try_from(LIMIT)?));
        let codes = converse(
            &compute,
            &[
                "EHLO client.example\r\n",
                "MAIL FROM:<>\r\n",
                "RCPT TO:<mail@example.test>\r\n",
                "DATA\r\n",
                &body,
                "QUIT\r\n",
            ],
        )
        .await?;
        assert_eq!(codes[5], "552");
        assert_eq!(*deliveries.lock().expect("test lock is not poisoned"), []);
        Ok(())
    }

    #[tokio::test]
    async fn message_is_received_after_starttls() -> anyhow::Result<()> {
        let (compute, deliveries) = fake_compute(StatusCode::NO_CONTENT).await?;
        let directory = tempfile::tempdir()?;
        let certificate = TestCertificate::generate()?;
        let acceptor = Certificates::load(certificate.write(directory.path())?)?.acceptor()?;
        let (client, server) = tokio::io::duplex(64 * 1024);
        let edge = tokio::spawn(async move { serve(server, config(), &compute, &acceptor).await });

        let mut plain = BufReader::new(client);
        let mut line = String::new();
        plain.read_line(&mut line).await?;
        assert!(line.starts_with("220 "));
        plain
            .get_mut()
            .write_all(b"EHLO client.example\r\n")
            .await?;
        let mut offered = false;
        loop {
            line.clear();
            plain.read_line(&mut line).await?;
            offered |= line.trim_end() == "250-STARTTLS";
            if line.as_bytes().get(3) == Some(&b' ') {
                break;
            }
        }
        assert!(offered);
        plain.get_mut().write_all(b"STARTTLS\r\n").await?;
        line.clear();
        plain.read_line(&mut line).await?;
        assert!(line.starts_with("220 "));

        let secure = connect(plain.into_inner(), &certificate.der).await?;
        let (reader, mut writer) = tokio::io::split(secure);
        let mut lines = BufReader::new(reader).lines();
        let mut codes = Vec::new();
        for command in [
            "EHLO client.example\r\n",
            "MAIL FROM:<sender@outside.example>\r\n",
            "RCPT TO:<mail@example.test>\r\n",
            "DATA\r\n",
            "secret\r\n.\r\n",
            "QUIT\r\n",
        ] {
            writer.write_all(command.as_bytes()).await?;
            writer.flush().await?;
            loop {
                let line = lines.next_line().await?.ok_or(anyhow::anyhow!("closed"))?;
                assert!(!line.contains("STARTTLS"));
                if line.as_bytes().get(3) != Some(&b'-') {
                    codes.push(line[..3].to_owned());
                    break;
                }
            }
        }
        assert_eq!(codes, ["250", "250", "250", "354", "250", "221"]);
        drop(writer);
        edge.await??;
        assert_eq!(
            *deliveries.lock().expect("test lock is not poisoned"),
            [("mail@example.test".to_owned(), b"secret\r\n".to_vec())]
        );
        Ok(())
    }
}
