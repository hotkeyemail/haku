//! Durable acceptance of a prepared outbound Message.

mod registry;

use std::{error::Error, sync::Arc};

use axum::{
    Json,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, StatusCode},
};
use haku_contract::{RECEIVED_WITH_HEADER, SUBMISSION_ENVELOPE_HEADER, SmtpSubmission};
use haku_core::{
    email_address::EmailAddress,
    submission::{
        SubmissionId, SubmissionOutcome, SubmissionRejection, add_recipient, validate_sender,
    },
};
use haku_protocol::{
    smtp::{TransmissionProtocol, received_header},
    submission::{PreparedMessage, prepare_submission},
};
use haku_storage::{DkimMode, InstanceId, MailAccountId, NewSubmission, RecordSubmissionError};
use tracing::Instrument as _;

use crate::{Compute, access::parse_access, delivery::received_at};

/// How often acceptance can retry after flag closure or a lost commit reply with no stored ID.
const WRITE_ATTEMPTS: usize = 4;

/// Authenticated context and envelope candidates for one Submission.
pub(crate) struct SubmissionEnvelope<'a> {
    pub(crate) instance_id: InstanceId,
    pub(crate) mail_account_id: &'a MailAccountId,
    pub(crate) id: SubmissionId,
    pub(crate) sender: &'a str,
    pub(crate) recipients: &'a [EmailAddress],
}

