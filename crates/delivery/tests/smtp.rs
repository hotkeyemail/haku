//! External SMTP behavior against a scripted loopback recipient.

use std::{future, sync::Arc, time::Duration};

use haku_core::email_address::EmailAddress;
use haku_delivery::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch, DeliveryFailure, DeliveryReason,
    HandoffPermission, RecipientOutcome,
    external_smtp::{ExternalSmtp, ExternalTls, SmtpCredentials, SmtpEndpoint},
};
use haku_telemetry::redact::ReplyStage;
use rustls::{RootCertStore, ServerConfig, pki_types::ServerName};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufStream},
    net::{TcpListener, TcpSocket, TcpStream},
    sync::oneshot,
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_util::sync::CancellationToken;

const TLS_NAME: &str = "smtp.provider.test";
const PASSWORD: &str = "synthetic-password-sentinel";
const MESSAGE: &[u8] = b"Subject: scripted test\r\n\r\n.leading dot\r\nlast line\r\n";
const TEST_DEADLINE: Duration = Duration::from_secs(10);

fn tls() -> (TlsAcceptor, RootCertStore) {
    let identity = rcgen::generate_simple_self_signed(vec![TLS_NAME.to_owned()])
        .expect("generate test certificate");
    let certificate = identity.cert.der().clone();
    let mut roots = RootCertStore::empty();
    roots
        .add(certificate.clone())
        .expect("trust test certificate");
    let server = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate],
            identity
                .key_pair
                .serialize_der()
                .try_into()
                .expect("DER private key"),
        )
        .expect("configure receiver TLS");
    (TlsAcceptor::from(Arc::new(server)), roots)
}

async fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listen on loopback")
}

fn adapter(
    listener: &TcpListener,
    name: &'static str,
    mode: ExternalTls,
    roots: RootCertStore,
) -> ExternalSmtp {
    adapter_as(listener, name, mode, roots, "user")
}

fn adapter_as(
    listener: &TcpListener,
    name: &'static str,
    mode: ExternalTls,
    roots: RootCertStore,
    username: &str,
) -> ExternalSmtp {
    let endpoint = SmtpEndpoint {
        address: listener.local_addr().expect("bound address"),
        tls_name: ServerName::try_from(name).expect("valid TLS name"),
        ehlo_name: "haku.example.test".try_into().expect("valid EHLO name"),
    };
    ExternalSmtp::with_roots(
        endpoint,
        mode,
        SmtpCredentials::new(username.into(), PASSWORD.into()),
        roots,
    )
}

async fn expect_command<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
    expected: &str,
) {
    let mut command = String::new();
    stream.read_line(&mut command).await.expect("read command");
    assert_eq!(command, expected);
}

async fn reply<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut BufStream<S>, reply: &[u8]) {
    stream.write_all(reply).await.expect("write reply");
    stream.flush().await.expect("flush reply");
}

async fn authenticate<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
    response: &[u8],
) {
    expect_command(stream, "EHLO haku.example.test\r\n").await;
    reply(
        stream,
        b"250-provider.test\r\n250-AUTH PLAIN\r\n250 SIZE 30000000\r\n",
    )
    .await;
    expect_plain_auth(stream).await;
    reply(stream, response).await;
}

async fn expect_plain_auth<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut BufStream<S>) {
    let mut command = String::new();
    stream.read_line(&mut command).await.expect("read AUTH");
    assert!(command.starts_with("AUTH PLAIN "), "AUTH PLAIN expected");
}

async fn read_message<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let mut line = Vec::new();
    loop {
        let read = stream.read_until(b'\n', &mut line).await;
        let done = match read {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => true,
            Err(error) => panic!("read DATA: {error}"),
        };
        if line == b".\r\n" {
            return (bytes, true);
        }
        let unstuffed = line.strip_prefix(b".").unwrap_or(&line);
        bytes.extend_from_slice(unstuffed);
        if done {
            return (bytes, false);
        }
        line.clear();
    }
}

fn addresses() -> [EmailAddress; 4] {
    ["first", "forwarded", "retry", "missing"].map(|local| {
        format!("{local}@recipient.test")
            .parse()
            .expect("valid recipient")
    })
}

