//! IMAP connections, driven by the portable session.

use std::{net::IpAddr, time::Duration};

use haku_contract::MailAccountAccess;
use haku_protocol::imap::{
    AppendResult, Authentication, Credentials, Event, ExpungeResult, FetchRequest, FlagUpdateMode,
    MailboxMutationResult, MailboxRead, SearchResult, Session, StoreRequest, StoreResult,
    TransferResult,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{Instant, sleep, timeout_at},
};

use tokio_rustls::TlsAcceptor;

use crate::{compute::Compute, sign_in::SignInLimits};

/// How long Edge waits for the client; RFC 3501 section 5.4 asks for at least 30 minutes.
const READ_TIMEOUT: Duration = Duration::from_mins(30);

/// Size of each read from the connection.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// Pause before reopening a failed IDLE mailbox watch so Edge does not hammer Compute.
const WATCH_RETRY_DELAY: Duration = Duration::from_secs(2);

/// Serves one IMAP connection until the client logs out, disconnects or times out.
///
/// # Errors
///
/// Returns an error if writing to or reading from the connection fails.
pub(crate) async fn serve<S>(
    mut stream: S,
    compute: &Compute,
    client: IpAddr,
    limits: &SignInLimits,
    max_message_size: u64,
    tls: &TlsAcceptor,
    implicit: bool,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    if implicit {
        let mut stream = tls.accept(stream).await?;
        let mut session = Session::with_max_message_size(max_message_size);
        stream.write_all(&session.greeting()).await?;
        converse(&mut stream, &mut session, compute, client, limits).await?;
        stream.shutdown().await?;
    } else {
        let mut session = Session::plaintext(max_message_size);
        stream.write_all(&session.greeting()).await?;
        if converse(&mut stream, &mut session, compute, client, limits).await? {
            let mut stream = tls.accept(stream).await?;
            session.tls_started();
            converse(&mut stream, &mut session, compute, client, limits).await?;
            stream.shutdown().await?;
        }
    }
    Ok(())
}

/// Returns true if the client requested a TLS upgrade.
async fn converse<S>(
    stream: &mut S,
    session: &mut Session,
    compute: &Compute,
    client: IpAddr,
    limits: &SignInLimits,
) -> std::io::Result<bool>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut access: Option<MailAccountAccess> = None;
    let mut buffer = vec![0; READ_BUFFER_SIZE];
    let sign_in_scope = (client, limits);
    let mut deadline = Instant::now() + READ_TIMEOUT;
    loop {
        while let Some(event) = session.next_event() {
            if matches!(event, Event::StartTls) {
                stream.flush().await?;
                return Ok(true);
            }
            if handle(event, stream, session, &mut access, compute, sign_in_scope).await? {
                stream.flush().await?;
                return Ok(false);
            }
        }
        stream.flush().await?;
        let read = if let (Some((name, after)), Some(access)) = (session.idle_mailbox(), &access) {
            tokio::select! {
                read = timeout_at(deadline, stream.read(&mut buffer)) => read,
                refreshed = watch(compute, access, name.to_owned(), after) => {
                    session.mailbox_refreshed(refreshed);
                    continue;
                }
            }
        } else {
            timeout_at(deadline, stream.read(&mut buffer)).await
        };
        let read = match read {
            Ok(read) => read?,
            Err(_elapsed) => {
                stream.write_all(b"* BYE Idle too long\r\n").await?;
                stream.flush().await?;
                return Ok(false);
            }
        };
        if read == 0 {
            return Ok(false);
        }
        deadline = Instant::now() + READ_TIMEOUT;
        session.receive(&buffer[..read]);
    }
}

/// Reopens a failed watch after a pause instead of hammering Compute.
async fn watch(
    compute: &Compute,
    access: &MailAccountAccess,
    name: String,
    after: u64,
) -> MailboxRead {
    let read = compute.read_mailbox(access, name, Some(after)).await;
    if !matches!(read, MailboxRead::Found(_)) {
        sleep(WATCH_RETRY_DELAY).await;
    }
    read
}

