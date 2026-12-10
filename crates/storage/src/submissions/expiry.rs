//! Removes the records of Submissions whose delivery ended long enough ago.

use sqlx::Connection;

use super::{QUOTA_WINDOW, RecordSubmissionError, jmap::log_submission_change};
use crate::{InstanceDatabases, InstanceId};

/// Limit one transaction, so that a backlog does not hold the write lock for long.
const EXPIRY_BATCH: usize = 200;

/// What one expiry pass removed from an Instance.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExpiredSubmissions {
    /// Records removed.
    pub removed: usize,
    /// Whether any of them was visible to a JMAP client.
    pub changed: bool,
}

impl InstanceDatabases {
    /// Removes the Submissions whose delivery ended at least `retention` seconds before `now`,
    /// recording each JMAP one as destroyed at its own change. A record also stays while it is
    /// a quota charge or its delivery Job is yet to be published. The Job in the Platform
    /// Registry is not touched.
    ///
    /// # Errors
    ///
    /// Returns an error if the Instance Database is missing or cannot be written. Batches that
    /// committed before the failure stay removed.
    pub async fn expire_submissions(
        &self,
        instance_id: InstanceId,
        now: i64,
        retention: i64,
    ) -> Result<ExpiredSubmissions, RecordSubmissionError> {
        let mut connection = self.open_database(instance_id, false).await?;
        let mut expired = ExpiredSubmissions::default();
        loop {
            let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM submissions s
                 WHERE delivery_ended_at <= ? AND accepted_at <= ?
                   AND NOT EXISTS (SELECT 1 FROM outbox o WHERE o.submission_id = s.id)
                 LIMIT ?",
            )
            .bind(now.saturating_sub(retention))
            .bind(now.saturating_sub(QUOTA_WINDOW))
            .bind(i64::try_from(EXPIRY_BATCH).unwrap_or(i64::MAX))
            .fetch_all(&mut *tx)
            .await?;
            for id in &ids {
                expired.changed |= log_submission_change(&mut tx, id, "destroyed").await?;
                // The recipients and the JMAP source go with it.
                sqlx::query("DELETE FROM submissions WHERE id = ?")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await.map_err(RecordSubmissionError::Commit)?;
            expired.removed += ids.len();
            if ids.len() < EXPIRY_BATCH {
                return Ok(expired);
            }
        }
    }
}
