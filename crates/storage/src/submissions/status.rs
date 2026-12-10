//! The status of accepted Submissions and the failure notices it leaves in the INBOX.

use std::fmt;

use haku_core::{
    delivery::{Delivered, RecipientDelivery},
    submission::SubmissionId,
};
use sqlx::{Connection, SqliteConnection, types::Json};

use super::jmap::log_submission_change;
use crate::{
    InstanceDatabases, InstanceId, NewMessage, RecordSubmissionError,
    delivery::{insert_into_inbox, read_snapshot},
};

/// An accepted Submission as far as its status is concerned.
pub struct SubmissionStatus {
    /// The newest version applied, zero before the first.
    pub version: u64,
    /// When the Submission was accepted, in Unix seconds.
    pub accepted_at: i64,
    /// The submitting Mail Account's address, unless it has been removed.
    pub mail_account: Option<String>,
    /// The original `Message-ID`, without angle brackets, while delivery is under way.
    pub original_message_id: Option<String>,
    /// The original decoded `Subject`, while delivery is under way.
    pub original_subject: Option<String>,
    /// The envelope recipients, in envelope order.
    pub recipients: Vec<SubmissionRecipient>,
}

/// One envelope recipient of an accepted Submission.
pub struct SubmissionRecipient {
    /// The envelope address.
    pub address: String,
    /// The newest status applied.
    pub delivery: Option<RecipientDelivery>,
    /// Whether a failure notice has ever been written for this recipient.
    pub noticed: bool,
}

// Neither prints an address or a header of the Message.
impl fmt::Debug for SubmissionStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SubmissionStatus")
            .field("version", &self.version)
            .field("recipients", &self.recipients)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for SubmissionRecipient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SubmissionRecipient")
            .field("delivery", &self.delivery)
            .field("noticed", &self.noticed)
            .finish_non_exhaustive()
    }
}

/// The version, acceptance time, Mail Account address, original `Message-ID` and `Subject`.
type StatusRow = (i64, i64, Option<String>, Option<String>, Option<String>);

/// A status to apply to a Submission, with the notices its Message Objects are stored for.
#[derive(Debug)]
pub struct StatusChange<'a> {
    /// The version of this status.
    pub version: u64,
    /// When it is applied, in Unix seconds.
    pub applied_at: i64,
    /// Statuses by envelope position.
    pub recipients: &'a [(u32, RecipientDelivery)],
    /// Notices by envelope position. One that was written before is skipped.
    pub notices: &'a [(u32, NewMessage)],
}

/// What an applied Submission status changed for clients.
#[derive(Clone, Copy, Debug)]
pub struct AppliedSubmissionStatus {
    /// Failure notices stored in the submitting Mail Account.
    pub notice_count: usize,
    /// Whether a client-visible Submission change or a failure notice was recorded.
    pub changed: bool,
}

impl InstanceDatabases {
    /// Reads a Submission for applying its status. Returns `None` when the Instance
    /// has no such Submission.
    ///
    /// # Errors
    ///
    /// Returns an error if the Instance Database is missing or cannot be read.
    pub async fn submission_status(
        &self,
        instance_id: InstanceId,
        submission_id: SubmissionId,
    ) -> Result<Option<SubmissionStatus>, RecordSubmissionError> {
        // An absent file is a broken deployment, not a Submission that no longer exists.
        let mut connection = self.open_database(instance_id, false).await?;
        let id = submission_id.to_string();
        let mut tx = connection.begin().await?;
        let row: Option<StatusRow> = sqlx::query_as(
            "SELECT s.status_version, s.accepted_at, a.address, s.original_message_id,
                        s.original_subject
                 FROM submissions s LEFT JOIN mail_accounts a ON a.id = s.mail_account_id
                 WHERE s.id = ?",
        )
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((version, accepted_at, mail_account, original_message_id, original_subject)) = row
        else {
            return Ok(None);
        };
        let recipients: Vec<(String, Option<Json<RecipientDelivery>>, bool)> = sqlx::query_as(
            "SELECT address, delivery, notice_email_id IS NOT NULL FROM submission_recipients
             WHERE submission_id = ? ORDER BY position",
        )
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?;
        Ok(Some(SubmissionStatus {
            version: version.unsigned_abs(),
            accepted_at,
            mail_account,
            original_message_id,
            original_subject,
            recipients: recipients
                .into_iter()
                .map(|(address, delivery, noticed)| SubmissionRecipient {
                    address,
                    delivery: delivery.map(|Json(delivery)| delivery),
                    noticed,
                })
                .collect(),
        }))
    }