/// Acts on one session event; returns true when the connection should close.
async fn handle<S>(
    event: Event,
    stream: &mut S,
    session: &mut Session,
    access: &mut Option<MailAccountAccess>,
    compute: &Compute,
    (client, limits): (IpAddr, &SignInLimits),
) -> std::io::Result<bool>
where
    S: AsyncWrite + Unpin,
{
    match event {
        Event::Reply(reply) => stream.write_all(&reply).await?,
        Event::Authenticate(credentials) => {
            stream.flush().await?;
            session.authenticated(sign_in(compute, credentials, access, client, limits).await);
        }
        Event::Close => return Ok(true),
        Event::StartTls => unreachable!("handled before dispatch"),
        Event::ListMailboxes
        | Event::ListSubscribedMailboxes
        | Event::ReadMailbox(_)
        | Event::RefreshMailbox(_)
        | Event::CreateMailbox(_)
        | Event::DeleteMailbox(_)
        | Event::RenameMailbox { .. }
        | Event::SubscribeMailbox { .. } => {
            handle_mailbox_event(event, stream, session, access.as_ref(), compute).await?;
        }
        Event::Fetch(_)
        | Event::StoreFlags(_)
        | Event::CopyMessages(_)
        | Event::MoveMessages(_)
        | Event::ExpungeMailbox(_)
        | Event::AppendMessage(_)
        | Event::SearchMailbox(_) => {
            handle_message_event(event, stream, session, access.as_ref(), compute).await?;
        }
    }
    Ok(false)
}

async fn handle_mailbox_event<S>(
    event: Event,
    stream: &mut S,
    session: &mut Session,
    access: Option<&MailAccountAccess>,
    compute: &Compute,
) -> std::io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    let Some(access) = access else {
        reject_without_access(&event, session);
        return Ok(());
    };
    stream.flush().await?;
    match event {
        Event::ListMailboxes => {
            let names = compute.list_mailboxes(access).await;
            session.mailboxes_listed(names.as_deref());
        }
        Event::ListSubscribedMailboxes => {
            let mailboxes = compute.list_subscribed_mailboxes(access).await;
            session.subscribed_mailboxes_listed(mailboxes.as_deref());
        }
        Event::ReadMailbox(name) => {
            let read = compute.read_mailbox(access, name, None).await;
            session.mailbox_read(read);
        }
        Event::RefreshMailbox(name) => {
            let read = compute.read_mailbox(access, name, None).await;
            session.mailbox_refreshed(read);
        }
        Event::CreateMailbox(name) => {
            session.mailbox_mutated(compute.create_mailbox(access, name).await);
        }
        Event::DeleteMailbox(name) => {
            session.mailbox_mutated(compute.delete_mailbox(access, name).await);
        }
        Event::RenameMailbox { from, to } => {
            session.mailbox_mutated(compute.rename_mailbox(access, from, to).await);
        }
        Event::SubscribeMailbox { name, subscribed } => {
            session.mailbox_mutated(compute.subscribe_mailbox(access, name, subscribed).await);
        }
        Event::Reply(_)
        | Event::Authenticate(_)
        | Event::Fetch(_)
        | Event::StoreFlags(_)
        | Event::CopyMessages(_)
        | Event::MoveMessages(_)
        | Event::ExpungeMailbox(_)
        | Event::AppendMessage(_)
        | Event::SearchMailbox(_)
        | Event::StartTls
        | Event::Close => {}
    }
    Ok(())
}

async fn handle_message_event<S>(
    event: Event,
    stream: &mut S,
    session: &mut Session,
    access: Option<&MailAccountAccess>,
    compute: &Compute,
) -> std::io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    let Some(access) = access else {
        reject_without_access(&event, session);
        return Ok(());
    };
    stream.flush().await?;
    match event {
        Event::Fetch(request) => match fetch(&request, stream, session, access, compute).await? {
            Some(change_counter) => session.fetch_finished(true, change_counter),
            None => session.fetch_finished(false, None),
        },
        Event::StoreFlags(request) => {
            session.flags_stored(compute.store_flags(access, &request).await);
        }
        Event::CopyMessages(request) => {
            session.messages_copied(compute.copy_messages(access, &request).await);
        }
        Event::MoveMessages(request) => {
            session.messages_moved(compute.move_messages(access, &request).await);
        }
        Event::ExpungeMailbox(request) => {
            session.mailbox_expunged(compute.expunge_mailbox(access, &request).await);
        }
        Event::AppendMessage(request) => {
            session.message_appended(compute.append_message(access, request).await);
        }
        Event::SearchMailbox(request) => {
            session.mailbox_searched(compute.search_mailbox(access, &request).await);
        }
        Event::Reply(_)
        | Event::Authenticate(_)
        | Event::ListMailboxes
        | Event::ListSubscribedMailboxes
        | Event::ReadMailbox(_)
        | Event::RefreshMailbox(_)
        | Event::CreateMailbox(_)
        | Event::DeleteMailbox(_)
        | Event::RenameMailbox { .. }
        | Event::SubscribeMailbox { .. }
        | Event::StartTls
        | Event::Close => {}
    }
    Ok(())
}

