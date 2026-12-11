//! SQLite serialization of Submission acceptance, quota and Outbox work.

pub(super) mod jmap;

use haku_core::{email_address::EmailAddress, submission::SubmissionId};
use sqlx::{Connection, SqliteConnection};

use crate::{InstanceDatabases, InstanceId, MailAccountId, MessageObjectKey};

mod expiry;
mod status;

pub use expiry::ExpiredSubmissions;
pub use status::{AppliedSubmissionStatus, StatusChange, SubmissionRecipient, SubmissionStatus};

/// Length of the rolling recipient quota window, in seconds.
const QUOTA_WINDOW: i64 = 24 * 60 * 60;

/// Default per-Mail Account quota for self-hosted Haku.
const DEFAULT_MAIL_ACCOUNT_RECIPIENT_LIMIT: i64 = 500;
/// Default per-Instance quota for self-hosted Haku.
const DEFAULT_INSTANCE_RECIPIENT_LIMIT: i64 = 5_000;

/// Recipient quotas over the rolling 24-hour window.
#[derive(Clone, Copy, Debug)]
pub struct SendingLimits {
    /// Maximum recipients submitted by one Mail Account.
    pub mail_account: i64,
    /// Maximum recipients submitted across an Instance.
    pub instance: i64,
}

impl Default for SendingLimits {
    fn default() -> Self {
        Self {
            mail_account: DEFAULT_MAIL_ACCOUNT_RECIPIENT_LIMIT,
            instance: DEFAULT_INSTANCE_RECIPIENT_LIMIT,
        }
    }
}

/// Recipient charges visible in one quota snapshot.
#[derive(Clone, Copy, Debug)]
pub struct SubmissionQuota {
    mail_account: i64,
    instance: i64,
}

impl SubmissionQuota {
    /// Checks both limits for the given number of additional distinct recipients.
    ///
    /// # Errors
    ///
    /// Returns a rate-limit refusal if either scope lacks capacity.
    pub fn check(
        self,
        recipients: usize,
        limits: SendingLimits,
    ) -> Result<(), RecordSubmissionError> {
        let recipients = i64::try_from(recipients).unwrap_or(i64::MAX);
        if self.mail_account.saturating_add(recipients) > limits.mail_account
            || self.instance.saturating_add(recipients) > limits.instance
        {
            return Err(RecordSubmissionError::RateLimit);
        }
        Ok(())
    }
}

/// A prepared Submission whose Message Object is already durable.
pub struct NewSubmission<'a> {
    /// The stable ID of this Submission and its delivery Job.
    pub id: SubmissionId,
    /// The submitting Mail Account.
    pub mail_account_id: &'a MailAccountId,
    /// The authenticated envelope sender.
    pub sender: &'a EmailAddress,
    /// Distinct accepted recipients, in envelope order.
    pub recipients: &'a [EmailAddress],
    /// The prepared bytes in this Instance's Message Storage.
    pub message_object: &'a MessageObjectKey,
    /// Exact size of those bytes, in octets.
    pub message_size: i64,
    /// Whether delivery requires 8BITMIME for the body.
    pub has_8bit_body: bool,
    /// Whether Compute signed the exact bytes with Haku-managed DKIM.
    pub haku_dkim_signed: bool,
    /// The acceptance timestamp, in Unix seconds.
    pub accepted_at: i64,
    /// The Message's `Message-ID` without angle brackets, to name it in a failure notice.
    pub original_message_id: Option<&'a str>,
    /// The Message's decoded `Subject`, to name it in a failure notice.
    pub original_subject: Option<&'a str>,
}

impl std::fmt::Debug for NewSubmission<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NewSubmission")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Why an Instance Database did not acknowledge a Submission write.
#[derive(Debug, thiserror::Error)]
pub enum RecordSubmissionError {
    /// The flag was closed by an Outbox drain while this Submission was in flight.
    #[error("closed Outbox flag version")]
    ClosedFlag {
        /// Every flag version through this one is closed to new writes.
        closed_through: i64,
    },
    /// The Mail Account disappeared or no longer owns the sending address.
    #[error("the envelope sender no longer matches the Mail Account")]
    MailAccountChanged,
    /// Accepting the recipients would exceed a rolling quota.
    #[error("rolling recipient limit reached")]
    RateLimit,
    /// The client's `ifInState` no longer matches the Mail Account.
    #[error("the submission state changed")]
    StateMismatch,
    /// Concurrent Submissions left no room for part of a batch that preflight had admitted.
    #[error("the rolling recipient quota changed")]
    QuotaChanged,
    /// SQLite failed before the commit was attempted.
    #[error("could not write the Submission")]
    Database(#[from] sqlx::Error),
    /// SQLite did not confirm the commit. Look up the Submission by ID before retrying.
    #[error("could not confirm the Submission commit")]
    Commit(#[source] sqlx::Error),
}

impl InstanceDatabases {
    /// Reads the sending address of the authenticated Mail Account in this Instance.
    ///
    /// # Errors
    ///
    /// Returns an error if the Instance Database cannot be read or contains an invalid address.
    pub async fn submission_mail_account(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Result<Option<EmailAddress>, RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        let address: Option<String> =
            sqlx::query_scalar("SELECT address FROM mail_accounts WHERE id = ?")
                .bind(mail_account_id.as_str())
                .fetch_optional(&mut connection)
                .await?;
        Ok(address
            .map(|address| address.parse())
            .transpose()
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?)
    }

    /// Looks up a committed Submission owned by the named Mail Account.
    ///
    /// # Errors
    ///
    /// Returns an error if the Instance Database cannot be read.
    pub async fn submission_exists(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        submission_id: SubmissionId,
    ) -> Result<bool, RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        Ok(
            submission_owner(&mut connection, &submission_id.to_string())
                .await?
                .is_some_and(|owner| owner == mail_account_id.as_str()),
        )
    }

    /// Checks the submitting address and quotas before writing the Message Object.
    ///
    /// # Errors
    ///
    /// Refuses if the address changed, the Submission would exceed quota or the database is unavailable.
    pub async fn check_submission(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        sender: &EmailAddress,
        recipients: usize,
        now: i64,
        limits: SendingLimits,
    ) -> Result<(), RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        check_acceptance(
            &mut connection,
            mail_account_id,
            sender,
            recipients,
            now,
            limits,
        )
        .await
    }

