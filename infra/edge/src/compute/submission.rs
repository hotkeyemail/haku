//! Streams one SMTP Submission over Edge's authenticated Compute connection.

use std::{io, time::Duration};

use futures_util::stream;
use haku_contract::{
    RECEIVED_WITH_HEADER, REQUEST_ID_HEADER, SUBMISSION_ENVELOPE_HEADER, SUBMIT_MESSAGE_PATH,
    SmtpSubmission,
};
use haku_core::submission::{SubmissionId, SubmissionOutcome, SubmissionRejection};
use haku_protocol::smtp::TransmissionProtocol;
use reqwest::{
    Body,
    header::{AUTHORIZATION, HeaderValue},
};
use tokio::{sync::mpsc, task::JoinHandle};

use super::{Compute, UPLOAD_QUEUE_LENGTH, new_request_id};

/// Bounds backpressure from Compute using RFC 5321 §4.5.3.2.5's DATA block timeout.
const UPLOAD_PART_TIMEOUT: Duration = Duration::from_mins(3);

/// RFC 5321 §4.5.3.2.6 recommends ten minutes for the reply after the final DATA marker.
const FINAL_REPLY_TIMEOUT: Duration = Duration::from_mins(10);

/// One streamed DATA transaction and its final reply.
pub(crate) struct SubmissionUpload {
    request_id: String,
    submission_id: SubmissionId,
    parts: mpsc::Sender<Part>,
    reply: JoinHandle<SubmissionOutcome>,
}

enum Part {
    Bytes(Vec<u8>),
    End,
}

impl Compute {
    pub(crate) fn submit_message(
        &self,
        envelope: &SmtpSubmission,
        protocol: TransmissionProtocol,
    ) -> Result<SubmissionUpload, SubmissionRejection> {
        let request_id = new_request_id();
        let submission_id = envelope.submission_id;
        let metadata =
            serde_json::to_string(envelope).map_err(|_cause| SubmissionRejection::Unavailable)?;
        let mut metadata =
            HeaderValue::try_from(metadata).map_err(|_cause| SubmissionRejection::Unavailable)?;
        metadata.set_sensitive(true);
        let (parts, receiver) = mpsc::channel(UPLOAD_QUEUE_LENGTH);
        let body = Body::wrap_stream(stream::unfold(Some(receiver), next_part));
        let request = self
            .client
            .post(self.endpoint(SUBMIT_MESSAGE_PATH))
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, &request_id)
            .header(SUBMISSION_ENVELOPE_HEADER, metadata)
            .header(RECEIVED_WITH_HEADER, protocol.as_str())
            .body(body);
        let reply = tokio::spawn(async move {
            let response = match request
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
            {
                Ok(response) => response,
                Err(cause) if cause.is_connect() => {
                    return SubmissionOutcome::Rejected(SubmissionRejection::Unavailable);
                }
                Err(_cause) => return SubmissionOutcome::Unknown,
            };
            match response.json::<SubmissionOutcome>().await {
                Ok(SubmissionOutcome::Accepted(id)) if id == submission_id => {
                    SubmissionOutcome::Accepted(id)
                }
                Ok(SubmissionOutcome::Rejected(reason)) => SubmissionOutcome::Rejected(reason),
                Ok(SubmissionOutcome::Accepted(_) | SubmissionOutcome::Unknown) | Err(_) => {
                    SubmissionOutcome::Unknown
                }
            }
        });
        Ok(SubmissionUpload {
            request_id,
            submission_id,
            parts,
            reply,
        })
    }
}

/// A disconnected or oversized DATA transaction fails the HTTP body. Only the SMTP terminator
/// allows a successful HTTP end-of-body, so Compute cannot accept a partially uploaded Message.
async fn next_part(
    receiver: Option<mpsc::Receiver<Part>>,
) -> Option<(io::Result<Vec<u8>>, Option<mpsc::Receiver<Part>>)> {
    let mut receiver = receiver?;
    match receiver.recv().await {
        Some(Part::Bytes(bytes)) => Some((Ok(bytes), Some(receiver))),
        Some(Part::End) => None,
        None => Some((Err(io::Error::other("submission interrupted")), None)),
    }
}

impl SubmissionUpload {
    pub(crate) async fn send(&self, bytes: Vec<u8>) -> Result<(), SubmissionRejection> {
        self.send_part(Part::Bytes(bytes)).await
    }

    async fn send_part(&self, part: Part) -> Result<(), SubmissionRejection> {
        let sent = tokio::time::timeout(UPLOAD_PART_TIMEOUT, self.parts.send(part))
            .await
            .map_err(|_elapsed| self.abort_timed_out_upload())?;
        if sent.is_err() {
            tracing::debug!(
                event = "submission.upload_ended",
                "Submission upload already ended"
            );
        }
        Ok(())
    }

    fn abort_timed_out_upload(&self) -> SubmissionRejection {
        self.reply.abort();
        tracing::warn!(
            event = "submission.upload_timed_out",
            request_id = %self.request_id,
            submission_id = %self.submission_id,
            "Timed out sending Submission to Compute"
        );
        SubmissionRejection::Unavailable
    }

    pub(crate) async fn finish(mut self) -> SubmissionOutcome {
        if let Err(reason) = self.send_part(Part::End).await {
            return SubmissionOutcome::Rejected(reason);
        }
        let outcome = match tokio::time::timeout(FINAL_REPLY_TIMEOUT, &mut self.reply).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) | Err(_) => SubmissionOutcome::Unknown,
        };
        if outcome == SubmissionOutcome::Unknown {
            tracing::warn!(
                event = "submission.commit_unknown",
                request_id = %self.request_id,
                submission_id = %self.submission_id,
                "Submission commit could not be determined"
            );
        }
        outcome
    }

    pub(crate) fn reject_oversized(self, mail_account: &haku_contract::MailAccountAccess) {
        tracing::info!(
            event = "submission.rejected",
            request_id = %self.request_id,
            instance_id = %mail_account.instance_id,
            mail_account_id = %mail_account.mail_account_id,
            submission_id = %self.submission_id,
            reason = SubmissionRejection::TooLarge.as_str(),
            "Submission exceeded the size limit"
        );
    }
}

impl Drop for SubmissionUpload {
    fn drop(&mut self) {
        self.reply.abort();
    }
}

#[cfg(test)]
mod tests;
