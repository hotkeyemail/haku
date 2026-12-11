//! Exercise the Worker-to-Relay adapter against a scripted HTTP peer.

use std::{io, time::Duration};

use haku_delivery::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch, RecipientOutcome,
    relay::{Correlation, RelayClient},
};
use secrecy::SecretString;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};
use tokio_util::sync::CancellationToken;

const MESSAGE: &[u8] = b"Subject: Relay test\r\n\r\n.Dot\r\n";

async fn headers(listener: &TcpListener) -> io::Result<BufReader<TcpStream>> {
    let (stream, _) = listener.accept().await?;
    let mut stream = BufReader::new(stream);
    let mut headers = String::new();
    loop {
        let start = headers.len();
        if stream.read_line(&mut headers).await? == 0 || &headers[start..] == "\r\n" {
            break;
        }
    }
    let headers = headers.to_ascii_lowercase();
    assert!(headers.starts_with("post /deliver http/1.1\r\n"));
    assert!(headers.contains(&format!("content-length: {}\r\n", MESSAGE.len())));
    assert!(headers.contains("x-haku-destination-domain: recipient.test\r\n"));
    assert!(headers.contains("x-haku-submission-id: submission\r\n"));
    assert!(headers.contains("x-haku-job-id: job\r\n"));
    assert!(headers.contains("x-haku-attempt-id: attempt\r\n"));
    assert!(!headers.contains("transfer-encoding"));
    Ok(stream)
}

fn adapter(listener: &TcpListener) -> io::Result<impl DeliveryAdapter + use<>> {
    let client = RelayClient::new(
        listener
            .local_addr()?
            .to_string()
            .parse()
            .expect("socket authority"),
        SecretString::from("fixture-secret"),
    );
    Ok(client.attempt(
        "recipient.test",
        Correlation {
            submission_id: "submission".to_owned(),
            job_id: "job".to_owned(),
            attempt_id: "attempt".to_owned(),
        },
    ))
}

#[tokio::test]
async fn saturation_arrives_before_any_handoff_is_recorded() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let adapter = adapter(&listener)?;
    let peer = async {
        let mut stream = headers(&listener).await?;
        stream
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await?;
        let mut body = Vec::new();
        stream.read_to_end(&mut body).await?;
        assert_eq!(body, [] as [u8; 0]);
        Ok::<(), io::Error>(())
    };
    let recipients = ["one@recipient.test".parse().expect("test address")];
    let mut message = MESSAGE;
    let token = CancellationToken::new();
    let outcome = adapter.deliver(DeliveryBatch {
        envelope_sender: None,
        recipients: &recipients,
        message: &mut message,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|_| panic!("saturation must never authorize handoff")),
        cancellation: &token,
    });
    let (outcome, peer) = tokio::join!(outcome, peer);
    peer?;
    assert_eq!(outcome, BatchOutcome::RelaySaturated);
    Ok(())
}

#[tokio::test]
async fn final_byte_waits_for_permission_and_a_lost_reply_is_unconfirmed() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let adapter = adapter(&listener)?;
    let (permit, permission) = oneshot::channel();
    let peer = async {
        let mut stream = headers(&listener).await?;
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        let mut prefix = vec![0; MESSAGE.len() - 1];
        stream.read_exact(&mut prefix).await?;
        assert_eq!(prefix, &MESSAGE[..MESSAGE.len() - 1]);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), stream.read_u8())
                .await
                .is_err()
        );
        permit.send(()).expect("adapter waiting for permission");
        assert_eq!(stream.read_u8().await?, b'\n');
        Ok::<(), io::Error>(())
    };
    let recipients = [
        "one@recipient.test".parse().expect("test address"),
        "two@recipient.test".parse().expect("test address"),
    ];
    let mut message = MESSAGE;
    let token = CancellationToken::new();
    let outcome = adapter.deliver(DeliveryBatch {
        envelope_sender: None,
        recipients: &recipients,
        message: &mut message,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|indices| {
            assert_eq!(indices, [0, 1]);
            Box::pin(async move { permission.await.is_ok() })
        }),
        cancellation: &token,
    });
    let (outcome, peer) = tokio::join!(outcome, peer);
    peer?;
    assert!(matches!(outcome, BatchOutcome::Recipients(ref outcomes)
        if matches!(&outcomes[..], [RecipientOutcome::Unconfirmed(_), RecipientOutcome::Unconfirmed(_)])));
    Ok(())
}

#[tokio::test]
async fn cancelling_during_authorization_closes_the_incomplete_upload() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let adapter = adapter(&listener)?;
    let cancellation = CancellationToken::new();
    let (started, authorizing) = oneshot::channel();
    let peer = async {
        let mut stream = headers(&listener).await?;
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        authorizing.await.expect("adapter asked permission");
        cancellation.cancel();
        let mut prefix = Vec::new();
        stream.read_to_end(&mut prefix).await?;
        assert_eq!(prefix, &MESSAGE[..MESSAGE.len() - 1]);
        Ok::<(), io::Error>(())
    };
    let recipients = ["one@recipient.test".parse().expect("test address")];
    let mut message = MESSAGE;
    let outcome = adapter.deliver(DeliveryBatch {
        envelope_sender: None,
        recipients: &recipients,
        message: &mut message,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|_| {
            started.send(()).expect("peer waiting for authorization");
            Box::pin(std::future::pending())
        }),
        cancellation: &cancellation,
    });
    let (outcome, peer) = tokio::join!(outcome, peer);
    peer?;
    assert!(matches!(outcome, BatchOutcome::Recipients(ref outcomes)
        if matches!(&outcomes[..], [RecipientOutcome::Temporary(_)])));
    Ok(())
}

#[tokio::test]
async fn an_early_data_failure_is_read_while_the_upload_is_incomplete() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let adapter = adapter(&listener)?;
    let (mut source, mut message) = tokio::io::duplex(MESSAGE.len());
    source.write_all(&MESSAGE[..8]).await?;
    let peer = async {
        let mut stream = headers(&listener).await?;
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        let mut prefix = [0; 8];
        stream.read_exact(&mut prefix).await?;
        assert_eq!(prefix, &MESSAGE[..8]);
        let result = br#"{"attempt_id":"attempt","outcomes":[{"outcome":"temporary","stage":"data","reason":"io"}]}"#;
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            result.len()
        );
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(result).await?;
        Ok::<(), io::Error>(())
    };
    let recipients = ["one@recipient.test".parse().expect("test address")];
    let token = CancellationToken::new();
    let outcome = adapter.deliver(DeliveryBatch {
        envelope_sender: None,
        recipients: &recipients,
        message: &mut message,
        message_length: MESSAGE.len() as u64,
        has_8bit_body: false,
        handoff_permission: Box::new(|_| panic!("early refusal must never authorize handoff")),
        cancellation: &token,
    });
    let (outcome, peer) = tokio::join!(outcome, peer);
    drop(source);
    peer?;
    assert!(matches!(outcome, BatchOutcome::Recipients(ref outcomes)
        if matches!(&outcomes[..], [RecipientOutcome::Temporary(failure)]
            if failure.stage == haku_telemetry::redact::ReplyStage::Data)));
    Ok(())
}