    /// Reads both quota charges for a batch before it prepares Message Objects.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot read the quota or the sender changed.
    pub async fn submission_quota(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        sender: &EmailAddress,
        now: i64,
    ) -> Result<SubmissionQuota, RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        read_quota(&mut connection, mail_account_id, sender, now).await
    }

    /// Commits the Submission, quota charges and Outbox entry together under the given flag.
    ///
    /// An already committed ID for this Mail Account succeeds without charging quota again.
    ///
    /// # Errors
    ///
    /// The error names the stage or refusal. On an unconfirmed commit, look up the ID before retrying.
    pub async fn record_submission(
        &self,
        instance_id: InstanceId,
        submission: &NewSubmission<'_>,
        flag_version: i64,
        limits: SendingLimits,
    ) -> Result<(), RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        let id = submission.id.to_string();
        if let Some(owner) = submission_owner(&mut tx, &id).await? {
            return if owner == submission.mail_account_id.as_str() {
                Ok(())
            } else {
                Err(RecordSubmissionError::MailAccountChanged)
            };
        }
        check_flag(&mut tx, flag_version).await?;
        record_prepared_submission(&mut tx, &id, submission, flag_version, limits).await?;
        tx.commit().await.map_err(RecordSubmissionError::Commit)
    }
}

async fn check_flag(
    tx: &mut SqliteConnection,
    flag_version: i64,
) -> Result<(), RecordSubmissionError> {
    let closed_through: i64 =
        sqlx::query_scalar("SELECT closed_through FROM outbox_state WHERE singleton = 1")
            .fetch_one(tx)
            .await?;
    if flag_version <= closed_through {
        return Err(RecordSubmissionError::ClosedFlag { closed_through });
    }
    Ok(())
}

async fn submission_owner(
    connection: &mut SqliteConnection,
    id: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT mail_account_id FROM submissions WHERE id = ?")
        .bind(id)
        .fetch_optional(connection)
        .await
}

async fn check_acceptance(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    sender: &EmailAddress,
    recipients: usize,
    now: i64,
    limits: SendingLimits,
) -> Result<(), RecordSubmissionError> {
    read_quota(connection, mail_account_id, sender, now)
        .await?
        .check(recipients, limits)
}

async fn read_quota(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    sender: &EmailAddress,
    now: i64,
) -> Result<SubmissionQuota, RecordSubmissionError> {
    let own_address: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM mail_accounts WHERE id = ? AND address = ?)",
    )
    .bind(mail_account_id.as_str())
    .bind(sender.as_str())
    .fetch_one(&mut *connection)
    .await?;
    if !own_address {
        return Err(RecordSubmissionError::MailAccountChanged);
    }
    let (mail_account, instance): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(recipient_count) FILTER (WHERE mail_account_id = ?), 0),
                COALESCE(SUM(recipient_count), 0)
         FROM submissions WHERE accepted_at > ?",
    )
    .bind(mail_account_id.as_str())
    .bind(now.saturating_sub(QUOTA_WINDOW))
    .fetch_one(connection)
    .await?;
    Ok(SubmissionQuota {
        mail_account,
        instance,
    })
}

async fn record_prepared_submission(
    tx: &mut SqliteConnection,
    id: &str,
    submission: &NewSubmission<'_>,
    flag_version: i64,
    limits: SendingLimits,
) -> Result<(), RecordSubmissionError> {
    check_acceptance(
        tx,
        submission.mail_account_id,
        submission.sender,
        submission.recipients.len(),
        submission.accepted_at,
        limits,
    )
    .await?;
    insert_submission(tx, id, submission, flag_version).await?;
    Ok(())
}

async fn insert_submission(
    tx: &mut SqliteConnection,
    id: &str,
    submission: &NewSubmission<'_>,
    flag_version: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO submissions (id, mail_account_id, envelope_sender, message_object,
                                  message_size, has_8bit_body, accepted_at, recipient_count,
                                  original_message_id, original_subject, haku_dkim_signed)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(submission.mail_account_id.as_str())
    .bind(submission.sender.as_str())
    .bind(submission.message_object.as_str())
    .bind(submission.message_size)
    .bind(submission.has_8bit_body)
    .bind(submission.accepted_at)
    .bind(i64::try_from(submission.recipients.len()).unwrap_or(i64::MAX))
    .bind(submission.original_message_id)
    .bind(submission.original_subject)
    .bind(submission.haku_dkim_signed)
    .execute(&mut *tx)
    .await?;
    for (position, recipient) in (0_i64..).zip(submission.recipients) {
        sqlx::query(
            "INSERT INTO submission_recipients (submission_id, position, address) VALUES (?, ?, ?)",
        )
        .bind(id)
        .bind(position)
        .bind(recipient.as_str())
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("INSERT INTO outbox (job_id, submission_id, flag_version) VALUES (?, ?, ?)")
        .bind(id)
        .bind(id)
        .bind(flag_version)
        .execute(tx)
        .await?;
    Ok(())
}