#[tokio::test]
async fn implicit_tls_preserves_recipient_order_and_applies_final_reply_only_to_accepted_recipients()
 {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept client");
        let mut stream = BufStream::new(tls.accept(socket).await.expect("TLS from first byte"));
        reply(&mut stream, b"220 provider.test ready\r\n").await;
        authenticate(&mut stream, b"235 2.7.0 logged in\r\n").await;
        expect_command(&mut stream, "MAIL FROM:<sender@haku.test> SIZE=51\r\n").await;
        reply(&mut stream, b"250 sender OK\r\n").await;
        for (recipient, response) in addresses().iter().zip([
            b"250 accepted\r\n".as_slice(),
            b"251 forwarded\r\n",
            b"450 4.2.0 try again\r\n",
            b"550 5.1.1 missing <missing@recipient.test>\r\n",
        ]) {
            expect_command(&mut stream, &format!("RCPT TO:<{recipient}>\r\n")).await;
            reply(&mut stream, response).await;
        }
        expect_command(&mut stream, "DATA\r\n").await;
        reply(&mut stream, b"354 send message\r\n").await;
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), true));
        reply(&mut stream, b"451 4.3.0 try the message again\r\n").await;
    });

    let mut body = MESSAGE;
    let sender = "sender@haku.test".parse().expect("valid envelope sender");
    let result = timeout(
        TEST_DEADLINE,
        adapter.deliver(DeliveryBatch {
            envelope_sender: Some(&sender),
            recipients: &addresses(),
            message: &mut body,
            message_length: MESSAGE.len() as u64,
            has_8bit_body: false,
            handoff_permission: Box::new(|accepted| {
                assert_eq!(accepted, [0, 1]);
                Box::pin(future::ready(true))
            }),
            cancellation: &CancellationToken::new(),
        }),
    )
    .await
    .expect("delivery finishes");
    server.await.expect("receiver finishes");
    let BatchOutcome::Recipients(outcomes) = result else {
        panic!("external SMTP cannot report Relay saturation");
    };
    let [
        RecipientOutcome::Temporary(first),
        RecipientOutcome::Temporary(forwarded),
        RecipientOutcome::Temporary(retry),
        RecipientOutcome::Permanent(missing),
    ] = outcomes.as_slice()
    else {
        panic!("unexpected results: {outcomes:?}");
    };
    assert_eq!(first, forwarded);
    assert_eq!(
        (first.stage, first.smtp_code, first.enhanced_status),
        (ReplyStage::FinalReply, Some(451), Some([4, 3, 0]))
    );
    assert_eq!(
        (retry.stage, retry.smtp_code),
        (ReplyStage::Rcpt, Some(450))
    );
    assert_eq!(
        (missing.stage, missing.smtp_code),
        (ReplyStage::Rcpt, Some(550))
    );
    assert_eq!(
        missing.smtp_reply_summary.as_deref(),
        Some("missing [redacted]@recipient.test")
    );
}

type Session = BufStream<TlsStream<TcpStream>>;

async fn implicit(listener: TcpListener, tls: TlsAcceptor) -> Session {
    let (socket, _) = listener.accept().await.expect("accept client");
    let mut stream = BufStream::new(tls.accept(socket).await.expect("connect with TLS"));
    reply(&mut stream, b"220 provider.test ready\r\n").await;
    stream
}

async fn starttls(listener: TcpListener, tls: TlsAcceptor) -> Session {
    let (socket, _) = listener.accept().await.expect("accept client");
    let mut stream = BufStream::new(socket);
    reply(&mut stream, b"220 provider.test ready\r\n").await;
    expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
    reply(
        &mut stream,
        b"250-provider.test\r\n250-AUTH LOGIN\r\n250 STARTTLS\r\n",
    )
    .await;
    expect_command(&mut stream, "STARTTLS\r\n").await;
    reply(&mut stream, b"220 go ahead\r\n").await;
    BufStream::new(
        tls.accept(stream.into_inner())
            .await
            .expect("upgrade to TLS"),
    )
}

async fn logged_in(listener: TcpListener, tls: TlsAcceptor) -> Session {
    let mut stream = implicit(listener, tls).await;
    authenticate(&mut stream, b"235 2.7.0 logged in\r\n").await;
    stream
}

async fn envelope(stream: &mut Session, mail: &str, rcpt_replies: &[&[u8]]) {
    expect_command(stream, mail).await;
    reply(stream, b"250 sender OK\r\n").await;
    for (recipient, response) in addresses().iter().zip(rcpt_replies) {
        expect_command(stream, &format!("RCPT TO:<{recipient}>\r\n")).await;
        reply(stream, response).await;
    }
}

async fn begin_data(stream: &mut Session) {
    expect_command(stream, "DATA\r\n").await;
    reply(stream, b"354 send message\r\n").await;
}

async fn quit<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut BufStream<S>) {
    expect_command(stream, "QUIT\r\n").await;
    reply(stream, b"221 closing\r\n").await;
}

async fn expect_closed<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut BufStream<S>) {
    let mut line = Vec::new();
    let result = stream.read_until(b'\n', &mut line).await;
    match result {
        Ok(length) => assert_eq!(length, 0, "client sent another command"),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof),
    }
    assert!(line.is_empty(), "client sent part of a command");
}

async fn attempt(
    adapter: &dyn DeliveryAdapter,
    mut body: &[u8],
    has_8bit_body: bool,
    recipients: usize,
    permission: HandoffPermission<'_>,
    cancellation: &CancellationToken,
) -> Vec<RecipientOutcome> {
    let length = body.len() as u64;
    let sender = "sender@haku.test".parse().expect("valid envelope sender");
    let result = timeout(
        TEST_DEADLINE,
        adapter.deliver(DeliveryBatch {
            envelope_sender: Some(&sender),
            recipients: &addresses()[..recipients],
            message: &mut body,
            message_length: length,
            has_8bit_body,
            handoff_permission: Box::new(move |accepted| permission(accepted)),
            cancellation,
        }),
    )
    .await
    .expect("delivery finishes");
    let BatchOutcome::Recipients(outcomes) = result else {
        panic!("external SMTP cannot report Relay saturation");
    };
    assert_eq!(outcomes.len(), recipients);
    outcomes
}

