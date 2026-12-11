//! Inbound SMTP and Submission connections, driven by the portable session.

mod submission;

use std::{collections::HashMap, net::IpAddr, time::Duration};

use haku_contract::DeliveryRecipient;
use haku_protocol::smtp::{Event, RecipientStatus, Session, SessionConfig};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

use uuid::Uuid;

use crate::{
    compute::{Compute, Envelope, Upload},
    routing::{Route, Routes},
    sign_in::SignInLimits,
};

/// One connection's state outside the portable session.
struct Connection<'a> {
    client_ip: IpAddr,
    received_by: &'a str,
    mail: Mail<'a>,
}

enum Mail<'a> {
    Inbound {
        routes: &'a Routes,
        upload: Option<Upload>,
        instances: HashMap<String, Uuid>,
    },
    Submission(submission::Connection<'a>),
}

/// How long Edge waits for the client between reads; RFC 5321 section 4.5.3.2.7 suggests 5 minutes.
const READ_TIMEOUT: Duration = Duration::from_mins(5);

/// Size of each read from the connection.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// What the session asks of the connection after an event.
enum Next {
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
    stream: S,
    client_ip: IpAddr,
    config: SessionConfig,
    routes: &Routes,
    tls: &TlsAcceptor,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let received_by = config.hostname.clone();
    let mail = Mail::Inbound {
        routes,
        upload: None,
        instances: HashMap::new(),
    };
    serve_session(
        stream,
        Session::new(config),
        Connection {
            client_ip,
            received_by: &received_by,
            mail,
        },
        tls,
    )
    .await
}

/// Serves a Submission connection, securing the transport before greeting on the implicit port.
pub(crate) async fn serve_submission<S>(
    stream: S,
    client_ip: IpAddr,
    config: SessionConfig,
    compute: &Compute,
    limits: &SignInLimits,
    tls: &TlsAcceptor,
    implicit_tls: bool,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let received_by = config.hostname.clone();
    let mail = Mail::Submission(submission::Connection {
        compute,
        limits,
        access: None,
        upload: None,
        refusal: None,
    });
    let connection = Connection {
        client_ip,
        received_by: &received_by,
        mail,
    };
    let session = Session::submission(config, implicit_tls);
    if implicit_tls {
        serve_session(negotiate_tls(stream, tls).await?, session, connection, tls).await
    } else {
        serve_session(stream, session, connection, tls).await
    }
}

async fn serve_session<S>(
    mut stream: S,
    mut session: Session,
    mut connection: Connection<'_>,
    tls: &TlsAcceptor,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream.write_all(session.greeting().as_bytes()).await?;
    stream.flush().await?;
    let mut result = converse(&mut stream, &mut session, &mut connection).await;
    if matches!(result, Ok(Next::StartTls)) {
        let mut secure = negotiate_tls(stream, tls).await?;
        session.tls_started();
        // The session never asks for TLS twice.
        result = converse(&mut secure, &mut session, &mut connection).await;
    }
    if let Mail::Inbound {
        upload: Some(upload),
        ..
    } = connection.mail
    {
        upload.abort().await;
    }
    result.map(|_next| ())
}

async fn negotiate_tls<S>(
    stream: S,
    tls: &TlsAcceptor,
) -> std::io::Result<tokio_rustls::server::TlsStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    timeout(READ_TIMEOUT, tls.accept(stream))
        .await
        .map_err(|_elapsed| {
            std::io::Error::new(std::io::ErrorKind::TimedOut, "SMTP TLS handshake timed out")
        })?
}