    /// Applies a newer status and stores its notices, in one write. A difference a JMAP client
    /// can see is recorded as a change to the `EmailSubmission`.
    ///
    /// Returns the client-visible effects of the write. When the version is stale or the
    /// Submission is gone, returns `None` and leaves everything as it was.
    ///
    /// # Errors
    ///
    /// Returns an error if the Instance Database cannot be written.
    pub async fn apply_submission_status(
        &self,
        instance_id: InstanceId,
        submission_id: SubmissionId,
        change: &StatusChange<'_>,
    ) -> Result<Option<AppliedSubmissionStatus>, RecordSubmissionError> {
        let mut connection = self.open_database(instance_id, false).await?;
        let id = submission_id.to_string();
        let version = i64::try_from(change.version).unwrap_or(i64::MAX);
        // The write lock keeps the version and notice checks true until the commit.
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        let mail_account: Option<(Option<String>,)> = sqlx::query_as(
            "SELECT a.address FROM submissions s
             LEFT JOIN mail_accounts a ON a.id = s.mail_account_id
             WHERE s.id = ? AND s.status_version < ?",
        )
        .bind(&id)
        .bind(version)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((mail_account,)) = mail_account else {
            return Ok(None);
        };
        let before = deliveries(&mut tx, &id).await?;
        for (position, delivery) in change.recipients {
            sqlx::query(
                "UPDATE submission_recipients SET delivery = ?
                 WHERE submission_id = ? AND position = ?",
            )
            .bind(Json(delivery))
            .bind(&id)
            .bind(position)
            .execute(&mut *tx)
            .await?;
        }
        let mut notice_count = 0;
        if let Some(mail_account) = mail_account {
            for (position, notice) in change.notices {
                notice_count += usize::from(
                    store_notice(&mut tx, &mail_account, &id, *position, notice).await?,
                );
            }
        }
        let after = deliveries(&mut tx, &id).await?;
        let changed = visible(&before) != visible(&after)
            && log_submission_change(&mut tx, &id, "updated").await?;
        finish(&mut tx, &id, &after, version, change.applied_at).await?;
        tx.commit().await.map_err(RecordSubmissionError::Commit)?;
        Ok(Some(AppliedSubmissionStatus {
            notice_count,
            changed: changed || notice_count > 0,
        }))
    }
}

/// Stores a notice unless one was written for the recipient before.
async fn store_notice(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account: &str,
    submission_id: &str,
    position: u32,
    notice: &NewMessage,
) -> Result<bool, sqlx::Error> {
    let first = sqlx::query(
        "UPDATE submission_recipients SET notice_email_id = ?
         WHERE submission_id = ? AND position = ? AND notice_email_id IS NULL",
    )
    .bind(notice.id.to_string())
    .bind(submission_id)
    .bind(position)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !first {
        return Ok(false);
    }
    let Some(snapshot) = read_snapshot(tx, mail_account, notice).await? else {
        return Err(sqlx::Error::RowNotFound);
    };
    let _stored = insert_into_inbox(tx, &snapshot, notice)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    Ok(true)
}

/// The statuses of a Submission's recipients, in envelope order.
async fn deliveries(
    tx: &mut SqliteConnection,
    id: &str,
) -> Result<Vec<Option<Json<RecipientDelivery>>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT delivery FROM submission_recipients WHERE submission_id = ? ORDER BY position",
    )
    .bind(id)
    .fetch_all(tx)
    .await
}

fn visible(deliveries: &[Option<Json<RecipientDelivery>>]) -> Vec<(Delivered, String)> {
    deliveries
        .iter()
        .map(|delivery| {
            RecipientDelivery::client_status(delivery.as_ref().map(|Json(delivery)| delivery))
        })
        .collect()
}

/// Records the applied version, and when every recipient has a final outcome, when that happened.
async fn finish(
    tx: &mut SqliteConnection,
    id: &str,
    recipients: &[Option<Json<RecipientDelivery>>],
    version: i64,
    applied_at: i64,
) -> Result<(), sqlx::Error> {
    let ended = recipients.iter().all(|delivery| {
        delivery
            .as_ref()
            .is_some_and(|Json(delivery)| delivery.outcome.is_terminal())
    });
    sqlx::query(
        "UPDATE submissions SET status_version = ?1,
             delivery_ended_at = CASE WHEN ?2 THEN coalesce(delivery_ended_at, ?3) END,
             original_message_id = CASE WHEN ?2 THEN NULL ELSE original_message_id END,
             original_subject = CASE WHEN ?2 THEN NULL ELSE original_subject END
         WHERE id = ?4",
    )
    .bind(version)
    .bind(ended)
    .bind(applied_at)
    .bind(id)
    .execute(tx)
    .await?;
    Ok(())
}