fn reject_without_access(event: &Event, session: &mut Session) {
    match event {
        Event::ListMailboxes => session.mailboxes_listed(None),
        Event::ListSubscribedMailboxes => session.subscribed_mailboxes_listed(None),
        Event::ReadMailbox(_) => session.mailbox_read(MailboxRead::Unavailable),
        Event::RefreshMailbox(_) => session.mailbox_refreshed(MailboxRead::Unavailable),
        Event::Fetch(_) => session.fetch_finished(false, None),
        Event::CreateMailbox(_)
        | Event::DeleteMailbox(_)
        | Event::RenameMailbox { .. }
        | Event::SubscribeMailbox { .. } => {
            session.mailbox_mutated(MailboxMutationResult::Unavailable);
        }
        Event::StoreFlags(_) => session.flags_stored(StoreResult::Unavailable),
        Event::CopyMessages(_) => session.messages_copied(TransferResult::Unavailable),
        Event::MoveMessages(_) => session.messages_moved(TransferResult::Unavailable),
        Event::ExpungeMailbox(_) => session.mailbox_expunged(ExpungeResult::Unavailable),
        Event::AppendMessage(_) => session.message_appended(AppendResult::Unavailable),
        Event::SearchMailbox(_) => session.mailbox_searched(SearchResult::Unavailable),
        Event::Reply(_) | Event::Authenticate(_) | Event::StartTls | Event::Close => {}
    }
}

/// Checks credentials with Compute and keeps the mail account they name.
async fn sign_in(
    compute: &Compute,
    credentials: Credentials,
    access: &mut Option<MailAccountAccess>,
    client: IpAddr,
    limits: &SignInLimits,
) -> Authentication {
    let Some(attempt) = limits.begin(client, Some(&credentials.username)) else {
        return Authentication::Rejected;
    };
    match compute.authenticate(credentials).await {
        Ok(Some(mail_account)) => {
            tracing::info!(
                event = "imap.sign_in",
                instance_id = %mail_account.instance_id,
                mail_account_id = %mail_account.mail_account_id,
                "IMAP sign-in"
            );
            *access = Some(mail_account);
            Authentication::Accepted
        }
        Ok(None) => {
            attempt.rejected();
            Authentication::Rejected
        }
        Err(()) => Authentication::Unavailable,
    }
}