/// Runs the session over the current transport until it closes or asks for TLS.
async fn converse<S>(
    stream: &mut S,
    session: &mut Session,
    connection: &mut Connection<'_>,
) -> std::io::Result<Next>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut buffer = vec![0; READ_BUFFER_SIZE];
    loop {
        while let Some(event) = session.next_event() {
            match event {
                Event::Reply(reply) => stream.write_all(&reply).await?,
                Event::StartTls => {
                    stream.flush().await?;
                    return Ok(Next::StartTls);
                }
                Event::Close => {
                    stream.flush().await?;
                    return Ok(Next::Close);
                }
                event @ (Event::CheckRecipient(_)
                | Event::Authenticate(_)
                | Event::MessageStarted { .. }) => {
                    stream.flush().await?;
                    connection.handle(event, session).await;
                }
                event @ (Event::MessageData(_)
                | Event::MessageEnded
                | Event::MessageAborted
                | Event::SubmissionRefused(_)) => {
                    connection.handle(event, session).await;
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
            return Ok(Next::Close);
        }
        session.receive(&buffer[..read]);
    }
}

impl Connection<'_> {
    async fn handle(&mut self, event: Event, session: &mut Session) {
        match event {
            Event::Authenticate(payload) => {
                if let Mail::Submission(connection) = &mut self.mail {
                    session.submission_authenticated(
                        connection.authenticate(self.client_ip, payload).await,
                    );
                }
            }
            Event::CheckRecipient(address) => {
                if let Mail::Inbound {
                    routes, instances, ..
                } = &mut self.mail
                {
                    let status = match routes.resolve(&address).await {
                        Some(Route::Accepted(instance_id)) => {
                            instances.insert(address.as_str().to_owned(), instance_id);
                            RecipientStatus::Accepted
                        }
                        Some(Route::UnknownMailAccount) => RecipientStatus::UnknownMailAccount,
                        Some(Route::NotRouted) => RecipientStatus::RelayDenied,
                        None => RecipientStatus::Unavailable,
                    };
                    session.recipient_checked(status);
                }
            }
            Event::MessageStarted {
                helo,
                mail_from,
                recipients,
                protocol,
            } => {
                self.start_message(helo, mail_from, recipients, protocol);
            }
            Event::MessageData(part) => self.send_part(part).await,
            Event::MessageEnded => match &mut self.mail {
                Mail::Inbound { upload, .. } => {
                    let stored = match upload.take() {
                        Some(upload) => upload.finish().await,
                        None => false,
                    };
                    session.message_stored(stored);
                }
                Mail::Submission(connection) => {
                    session.submission_finished(connection.finish_message().await);
                }
            },
            Event::MessageAborted => self.reject_oversized().await,
            Event::SubmissionRefused(refusal) => {
                if let Mail::Submission(connection) = &self.mail {
                    connection.log_refusal(refusal);
                }
            }
            Event::Reply(_) | Event::StartTls | Event::Close => {}
        }
    }

    async fn send_part(&mut self, part: Vec<u8>) {
        match &mut self.mail {
            Mail::Inbound { upload, .. } => {
                if let Some(upload) = upload {
                    upload.send(part).await;
                }
            }
            Mail::Submission(connection) => connection.send_part(part).await,
        }
    }

    async fn reject_oversized(&mut self) {
        match &mut self.mail {
            Mail::Inbound { upload, .. } => {
                if let Some(upload) = upload.take() {
                    upload.abort().await;
                }
            }
            Mail::Submission(connection) => connection.reject_oversized(),
        }
    }

    fn start_message(
        &mut self,
        helo: String,
        mail_from: String,
        recipients: Vec<haku_core::email_address::EmailAddress>,
        protocol: haku_protocol::smtp::TransmissionProtocol,
    ) {
        match &mut self.mail {
            Mail::Inbound {
                routes,
                upload,
                instances,
            } => {
                let recipients: Vec<DeliveryRecipient> = recipients
                    .into_iter()
                    .filter_map(|address| {
                        Some(DeliveryRecipient {
                            instance_id: *instances.get(address.as_str())?,
                            address,
                        })
                    })
                    .collect();
                *upload = Some(routes.compute().upload(&Envelope {
                    client_ip: self.client_ip,
                    received_by: self.received_by,
                    protocol,
                    helo: &helo,
                    mail_from: &mail_from,
                    recipients: &recipients,
                }));
            }
            Mail::Submission(connection) => connection.start_message(
                self.client_ip,
                self.received_by,
                helo,
                mail_from,
                recipients,
                protocol,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::Ipv4Addr,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    use axum::{
        Json, Router,
        body::Bytes,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use haku_contract::{
        AUTHENTICATE_MAIL_ACCOUNT_PATH, AuthenticateMailAccountResponse, CHECK_RECIPIENT_PATH,
        CLIENT_IP_HEADER, CheckRecipientRequest, CheckRecipientResponse, DELIVER_MESSAGE_PATH,
        HELO_HEADER, MAIL_FROM_HEADER, MailAccountAccess, RECEIVED_BY_HEADER, RECEIVED_WITH_HEADER,
        RECIPIENTS_HEADER, RecipientCheck,
    };
    use haku_protocol::smtp::{Session, SessionConfig};
    use secrecy::SecretString;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tracing::instrument::WithSubscriber as _;
    use uuid::Uuid;

    use super::{Connection, Mail, serve, serve_session};
    use crate::{
        compute::Compute,
        routing::Routes,
        sign_in::SignInLimits,
        tls::{
            Certificates,
            testing::{HOSTNAME, TestCertificate, connect},
        },
    };

    /// Each delivery's SMTP details, in the order the headers are listed, and its body.
    type Deliveries = Arc<Mutex<Vec<(Vec<String>, Vec<u8>)>>>;

    const DETAIL_HEADERS: [&str; 6] = [
        RECIPIENTS_HEADER,
        CLIENT_IP_HEADER,
        RECEIVED_BY_HEADER,
        RECEIVED_WITH_HEADER,
        HELO_HEADER,
        MAIL_FROM_HEADER,
    ];

    const LIMIT: u64 = 1024;

    const INSTANCE: Uuid = Uuid::from_u128(7);

    /// A stand-in for Compute that knows one mail account.
    struct FakeCompute {
        routes: Routes,
        deliveries: Deliveries,
        /// While set, recipient checks fail as they do when PostgreSQL is unreachable.
        registry_down: Arc<AtomicBool>,
    }

    async fn fake_compute(store_status: StatusCode) -> anyhow::Result<FakeCompute> {
        let deliveries = Deliveries::default();
        let recorded = Arc::clone(&deliveries);
        let registry_down = Arc::new(AtomicBool::new(false));
        let down = Arc::clone(&registry_down);
        let application = Router::new()
            .route(
                CHECK_RECIPIENT_PATH,
                post(
                    move |Json(request): Json<CheckRecipientRequest>| async move {
                        if down.load(Ordering::SeqCst) {
                            return Err(StatusCode::INTERNAL_SERVER_ERROR);
                        }
                        let recipient = match request.address.as_str() {
                            "mail@example.test" => RecipientCheck::Accepted,
                            address if address.ends_with("@example.test") => {
                                RecipientCheck::UnknownMailAccount
                            }
                            _ => RecipientCheck::NotRouted,
                        };
                        let instance_id =
                            (recipient != RecipientCheck::NotRouted).then_some(INSTANCE);
                        Ok(Json(CheckRecipientResponse {
                            recipient,
                            instance_id,
                        }))
                    },
                ),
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
        Ok(FakeCompute {
            routes: Routes::new(Compute::new(url, SecretString::from("0".repeat(64)))),
            deliveries,
            registry_down,
        })
    }

    fn config() -> SessionConfig {
        SessionConfig {
            hostname: HOSTNAME.to_owned(),
            max_message_size: LIMIT,
        }
    }

    /// Runs a client script against Edge and returns the reply codes in order.
    async fn converse(routes: &Routes, script: &[&str]) -> anyhow::Result<Vec<String>> {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let directory = tempfile::tempdir()?;
        let acceptor = Certificates::load(TestCertificate::generate()?.write(directory.path())?)?
            .acceptor()?;
        let routes = routes.clone();
        let edge = tokio::spawn(async move {
            serve(
                server,
                Ipv4Addr::new(192, 0, 2, 1).into(),
                config(),
                &routes,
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
    async fn refused_submission_envelopes_are_logged_without_addresses() -> anyhow::Result<()> {
        let application = Router::new().route(
            AUTHENTICATE_MAIL_ACCOUNT_PATH,
            post(|| async {
                Json(AuthenticateMailAccountResponse {
                    mail_account: Some(MailAccountAccess {
                        instance_id: INSTANCE.to_string(),
                        mail_account_id: "account-1".to_owned(),
                    }),
                })
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?).parse()?;
        tokio::spawn(async move { axum::serve(listener, application).await });

        let directory = tempfile::tempdir()?;
        let log_file = directory.path().join("edge.log");
        let subscriber = tracing_subscriber::fmt()
            .json()
            .flatten_event(true)
            .with_writer(std::fs::File::create(&log_file)?)
            .finish();
        let acceptor = Certificates::load(TestCertificate::generate()?.write(directory.path())?)?
            .acceptor()?;
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let edge = async move {
            let compute = Compute::new(url, SecretString::from("0".repeat(64)));
            let limits = SignInLimits::default();
            let connection = Connection {
                client_ip: Ipv4Addr::new(192, 0, 2, 1).into(),
                received_by: HOSTNAME,
                mail: Mail::Submission(super::submission::Connection {
                    compute: &compute,
                    limits: &limits,
                    access: None,
                    upload: None,
                    refusal: None,
                }),
            };
            // The session treats the transport as already secured, as on the implicit TLS port.
            let session = Session::submission(config(), true);
            serve_session(server, session, connection, &acceptor).await
        };
        let edge = tokio::spawn(edge.with_subscriber(subscriber));
        let sign_in = format!(
            "AUTH PLAIN {}\r\n",
            STANDARD.encode(b"\0mail@example.test\0password")
        );
        for command in [
            "EHLO client.example\r\n",
            &sign_in,
            "MAIL FROM:<intruder@example.test>\r\n",
            "MAIL FROM:<mail@example.test>\r\n",
            "RCPT TO:<private.person@[192.0.2.9]>\r\n",
            "DATA\r\n",
            "QUIT\r\n",
        ] {
            client.write_all(command.as_bytes()).await?;
        }
        let mut replies = String::new();
        client.read_to_string(&mut replies).await?;
        edge.await??;

        let log = std::fs::read_to_string(log_file)?;
        let mut reasons = Vec::new();
        for line in log.lines() {
            let event: serde_json::Value = serde_json::from_str(line)?;
            if event["event"] == "submission.rejected" {
                assert_eq!(event["instance_id"], INSTANCE.to_string());
                assert_eq!(event["mail_account_id"], "account-1");
                reasons.push(event["reason"].as_str().unwrap_or_default().to_owned());
            }
        }
        assert_eq!(
            reasons,
            ["forbidden_mail_from", "invalid_address", "no_recipients"],
            "{replies}"
        );
        for private in ["intruder@", "private.person", "mail@example.test"] {
            assert!(!log.contains(private), "{log}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn message_is_streamed_to_compute_and_acknowledged_once_stored() -> anyhow::Result<()> {
        let compute = fake_compute(StatusCode::NO_CONTENT).await?;
        let codes = converse(
            &compute.routes,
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
        let deliveries = compute
            .deliveries
            .lock()
            .expect("test lock is not poisoned");
        assert_eq!(
            *deliveries,
            [(
                vec![
                    format!("{INSTANCE}:mail@example.test"),
                    "192.0.2.1".to_owned(),
                    "mx.example.test".to_owned(),
                    "ESMTP".to_owned(),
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
        let compute = fake_compute(StatusCode::INTERNAL_SERVER_ERROR).await?;
        let codes = converse(
            &compute.routes,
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
        let compute = fake_compute(StatusCode::NO_CONTENT).await?;
        let codes = converse(
            &compute.routes,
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
        let compute = fake_compute(StatusCode::NO_CONTENT).await?;
        let body = format!("{}\r\n.\r\n", "x".repeat(2 * usize::try_from(LIMIT)?));
        let codes = converse(
            &compute.routes,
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
        assert_eq!(
            *compute
                .deliveries
                .lock()
                .expect("test lock is not poisoned"),
            []
        );
        Ok(())
    }

    #[tokio::test]
    async fn cached_addresses_keep_receiving_mail_while_the_registry_is_down() -> anyhow::Result<()>
    {
        let compute = fake_compute(StatusCode::NO_CONTENT).await?;
        let check = [
            "EHLO client.example\r\n",
            "MAIL FROM:<>\r\n",
            "RCPT TO:<mail@example.test>\r\n",
            "RCPT TO:<nobody@example.test>\r\n",
            "QUIT\r\n",
        ];
        assert_eq!(
            converse(&compute.routes, &check).await?[3..5],
            ["250", "550"]
        );

        compute.registry_down.store(true, Ordering::SeqCst);
        compute.routes.refresh();
        let codes = converse(
            &compute.routes,
            &[
                "EHLO client.example\r\n",
                "MAIL FROM:<>\r\n",
                "RCPT TO:<mail@example.test>\r\n",
                "RCPT TO:<nobody@example.test>\r\n",
                "RCPT TO:<new@example.test>\r\n",
                "DATA\r\n",
                "x\r\n.\r\n",
                "QUIT\r\n",
            ],
        )
        .await?;
        assert_eq!(codes[3..8], ["250", "550", "451", "354", "250"]);
        assert_eq!(
            *compute
                .deliveries
                .lock()
                .expect("test lock is not poisoned"),
            [(
                vec![
                    format!("{INSTANCE}:mail@example.test"),
                    "192.0.2.1".into(),
                    "mx.example.test".into(),
                    "ESMTP".into(),
                    "client.example".into(),
                    String::new()
                ],
                b"x\r\n".to_vec()
            )]
        );
        Ok(())
    }

    #[tokio::test]
    async fn message_is_received_after_starttls() -> anyhow::Result<()> {
        let compute = fake_compute(StatusCode::NO_CONTENT).await?;
        let routes = compute.routes.clone();
        let directory = tempfile::tempdir()?;
        let certificate = TestCertificate::generate()?;
        let acceptor = Certificates::load(certificate.write(directory.path())?)?.acceptor()?;
        let (client, server) = tokio::io::duplex(64 * 1024);
        let edge = tokio::spawn(async move {
            serve(
                server,
                Ipv4Addr::new(192, 0, 2, 1).into(),
                config(),
                &routes,
                &acceptor,
            )
            .await
        });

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
            *compute
                .deliveries
                .lock()
                .expect("test lock is not poisoned"),
            [(
                vec![
                    format!("{INSTANCE}:mail@example.test"),
                    "192.0.2.1".into(),
                    "mx.example.test".into(),
                    "ESMTPS".into(),
                    "client.example".into(),
                    "sender@outside.example".into()
                ],
                b"secret\r\n".to_vec()
            )]
        );
        Ok(())
    }

    #[tokio::test]
    async fn helo_sends_smtp_protocol_to_compute() -> anyhow::Result<()> {
        let compute = fake_compute(StatusCode::NO_CONTENT).await?;
        let codes = converse(
            &compute.routes,
            &[
                "HELO client.example\r\n",
                "MAIL FROM:<sender@outside.example>\r\n",
                "RCPT TO:<mail@example.test>\r\n",
                "DATA\r\n",
                "Subject: helo\r\n\r\nhi\r\n.\r\n",
                "QUIT\r\n",
            ],
        )
        .await?;
        assert_eq!(codes, ["220", "250", "250", "250", "354", "250", "221"]);
        assert_eq!(
            *compute
                .deliveries
                .lock()
                .expect("test lock is not poisoned"),
            [(
                vec![
                    format!("{INSTANCE}:mail@example.test"),
                    "192.0.2.1".into(),
                    "mx.example.test".into(),
                    "SMTP".into(),
                    "client.example".into(),
                    "sender@outside.example".into()
                ],
                b"Subject: helo\r\n\r\nhi\r\n".to_vec()
            )]
        );
        Ok(())
    }
}
