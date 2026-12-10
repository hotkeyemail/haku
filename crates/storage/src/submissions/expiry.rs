//! Removes the records of Submissions whose delivery ended long enough ago.

use sqlx::Connection;

use super::{QUOTA_WINDOW, RecordSubmissionError, jmap::log_submission_change};
use crate::{InstanceDatabases, InstanceId};

/// Limit one transaction, so that a backlog does not hold the write lock for long.
const EXPIRY_BATCH: i64 = 200;

/// Selects eligible Submissions both before and after acquiring the write lock.
const DUE_SUBMISSIONS: &str = "SELECT id FROM submissions s
    WHERE delivery_ended_at IS NOT NULL AND delivery_ended_at <= ? AND accepted_at <= ?
      AND NOT EXISTS (SELECT 1 FROM outbox o WHERE o.submission_id = s.id)
    LIMIT ?";

/// What one expiry batch removed from an Instance.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExpiredSubmissions {
    /// Records removed.
    pub removed: usize,
    /// Whether any of them was visible to a JMAP client.
    pub changed: bool,
}

impl InstanceDatabases {
    /// Removes one batch of Submissions whose delivery ended at least `retention_seconds` ago.
    ///
    /// Records each JMAP Submission as destroyed at its own change. A record stays while it
    /// is a quota charge or its delivery Job is yet to be published. Call until no records are
    /// removed to sweep all eligible records as of `now`, in Unix seconds.
    ///
    /// # Errors
    ///
    /// Returns an error if the Instance Database is missing or the batch cannot be read or written.
    pub async fn expire_submissions(
        &self,
        instance_id: InstanceId,
        now: i64,
        retention_seconds: u64,
    ) -> Result<ExpiredSubmissions, RecordSubmissionError> {
        let mut connection = self.open_database(instance_id, false).await?;
        let ended_before = now.saturating_sub_unsigned(retention_seconds);
        let accepted_before = now.saturating_sub(QUOTA_WINDOW);
        let due: Option<String> = sqlx::query_scalar(DUE_SUBMISSIONS)
            .bind(ended_before)
            .bind(accepted_before)
            .bind(1_i64)
            .fetch_optional(&mut connection)
            .await?;
        if due.is_none() {
            return Ok(ExpiredSubmissions::default());
        }

        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        let ids: Vec<String> = sqlx::query_scalar(DUE_SUBMISSIONS)
            .bind(ended_before)
            .bind(accepted_before)
            .bind(EXPIRY_BATCH)
            .fetch_all(&mut *tx)
            .await?;
        let mut changed = false;
        for id in &ids {
            changed |= log_submission_change(&mut tx, id, "destroyed").await?;
            sqlx::query("DELETE FROM submissions WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await.map_err(RecordSubmissionError::Commit)?;
        Ok(ExpiredSubmissions {
            removed: ids.len(),
            changed,
        })
    }
}