fn allow(_accepted: Vec<usize>) -> std::pin::Pin<Box<dyn future::Future<Output = bool> + Send>> {
    Box::pin(future::ready(true))
}

fn unexpected_permission(
    _accepted: Vec<usize>,
) -> std::pin::Pin<Box<dyn future::Future<Output = bool> + Send>> {
    panic!("permission must not be requested");
}

fn temporary(outcome: &RecipientOutcome) -> &DeliveryFailure {
    let RecipientOutcome::Temporary(failure) = outcome else {
        panic!("expected retryable result, got {outcome:?}");
    };
    failure
}

fn permanent(outcome: &RecipientOutcome) -> &DeliveryFailure {
    let RecipientOutcome::Permanent(failure) = outcome else {
        panic!("expected permanent result, got {outcome:?}");
    };
    failure
}

#[tokio::test]
async fn required_starttls_uses_only_the_encrypted_ehlo_capabilities() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::StartTls, roots);
    let server = tokio::spawn(async move {
        let mut stream = starttls(listener, tls).await;
        authenticate(&mut stream, b"235 2.7.0 logged in\r\n").await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), true));
        reply(&mut stream, b"250 2.0.0 accepted\r\n").await;
        quit(&mut stream).await;
    });

    assert_eq!(
        attempt(
            &adapter,
            MESSAGE,
            false,
            1,
            Box::new(allow),
            &CancellationToken::new()
        )
        .await,
        [RecipientOutcome::Accepted],
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn missing_starttls_closes_the_plaintext_connection_even_if_auth_is_advertised() {
    let (_tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::StartTls, roots);
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept client");
        let mut stream = BufStream::new(socket);
        reply(&mut stream, b"220 provider.test ready\r\n").await;
        expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
        reply(&mut stream, b"250-provider.test\r\n250 AUTH PLAIN\r\n").await;
        quit(&mut stream).await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    let failure = temporary(&outcomes[0]);
    assert_eq!(
        (failure.stage, failure.reason),
        (ReplyStage::Tls, DeliveryReason::StartTlsUnavailable)
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn rejects_a_trusted_certificate_for_the_wrong_name_in_both_modes() {
    for mode in [ExternalTls::Implicit, ExternalTls::StartTls] {
        let (tls, roots) = tls();
        let listener = listener().await;
        let adapter = adapter(&listener, "wrong.provider.test", mode, roots);
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept client");
            let mut stream = BufStream::new(socket);
            if mode == ExternalTls::StartTls {
                reply(&mut stream, b"220 provider.test ready\r\n").await;
                expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
                reply(&mut stream, b"250-provider.test\r\n250 STARTTLS\r\n").await;
                expect_command(&mut stream, "STARTTLS\r\n").await;
                reply(&mut stream, b"220 go ahead\r\n").await;
            }
            assert!(
                tls.accept(stream.into_inner()).await.is_err(),
                "TLS should fail"
            );
        });
        let outcomes = attempt(
            &adapter,
            MESSAGE,
            false,
            1,
            Box::new(unexpected_permission),
            &CancellationToken::new(),
        )
        .await;
        let failure = temporary(&outcomes[0]);
        assert_eq!(
            (failure.stage, failure.reason),
            (ReplyStage::Tls, DeliveryReason::CertificateNameMismatch)
        );
        server.await.expect("scripted receiver");
    }
}

#[tokio::test]
async fn encrypted_ehlo_rejection_is_a_permanent_connect_outcome_in_both_modes() {
    for mode in [ExternalTls::Implicit, ExternalTls::StartTls] {
        let (tls, roots) = tls();
        let listener = listener().await;
        let adapter = adapter(&listener, TLS_NAME, mode, roots);
        let server = tokio::spawn(async move {
            let mut stream = match mode {
                ExternalTls::Implicit => implicit(listener, tls).await,
                ExternalTls::StartTls => starttls(listener, tls).await,
            };
            expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
            reply(&mut stream, b"550 5.7.1 EHLO denied\r\n").await;
            expect_closed(&mut stream).await;
        });
        let outcomes = attempt(
            &adapter,
            MESSAGE,
            false,
            1,
            Box::new(unexpected_permission),
            &CancellationToken::new(),
        )
        .await;
        assert_eq!(
            permanent(&outcomes[0]),
            &DeliveryFailure {
                stage: ReplyStage::Connect,
                reason: DeliveryReason::Rejected,
                smtp_code: Some(550),
                enhanced_status: Some([5, 7, 1]),
                smtp_reply_summary: Some("EHLO denied".to_owned()),
            }
        );
        server.await.expect("scripted receiver");
    }
}

#[tokio::test]
async fn unsupported_auth_mechanisms_are_unavailable_without_an_auth_command() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = implicit(listener, tls).await;
        expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
        reply(
            &mut stream,
            b"250-provider.test\r\n250 AUTH CRAM-MD5 DIGEST-MD5\r\n",
        )
        .await;
        expect_closed(&mut stream).await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    server.await.expect("scripted receiver");
    assert_eq!(
        temporary(&outcomes[0]),
        &DeliveryFailure {
            stage: ReplyStage::Auth,
            reason: DeliveryReason::AuthenticationUnavailable,
            smtp_code: None,
            enhanced_status: None,
            smtp_reply_summary: None,
        }
    );
}

