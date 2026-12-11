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
    submission::prepare_submission,
};
use haku_storage::{
    InstanceId, MailAccountId, MessageObjectKey, NewSubmission, RecordSubmissionError,
    SubmissionQuota,
};
use tracing::Instrument as _;

use crate::{
    Compute,
    access::parse_access,
    delivery::{MessageMetadata, received_at},
    dkim::signing::PreparedOutbound,
};

/// How often acceptance can retry after flag closure or a lost commit reply with no stored ID.
const WRITE_ATTEMPTS: usize = 4;

/// Authenticated sending address and clock shared by the acceptance stages.
pub(crate) struct SubmissionAccount<'a> {
    pub(crate) instance_id: InstanceId,
    pub(crate) mail_account_id: &'a MailAccountId,
    pub(crate) sender: &'a EmailAddress,
    pub(crate) now: i64,
}

/// Durable prepared bytes and the canonical envelope recipient list.
pub(crate) struct StoredSubmission {
    id: SubmissionId,
    recipients: Vec<EmailAddress>,
    key: MessageObjectKey,
    message_size: i64,
    has_8bit_body: bool,
    haku_dkim_signed: bool,
    original_message_id: Option<String>,
    original_subject: Option<String>,
}

impl StoredSubmission {
    pub(crate) fn id(&self) -> SubmissionId {
        self.id
    }

    pub(crate) fn record<'a>(&'a self, account: &'a SubmissionAccount<'_>) -> NewSubmission<'a> {
        NewSubmission {
            id: self.id,
            mail_account_id: account.mail_account_id,
            sender: account.sender,
            recipients: &self.recipients,
            message_object: &self.key,
            message_size: self.message_size,
            has_8bit_body: self.has_8bit_body,
            haku_dkim_signed: self.haku_dkim_signed,
            accepted_at: account.now,
            original_message_id: self.original_message_id.as_deref(),
            original_subject: self.original_subject.as_deref(),
        }
    }

    pub(crate) fn recipient_count(&self) -> usize {
        self.recipients.len()
    }
}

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

pub(crate) enum FlaggedWriteError {
    Flag(SubmissionRejection),
    Write(RecordSubmissionError),
    AttemptsExhausted,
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
        let account = SubmissionAccount {
            instance_id,
            mail_account_id,
            sender: &mail_account,
            now,
        };
        let stored = self
            .prepare_and_store(&account, id, distinct, source, trace.as_bytes(), None)
            .await?;
        let submission = stored.record(&account);
        self.record_submission(instance_id, &submission, |version| {
            self.databases
                .record_submission(instance_id, &submission, version, self.sending_limits)
        })
        .await
    }

    /// Checks readiness and quota, then stores the final outbound copy of a Message.
    ///
    /// A batch passes its quota snapshot and the recipients its earlier creates will charge.
    pub(crate) async fn prepare_and_store(
        &self,
        account: &SubmissionAccount<'_>,
        id: SubmissionId,
        recipients: Vec<EmailAddress>,
        source: &[u8],
        trace: &[u8],
        quota: Option<(SubmissionQuota, usize)>,
    ) -> Result<StoredSubmission, SubmissionRejection> {
        if u64::try_from(source.len()).unwrap_or(u64::MAX) > self.max_message_size {
            return Err(SubmissionRejection::TooLarge);
        }
        let domain = account.sender.domain();
        let prepared = prepare_submission(account.sender, source, trace)?;
        let connection =
            registry::connection_kind(&self.registry, account.instance_id, domain).await?;
        let checked = if let Some((quota, earlier_recipients)) = quota {
            quota.check(
                recipients.len().saturating_add(earlier_recipients),
                self.sending_limits,
            )
        } else {
            self.databases
                .check_submission(
                    account.instance_id,
                    account.mail_account_id,
                    account.sender,
                    recipients.len(),
                    account.now,
                    self.sending_limits,
                )
                .await
        };
        checked.map_err(|error| storage_refusal(&error))?;

        let PreparedOutbound {
            bytes,
            has_8bit_body,
            haku_dkim_signed,
        } = self
            .prepare_outbound_message(
                account.instance_id,
                domain,
                source.len(),
                prepared,
                connection,
            )
            .await?;
        let message_size =
            i64::try_from(bytes.len()).map_err(|_overflow| SubmissionRejection::TooLarge)?;
        let original = MessageMetadata::parse(&bytes);
        let key = self
            .message_storage
            .put(account.instance_id, &bytes)
            .await
            .map_err(|_cause| dependency_failed("store_message_object"))?;
        Ok(StoredSubmission {
            id,
            recipients,
            key,
            message_size,
            has_8bit_body,
            haku_dkim_signed,
            original_message_id: original.message_id,
            original_subject: original.subject,
        })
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
        let recover = || async {
            self.databases
                .submission_exists(instance_id, submission.mail_account_id, submission.id)
                .await
                .map(|exists| exists.then_some(()))
        };
        let result = self
            .flagged_write(instance_id, submission.sender.domain(), write, recover)
            .await;
        match result {
            Ok(Some(())) => Ok(SubmissionOutcome::Accepted(submission.id)),
            Ok(None) => Ok(SubmissionOutcome::Unknown),
            Err(FlaggedWriteError::Flag(reason)) => Err(reason),
            Err(FlaggedWriteError::Write(error)) => Err(storage_refusal(&error)),
            Err(FlaggedWriteError::AttemptsExhausted) => {
                Err(dependency_failed("record_submission"))
            }
        }
    }

    /// Runs one guarded write with closed-flag and lost-commit recovery.
    ///
    /// None means the commit could not be determined. A fresh flag or write
    /// is safe only when the previous attempt is known to have committed nothing.
    pub(crate) async fn flagged_write<T, W, WF, R, RF>(
        &self,
        instance_id: InstanceId,
        domain: &str,
        write: W,
        recover: R,
    ) -> Result<Option<T>, FlaggedWriteError>
    where
        W: Fn(i64) -> WF,
        WF: Future<Output = Result<T, RecordSubmissionError>>,
        R: Fn() -> RF,
        RF: Future<Output = Result<Option<T>, RecordSubmissionError>>,
    {
        let mut closed_through = 0;
        for _attempt in 0..WRITE_ATTEMPTS {
            let version = registry::flag(&self.registry, instance_id, domain, closed_through)
                .await
                .map_err(FlaggedWriteError::Flag)?;
            match write(version).await {
                Ok(result) => {
                    self.outbox.submission_committed();
                    return Ok(Some(result));
                }
                Err(RecordSubmissionError::ClosedFlag {
                    closed_through: closed,
                }) => {
                    closed_through = closed;
                }
                Err(RecordSubmissionError::Commit(_cause)) => match recover().await {
                    Ok(Some(result)) => {
                        self.outbox.submission_committed();
                        return Ok(Some(result));
                    }
                    Ok(None) => {}
                    Err(_cause) => return Ok(None),
                },
                Err(error) => return Err(FlaggedWriteError::Write(error)),
            }
        }
        Err(FlaggedWriteError::AttemptsExhausted)
    }
}

fn storage_refusal(error: &RecordSubmissionError) -> SubmissionRejection {
    match error {
        RecordSubmissionError::MailAccountChanged => SubmissionRejection::ForbiddenMailFrom,
        RecordSubmissionError::RateLimit => SubmissionRejection::RateLimit,
        RecordSubmissionError::ClosedFlag { .. }
        | RecordSubmissionError::QuotaChanged
        | RecordSubmissionError::StateMismatch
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
pub(crate) mod tests;
