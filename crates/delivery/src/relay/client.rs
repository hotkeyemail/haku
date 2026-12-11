//! Send a prepared Message over one full-duplex HTTP/1.1 exchange.

use std::time::Duration;

use haku_telemetry::redact::ReplyStage;
use http::uri::Authority;
use secrecy::{ExposeSecret as _, SecretString};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _,
        BufReader,
    },
    net::TcpStream,
    time::timeout,
};

use super::{
    ATTEMPT_ID_HEADER, DELIVERY_PATH, DESTINATION_DOMAIN_HEADER, DeliveryResponse,
    EIGHT_BIT_BODY_HEADER, ENVELOPE_SENDER_HEADER, JOB_ID_HEADER, RECIPIENTS_HEADER,
    SATURATION_STATUS, SUBMISSION_ID_HEADER,
};
use crate::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch, DeliveryFailure, DeliveryReason, RecipientOutcome,
};

/// Time for a connection on the deployment's private network.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Allows setup and up to 100 SMTP RCPT replies at RFC 5321 step deadlines.
const UPLOAD_TIMEOUT: Duration = Duration::from_hours(12);
/// RFC 5321 gives the last DATA block three minutes and the final reply ten.
const FINAL_TIMEOUT: Duration = Duration::from_mins(14);
/// Give a Relay that already refused delivery time to finish writing its response.
const EARLY_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// The Relay sends a small, fixed set of response headers.
const RESPONSE_HEAD_LIMIT: u64 = 8 * 1024;
/// Allows 100 outcomes with their bounded diagnostics, including JSON escaping.
const RESPONSE_BODY_LIMIT: usize = 128 * 1024;
/// Bound local reads and keep backpressure from the TCP connection.
const UPLOAD_BLOCK: usize = 16 * 1024;
/// Maximum length permitted by the Relay for each correlation header.
const MAX_ID_BYTES: usize = 128;

/// The opaque identifiers sent to the Relay with a delivery batch.
#[derive(Debug)]
pub struct Correlation {
    /// Identifies the Submission or Test Send.
    pub submission_id: String,
    /// Identifies the Job.
    pub job_id: String,
    /// Identifies this batch's attempt.
    pub attempt_id: String,
}

/// A connection to the Relay's private HTTP listener.
#[derive(Clone, Debug)]
pub struct RelayClient {
    address: Authority,
    credential: SecretString,
}

impl RelayClient {
    /// Uses the given HTTP authority and dedicated Worker credential.
    #[must_use]
    pub fn new(address: Authority, credential: SecretString) -> Self {
        Self {
            address,
            credential,
        }
    }

    /// Builds an adapter for one destination domain and its correlation identifiers.
    #[must_use]
    pub fn attempt(&self, destination: &str, correlation: Correlation) -> RelayAttempt {
        RelayAttempt {
            client: self.clone(),
            destination: destination.to_owned(),
            correlation,
        }
    }
}

/// A Relay delivery adapter bound to one destination and attempt.
#[derive(Debug)]
pub struct RelayAttempt {
    client: RelayClient,
    destination: String,
    correlation: Correlation,
}

impl DeliveryAdapter for RelayAttempt {
    fn deliver<'a>(
        &'a self,
        batch: DeliveryBatch<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = BatchOutcome> + Send + 'a>> {
        Box::pin(self.exchange(batch))
    }
}

impl RelayAttempt {
    async fn exchange(&self, batch: DeliveryBatch<'_>) -> BatchOutcome {
        let count = batch.recipients.len();
        let mut stage = ReplyStage::Connect;
        match self.request(batch, &mut stage).await {
            Ok(response) => response.outcome(&self.correlation.attempt_id, count, stage),
            Err(reason) => failure(count, stage, reason),
        }
    }