#[tokio::test]
async fn a_temporary_plain_auth_rejection_does_not_try_cram_md5() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = implicit(listener, tls).await;
        expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
        reply(
            &mut stream,
            b"250-provider.test\r\n250 AUTH PLAIN CRAM-MD5\r\n",
        )
        .await;
        expect_plain_auth(&mut stream).await;
        reply(
            &mut stream,
            b"454 4.7.0 authentication temporarily unavailable\r\n",
        )
        .await;
        quit(&mut stream).await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    server.await.expect("scripted receiver");
    assert_eq!(
        temporary(&outcomes[0]),
        &DeliveryFailure {
            stage: ReplyStage::Auth,
            reason: DeliveryReason::AuthenticationFailed,
            smtp_code: Some(454),
            enhanced_status: Some([4, 7, 0]),
            smtp_reply_summary: None,
        }
    );
}

#[tokio::test]
async fn auth_rejection_retries_with_code_and_status_but_without_reply_text() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = implicit(listener, tls).await;
        let echo = format!("535 5.7.8 AUTH PLAIN {PASSWORD}\r\n");
        authenticate(&mut stream, echo.as_bytes()).await;
        quit(&mut stream).await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        temporary(&outcomes[0]),
        &DeliveryFailure {
            stage: ReplyStage::Auth,
            reason: DeliveryReason::AuthenticationFailed,
            smtp_code: Some(535),
            enhanced_status: Some([5, 7, 8]),
            smtp_reply_summary: None,
        }
    );
    assert!(!format!("{adapter:?} {outcomes:?}").contains(PASSWORD));
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn size_and_eight_bit_mime_are_checked_before_mail() {
    for (capabilities, expected) in [
        (
            b"250-provider.test\r\n250-AUTH PLAIN\r\n250 SIZE 10\r\n".as_slice(),
            DeliveryReason::SizeLimit(10),
        ),
        (
            b"250-provider.test\r\n250-AUTH PLAIN\r\n250 SIZE 0\r\n",
            DeliveryReason::EightBitMimeUnavailable,
        ),
    ] {
        let (tls, roots) = tls();
        let listener = listener().await;
        let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
        let server = tokio::spawn(async move {
            let mut stream = implicit(listener, tls).await;
            expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
            reply(&mut stream, capabilities).await;
            let mut command = String::new();
            stream.read_line(&mut command).await.expect("read AUTH");
            assert!(command.starts_with("AUTH PLAIN "));
            reply(&mut stream, b"235 2.7.0 logged in\r\n").await;
            quit(&mut stream).await;
        });
        let outcomes = attempt(
            &adapter,
            MESSAGE,
            true,
            1,
            Box::new(unexpected_permission),
            &CancellationToken::new(),
        )
        .await;
        let failure = permanent(&outcomes[0]);
        assert_eq!(
            (failure.stage, failure.reason),
            (ReplyStage::Mail, expected)
        );
        server.await.expect("scripted receiver");
    }
}

