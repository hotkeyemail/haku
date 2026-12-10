//! Submission upload behavior against a stalled Compute connection.

use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
};

use anyhow::{Context as _, Result, ensure};
use haku_contract::MailAccountAccess;
use secrecy::SecretString;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    net::TcpListener,
    time::{advance, pause, resume, timeout},
};
use uuid::Uuid;

use super::*;

const TEST_IO_TIMEOUT: Duration = Duration::from_secs(2);

fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

async fn stalled_compute() -> Result<(TcpListener, SubmissionUpload)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?).parse()?;
    let compute = Compute::new(url, SecretString::from("fixture"));
    let upload = compute
        .submit_message(
            &SmtpSubmission {
                submission_id: Uuid::from_u128(1).into(),
                mail_account: MailAccountAccess {
                    instance_id: Uuid::from_u128(2).to_string(),
                    mail_account_id: Uuid::from_u128(3).simple().to_string(),
                },
                sender: "mail@example.test".into(),
                recipients: vec!["recipient@example.test".parse()?],
                client_ip: "192.0.2.1".parse()?,
                helo: "client.example.test".into(),
                received_by: "mx.example.test".into(),
            },
            TransmissionProtocol::Esmtpsa,
        )
        .map_err(|reason| anyhow::anyhow!("could not start upload: {reason:?}"))?;
    Ok((listener, upload))
}

#[tokio::test]
async fn stalled_compute_cannot_keep_a_submission_part_waiting() -> Result<()> {
    let (listener, upload) = stalled_compute().await?;
    let (mut socket, _) = timeout(TEST_IO_TIMEOUT, listener.accept())
        .await
        .context("Compute did not receive a connection")??;
    // The stub never reads the request, so the socket and upload queue both fill.
    let send = async {
        for _ in 0..32 {
            upload.send(vec![b'x'; 1024 * 1024]).await?;
        }
        Ok(())
    };
    tokio::pin!(send);
    assert!(
        timeout(Duration::from_millis(100), send.as_mut())
            .await
            .is_err(),
        "the upload did not encounter backpressure"
    );

    pause();
    advance(Duration::from_mins(3) + Duration::from_secs(1)).await;
    assert_eq!(
        poll_once(send.as_mut()),
        Poll::Ready(Err(SubmissionRejection::Unavailable))
    );
    resume();

    timeout(TEST_IO_TIMEOUT, socket.read_to_end(&mut Vec::new()))
        .await
        .context("Edge kept the connection open")??;
    Ok(())
}

#[tokio::test]
async fn final_reply_timeout_closes_the_compute_connection() -> Result<()> {
    let (listener, upload) = stalled_compute().await?;
    assert_eq!(upload.send(b"example\r\n".to_vec()).await, Ok(()));
    let (socket, _) = timeout(TEST_IO_TIMEOUT, listener.accept())
        .await
        .context("Compute did not receive a connection")??;
    let mut socket = BufReader::new(socket);
    let finish = upload.finish();
    tokio::pin!(finish);
    assert!(poll_once(finish.as_mut()).is_pending());
    timeout(TEST_IO_TIMEOUT, async {
        let mut line = Vec::new();
        loop {
            line.clear();
            ensure!(
                socket.read_until(b'\n', &mut line).await? > 0,
                "missing final chunk"
            );
            if line == b"0\r\n" {
                return Ok(());
            }
        }
    })
    .await??;

    pause();
    advance(FINAL_REPLY_TIMEOUT + Duration::from_secs(1)).await;
    assert_eq!(
        poll_once(finish.as_mut()),
        Poll::Ready(SubmissionOutcome::Unknown)
    );
    resume();

    timeout(TEST_IO_TIMEOUT, socket.read_to_end(&mut Vec::new()))
        .await
        .context("Edge kept the connection open")??;
    Ok(())
}

#[tokio::test]
async fn dropping_an_unfinished_upload_closes_the_compute_connection() -> Result<()> {
    let (listener, upload) = stalled_compute().await?;
    let (socket, _) = timeout(TEST_IO_TIMEOUT, listener.accept())
        .await
        .context("Compute did not receive a connection")??;
    let mut socket = BufReader::new(socket);
    let mut header = Vec::new();
    timeout(TEST_IO_TIMEOUT, socket.read_until(b'\n', &mut header)).await??;
    assert!(header.starts_with(b"POST "));
    drop(upload);
    timeout(TEST_IO_TIMEOUT, socket.read_to_end(&mut Vec::new()))
        .await
        .context("Edge kept the connection open")??;
    Ok(())
}