pub(crate) async fn submit_smtp(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<SubmissionOutcome>, StatusCode> {
    let envelope: SmtpSubmission = headers
        .get(SUBMISSION_ENVELOPE_HEADER)
        .and_then(|value| serde_json::from_slice(value.as_bytes()).ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let protocol = headers
        .get(RECEIVED_WITH_HEADER)
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let (instance_id, mail_account_id) = parse_access(&envelope.mail_account)?;
    let submission_id = envelope.submission_id;
    let span = tracing::info_span!(
        "submission",
        %instance_id,
        mail_account_id = mail_account_id.as_str(),
        %submission_id,
        job_id = %submission_id,
    );
    let outcome = async {
        let outcome = accept_smtp(
            &compute,
            instance_id,
            &mail_account_id,
            envelope,
            protocol,
            body,
        )
        .await;
        match outcome {
            SubmissionOutcome::Accepted(_) => {
                tracing::info!(event = "submission.accepted", "accepted Submission");
            }
            SubmissionOutcome::Rejected(reason) => {
                tracing::info!(
                    event = "submission.rejected",
                    reason = reason.as_str(),
                    "refused Submission"
                );
            }
            SubmissionOutcome::Unknown => {
                tracing::warn!(
                    event = "submission.commit_unknown",
                    "Submission commit could not be determined"
                );
            }
        }
        outcome
    }
    .instrument(span)
    .await;
    Ok(Json(outcome))
}

async fn accept_smtp(
    compute: &Compute,
    instance_id: InstanceId,
    mail_account_id: &MailAccountId,
    envelope: SmtpSubmission,
    protocol: TransmissionProtocol,
    body: Body,
) -> SubmissionOutcome {
    let result = async {
        let limit = usize::try_from(compute.max_message_size).unwrap_or(usize::MAX);
        let source = to_bytes(body, limit).await.map_err(|error| {
            if error
                .source()
                .is_some_and(<dyn Error>::is::<http_body_util::LengthLimitError>)
            {
                SubmissionRejection::TooLarge
            } else {
                dependency_failed("read_submission_body")
            }
        })?;
        let now = received_at().ok_or_else(|| dependency_failed("read_clock"))?;
        let trace = received_header(
            &envelope.helo,
            envelope.client_ip,
            &envelope.received_by,
            protocol,
            now,
        );
        let envelope = SubmissionEnvelope {
            instance_id,
            mail_account_id,
            id: envelope.submission_id,
            sender: &envelope.sender,
            recipients: &envelope.recipients,
        };
        compute
            .accept_submission(envelope, &source, &trace, now)
            .await
    }
    .await;
    result.unwrap_or_else(SubmissionOutcome::Rejected)
}

impl Compute {
    /// Validates and stores a Submission, then signals the Outbox publisher.
    pub(crate) async fn accept_submission(
        &self,
        envelope: SubmissionEnvelope<'_>,
        source: &[u8],
        trace: &str,
        now: i64,
    ) -> Result<SubmissionOutcome, SubmissionRejection> {
        if u64::try_from(source.len()).unwrap_or(u64::MAX) > self.max_message_size {
            return Err(SubmissionRejection::TooLarge);
        }
        let SubmissionEnvelope {
            instance_id,
            mail_account_id,
            id,
            sender,
            recipients,
        } = envelope;
        if self
            .databases
            .submission_exists(instance_id, mail_account_id, id)
            .await
            .map_err(|error| storage_refusal(&error))?
        {
            self.outbox.submission_committed();
            return Ok(SubmissionOutcome::Accepted(id));
        }
        let mail_account = self
            .databases
            .submission_mail_account(instance_id, mail_account_id)
            .await
            .map_err(|error| storage_refusal(&error))?
            .ok_or(SubmissionRejection::ForbiddenMailFrom)?;
        validate_sender(sender, &mail_account)?;
        let mut distinct = Vec::new();
        for address in recipients {
            add_recipient(&mut distinct, address.as_str())?;
        }
        if distinct.is_empty() {
            return Err(SubmissionRejection::NoRecipients);
        }
        let sender = &mail_account;
        let PreparedMessage {
            bytes,
            has_8bit_body,
        } = prepare_submission(&mail_account, source, trace.as_bytes())?;

        self.require_sending_activation(instance_id, sender.domain())
            .await?;
        self.databases
            .check_submission(
                instance_id,
                mail_account_id,
                sender,
                distinct.len(),
                now,
                self.sending_limits,
            )
            .await
            .map_err(|error| storage_refusal(&error))?;

        let message_size =
            i64::try_from(bytes.len()).map_err(|_overflow| SubmissionRejection::TooLarge)?;
        let key = self
            .message_storage
            .put(instance_id, &bytes)
            .await
            .map_err(|_cause| dependency_failed("store_message_object"))?;
        let submission = NewSubmission {
            id,
            mail_account_id,
            sender,
            recipients: &distinct,
            message_object: &key,
            message_size,
            has_8bit_body,
            accepted_at: now,
        };
        let outcome = self
            .record_submission(instance_id, &submission, |version| {
                self.databases.record_submission(
                    instance_id,
                    &submission,
                    version,
                    self.sending_limits,
                )
            })
            .await?;
        if matches!(outcome, SubmissionOutcome::Accepted(_)) {
            self.outbox.submission_committed();
        }
        Ok(outcome)
    }

    async fn require_sending_activation(
        &self,
        instance_id: InstanceId,
        domain: &str,
    ) -> Result<(), SubmissionRejection> {
        let kind = registry::connection_kind(&self.registry, instance_id, domain).await?;
        let mode = self
            .databases
            .dkim_domain(instance_id, domain)
            .await
            .map_err(|_cause| dependency_failed("read_dkim_mode"))?
            .mode;
        if kind != "external_smtp" || mode == DkimMode::HakuManaged {
            return Err(SubmissionRejection::DkimUnavailable);
        }
        Ok(())
    }

    async fn record_submission<F, Fut>(
        &self,
        instance_id: InstanceId,
        submission: &NewSubmission<'_>,
        write: F,
    ) -> Result<SubmissionOutcome, SubmissionRejection>
    where
        F: Fn(i64) -> Fut + Send,
        Fut: Future<Output = Result<(), RecordSubmissionError>> + Send,
    {
        let mut closed_through = 0;
        for _attempt in 0..WRITE_ATTEMPTS {
            let version = registry::flag(
                &self.registry,
                instance_id,
                submission.sender.domain(),
                closed_through,
            )
            .await?;
            match write(version).await {
                Ok(()) => return Ok(SubmissionOutcome::Accepted(submission.id)),
                Err(RecordSubmissionError::ClosedFlag {
                    closed_through: closed,
                }) => {
                    closed_through = closed;
                }
                Err(RecordSubmissionError::Commit(_cause)) => {
                    match self
                        .databases
                        .submission_exists(instance_id, submission.mail_account_id, submission.id)
                        .await
                    {
                        Ok(true) => return Ok(SubmissionOutcome::Accepted(submission.id)),
                        Ok(false) => {}
                        Err(_cause) => return Ok(SubmissionOutcome::Unknown),
                    }
                }
                Err(
                    error @ (RecordSubmissionError::MailAccountChanged
                    | RecordSubmissionError::RateLimit
                    | RecordSubmissionError::Database(_)),
                ) => {
                    return Err(storage_refusal(&error));
                }
            }
        }
        Err(dependency_failed("record_submission"))
    }
}

fn storage_refusal(error: &RecordSubmissionError) -> SubmissionRejection {
    match error {
        RecordSubmissionError::MailAccountChanged => SubmissionRejection::ForbiddenMailFrom,
        RecordSubmissionError::RateLimit => SubmissionRejection::RateLimit,
        RecordSubmissionError::ClosedFlag { .. }
        | RecordSubmissionError::Commit(_)
        | RecordSubmissionError::Database(_) => dependency_failed("access_submission_database"),
    }
}

fn dependency_failed(stage: &'static str) -> SubmissionRejection {
    tracing::warn!(
        event = "submission.dependency_failed",
        stage,
        "Submission dependency unavailable"
    );
    SubmissionRejection::Unavailable
}

#[cfg(test)]
mod tests;