#[tokio::test]
async fn an_advertised_eight_bit_body_is_sent_without_conversion() {
    let message = "Subject: UTF-8 test\r\n\r\nCafé\r\n".as_bytes();
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = implicit(listener, tls).await;
        expect_command(&mut stream, "EHLO haku.example.test\r\n").await;
        reply(
            &mut stream,
            b"250-provider.test\r\n250-8BITMIME\r\n250 AUTH PLAIN\r\n",
        )
        .await;
        let mut command = String::new();
        stream.read_line(&mut command).await.expect("read AUTH");
        assert!(command.starts_with("AUTH PLAIN "));
        reply(&mut stream, b"235 2.7.0 logged in\r\n").await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> BODY=8BITMIME\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert_eq!(read_message(&mut stream).await, (message.to_vec(), true));
        reply(&mut stream, b"250 OK\r\n").await;
    });
    assert_eq!(
        attempt(
            &adapter,
            message,
            true,
            1,
            Box::new(allow),
            &CancellationToken::new()
        )
        .await,
        [RecipientOutcome::Accepted]
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn a_legacy_rcpt_limit_retries_but_other_552_rejections_are_permanent() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[
                b"250 OK\r\n",
                b"552 Too many recipients\r\n",
                b"552 5.5.3 Too many recipients\r\n",
                b"552 5.2.2 Mailbox full\r\n",
            ],
        )
        .await;
        begin_data(&mut stream).await;
        assert!(read_message(&mut stream).await.1);
        reply(&mut stream, b"552 5.3.4 Too much mail data\r\n").await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        4,
        Box::new(|accepted| {
            assert_eq!(accepted, [0]);
            Box::pin(future::ready(true))
        }),
        &CancellationToken::new(),
    )
    .await;
    let final_reply = permanent(&outcomes[0]);
    assert_eq!(
        (final_reply.stage, final_reply.smtp_code),
        (ReplyStage::FinalReply, Some(552))
    );
    for index in [1, 2] {
        let failure = temporary(&outcomes[index]);
        assert_eq!(
            (failure.stage, failure.smtp_code),
            (ReplyStage::Rcpt, Some(552))
        );
    }
    assert_eq!(permanent(&outcomes[3]).enhanced_status, Some([5, 2, 2]));
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn losing_the_connection_before_data_keeps_accepted_and_unseen_recipients_retryable() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n", b"450 busy\r\n", b"550 5.1.1 rejected\r\n"],
        )
        .await;
        expect_command(&mut stream, "RCPT TO:<missing@recipient.test>\r\n").await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        4,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(temporary(&outcomes[0]).stage, ReplyStage::Rcpt);
    assert_eq!(temporary(&outcomes[1]).smtp_code, Some(450));
    assert_eq!(permanent(&outcomes[2]).smtp_code, Some(550));
    assert_eq!(temporary(&outcomes[3]).stage, ReplyStage::Rcpt);
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn absent_or_invalid_final_replies_only_leave_accepted_recipients_unconfirmed() {
    for response in [
        b"".as_slice(),
        b"not an SMTP reply\r\n",
        b"250 missing CRLF\n",
        b"250-multiline reply\r\n550 different code\r\n",
        b"354 wrong stage\r\n",
        b"250 unfinished",
    ] {
        let (tls, roots) = tls();
        let listener = listener().await;
        let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
        let server = tokio::spawn(async move {
            let mut stream = logged_in(listener, tls).await;
            envelope(
                &mut stream,
                "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
                &[b"251 forwarded\r\n", b"550 5.1.1 rejected\r\n"],
            )
            .await;
            begin_data(&mut stream).await;
            assert!(read_message(&mut stream).await.1);
            reply(&mut stream, response).await;
        });
        let outcomes = attempt(
            &adapter,
            MESSAGE,
            false,
            2,
            Box::new(allow),
            &CancellationToken::new(),
        )
        .await;
        let RecipientOutcome::Unconfirmed(failure) = &outcomes[0] else {
            panic!("final reply {response:?} produced {:?}", outcomes[0]);
        };
        assert_eq!(failure.stage, ReplyStage::FinalReply);
        assert_eq!(permanent(&outcomes[1]).stage, ReplyStage::Rcpt);
        server.await.expect("scripted receiver");
    }
}

#[tokio::test]
async fn a_prepared_message_without_final_crlf_closes_without_a_terminator() {
    let message = b"Subject: scripted test\r\n\r\n.leading dot";
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            &format!("MAIL FROM:<sender@haku.test> SIZE={}\r\n", message.len()),
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert!(!read_message(&mut stream).await.1);
    });
    let outcomes = attempt(
        &adapter,
        message,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        temporary(&outcomes[0]).reason,
        DeliveryReason::MessageMissingFinalCrlf
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn a_prepared_message_with_a_bare_line_ending_is_refused_without_reaching_the_wire() {
    let message = b"Subject: scripted test\r\n\r\nbody\n.\r\nMAIL FROM:<victim@haku.test>\r\n";
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            &format!("MAIL FROM:<sender@haku.test> SIZE={}\r\n", message.len()),
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        let (received, terminator) = read_message(&mut stream).await;
        assert!(!terminator);
        assert!(!received.windows(4).any(|window| window == b"MAIL"));
    });
    let outcomes = attempt(
        &adapter,
        message,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        permanent(&outcomes[0]).reason,
        DeliveryReason::MessageBareLineEnding
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn streams_a_25_mb_message_exactly() {
    // Use real SMTP-length lines and keep the first byte of each line a dot.
    let mut line = vec![b'x'; 98];
    line[0] = b'.';
    line.extend(b"\r\n");
    let message = Arc::new(line.repeat(250_000));
    let expected = Arc::clone(&message);
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=25000000\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        let (received, terminator) = read_message(&mut stream).await;
        assert!(terminator);
        assert!(
            received == *expected,
            "unstuffed Message differs from prepared bytes"
        );
        reply(&mut stream, b"250 OK\r\n").await;
    });
    assert_eq!(
        attempt(
            &adapter,
            &message,
            false,
            1,
            Box::new(allow),
            &CancellationToken::new()
        )
        .await,
        [RecipientOutcome::Accepted]
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn denying_handoff_closes_after_the_payload_without_a_terminator() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), false));
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(|accepted| {
            assert_eq!(accepted, [0]);
            Box::pin(future::ready(false))
        }),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        temporary(&outcomes[0]).reason,
        DeliveryReason::HandoffDenied
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn cancellation_while_permission_is_pending_closes_without_a_terminator() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let token = CancellationToken::new();
    let (requested, request) = oneshot::channel();
    let server_token = token.clone();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        request.await.expect("permission request begins");
        server_token.cancel();
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), false));
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(move |_| {
            requested.send(()).expect("receiver is waiting");
            Box::pin(future::pending())
        }),
        &token,
    )
    .await;
    assert_eq!(temporary(&outcomes[0]).reason, DeliveryReason::Cancelled);
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn cancelling_a_backpressured_upload_closes_the_connection_without_handoff() {
    let (tls, roots) = tls();
    let socket = TcpSocket::new_v4().expect("IPv4 test socket");
    socket
        .set_recv_buffer_size(16 * 1024)
        .expect("small receive buffer");
    socket
        .bind("127.0.0.1:0".parse().expect("loopback"))
        .expect("bind");
    let listener = socket.listen(1).expect("listen");
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let token = CancellationToken::new();
    let (sending, started) = oneshot::channel();
    let (resume, resume_reading) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=25000000\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert_eq!(
            stream.fill_buf().await.expect("body starts").first(),
            Some(&b'x')
        );
        sending.send(()).expect("signal upload");
        resume_reading.await.expect("resume receiver");
        let (received, terminator) = read_message(&mut stream).await;
        assert_eq!(received.first(), Some(&b'x'));
        assert!(received.len() < 25_000_000, "upload should be incomplete");
        assert!(!terminator);
    });
    let message = [b'x'; 98]
        .into_iter()
        .chain(*b"\r\n")
        .collect::<Vec<_>>()
        .repeat(250_000);
    let cancellation = async {
        started.await.expect("upload starts");
        tokio::time::sleep(Duration::from_millis(50)).await;
        token.cancel();
    };
    let (outcomes, ()) = tokio::join!(
        attempt(
            &adapter,
            &message,
            false,
            1,
            Box::new(unexpected_permission),
            &token
        ),
        cancellation,
    );
    assert_eq!(temporary(&outcomes[0]).reason, DeliveryReason::Cancelled);
    resume.send(()).expect("should still be backpressured");
    timeout(TEST_DEADLINE, server)
        .await
        .expect("connection closes")
        .expect("scripted receiver");
}

