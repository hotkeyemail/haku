//! IMAP connections, driven by the portable session.

use std::{net::IpAddr, time::Duration};

use haku_contract::MailAccountAccess;
use haku_protocol::imap::{Authentication, Credentials, Event, FetchRequest, MailboxRead, Session};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{Instant, sleep, timeout_at},
};

use crate::{compute::Compute, sign_in::SignInLimits};

/// How long Edge waits for the client; RFC 3501 section 5.4 asks for at least 30 minutes.
const READ_TIMEOUT: Duration = Duration::from_mins(30);

/// Size of each read from the connection.
const READ_BUFFER_SIZE: usize = 16 * 1024;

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
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut session = Session::new();
    stream.write_all(&session.greeting()).await?;
    let mut access: Option<MailAccountAccess> = None;
    let mut buffer = vec![0; READ_BUFFER_SIZE];
    let sign_in_scope = (client, limits);
    let mut deadline = Instant::now() + READ_TIMEOUT;
    loop {
        while let Some(event) = session.next_event() {
            if handle(
                event,
                &mut stream,
                &mut session,
                &mut access,
                compute,
                sign_in_scope,
            )
            .await?
            {
                return stream.flush().await;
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
                return stream.flush().await;
            }
        };
        if read == 0 {
            return Ok(());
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
        sleep(Duration::from_secs(2)).await;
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
        Event::ListMailboxes => {
            stream.flush().await?;
            let names = match access {
                Some(access) => compute.list_mailboxes(access).await,
                None => None,
            };
            session.mailboxes_listed(names.as_deref());
        }
        Event::ReadMailbox(name) => {
            stream.flush().await?;
            let read = match access {
                Some(access) => compute.read_mailbox(access, name, None).await,
                None => MailboxRead::Unavailable,
            };
            session.mailbox_read(read);
        }
        Event::RefreshMailbox(name) => {
            let read = match access {
                Some(access) => compute.read_mailbox(access, name, None).await,
                None => MailboxRead::Unavailable,
            };
            session.mailbox_refreshed(read);
        }
        Event::Fetch(request) => {
            let complete = match access {
                Some(access) => fetch(&request, stream, session, access, compute).await?,
                None => false,
            };
            session.fetch_finished(complete);
        }
        Event::Close => return Ok(true),
    }
    Ok(false)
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
/// Returns false when a message could not be read.
async fn fetch<S>(
    request: &FetchRequest,
    stream: &mut S,
    session: &Session,
    access: &MailAccountAccess,
    compute: &Compute,
) -> std::io::Result<bool>
where
    S: AsyncWrite + Unpin,
{
    for target in &request.messages {
        let content = if request.needs_content {
            stream.flush().await?;
            let Some(content) = compute
                .read_message(access, &request.mailbox_id, target.message.uid)
                .await
            else {
                return Ok(false);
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
    Ok(true)
}

#[cfg(test)]
mod tests {
    use axum::{Json, Router, http::StatusCode, routing::post};
    use haku_contract::{
        AUTHENTICATE_MAIL_ACCOUNT_PATH, AuthenticateMailAccountRequest,
        AuthenticateMailAccountResponse, LIST_MAILBOXES_PATH, ListMailboxesRequest,
        ListMailboxesResponse, MailAccountAccess, MailboxContents, MailboxMessage,
        READ_MAILBOX_PATH, READ_MESSAGE_PATH, ReadMailboxRequest, ReadMailboxResponse,
        ReadMessageRequest,
    };
    use secrecy::{ExposeSecret, SecretString};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::serve;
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
                                uid: 1,
                                size: MESSAGE.len() as u64,
                                received_at: 0,
                            }],
                        }),
                    })
                }),
            )
            .route(
                READ_MESSAGE_PATH,
                post(|Json(request): Json<ReadMessageRequest>| async move {
                    if request.mailbox_id == "inbox" && request.uid == 1 {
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
            serve(
                server,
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
}