    async fn request(
        &self,
        batch: DeliveryBatch<'_>,
        stage: &mut ReplyStage,
    ) -> Result<Response, DeliveryReason> {
        let head = self.request_head(&batch)?;
        let cancellation = batch.cancellation;
        let host = self.client.address.host().trim_matches(['[', ']']);
        let port = self.client.address.port_u16().unwrap_or(80);
        let socket = timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port)));
        let socket = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeliveryReason::Cancelled),
            result = socket => result
                .map_err(|_deadline| DeliveryReason::Timeout)?
                .map_err(|_socket| DeliveryReason::Io)?,
        };
        let (reader, mut writer) = socket.into_split();
        let mut reader = BufReader::new(reader);
        let admission = async {
            if writer.write_all(head.as_bytes()).await.is_err() {
                return read_early_reply(&mut reader).await;
            }
            Response::read(&mut reader).await
        };
        let response = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeliveryReason::Cancelled),
            result = timeout(UPLOAD_TIMEOUT, admission) => result
                .map_err(|_deadline| DeliveryReason::Timeout)??,
        };
        if response.status != 100 {
            return Ok(response);
        }
        *stage = ReplyStage::Data;
        let handoff = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeliveryReason::Cancelled),
            // Stop uploading on the first reply bytes, even if the response is fragmented.
            available = reader.fill_buf() => {
                available.map_err(|_read| DeliveryReason::Io)?;
                return early_upload_reply(&mut reader, cancellation).await;
            }
            result = timeout(UPLOAD_TIMEOUT, prepare_handoff(&mut writer, batch)) =>
                result.map_err(|_deadline| DeliveryReason::Timeout)?,
        };
        match handoff {
            Ok(last) => send_last_byte(&mut reader, &mut writer, last, stage).await,
            Err(DeliveryReason::Io) => early_upload_reply(&mut reader, cancellation).await,
            Err(reason) => Err(reason),
        }
    }

    fn request_head(&self, batch: &DeliveryBatch<'_>) -> Result<String, DeliveryReason> {
        let Correlation {
            submission_id,
            job_id,
            attempt_id,
        } = &self.correlation;
        let credential = self.client.credential.expose_secret();
        if ![submission_id, job_id, attempt_id]
            .into_iter()
            .all(|id| valid_id(id))
            || credential.is_empty()
            || !credential.bytes().all(|byte| byte.is_ascii_graphic())
            || self.destination.is_empty()
            || !self
                .destination
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-.".contains(&byte))
        {
            return Err(DeliveryReason::InvalidReply);
        }
        let recipients = batch
            .recipients
            .iter()
            .map(haku_core::email_address::EmailAddress::as_str)
            .collect::<Vec<_>>()
            .join(",");
        let sender = batch
            .envelope_sender
            .map_or("<>", haku_core::email_address::EmailAddress::as_str);
        let host = &self.client.address;
        let length = batch.message_length;
        let eight_bit = batch.has_8bit_body;
        Ok(format!(
            "POST {DELIVERY_PATH} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {credential}\r\n\
             Connection: close\r\nExpect: 100-continue\r\nContent-Length: {length}\r\n\
             {ENVELOPE_SENDER_HEADER}: {sender}\r\n{DESTINATION_DOMAIN_HEADER}: {}\r\n\
             {RECIPIENTS_HEADER}: {recipients}\r\n{EIGHT_BIT_BODY_HEADER}: {eight_bit}\r\n\
             {SUBMISSION_ID_HEADER}: {submission_id}\r\n{JOB_ID_HEADER}: {job_id}\r\n\
             {ATTEMPT_ID_HEADER}: {attempt_id}\r\n\r\n",
            self.destination,
        ))
    }
}

async fn prepare_handoff(
    writer: &mut (impl AsyncWrite + Unpin),
    batch: DeliveryBatch<'_>,
) -> Result<u8, DeliveryReason> {
    let Some(mut remaining) = batch.message_length.checked_sub(1) else {
        return Err(DeliveryReason::MessageLengthMismatch);
    };
    let mut buffer = vec![0; UPLOAD_BLOCK];
    while remaining > 0 {
        let limit = usize::try_from(remaining)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let count = batch
            .message
            .read(&mut buffer[..limit])
            .await
            .map_err(|_read| DeliveryReason::Io)?;
        if count == 0 {
            return Err(DeliveryReason::MessageLengthMismatch);
        }
        writer
            .write_all(&buffer[..count])
            .await
            .map_err(|_broken_pipe| DeliveryReason::Io)?;
        remaining -= count as u64;
    }
    let last = batch.message.read_u8().await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::UnexpectedEof {
            DeliveryReason::MessageLengthMismatch
        } else {
            DeliveryReason::Io
        }
    })?;
    if batch
        .message
        .read(&mut buffer[..1])
        .await
        .map_err(|_read| DeliveryReason::Io)?
        != 0
    {
        return Err(DeliveryReason::MessageLengthMismatch);
    }
    if !(batch.handoff_permission)((0..batch.recipients.len()).collect()).await {
        return Err(DeliveryReason::HandoffDenied);
    }
    if batch.cancellation.is_cancelled() {
        return Err(DeliveryReason::Cancelled);
    }
    Ok(last)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