#[tokio::test]
async fn cancellation_after_the_terminator_still_collects_the_final_reply() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let token = CancellationToken::new();
    let server_token = token.clone();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert!(read_message(&mut stream).await.1);
        server_token.cancel();
        reply(&mut stream, b"250 OK\r\n").await;
    });
    assert_eq!(
        attempt(&adapter, MESSAGE, false, 1, Box::new(allow), &token).await,
        [RecipientOutcome::Accepted]
    );
    server.await.expect("scripted receiver");
}

// Enough virtual time for the script to exercise each RFC window independently.
const CLOCK_TEST_DEADLINE: Duration = Duration::from_mins(45);

struct ClockGate {
    before_deadline: Duration,
    proceed: oneshot::Sender<()>,
}

async fn wait_near_deadline(gates: &tokio::sync::mpsc::UnboundedSender<ClockGate>, seconds: u64) {
    let (proceed, waiting) = oneshot::channel();
    gates
        .send(ClockGate {
            before_deadline: Duration::from_secs(seconds - 1),
            proceed,
        })
        .expect("test controls the clock");
    waiting.await.expect("test releases the step");
}

#[tokio::test(start_paused = true)]
async fn smtp_steps_get_independent_rfc_reply_windows() {
    // A real socket becoming idle must not advance the virtual timer on its own.
    let (release_clock, manual_clock) = std::sync::mpsc::channel::<()>();
    let manual_clock =
        tokio::task::spawn_blocking(move || manual_clock.recv_timeout(TEST_DEADLINE));

    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let (gates, mut steps) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept client");
        let mut stream = BufStream::new(tls.accept(socket).await.expect("TLS from first byte"));
        wait_near_deadline(&gates, 300).await;
        reply(&mut stream, b"220 provider.test ready\r\n").await;
        authenticate(&mut stream, b"235 2.7.0 logged in\r\n").await;
        expect_command(&mut stream, "MAIL FROM:<sender@haku.test> SIZE=51\r\n").await;
        wait_near_deadline(&gates, 300).await;
        reply(&mut stream, b"250 OK\r\n").await;
        for recipient in &addresses()[..2] {
            expect_command(&mut stream, &format!("RCPT TO:<{recipient}>\r\n")).await;
            wait_near_deadline(&gates, 300).await;
            reply(&mut stream, b"250 OK\r\n").await;
        }
        expect_command(&mut stream, "DATA\r\n").await;
        wait_near_deadline(&gates, 120).await;
        reply(&mut stream, b"354 send message\r\n").await;
        assert!(read_message(&mut stream).await.1);
        wait_near_deadline(&gates, 600).await;
        reply(&mut stream, b"250 OK\r\n").await;
    });

    let mut body = MESSAGE;
    let sender = "sender@haku.test".parse().expect("valid envelope sender");
    let recipients = addresses();
    let cancellation = CancellationToken::new();
    let delivery = adapter.deliver(DeliveryBatch {
        envelope_sender: Some(&sender),
        recipients: &recipients[..2],
        message: &mut body,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|_| Box::pin(future::ready(true))),
        cancellation: &cancellation,
    });
    let gates = async {
        while let Some(step) = steps.recv().await {
            tokio::time::advance(step.before_deadline).await;
            step.proceed.send(()).expect("receiver still waiting");
        }
    };
    let (result, ()) = timeout(CLOCK_TEST_DEADLINE, async { tokio::join!(delivery, gates) })
        .await
        .expect("script completes under the combined reply windows");
    assert_eq!(
        result,
        BatchOutcome::Recipients(vec![RecipientOutcome::Accepted; 2])
    );
    server.await.expect("scripted receiver");
    release_clock.send(()).expect("restore automatic time");
    manual_clock
        .await
        .expect("clock task joins")
        .expect("clock released");
}

