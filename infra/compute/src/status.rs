//! Worker's operation that applies the status of a Submission and tells its sender
//! about recipients Haku stopped trying.

use std::sync::Arc;

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
};
use haku_contract::SubmissionStatusUpdate;
use haku_core::{
    delivery::RecipientDelivery, email_address::EmailAddress, message::MessageId,
    submission::SubmissionId,
};
use haku_protocol::notice::{FailureNotice, failure_notice};
use haku_storage::{DeliveryFingerprint, InstanceId, NewMessage, StatusChange, SubmissionStatus};

use crate::{
    Compute,
    delivery::{new_message, new_message_id, received_at},
    internal_error, internal_error_caused_by,
};

/// Allows 100 recipients with every diagnostic field filled.
pub(crate) const STATUS_BODY_LIMIT: usize = 128 * 1024;

pub(crate) async fn apply(
    State(compute): State<Arc<Compute>>,
    request: Result<Json<SubmissionStatusUpdate>, JsonRejection>,
) -> Result<StatusCode, StatusCode> {
    let Json(update) = request.map_err(|rejection| rejection.status())?;
    compute.apply_status(update).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl Compute {
    /// Applies the status of a Submission, once for each version.
    pub(crate) async fn apply_status(
        &self,
        update: SubmissionStatusUpdate,
    ) -> Result<(), StatusCode> {
        let instance_id = InstanceId::from(update.instance_id);
        let Some(submission) = self
            .databases
            .submission_status(instance_id, update.submission_id)
            .await
            .map_err(|cause| {
                internal_error_caused_by("cannot read a Submission's status", cause)
            })?
        else {
            // Its history is gone, and a replay must not bring any of it back.
            return Ok(());
        };
        if update.version <= submission.version {
            return Ok(());
        }
        let recipients: Vec<(u32, RecipientDelivery)> = update
            .recipients
            .into_iter()
            .map(|recipient| (recipient.position, recipient.delivery))
            .collect();
        let now =
            received_at().ok_or_else(|| internal_error("system clock is before the Unix epoch"))?;
        let notices = self
            .write_notices(
                instance_id,
                update.submission_id,
                &submission,
                &recipients,
                now,
            )
            .await?;
        let change = StatusChange {
            version: update.version,
            applied_at: now,
            recipients: &recipients,
            notices: &notices,
        };
        let applied = self
            .databases
            .apply_submission_status(instance_id, update.submission_id, &change)
            .await
            .map_err(|cause| {
                internal_error_caused_by("cannot apply a Submission's status", cause)
            })?;
        if let Some(applied) = applied {
            if applied.changed {
                crate::changes::publish(&self.registry, instance_id).await;
            }
            tracing::info!(
                event = "submission.status_applied",
                %instance_id,
                submission_id = %update.submission_id,
                job_id = %update.submission_id,
                version = update.version,
                notice_count = applied.notice_count,
                "applied the Submission status"
            );
        }
        Ok(())
    }

    /// Stores a Message Object for each notice that has yet to be written. The guarded write
    /// that follows decides which of them reach the INBOX.
    async fn write_notices(
        &self,
        instance_id: InstanceId,
        submission_id: SubmissionId,
        submission: &SubmissionStatus,
        recipients: &[(u32, RecipientDelivery)],
        now: i64,
    ) -> Result<Vec<(u32, NewMessage)>, StatusCode> {
        let Some(address) = &submission.mail_account else {
            return Ok(Vec::new());
        };
        let mail_account: EmailAddress = address
            .parse()
            .map_err(|_invalid| internal_error("invalid Mail Account address"))?;
        let mut notices = Vec::new();
        for (position, delivery) in recipients {
            let recipient = usize::try_from(*position)
                .ok()
                .and_then(|index| submission.recipients.get(index))
                .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
            if recipient.noticed || !delivery.outcome.needs_failure_notice() {
                continue;
            }
            // Envelope addresses were validated at acceptance; one that no longer parses is a
            // storage fault, not a reason to write a malformed notice.
            let recipient_address: EmailAddress = recipient
                .address
                .parse()
                .map_err(|_invalid| internal_error("invalid envelope recipient address"))?;
            let bytes = failure_notice(&FailureNotice {
                submission_id,
                position: *position,
                mail_account: &mail_account,
                recipient: &recipient_address,
                accepted_at: submission.accepted_at,
                created_at: now,
                original_message_id: submission.original_message_id.as_deref(),
                original_subject: submission.original_subject.as_deref(),
                delivery,
            });
            let key = self
                .message_storage
                .put(instance_id, &bytes)
                .await
                .map_err(|cause| {
                    internal_error_caused_by("cannot store a failure notice", cause)
                })?;
            let id: MessageId = new_message_id()?;
            let fingerprint = DeliveryFingerprint::of(&bytes);
            notices.push((*position, new_message(id, key, fingerprint, &bytes, now)));
        }
        Ok(notices)
    }
}

#[cfg(test)]
mod tests {
    use anyhow::{Context, Result};
    use haku_contract::RecipientStatus;
    use haku_core::delivery::{Outcome, TerminalReason};
    use haku_storage::{MailAccountId, NewSubmission, SendingLimits};
    use sqlx::{Connection, SqliteConnection};
    use uuid::Uuid;

    use super::*;

    const ADDRESS: &str = "mail@example.test";
    const SOURCE: &[u8] = b"From: mail@example.test\r\nSubject: Plan\r\n\r\nsecret body text\r\n";

    struct Fixture {
        directory: tempfile::TempDir,
        compute: Arc<Compute>,
        submission: SubmissionId,
        mail_account: MailAccountId,
    }

    impl Fixture {
        async fn new(recipients: &[&str]) -> Result<Self> {
            let (directory, compute) = crate::delivery::tests::test_compute(1024 * 1024).await?;
            let instance = instance();
            let address: EmailAddress = ADDRESS.parse()?;
            compute
                .databases
                .create_mail_account(instance, &address, "hash")
                .await?;
            let mail_account = compute
                .databases
                .mail_account_credential(instance, &address)
                .await?
                .context("no Mail Account")?
                .id;
            let recipients = recipients
                .iter()
                .map(|recipient| recipient.parse())
                .collect::<Result<Vec<EmailAddress>, _>>()?;
            let submission: SubmissionId = Uuid::from_u128(7).into();
            let key = compute.message_storage.put(instance, SOURCE).await?;
            compute
                .databases
                .record_submission(
                    instance,
                    &NewSubmission {
                        id: submission,
                        mail_account_id: &mail_account,
                        sender: &address,
                        recipients: &recipients,
                        message_object: &key,
                        message_size: i64::try_from(SOURCE.len())?,
                        has_8bit_body: false,
                        haku_dkim_signed: false,
                        accepted_at: 1_798_000_000,
                        original_message_id: Some("plan@example.test"),
                        original_subject: Some("Plan"),
                    },
                    1,
                    SendingLimits::default(),
                )
                .await?;
            Ok(Self {
                directory,
                compute,
                submission,
                mail_account,
            })
        }

        async fn send(&self, version: u64, outcomes: &[Outcome]) -> Result<StatusCode, StatusCode> {
            let update = SubmissionStatusUpdate {
                instance_id: instance().into(),
                submission_id: self.submission,
                version,
                recipients: (0..)
                    .zip(outcomes)
                    .map(|(position, &outcome)| RecipientStatus {
                        position,
                        delivery: delivery(outcome),
                    })
                    .collect(),
            };
            apply(State(Arc::clone(&self.compute)), Ok(Json(update))).await
        }

        async fn sqlite(&self) -> Result<SqliteConnection> {
            let path = self
                .directory
                .path()
                .join("instances")
                .join(format!("{}.sqlite3", instance()));
            Ok(SqliteConnection::connect(&format!("sqlite://{}", path.display())).await?)
        }

        /// The notices in the INBOX, oldest first.
        async fn inbox(&self) -> Result<Vec<String>> {
            let keys: Vec<String> = sqlx::query_scalar(
                "SELECT m.message_object FROM messages m
                 JOIN mailbox_messages b ON b.message_id = m.id
                 JOIN mailboxes x ON x.id = b.mailbox_id AND x.role = 'inbox' ORDER BY b.uid",
            )
            .fetch_all(&mut self.sqlite().await?)
            .await?;
            let mut notices = Vec::new();
            for key in keys {
                let bytes = self
                    .compute
                    .message_storage
                    .get(instance(), &key.parse()?)
                    .await?;
                notices.push(String::from_utf8(bytes)?);
            }
            Ok(notices)
        }

        async fn stored_outcomes(&self) -> Result<Vec<Option<Outcome>>> {
            let status = self
                .compute
                .databases
                .submission_status(instance(), self.submission)
                .await?
                .context("no Submission")?;
            Ok(status
                .recipients
                .into_iter()
                .map(|recipient| recipient.delivery.map(|delivery| delivery.outcome))
                .collect())
        }
    }

    fn instance() -> InstanceId {
        InstanceId::from(Uuid::from_u128(5))
    }

    fn delivery(outcome: Outcome) -> RecipientDelivery {
        RecipientDelivery {
            outcome,
            terminal_reason: outcome
                .needs_failure_notice()
                .then_some(TerminalReason::PermanentFailure),
            stage: None,
            reason: None,
            smtp_code: None,
            enhanced_status: None,
            smtp_reply_summary: None,
        }
    }

    #[tokio::test]
    async fn each_failed_or_unconfirmed_recipient_gets_one_notice() -> Result<()> {
        let fixture = Fixture::new(&[
            "ok@remote.test",
            "bad@remote.test",
            "late@remote.test",
            "maybe@remote.test",
        ])
        .await?;
        let first = [
            Outcome::AcceptedByRemote,
            Outcome::ConfirmedFailed,
            Outcome::TemporaryFailed,
            Outcome::HandoffUnconfirmedRetrying,
        ];
        assert_eq!(fixture.send(1, &first).await, Ok(StatusCode::NO_CONTENT));
        assert_eq!(fixture.inbox().await?.len(), 1);

        let last = [
            Outcome::AcceptedByRemote,
            Outcome::ConfirmedFailed,
            Outcome::RetryExhausted,
            Outcome::Unconfirmed,
        ];
        assert_eq!(fixture.send(2, &last).await, Ok(StatusCode::NO_CONTENT));
        // A replay after a lost acknowledgement changes nothing.
        assert_eq!(fixture.send(2, &last).await, Ok(StatusCode::NO_CONTENT));
        let notices = fixture.inbox().await?;
        let recipients = ["bad@remote.test", "late@remote.test", "maybe@remote.test"];
        assert_eq!(notices.len(), recipients.len());
        for (notice, recipient) in notices.iter().zip(recipients) {
            assert!(notice.contains(&format!("Final-Recipient: rfc822; {recipient}")));
            assert!(notice.contains("X-Haku-Original-Message-ID: <plan@example.test>"));
            assert!(notice.contains("Subject: Plan"));
            assert!(!notice.contains("secret body text"));
        }
        // The sender's clients learn of each notice through the change log.
        let (emails,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM changes WHERE data_type = 'Email' AND kind = 'created'",
        )
        .fetch_one(&mut fixture.sqlite().await?)
        .await?;
        assert_eq!(emails, 3);
        Ok(())
    }

    #[tokio::test]
    async fn an_older_version_never_overwrites_a_newer_status() -> Result<()> {
        let fixture = Fixture::new(&["bad@remote.test"]).await?;
        fixture
            .send(3, &[Outcome::AcceptedByRemote])
            .await
            .map_err(|status| anyhow::anyhow!("{status}"))?;
        assert_eq!(
            fixture.send(2, &[Outcome::ConfirmedFailed]).await,
            Ok(StatusCode::NO_CONTENT)
        );
        assert_eq!(
            fixture.stored_outcomes().await?,
            [Some(Outcome::AcceptedByRemote)]
        );
        assert_eq!(fixture.inbox().await?, [] as [String; 0]);
        Ok(())
    }

    #[tokio::test]
    async fn a_deleted_notice_is_never_written_again() -> Result<()> {
        let fixture = Fixture::new(&["bad@remote.test", "late@remote.test"]).await?;
        fixture
            .send(1, &[Outcome::ConfirmedFailed, Outcome::TemporaryFailed])
            .await
            .map_err(|status| anyhow::anyhow!("{status}"))?;
        let mut sqlite = fixture.sqlite().await?;
        for table in [
            "mailbox_messages",
            "message_headers",
            "message_sent_dates",
            "message_thread_keys",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}")))
                .execute(&mut sqlite)
                .await?;
        }
        sqlx::query("DELETE FROM messages")
            .execute(&mut sqlite)
            .await?;
        assert_eq!(
            fixture
                .send(2, &[Outcome::ConfirmedFailed, Outcome::TemporaryFailed])
                .await,
            Ok(StatusCode::NO_CONTENT)
        );
        assert_eq!(fixture.inbox().await?, [] as [String; 0]);
        Ok(())
    }

    #[tokio::test]
    async fn a_removed_account_or_submission_is_acknowledged_without_a_notice() -> Result<()> {
        let mut fixture = Fixture::new(&["bad@remote.test"]).await?;
        fixture
            .compute
            .databases
            .remove_mail_account(instance(), &ADDRESS.parse()?)
            .await?;
        assert_eq!(
            fixture.send(1, &[Outcome::ConfirmedFailed]).await,
            Ok(StatusCode::NO_CONTENT)
        );
        assert_eq!(fixture.inbox().await?, [] as [String; 0]);
        let (kept,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM submissions
             WHERE mail_account_id = ? AND original_subject IS NULL",
        )
        .bind(fixture.mail_account.as_str())
        .fetch_one(&mut fixture.sqlite().await?)
        .await?;
        assert_eq!(kept, 1);

        fixture.submission = Uuid::from_u128(8).into();
        assert_eq!(
            fixture.send(1, &[Outcome::ConfirmedFailed]).await,
            Ok(StatusCode::NO_CONTENT)
        );
        Ok(())
    }

    #[tokio::test]
    async fn an_expired_smtp_submission_is_removed_without_a_change_or_a_second_notice()
    -> Result<()> {
        let fixture = Fixture::new(&["bad@remote.test"]).await?;
        fixture
            .send(1, &[Outcome::ConfirmedFailed])
            .await
            .map_err(|status| anyhow::anyhow!("{status}"))?;
        let mut sqlite = fixture.sqlite().await?;
        sqlx::query("DELETE FROM outbox")
            .execute(&mut sqlite)
            .await?;
        let counter = "SELECT change_counter FROM mail_accounts";
        let before: i64 = sqlx::query_scalar(counter).fetch_one(&mut sqlite).await?;

        let now = received_at().context("system clock")?;
        fixture
            .compute
            .expire_submissions(now + 31 * crate::config::SECONDS_PER_DAY)
            .await?;

        let (records, recipients): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM submissions),
                    (SELECT count(*) FROM submission_recipients)",
        )
        .fetch_one(&mut sqlite)
        .await?;
        assert_eq!((records, recipients), (0, 0));
        let after: i64 = sqlx::query_scalar(counter).fetch_one(&mut sqlite).await?;
        assert_eq!(after, before);
        assert_eq!(
            fixture.send(2, &[Outcome::ConfirmedFailed]).await,
            Ok(StatusCode::NO_CONTENT)
        );
        assert_eq!(fixture.inbox().await?.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn an_accepted_smtp_submission_does_not_change_the_mail_account_state() -> Result<()> {
        let fixture = Fixture::new(&["ok@remote.test"]).await?;
        let mut sqlite = fixture.sqlite().await?;
        let counter = "SELECT change_counter FROM mail_accounts";
        let before: i64 = sqlx::query_scalar(counter).fetch_one(&mut sqlite).await?;
        assert_eq!(
            fixture.send(1, &[Outcome::AcceptedByRemote]).await,
            Ok(StatusCode::NO_CONTENT)
        );
        assert_eq!(
            fixture.stored_outcomes().await?,
            [Some(Outcome::AcceptedByRemote)]
        );
        let after: i64 = sqlx::query_scalar(counter).fetch_one(&mut sqlite).await?;
        assert_eq!(after, before);
        assert_eq!(fixture.inbox().await?, [] as [String; 0]);
        Ok(())
    }

    #[tokio::test]
    async fn expiry_between_reading_and_applying_status_prevents_resurrection() -> Result<()> {
        let fixture = Fixture::new(&["bad@remote.test"]).await?;
        let compute = &fixture.compute;
        let instance = instance();
        let id = fixture.submission;
        assert_eq!(
            fixture.send(1, &[Outcome::AcceptedByRemote]).await,
            Ok(StatusCode::NO_CONTENT)
        );
        sqlx::query("DELETE FROM outbox")
            .execute(&mut fixture.sqlite().await?)
            .await?;

        let snapshot = compute
            .databases
            .submission_status(instance, id)
            .await?
            .context("Submission before expiry")?;
        let now = received_at().context("system clock")?;
        let recipients = [(0, delivery(Outcome::ConfirmedFailed))];
        let notices = compute
            .write_notices(instance, id, &snapshot, &recipients, now)
            .await
            .map_err(|status| anyhow::anyhow!("{status}"))?;
        assert_eq!(notices.len(), 1);
        compute
            .expire_submissions(now + 31 * crate::config::SECONDS_PER_DAY)
            .await?;
        let change = StatusChange {
            version: snapshot.version + 1,
            applied_at: now,
            recipients: &recipients,
            notices: &notices,
        };
        assert!(
            compute
                .databases
                .apply_submission_status(instance, id, &change)
                .await?
                .is_none()
        );
        assert!(
            compute
                .databases
                .submission_status(instance, id)
                .await?
                .is_none()
        );
        assert_eq!(fixture.inbox().await?, [] as [String; 0]);
        Ok(())
    }

    #[tokio::test]
    async fn a_missing_instance_database_keeps_the_update_pending() -> Result<()> {
        let fixture = Fixture::new(&["bad@remote.test"]).await?;
        std::fs::remove_dir_all(fixture.directory.path().join("instances"))?;
        assert_eq!(
            fixture.send(1, &[Outcome::ConfirmedFailed]).await,
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        );
        Ok(())
    }
}