async fn read_early_reply(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> Result<Response, DeliveryReason> {
    timeout(EARLY_REPLY_TIMEOUT, Response::read(reader))
        .await
        .unwrap_or(Err(DeliveryReason::Io))
}

async fn early_upload_reply(
    reader: &mut (impl AsyncBufRead + Unpin),
    cancellation: &tokio_util::sync::CancellationToken,
) -> Result<Response, DeliveryReason> {
    // A write error can race a response already sent by the Relay.
    tokio::select! {
        biased;
        () = cancellation.cancelled() => Err(DeliveryReason::Cancelled),
        result = read_early_reply(reader) => result,
    }
}

async fn send_last_byte(
    reader: &mut (impl AsyncBufRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
    last: u8,
    stage: &mut ReplyStage,
) -> Result<Response, DeliveryReason> {
    timeout(FINAL_TIMEOUT, async {
        tokio::select! {
            biased;
            available = reader.fill_buf() => {
                available.map_err(|_read| DeliveryReason::Io)?;
            }
            _write = async {
                *stage = ReplyStage::FinalReply;
                writer.write_all(&[last]).await
            } => {}
        }
        // Keep reading even if the write half failed.
        Response::read(reader).await
    })
    .await
    .map_err(|_deadline| DeliveryReason::Timeout)?
}

struct Response {
    status: u16,
    body: Vec<u8>,
}

impl Response {
    async fn read(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Self, DeliveryReason> {
        let mut header_bytes = Vec::new();
        let mut limited = (&mut *reader).take(RESPONSE_HEAD_LIMIT);
        loop {
            let start = header_bytes.len();
            let read = limited
                .read_until(b'\n', &mut header_bytes)
                .await
                .map_err(|_read| DeliveryReason::Io)?;
            if read == 0 {
                return Err(DeliveryReason::InvalidReply);
            }
            if &header_bytes[start..] == b"\r\n" {
                break;
            }
        }
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut parsed = httparse::Response::new(&mut headers);
        let Ok(httparse::Status::Complete(_)) = parsed.parse(&header_bytes) else {
            return Err(DeliveryReason::InvalidReply);
        };
        let status = parsed.code.ok_or(DeliveryReason::InvalidReply)?;
        let mut body = Vec::new();
        if matches!(status, 200 | SATURATION_STATUS) {
            let length = response_length(parsed.headers)?;
            body.resize(length, 0);
            reader
                .read_exact(&mut body)
                .await
                .map_err(|_read| DeliveryReason::Io)?;
        }
        Ok(Self { status, body })
    }

    fn outcome(self, attempt: &str, count: usize, stage: ReplyStage) -> BatchOutcome {
        let released = stage == ReplyStage::FinalReply;
        if self.status == SATURATION_STATUS && self.body.is_empty() && !released {
            return BatchOutcome::RelaySaturated;
        }
        if self.status == 200
            && let Ok(result) = serde_json::from_slice::<DeliveryResponse>(&self.body)
            && result.attempt_id == attempt
            && result.outcomes.len() == count
            && (released || result.outcomes.iter().all(is_pre_handoff))
        {
            return BatchOutcome::Recipients(result.outcomes);
        }
        failure(count, stage, DeliveryReason::InvalidReply)
    }
}

fn response_length(headers: &[httparse::Header<'_>]) -> Result<usize, DeliveryReason> {
    if headers
        .iter()
        .any(|header| header.name.eq_ignore_ascii_case("transfer-encoding"))
    {
        return Err(DeliveryReason::InvalidReply);
    }
    let mut lengths = headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("content-length"));
    let length = lengths
        .next()
        .and_then(|header| std::str::from_utf8(header.value).ok())
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&value| value <= RESPONSE_BODY_LIMIT)
        .ok_or(DeliveryReason::InvalidReply)?;
    if lengths.next().is_some() {
        return Err(DeliveryReason::InvalidReply);
    }
    Ok(length)
}

fn is_pre_handoff(outcome: &RecipientOutcome) -> bool {
    match outcome {
        RecipientOutcome::Accepted | RecipientOutcome::Unconfirmed(_) => false,
        RecipientOutcome::Permanent(failure) | RecipientOutcome::Temporary(failure) => {
            failure.stage != ReplyStage::FinalReply
        }
    }
}

fn failure(count: usize, stage: ReplyStage, reason: DeliveryReason) -> BatchOutcome {
    let diagnostic = DeliveryFailure::new(stage, reason);
    let outcome = if stage == ReplyStage::FinalReply {
        RecipientOutcome::Unconfirmed(diagnostic)
    } else {
        RecipientOutcome::Temporary(diagnostic)
    };
    BatchOutcome::Recipients(vec![outcome; count])
}
