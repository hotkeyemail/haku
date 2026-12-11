//! SQLite closure, reads and acknowledgements for the Instance Outbox.

use sqlx::{Row, types::Json};

use crate::{InstanceDatabases, InstanceId};

/// Upper bound on the number of entries copied in one PostgreSQL transaction.
const PUBLISH_BATCH: i64 = 128;

/// A committed Outbox entry with the references and envelope used by its Job.
pub struct OutboxEntry {
    /// Stable Job ID, also used as the Submission ID.
    pub job_id: String,
    /// The submitting Mail Account.
    pub mail_account_id: String,
    /// The authenticated envelope sender.
    pub envelope_sender: String,
    /// The recipients in the Submission's envelope order.
    pub recipients: Vec<String>,
    /// The prepared Message Object key.
    pub message_object: String,
    /// The prepared size in octets.
    pub message_size: i64,
    /// Whether the prepared body requires 8BITMIME.
    pub has_8bit_body: bool,
    /// Whether Compute signed the exact bytes with Haku-managed DKIM.
    pub haku_dkim_signed: bool,
    /// Submission acceptance time in Unix seconds.
    pub accepted_at: i64,
    /// The flag under which the Submission committed.
    pub flag_version: i64,
}

impl std::fmt::Debug for OutboxEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OutboxEntry")
            .field("job_id", &self.job_id)
            .field("flag_version", &self.flag_version)
            .finish_non_exhaustive()
    }
}

/// SQLite could not close, read or acknowledge the Outbox.
#[derive(Debug, thiserror::Error)]
#[error("Instance Outbox operation failed")]
pub struct OutboxError(#[from] sqlx::Error);

impl InstanceDatabases {
    /// Closes every flag through this version under SQLite's write lock.
    ///
    /// # Errors
    ///
    /// Returns an error when the closure could not be confirmed.
    pub async fn close_outbox(
        &self,
        instance: InstanceId,
        version: i64,
    ) -> Result<(), OutboxError> {
        let mut connection = self.open_database(instance, false).await?;
        sqlx::query(
            "UPDATE outbox_state SET closed_through = max(closed_through, ?) WHERE singleton = 1",
        )
        .bind(version)
        .execute(&mut connection)
        .await?;
        Ok(())
    }

    /// Reads the next batch from the closed versions, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error if the batch cannot be read.
    pub async fn outbox_batch(
        &self,
        instance: InstanceId,
        version: i64,
    ) -> Result<Vec<OutboxEntry>, OutboxError> {
        let mut connection = self.open_database(instance, false).await?;
        Ok(sqlx::query(
            "WITH batch AS (
                SELECT job_id, submission_id, flag_version FROM outbox
                WHERE flag_version <= ?
                ORDER BY flag_version, job_id LIMIT ?
             )
             SELECT b.job_id, b.flag_version, s.mail_account_id, s.envelope_sender,
                    s.message_object, s.message_size, s.has_8bit_body, s.haku_dkim_signed, s.accepted_at,
                    (SELECT json_group_array(r.address ORDER BY r.position)
                     FROM submission_recipients r WHERE r.submission_id = s.id) AS recipients
             FROM batch b JOIN submissions s ON s.id = b.submission_id
             ORDER BY b.flag_version, b.job_id",
        )
        .bind(version)
        .bind(PUBLISH_BATCH)
        .try_map(|row: sqlx::sqlite::SqliteRow| {
            Ok(OutboxEntry {
                job_id: row.try_get("job_id")?,
                mail_account_id: row.try_get("mail_account_id")?,
                envelope_sender: row.try_get("envelope_sender")?,
                recipients: row.try_get::<Json<_>, _>("recipients")?.0,
                message_object: row.try_get("message_object")?,
                message_size: row.try_get("message_size")?,
                has_8bit_body: row.try_get("has_8bit_body")?,
                haku_dkim_signed: row.try_get("haku_dkim_signed")?,
                accepted_at: row.try_get("accepted_at")?,
                flag_version: row.try_get("flag_version")?,
            })
        })
        .fetch_all(&mut connection)
        .await?)
    }

    /// Releases the Outbox references through the last entry of a confirmed published batch.
    ///
    /// # Errors
    ///
    /// Returns an error if SQLite cannot acknowledge the batch.
    pub async fn acknowledge_outbox(
        &self,
        instance: InstanceId,
        last: &OutboxEntry,
    ) -> Result<(), OutboxError> {
        let mut connection = self.open_database(instance, false).await?;
        sqlx::query("DELETE FROM outbox WHERE (flag_version, job_id) <= (?, ?)")
            .bind(last.flag_version)
            .bind(&last.job_id)
            .execute(&mut connection)
            .await?;
        Ok(())
    }
}
