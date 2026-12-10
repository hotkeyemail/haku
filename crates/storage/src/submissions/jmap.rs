//! Atomic JMAP Submission batches and their client-visible records.

use haku_core::{
    delivery::RecipientDelivery,
    email_address::EmailAddress,
    message::{MessageId, ThreadId},
    submission::SubmissionId,
};
use sqlx::{Connection, SqliteConnection, Transaction, types::Json};

use super::{
    NewSubmission, RecordSubmissionError, SendingLimits, check_flag, record_prepared_submission,
};
use crate::{InstanceDatabases, InstanceId, MailAccountId, delivery::counter_u64};

/// The client's Email and Thread IDs, retained after either object is destroyed.
#[derive(Clone, Copy, Debug)]
pub struct SubmissionSource {
    /// The Email the client asked to send.
    pub email_id: MessageId,
    /// The Email's Thread at submission time.
    pub thread_id: ThreadId,
}

/// A durable outbound Message together with its JMAP source.
#[derive(Debug)]
pub struct NewJmapSubmission<'a> {
    /// The same acceptance record used by SMTP.
    pub submission: NewSubmission<'a>,
    /// The source Email and Thread.
    pub source: SubmissionSource,
}

/// Preconditions for the guarded acceptance, taken before Message Objects are written.
#[derive(Debug)]
pub struct SubmissionGuard {
    /// Both quota limits to enforce.
    pub limits: SendingLimits,
    /// State requested by the client, if any.
    pub if_in_state: Option<u64>,
}

/// Outcome of a guarded JMAP Submission write.
#[derive(Debug)]
pub struct JmapSubmissionCommit {
    /// Mail Account state immediately before acceptance.
    pub old_state: u64,
    /// Mail Account state after acceptance.
    pub new_state: u64,
}

/// One JMAP-visible Submission and its envelope.
pub struct JmapSubmissionRow {
    /// The Submission ID, also used by the Outbox.
    pub id: SubmissionId,
    /// The source Email and Thread.
    pub source: SubmissionSource,
    /// Seconds since the Unix epoch when the Submission was accepted.
    pub accepted_at: i64,
    /// The canonical MAIL FROM address.
    pub sender: EmailAddress,
    /// The canonical RCPT TO addresses in envelope order, each with the newest status applied.
    pub recipients: Vec<(EmailAddress, Option<RecipientDelivery>)>,
}

impl std::fmt::Debug for JmapSubmissionRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JmapSubmissionRow")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl InstanceDatabases {
    /// Commits a batch of JMAP Submissions and one Change Counter increment under the flag.
    ///
    /// The batch holds the creates that preflight found room for, in order. Both quotas are
    /// checked again against the current charges, so a concurrent Submission matters only when
    /// part of the batch no longer fits. Then nothing is written and preflight must run again.
    ///
    /// # Errors
    ///
    /// Returns an error if state, address ownership or the flag changed, part of the batch no
    /// longer fits, or storage failed. On an unconfirmed commit, look up all candidate IDs
    /// before retrying.
    pub async fn record_jmap_submissions(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        batch: &[NewJmapSubmission<'_>],
        flag_version: i64,
        guard: &SubmissionGuard,
    ) -> Result<JmapSubmissionCommit, RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        let old_counter = account_counter(&mut tx, mail_account_id).await?;
        let old_state = counter_u64(old_counter)?;
        if guard
            .if_in_state
            .is_some_and(|expected| expected != old_state)
        {
            return Err(RecordSubmissionError::StateMismatch);
        }
        check_flag(&mut tx, flag_version).await?;

        if batch.is_empty() {
            return Ok(JmapSubmissionCommit {
                old_state,
                new_state: old_state,
            });
        }
        for entry in batch {
            record_candidate(
                &mut tx,
                mail_account_id,
                entry,
                flag_version,
                guard.limits,
                old_counter + 1,
            )
            .await?;
        }
        crate::delivery::increment_change_counter(&mut tx, mail_account_id.as_str(), old_counter)
            .await?;
        let new_state = counter_u64(old_counter + 1)?;
        tx.commit().await.map_err(RecordSubmissionError::Commit)?;
        Ok(JmapSubmissionCommit {
            old_state,
            new_state,
        })
    }

    /// Looks up the result of an unconfirmed JMAP batch using a single snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot establish which IDs committed.
    pub async fn recover_jmap_submissions(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        ids: &[SubmissionId],
    ) -> Result<Option<JmapSubmissionCommit>, RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        let mut tx = connection.begin().await?;
        // One transaction wrote the whole batch, so any committed ID names its change.
        for id in ids {
            let change: Option<i64> = sqlx::query_scalar(
                "SELECT j.created_change FROM jmap_submissions j JOIN submissions s
                 ON s.id = j.submission_id WHERE s.mail_account_id = ? AND s.id = ?",
            )
            .bind(mail_account_id.as_str())
            .bind(id.to_string())
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(change) = change {
                let new_state = counter_u64(change)?;
                return Ok(Some(JmapSubmissionCommit {
                    old_state: new_state - 1,
                    new_state,
                }));
            }
        }
        Ok(None)
    }

    /// Reads JMAP Submissions visible to the Mail Account and their common snapshot state.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be read or contains invalid rows.
    pub async fn jmap_submissions(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        ids: Option<&[SubmissionId]>,
        limit: usize,
    ) -> Result<(u64, Vec<JmapSubmissionRow>), RecordSubmissionError> {
        let mut connection = self.open(instance_id).await?;
        let mut tx = connection.begin().await?;
        let state = counter_u64(account_counter(&mut tx, mail_account_id).await?)?;
        let mut rows = Vec::new();
        if let Some(ids) = ids {
            for id in ids {
                if let Some(row) = read_submission(&mut tx, mail_account_id, *id).await? {
                    rows.push(row);
                }
            }
        } else {
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT s.id FROM submissions s JOIN jmap_submissions j ON j.submission_id = s.id
                 WHERE s.mail_account_id = ? ORDER BY s.accepted_at, s.id LIMIT ?",
            )
            .bind(mail_account_id.as_str())
            .bind(i64::try_from(limit).unwrap_or(i64::MAX))
            .fetch_all(&mut *tx)
            .await?;
            for id in ids {
                if let Some(row) =
                    read_submission(&mut tx, mail_account_id, id.parse().map_err(decode)?).await?
                {
                    rows.push(row);
                }
            }
        }
        Ok((state, rows))
    }
}