/// Writes one response per message, holding at most one message in memory.
///
/// Returns `None` when a message could not be read or `\Seen` flags could not be stored,
/// and `Some(change_counter)` on success (with `Some(counter)` when `\Seen` was updated).
async fn fetch<S>(
    request: &FetchRequest,
    stream: &mut S,
    session: &Session,
    access: &MailAccountAccess,
    compute: &Compute,
) -> std::io::Result<Option<Option<u64>>>
where
    S: AsyncWrite + Unpin,
{
    for target in &request.messages {
        let content = if target.needs_content {
            stream.flush().await?;
            let Some(content) = compute
                .read_message(access, &request.mailbox_id, target.message.uid)
                .await
            else {
                return Ok(None);
            };
            Some(content)
        } else {
            None
        };
        let response = session.fetch_response(target, content.as_deref());
        for chunk in &response.chunks {
            stream.write_all(chunk.as_bytes()).await?;
        }
    }
    if request.mark_seen_uids.is_empty() {
        return Ok(Some(None));
    }
    let store = StoreRequest {
        mailbox_id: request.mailbox_id.clone(),
        uids: request.mark_seen_uids.clone(),
        mode: FlagUpdateMode::Add,
        deleted: false,
        keywords: vec![String::from("$seen")],
    };
    match compute.store_flags(access, &store).await {
        StoreResult::Completed { change_counter, .. } => Ok(Some(Some(change_counter))),
        StoreResult::NotFound | StoreResult::Unavailable => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        Json, Router,
        body::to_bytes,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use haku_contract::{
        APPEND_MESSAGE_PATH, APPEND_REQUEST_HEADER, AUTHENTICATE_MAIL_ACCOUNT_PATH,
        AppendMessageRequest, AppendOutcome, AuthenticateMailAccountRequest,
        AuthenticateMailAccountResponse, COPY_MESSAGES_PATH, CREATE_MAILBOX_PATH,
        CreateMailboxRequest, DELETE_MAILBOX_PATH, DeleteMailboxRequest, EXPUNGE_MAILBOX_PATH,
        ExpungeMailboxRequest, ExpungeMailboxResponse, LIST_MAILBOXES_PATH,
        LIST_SUBSCRIBED_MAILBOXES_PATH, ListMailboxesRequest, ListMailboxesResponse,
        ListSubscribedMailboxesResponse, MOVE_MESSAGES_PATH, MailAccountAccess, MailboxContents,
        MailboxMessage, MailboxMutationOutcome, MailboxMutationResponse, READ_MAILBOX_PATH,
        READ_MESSAGE_PATH, RENAME_MAILBOX_PATH, ReadMailboxRequest, ReadMailboxResponse,
        ReadMessageRequest, RenameMailboxRequest, SEARCH_MAILBOX_PATH, STORE_FLAGS_PATH,
        SUBSCRIBE_MAILBOX_PATH, SearchMailboxRequest, SearchMailboxResponse, StoreFlagsRequest,
        StoreFlagsResponse, StoredMessageFlags, SubscribeMailboxRequest, SubscribedMailbox,
        TransferMessagesRequest, TransferOutcome,
    };
    use secrecy::{ExposeSecret, SecretString};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use crate::compute::Compute;

    const MESSAGE: &[u8] = b"Subject: Hello\r\n\r\nHello\r\n";

    fn access() -> MailAccountAccess {
        MailAccountAccess {
            instance_id: "ddd38c02-be36-4a2e-a537-b104ddebeea0".to_owned(),
            mail_account_id: "account".to_owned(),
        }
    }

    /// Starts a stand-in for Compute with one mail account holding one message.
    async fn fake_compute() -> anyhow::Result<Compute> {
        let application = Router::new()
            .route(
                AUTHENTICATE_MAIL_ACCOUNT_PATH,
                post(
                    |Json(request): Json<AuthenticateMailAccountRequest>| async move {
                        let valid = request.username == "mail@example.test"
                            && request.password.expose_secret() == "secret";
                        Json(AuthenticateMailAccountResponse {
                            mail_account: valid.then(access),
                        })
                    },
                ),
            )
            .route(
                LIST_MAILBOXES_PATH,
                post(|Json(request): Json<ListMailboxesRequest>| async move {
                    assert_eq!(request.mail_account, access());
                    Json(ListMailboxesResponse {
                        names: vec!["INBOX".to_owned()],
                    })
                }),
            )
            .route(
                READ_MAILBOX_PATH,
                post(|Json(request): Json<ReadMailboxRequest>| async move {
                    Json(ReadMailboxResponse {
                        mailbox: (request.name == "INBOX").then(|| MailboxContents {
                            id: "inbox".to_owned(),
                            uid_validity: 7,
                            uid_next: 2,
                            change_counter: 1,
                            messages: vec![MailboxMessage {
                                envelope: None,
                                body_structure: None,
                                uid: haku_core::message::Uid::new(1).expect("nonzero UID"),
                                size: MESSAGE.len() as u64,
                                received_at: 0,
                                deleted: false,
                                keywords: Vec::new(),
                            }],
                        }),
                    })
                }),
            )
            .route(
                READ_MESSAGE_PATH,
                post(|Json(request): Json<ReadMessageRequest>| async move {
                    if request.mailbox_id == "inbox" && request.uid.get() == 1 {
                        Ok(MESSAGE.to_vec())
                    } else {
                        Err(StatusCode::NOT_FOUND)
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?).parse()?;
        tokio::spawn(async move { axum::serve(listener, application).await });
        Ok(Compute::new(url, SecretString::from("0".repeat(64))))
    }

    /// Sends the whole script, then returns everything Edge wrote until it closed.
    async fn converse(compute: Compute, script: &str) -> anyhow::Result<String> {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let edge = tokio::spawn(async move {
            let mut server = server;
            let mut session = haku_protocol::imap::Session::with_max_message_size(
                haku_protocol::imap::DEFAULT_MAX_APPEND_SIZE,
            );
            server.write_all(&session.greeting()).await?;
            super::converse(
                &mut server,
                &mut session,
                &compute,
                std::net::Ipv4Addr::LOCALHOST.into(),
                &crate::sign_in::SignInLimits::default(),
            )
            .await
        });
        client.write_all(script.as_bytes()).await?;
        let mut output = Vec::new();
        client.read_to_end(&mut output).await?;
        edge.await??;
        Ok(String::from_utf8(output)?)
    }

    #[tokio::test]
    async fn tls_listeners_protect_authentication_and_reload() -> anyhow::Result<()> {
        use crate::tls::{
            Certificates,
            testing::{TestCertificate, connect},
        };
        use tokio::io::{AsyncBufReadExt, BufReader};
        let directory = tempfile::tempdir()?;
        let certificate = TestCertificate::generate()?;
        let certificates = Certificates::load(certificate.write(directory.path())?)?;
        let acceptor = certificates.acceptor()?;
        let compute = fake_compute().await?;
        let (client, server) = tokio::io::duplex(65536);
        let tls = acceptor.clone();
        let task = tokio::spawn(async move {
            super::serve(
                server,
                &compute,
                std::net::Ipv4Addr::LOCALHOST.into(),
                &crate::sign_in::SignInLimits::default(),
                1024,
                &tls,
                false,
            )
            .await
        });
        let mut client = BufReader::new(client);
        let mut line = String::new();
        client.read_line(&mut line).await?;
        assert!(line.contains("STARTTLS LOGINDISABLED"));
        client.get_mut().write_all(b"a LOGIN mail@example.test secret\r\nb AUTHENTICATE PLAIN\r\nc STARTTLS\r\nx LOGIN mail@example.test secret\r\n").await?;
        for expected in ["a NO", "b NO", "c OK"] {
            line.clear();
            client.read_line(&mut line).await?;
            assert!(line.starts_with(expected), "{line}");
        }
        assert_eq!(client.buffer(), &[] as &[u8]);
        let mut client = BufReader::new(connect(client.into_inner(), &certificate.der).await?);
        client
            .get_mut()
            .write_all(b"d CAPABILITY\r\ne LOGIN mail@example.test secret\r\nf LOGOUT\r\n")
            .await?;
        let mut output = String::new();
        client.read_to_string(&mut output).await?;
        assert!(output.contains("AUTH=PLAIN"));
        assert!(!output.contains("LOGINDISABLED"));
        assert!(!output.contains("x OK"));
        assert!(output.contains("e OK"), "{output}");
        task.await??;

        let replacement = TestCertificate::generate()?;
        replacement.write(directory.path())?;
        assert!(certificates.reload()?);
        let compute = fake_compute().await?;
        let (client, server) = tokio::io::duplex(65536);
        let task = tokio::spawn(async move {
            super::serve(
                server,
                &compute,
                std::net::Ipv4Addr::LOCALHOST.into(),
                &crate::sign_in::SignInLimits::default(),
                1024,
                &acceptor,
                true,
            )
            .await
        });
        let mut client = BufReader::new(connect(client, &replacement.der).await?);
        line.clear();
        client.read_line(&mut line).await?;
        assert!(line.contains("AUTH=PLAIN"));
        client
            .get_mut()
            .write_all(b"a LOGIN mail@example.test secret\r\nb LOGOUT\r\n")
            .await?;
        output.clear();
        client.read_to_string(&mut output).await?;
        assert!(output.contains("a OK"), "{output}");
        task.await??;
        Ok(())
    }

    #[tokio::test]
    async fn client_signs_in_and_reads_the_inbox() -> anyhow::Result<()> {
        let output = converse(
            fake_compute().await?,
            "a LOGIN mail@example.test wrong\r\n\
             b LOGIN mail@example.test secret\r\n\
             c LIST \"\" *\r\n\
             d SELECT INBOX\r\n\
             e UID FETCH 1:* (UID RFC822.SIZE BODY.PEEK[])\r\n\
             f LOGOUT\r\n",
        )
        .await?;
        assert!(output.contains("a NO [AUTHENTICATIONFAILED]"), "{output}");
        assert!(output.contains("b OK"), "{output}");
        assert!(output.contains("* LIST () \"/\" INBOX\r\n"), "{output}");
        assert!(output.contains("* OK [UIDVALIDITY 7]"), "{output}");
        assert!(
            output.contains(
                "* 1 FETCH (UID 1 RFC822.SIZE 25 BODY[] {25}\r\nSubject: Hello\r\n\r\nHello\r\n)\r\ne OK FETCH completed\r\n"
            ),
            "{output}"
        );
        assert!(output.ends_with("* BYE Logging out\r\nf OK LOGOUT completed\r\n"));
        Ok(())
    }

    #[tokio::test]
    async fn unreachable_compute_is_a_temporary_failure() -> anyhow::Result<()> {
        let compute = Compute::new(
            "http://127.0.0.1:9".parse()?,
            SecretString::from("0".repeat(64)),
        );
        let output = converse(compute, "a LOGIN mail@example.test secret\r\nb LOGOUT\r\n").await?;
        assert!(output.contains("a NO [UNAVAILABLE]"), "{output}");
        Ok(())
    }

    async fn fake_organise_compute() -> anyhow::Result<Compute> {
        let router = fake_message_organise_routes(fake_mailbox_routes(fake_organise_base()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?).parse()?;
        tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Compute::new(url, SecretString::from("0".repeat(64))))
    }

    fn fake_organise_base() -> Router {
        Router::new()
            .route(
                AUTHENTICATE_MAIL_ACCOUNT_PATH,
                post(
                    |Json(request): Json<AuthenticateMailAccountRequest>| async move {
                        let valid = request.username == "mail@example.test"
                            && request.password.expose_secret() == "secret";
                        Json(AuthenticateMailAccountResponse {
                            mail_account: valid.then(access),
                        })
                    },
                ),
            )
            .route(
                READ_MAILBOX_PATH,
                post(|Json(_request): Json<ReadMailboxRequest>| async move {
                    Json(ReadMailboxResponse {
                        mailbox: Some(MailboxContents {
                            id: "inbox".to_owned(),
                            uid_validity: 7,
                            uid_next: 2,
                            change_counter: 1,
                            messages: vec![MailboxMessage {
                                envelope: None,
                                body_structure: None,
                                uid: haku_core::message::Uid::new(1).expect("nonzero UID"),
                                size: MESSAGE.len() as u64,
                                received_at: 0,
                                deleted: false,
                                keywords: Vec::new(),
                            }],
                        }),
                    })
                }),
            )
            .route(
                READ_MESSAGE_PATH,
                post(|Json(_request): Json<ReadMessageRequest>| async move { MESSAGE.to_vec() }),
            )
    }

    fn fake_mailbox_routes(router: Router) -> Router {
        router
            .route(
                LIST_SUBSCRIBED_MAILBOXES_PATH,
                post(|Json(_request): Json<ListMailboxesRequest>| async move {
                    Json(ListSubscribedMailboxesResponse {
                        mailboxes: vec![SubscribedMailbox {
                            name: "Archive".to_owned(),
                            selectable: true,
                        }],
                    })
                }),
            )
            .route(
                CREATE_MAILBOX_PATH,
                post(|Json(_request): Json<CreateMailboxRequest>| async move {
                    Json(MailboxMutationResponse {
                        outcome: MailboxMutationOutcome::Ok,
                    })
                }),
            )
            .route(
                DELETE_MAILBOX_PATH,
                post(|Json(_request): Json<DeleteMailboxRequest>| async move {
                    Json(MailboxMutationResponse {
                        outcome: MailboxMutationOutcome::Ok,
                    })
                }),
            )
            .route(
                RENAME_MAILBOX_PATH,
                post(|Json(_request): Json<RenameMailboxRequest>| async move {
                    Json(MailboxMutationResponse {
                        outcome: MailboxMutationOutcome::Ok,
                    })
                }),
            )
            .route(
                SUBSCRIBE_MAILBOX_PATH,
                post(|Json(_request): Json<SubscribeMailboxRequest>| async move {
                    Json(MailboxMutationResponse {
                        outcome: MailboxMutationOutcome::Ok,
                    })
                }),
            )
    }

    fn test_uid(value: u32) -> haku_core::message::Uid {
        haku_core::message::Uid::new(value).expect("test UIDs are nonzero")
    }

    fn fake_message_organise_routes(router: Router) -> Router {
        router
            .route(
                STORE_FLAGS_PATH,
                post(|Json(request): Json<StoreFlagsRequest>| async move {
                    Json(StoreFlagsResponse {
                        found: true,
                        change_counter: 2,
                        messages: request
                            .uids
                            .into_iter()
                            .map(|uid| StoredMessageFlags {
                                uid,
                                deleted: request.deleted,
                                keywords: request.keywords.clone(),
                            })
                            .collect(),
                    })
                }),
            )
            .route(
                COPY_MESSAGES_PATH,
                post(|Json(request): Json<TransferMessagesRequest>| async move {
                    Json(TransferOutcome::Completed {
                        destination_uid_validity: 9,
                        source_uids: request.uids,
                        destination_uids: vec![test_uid(11)],
                        change_counter: 3,
                    })
                }),
            )
            .route(
                MOVE_MESSAGES_PATH,
                post(|Json(request): Json<TransferMessagesRequest>| async move {
                    Json(TransferOutcome::Completed {
                        destination_uid_validity: 9,
                        source_uids: request.uids,
                        destination_uids: vec![test_uid(12)],
                        change_counter: 4,
                    })
                }),
            )
            .route(
                EXPUNGE_MAILBOX_PATH,
                post(|Json(_request): Json<ExpungeMailboxRequest>| async move {
                    Json(ExpungeMailboxResponse {
                        found: true,
                        change_counter: 5,
                        expunged_uids: vec![test_uid(1)],
                    })
                }),
            )
            .route(
                APPEND_MESSAGE_PATH,
                post(|headers: HeaderMap, body: axum::body::Body| async move {
                    let raw = headers
                        .get(APPEND_REQUEST_HEADER)
                        .and_then(|v| STANDARD.decode(v.as_bytes()).ok())
                        .unwrap_or_default();
                    let meta: AppendMessageRequest =
                        serde_json::from_slice(&raw).expect("valid append header");
                    let bytes = to_bytes(body, 1024).await.expect("body fits");
                    Json(AppendOutcome::Appended {
                        uid_validity: 7,
                        uid: test_uid(2),
                        change_counter: 6,
                        size: bytes.len() as u64,
                        received_at: meta.received_at.unwrap_or(100),
                        deleted: meta.deleted,
                        keywords: meta.keywords,
                        imap_metadata: haku_protocol::imap::message_metadata(&bytes),
                    })
                }),
            )
            .route(
                SEARCH_MAILBOX_PATH,
                post(|Json(_request): Json<SearchMailboxRequest>| async move {
                    Json(SearchMailboxResponse {
                        found: true,
                        uids: vec![test_uid(1)],
                    })
                }),
            )
    }

    #[tokio::test]
    async fn organise_commands_relay_between_client_and_compute() -> anyhow::Result<()> {
        let output = converse(
            fake_organise_compute().await?,
            "a LOGIN mail@example.test secret\r\n\
             b CREATE Archive\r\n\
             c SUBSCRIBE Archive\r\n\
             d LSUB \"\" *\r\n\
             e APPEND Archive (\\Seen) {25}\r\nSubject: Hello\r\n\r\nHello\r\n\r\n\
             f SELECT INBOX\r\n\
             g FETCH 1 BODY[]\r\n\
             h SEARCH ALL\r\n\
             i STORE 1 +FLAGS (\\Deleted)\r\n\
             j COPY 1 Archive\r\n\
             k MOVE 1 Archive\r\n\
             l EXPUNGE\r\n\
             m CLOSE\r\n\
             n RENAME Archive Old\r\n\
             o DELETE Old\r\n\
             p LOGOUT\r\n",
        )
        .await?;
        assert!(output.contains("b OK CREATE completed\r\n"), "{output}");
        assert!(output.contains("c OK SUBSCRIBE completed\r\n"), "{output}");
        assert!(output.contains("* LSUB () \"/\" Archive\r\n"), "{output}");
        assert!(
            output.contains("e OK [APPENDUID 7 2] APPEND completed\r\n"),
            "{output}"
        );
        assert!(output.contains("g OK FETCH completed\r\n"), "{output}");
        assert!(output.contains("* SEARCH 1\r\n"), "{output}");
        assert!(
            output.contains("* 1 FETCH (FLAGS (\\Deleted))\r\n"),
            "{output}"
        );
        assert!(
            output.contains("j OK [COPYUID 9 1 11] COPY completed\r\n"),
            "{output}"
        );
        assert!(
            output.contains("* OK [COPYUID 9 1 12] Moved\r\n"),
            "{output}"
        );
        assert!(output.contains("* 1 EXPUNGE\r\n"), "{output}");
        assert!(output.contains("m OK CLOSE completed\r\n"), "{output}");
        assert!(output.contains("n OK RENAME completed\r\n"), "{output}");
        assert!(output.contains("o OK DELETE completed\r\n"), "{output}");
        Ok(())
    }
}