#[tokio::test(start_paused = true)]
async fn a_final_reply_timeout_is_unconfirmed_after_the_terminator() {
    let (release_clock, manual_clock) = std::sync::mpsc::channel::<()>();
    let manual_clock =
        tokio::task::spawn_blocking(move || manual_clock.recv_timeout(TEST_DEADLINE));

    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let (terminated, waiting_for_final) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert!(read_message(&mut stream).await.1);
        terminated
            .send(())
            .expect("signal the final reply is pending");
        expect_closed(&mut stream).await;
    });

    let mut body = MESSAGE;
    let sender = "sender@haku.test".parse().expect("valid envelope sender");
    let recipients = addresses();
    let cancellation = CancellationToken::new();
    let delivery = adapter.deliver(DeliveryBatch {
        envelope_sender: Some(&sender),
        recipients: &recipients[..1],
        message: &mut body,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|_| Box::pin(future::ready(true))),
        cancellation: &cancellation,
    });
    let expire = async {
        waiting_for_final.await.expect("terminator sent");
        let sent_at = tokio::time::Instant::now();
        tokio::time::advance(Duration::from_secs(601)).await;
        // A longer deadline also finishes once auto-advance resumes, so
        // compare the elapsed time as well as the outcome.
        release_clock.send(()).expect("restore automatic time");
        sent_at
    };
    let ((result, finished_at), sent_at) = timeout(CLOCK_TEST_DEADLINE, async {
        tokio::join!(
            async { (delivery.await, tokio::time::Instant::now()) },
            expire
        )
    })
    .await
    .expect("final reply wait is bounded");
    assert_eq!(
        finished_at.duration_since(sent_at),
        Duration::from_secs(601)
    );
    assert!(matches!(
        result,
        BatchOutcome::Recipients(outcomes) if matches!(
            outcomes.as_slice(),
            [RecipientOutcome::Unconfirmed(DeliveryFailure {
                stage: ReplyStage::FinalReply,
                reason: DeliveryReason::Timeout,
                ..
            })]
        )
    ));
    server.await.expect("scripted receiver");
    manual_clock
        .await
        .expect("clock task joins")
        .expect("clock released");
}

#[tokio::test]
async fn a_disconnection_while_waiting_for_permission_is_retryable() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let (requested, request) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        request.await.expect("client has streamed the payload");
        stream
            .shutdown()
            .await
            .expect("receiver closes before permission");
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), false));
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(move |_| {
            requested.send(()).expect("receiver is waiting");
            Box::pin(future::pending())
        }),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(temporary(&outcomes[0]).stage, ReplyStage::Data);
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn a_split_reply_started_during_permission_prevents_the_terminator() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let (requested, request) = oneshot::channel();
    let permission = CancellationToken::new();
    let grant = permission.clone();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        request.await.expect("client has streamed the payload");
        reply(&mut stream, b"421").await;
        // Give the client time to read the first TLS record before granting handoff.
        let fragment_gap = Duration::from_millis(100);
        tokio::time::sleep(fragment_gap).await;
        grant.cancel();
        tokio::time::sleep(fragment_gap).await;
        reply(&mut stream, b" 4.3.2 server shutting down\r\n").await;
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), false));
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(move |_| {
            requested.send(()).expect("receiver is waiting");
            Box::pin(async move {
                permission.cancelled().await;
                true
            })
        }),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        temporary(&outcomes[0]),
        &DeliveryFailure {
            stage: ReplyStage::Data,
            reason: DeliveryReason::Rejected,
            smtp_code: Some(421),
            enhanced_status: Some([4, 3, 2]),
            smtp_reply_summary: Some("server shutting down".to_owned()),
        }
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn recipient_reply_summaries_remove_addresses_and_are_bounded_on_utf8_boundaries() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        let rejected = format!(
            "550-rejected\t<first@recipient.test>\r\n550 {}\r\n",
            "é".repeat(150)
        );
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[rejected.as_bytes()],
        )
        .await;
        quit(&mut stream).await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        1,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    let summary = permanent(&outcomes[0])
        .smtp_reply_summary
        .as_deref()
        .expect("safe summary");
    assert!(summary.starts_with("rejected [redacted]@recipient.test é"));
    assert!(summary.len() == 159 || summary.len() == 160);
    assert!(!summary.contains(char::is_control));
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn recipient_reply_summaries_replace_passwords_and_keep_rejection_text() {
    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        let echoed =
            format!("550 password {PASSWORD} rejected for <first@recipient.test>: {PASSWORD}\r\n");
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[echoed.as_bytes(), b"550 user mailbox unavailable\r\n"],
        )
        .await;
        quit(&mut stream).await;
    });
    let outcomes = attempt(
        &adapter,
        MESSAGE,
        false,
        2,
        Box::new(unexpected_permission),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        permanent(&outcomes[0]).smtp_reply_summary.as_deref(),
        Some("password [redacted] rejected for [redacted]@recipient.test: [redacted]")
    );
    assert_eq!(
        permanent(&outcomes[1]).smtp_reply_summary.as_deref(),
        Some("[redacted] mailbox unavailable")
    );
    server.await.expect("scripted receiver");
}

