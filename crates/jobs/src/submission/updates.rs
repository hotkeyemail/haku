//! Status updates that wait in the Platform Registry for Compute to acknowledge them.
//!
//! Sending them never touches a Job's claim or schedule, so a Compute outage delays what the
//! sender sees and nothing else.

use std::time::Duration;

use haku_contract::{RecipientStatus, SubmissionStatusUpdate};
use sqlx::types::Json;
use uuid::Uuid;

use super::{DeliveryQueue, checkpoint::DeliveryState};
use crate::{claims::now_sql, test_send::JobRegistryError};

/// Wait before offering a refused or unanswered update again.
const UPDATE_RETRY_DELAY: Duration = Duration::from_secs(5);
/// Limit one pass, so a backlog after an outage leaves in portions.
const UPDATE_BATCH: i64 = 32;

impl DeliveryQueue<'_> {
    /// Removes old acknowledged Submission diagnostics while retaining their deduplication tombstones.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the diagnostics cannot be removed.
    pub async fn prune_diagnostics(&self, retention: Duration) -> Result<u64, JobRegistryError> {
        let result = sqlx::query(concat!(
            "DELETE FROM jobs WHERE job_id IN (
                 SELECT job_id FROM jobs WHERE submission_id IS NOT NULL
                   AND completed_at IS NOT NULL AND pending_compute_updates = '[]'::jsonb
                   AND EXISTS (SELECT 1 FROM completed_jobs WHERE completed_jobs.job_id = jobs.job_id)
                   AND completed_at <= ",
            now_sql!("$1"),
            " - make_interval(secs => $2)
                 ORDER BY completed_at LIMIT $3 FOR UPDATE SKIP LOCKED
             )"
        ))
        .bind(self.now)
        .bind(retention.as_secs_f64())
        .bind(UPDATE_BATCH)
        .execute(self.registry)
        .await?;
        Ok(result.rows_affected())
    }

    /// Reads the updates due to be sent to Compute, longest waiting first.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the pending updates cannot be read.
    pub async fn due_updates(&self) -> Result<Vec<SubmissionStatusUpdate>, JobRegistryError> {
        // The predicate and the order match the `jobs_pending_compute_updates` index.
        let rows: Vec<(Uuid, Uuid, i64, Json<DeliveryState>)> = sqlx::query_as(concat!(
            "SELECT job_id, instance_id, (pending_compute_updates -> 0 ->> 'version')::bigint,
                    recipients
             FROM jobs
             WHERE pending_compute_updates <> '[]'::jsonb
               AND (pending_compute_updates -> 0 ->> 'retry_at')::bigint
                   <= (extract(epoch FROM ",
            now_sql!("$1"),
            ") * 1000000)::bigint
             ORDER BY (pending_compute_updates -> 0 ->> 'retry_at')::bigint, job_id LIMIT $2"
        ))
        .bind(self.now)
        .bind(UPDATE_BATCH)
        .fetch_all(self.registry)
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(job_id, instance_id, version, Json(state))| SubmissionStatusUpdate {
                    instance_id,
                    submission_id: job_id.into(),
                    version: version.unsigned_abs(),
                    recipients: (0..)
                        .zip(&state.progress)
                        .filter_map(|(position, progress)| {
                            Some(RecipientStatus {
                                position,
                                delivery: progress.as_ref()?.into(),
                            })
                        })
                        .collect(),
                },
            )
            .collect())
    }

    /// Clears an update Compute applied, unless a newer version has replaced it.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the acknowledgement cannot be confirmed.
    pub async fn acknowledge_update(
        &self,
        update: &SubmissionStatusUpdate,
    ) -> Result<(), JobRegistryError> {
        sqlx::query(
            "UPDATE jobs SET pending_compute_updates = '[]'
             WHERE job_id = $1 AND (pending_compute_updates -> 0 ->> 'version')::bigint = $2",
        )
        .bind(Uuid::from(update.submission_id))
        .bind(i64::try_from(update.version).unwrap_or(i64::MAX))
        .execute(self.registry)
        .await?;
        Ok(())
    }

    /// Puts off an update Compute did not acknowledge.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the new time cannot be confirmed.
    pub async fn defer_update(
        &self,
        update: &SubmissionStatusUpdate,
    ) -> Result<(), JobRegistryError> {
        sqlx::query(concat!(
            "UPDATE jobs SET pending_compute_updates = jsonb_set(pending_compute_updates,
                 '{0,retry_at}', to_jsonb((extract(epoch FROM ",
            now_sql!("$3"),
            " + make_interval(secs => $4)) * 1000000)::bigint))
             WHERE job_id = $1 AND (pending_compute_updates -> 0 ->> 'version')::bigint = $2"
        ))
        .bind(Uuid::from(update.submission_id))
        .bind(i64::try_from(update.version).unwrap_or(i64::MAX))
        .bind(self.now)
        .bind(UPDATE_RETRY_DELAY.as_secs_f64())
        .execute(self.registry)
        .await?;
        Ok(())
    }
}