async fn account_counter(
    tx: &mut SqliteConnection,
    account: &MailAccountId,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT change_counter FROM mail_accounts WHERE id = ?")
        .bind(account.as_str())
        .fetch_one(tx)
        .await
}

async fn record_candidate(
    tx: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    entry: &NewJmapSubmission<'_>,
    flag_version: i64,
    limits: SendingLimits,
    change: i64,
) -> Result<(), RecordSubmissionError> {
    let submission = &entry.submission;
    if submission.mail_account_id != mail_account_id {
        return Err(RecordSubmissionError::MailAccountChanged);
    }
    let id = submission.id.to_string();
    record_prepared_submission(tx, &id, submission, flag_version, limits)
        .await
        .map_err(|error| {
            // Preflight found room for the whole batch, so what fits has changed.
            if matches!(error, RecordSubmissionError::RateLimit) {
                RecordSubmissionError::QuotaChanged
            } else {
                error
            }
        })?;
    sqlx::query(
        "INSERT INTO jmap_submissions (submission_id, email_id, thread_id, created_change)
         VALUES (?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(entry.source.email_id.to_string())
    .bind(entry.source.thread_id.to_string())
    .bind(change)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO changes (mail_account_id, change, data_type, entity_id, kind)
         VALUES (?, ?, 'EmailSubmission', ?, 'created')",
    )
    .bind(mail_account_id.as_str())
    .bind(change)
    .bind(&id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn read_submission(
    tx: &mut SqliteConnection,
    account: &MailAccountId,
    id: SubmissionId,
) -> Result<Option<JmapSubmissionRow>, sqlx::Error> {
    let row: Option<(String, String, i64, String)> = sqlx::query_as(
        "SELECT j.email_id, j.thread_id, s.accepted_at, s.envelope_sender
         FROM jmap_submissions j JOIN submissions s ON s.id = j.submission_id
         WHERE s.mail_account_id = ? AND s.id = ?",
    )
    .bind(account.as_str())
    .bind(id.to_string())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((email, thread, accepted_at, sender)) = row else {
        return Ok(None);
    };
    let recipients: Vec<(String, Option<Json<RecipientDelivery>>)> = sqlx::query_as(
        "SELECT address, delivery FROM submission_recipients
         WHERE submission_id = ? ORDER BY position",
    )
    .bind(id.to_string())
    .fetch_all(tx)
    .await?;
    Ok(Some(JmapSubmissionRow {
        id,
        source: SubmissionSource {
            email_id: MessageId::from(email.parse::<uuid::Uuid>().map_err(decode)?),
            thread_id: ThreadId::from(thread.parse::<uuid::Uuid>().map_err(decode)?),
        },
        accepted_at,
        sender: sender.parse().map_err(decode)?,
        recipients: recipients
            .into_iter()
            .map(|(address, delivery)| {
                let address = address.parse().map_err(decode)?;
                Ok((address, delivery.map(|Json(delivery)| delivery)))
            })
            .collect::<Result<_, sqlx::Error>>()?,
    }))
}

/// Records a change to a JMAP Submission at its Mail Account's next change. An SMTP Submission,
/// and one whose Mail Account was removed, has no client to tell.
pub(super) async fn log_submission_change(
    tx: &mut Transaction<'_, sqlx::Sqlite>,
    submission_id: &str,
    kind: &str,
) -> Result<bool, sqlx::Error> {
    let account: Option<(String, i64)> = sqlx::query_as(
        "SELECT a.id, a.change_counter FROM submissions s
         JOIN jmap_submissions j ON j.submission_id = s.id
         JOIN mail_accounts a ON a.id = s.mail_account_id
         WHERE s.id = ?",
    )
    .bind(submission_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((account, counter)) = account else {
        return Ok(false);
    };
    crate::delivery::increment_change_counter(tx, &account, counter).await?;
    sqlx::query(
        "INSERT INTO changes (mail_account_id, change, data_type, entity_id, kind)
         VALUES (?, ?, 'EmailSubmission', ?, ?)",
    )
    .bind(account)
    .bind(counter + 1)
    .bind(submission_id)
    .bind(kind)
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

fn decode(error: impl std::error::Error + Send + Sync + 'static) -> sqlx::Error {
    sqlx::Error::Decode(Box::new(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_submission_row_debug_output_holds_no_address() {
        let id = SubmissionId::from(uuid::Uuid::from_u128(1));
        let row = JmapSubmissionRow {
            id,
            source: SubmissionSource {
                email_id: MessageId::from(uuid::Uuid::from_u128(2)),
                thread_id: ThreadId::from(uuid::Uuid::from_u128(3)),
            },
            accepted_at: 0,
            sender: "private-sender@example.test"
                .parse()
                .expect("valid address"),
            recipients: vec![(
                "private-recipient@example.test"
                    .parse()
                    .expect("valid address"),
                None,
            )],
        };

        let output = format!("{row:?}");

        assert!(output.contains(&id.to_string()), "{output}");
        assert!(!output.contains("private"), "{output}");
    }
}