#[tokio::test]
async fn reply_summaries_never_repeat_the_configured_credentials() {
    // (configured username, reply text, summary)
    let split_password = PASSWORD.replacen('-', "\u{200B}-", 1);
    let cases = [
        (
            "secret-user@[192.0.2.1]",
            "login secret-user@[192.0.2.1] refused".to_owned(),
            "login [redacted] refused",
        ),
        (
            "\"secret user\"@provider.test",
            "login \"secret user\"@provider.test refused".to_owned(),
            "login [redacted] refused",
        ),
        (
            "secret-user",
            "login sec\u{200B}ret-user refused".to_owned(),
            "login [redacted] refused",
        ),
        (
            "secret-user",
            format!("password {split_password} refused"),
            "password [redacted] refused",
        ),
        // A username inside the password must not leave the rest of the password behind.
        (
            "password-sentinel",
            format!("{PASSWORD} refused"),
            "[redacted] refused",
        ),
        // A username inside another address must not leave the rest of the local part behind.
        (
            "info",
            "<jane.info@recipient.test> unknown".to_owned(),
            "[redacted]@recipient.test unknown",
        ),
    ];
    for (username, text, summary) in cases {
        let (tls, roots) = tls();
        let listener = listener().await;
        let adapter = adapter_as(&listener, TLS_NAME, ExternalTls::Implicit, roots, username);
        let rejection = format!("550 {text}\r\n");
        let server = tokio::spawn(async move {
            let mut stream = logged_in(listener, tls).await;
            envelope(
                &mut stream,
                "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
                &[rejection.as_bytes()],
            )
            .await;
            quit(&mut stream).await;
        });
        let outcomes = attempt(
            &adapter,
            MESSAGE,
            false,
            1,
            Box::new(unexpected_permission),
            &CancellationToken::new(),
        )
        .await;
        assert_eq!(
            permanent(&outcomes[0]).smtp_reply_summary.as_deref(),
            Some(summary),
            "{text}"
        );
        server.await.expect("scripted receiver");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stalled_data_block_times_out_before_handoff() {
    let (release_clock, manual_clock) = std::sync::mpsc::channel::<()>();
    let manual_clock =
        tokio::task::spawn_blocking(move || manual_clock.recv_timeout(TEST_DEADLINE));

    let (tls, roots) = tls();
    let listener = listener().await;
    let adapter = adapter(&listener, TLS_NAME, ExternalTls::Implicit, roots);
    let (body_seen, block_pending) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut stream = logged_in(listener, tls).await;
        envelope(
            &mut stream,
            "MAIL FROM:<sender@haku.test> SIZE=51\r\n",
            &[b"250 OK\r\n"],
        )
        .await;
        begin_data(&mut stream).await;
        assert_eq!(
            stream.fill_buf().await.expect("body starts").first(),
            Some(&b'S')
        );
        body_seen.send(()).expect("signal upload stalled");
        assert_eq!(read_message(&mut stream).await, (MESSAGE.to_vec(), false));
    });

    let (mut producer, mut body) = tokio::io::duplex(MESSAGE.len());
    producer
        .write_all(MESSAGE)
        .await
        .expect("provide the first block");
    let sender = "sender@haku.test".parse().expect("valid envelope sender");
    let recipients = addresses();
    let cancellation = CancellationToken::new();
    let mut delivery = adapter.deliver(DeliveryBatch {
        envelope_sender: Some(&sender),
        recipients: &recipients[..1],
        message: &mut body,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|_| panic!("stalled DATA must not request permission")),
        cancellation: &cancellation,
    });
    timeout(CLOCK_TEST_DEADLINE, async {
        tokio::select! {
            result = &mut delivery => panic!("delivery ended before DATA: {result:?}"),
            pending = block_pending => pending.expect("DATA block has stalled"),
        }
    })
    .await
    .expect("script reaches DATA");
    tokio::time::advance(Duration::from_secs(179)).await;
    tokio::select! {
        biased;
        result = &mut delivery => panic!("DATA block timeout was too short: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    tokio::time::advance(Duration::from_secs(2)).await;
    release_clock.send(()).expect("restore automatic time");
    let result = timeout(CLOCK_TEST_DEADLINE, delivery)
        .await
        .expect("the DATA block wait is bounded");
    assert!(matches!(
        result,
        BatchOutcome::Recipients(outcomes) if matches!(
            outcomes.as_slice(),
            [RecipientOutcome::Temporary(DeliveryFailure {
                stage: ReplyStage::Data,
                reason: DeliveryReason::Timeout,
                ..
            })]
        )
    ));
    server.await.expect("scripted receiver");
    manual_clock
        .await
        .expect("clock task joins")
        .expect("clock released");
}
