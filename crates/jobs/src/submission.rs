//! Registry claims, handoff fences and checkpoints for Submission delivery Jobs.

use std::{fmt, num::NonZeroU32};

use haku_delivery::RecipientOutcome;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Row, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    claims::{BUSY_INSTANCE_LIMIT, JobKind, candidate, claim_seconds, owns_domain, reserve},
    test_send::JobRegistryError,
};

/// PostgreSQL notification channel for newly queued delivery Jobs.
pub const QUEUE_CHANNEL: &str = "haku_jobs_queued";

/// Serializes Outbox publication and completion independently of the Instance claim lock.
const PUBLICATION_LOCK_NAMESPACE: i64 = 151;

/// Orders publication and tombstone creation for an Instance within the supplied transaction.
///
/// # Errors
///
/// Returns a PostgreSQL error when the transaction cannot acquire the lock.
pub async fn lock_publication(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
) -> Result<(), JobRegistryError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::uuid::text, $2))")
        .bind(instance_id)
        .bind(PUBLICATION_LOCK_NAMESPACE)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Delay for a batch that cannot run until its activation becomes ready.
const READINESS_DELAY_SECONDS: u32 = 30 * 60;

/// A claimed Submission and the envelope and object reference needed to send it.
pub struct DeliveryClaim {
    /// Stable Job ID, also used as the Submission ID.
    pub job_id: Uuid,
    /// Instance that owns the Submission.
    pub instance_id: Uuid,
    /// Sender Domain whose activation selects the connection.
    pub domain: String,
    /// Generation allocated by this claim.
    pub generation: i64,
    /// Prepared Message Object key within the Instance.
    pub message_object: String,
    /// Exact octet length of the prepared Message.
    pub message_size: i64,
    /// Whether the prepared body requires 8BITMIME.
    pub requires_8bit_mime: bool,
    /// Authenticated envelope sender.
    pub envelope_sender: String,
    /// Eligible recipients, in envelope order.
    pub recipients: Vec<String>,
    /// Age of the Submission at claim time.
    pub queue_age_ms: i64,
    attempt_id: Uuid,
}

impl DeliveryClaim {
    /// Names this claim's one delivery attempt, in the registry and in diagnostics.
    #[must_use]
    pub fn attempt_id(&self) -> Uuid {
        self.attempt_id
    }
}

impl fmt::Debug for DeliveryClaim {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeliveryClaim")
            .field("job_id", &self.job_id)
            .field("instance_id", &self.instance_id)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

/// The result of one Submission delivery attempt.
#[derive(Debug)]
pub enum AttemptOutcome {
    /// Every recipient was accepted in the final reply.
    Delivered,
    /// The batch could not start because its connection was not ready.
    DeferredNotReady {
        /// Stable readiness reason for this deferral.
        reason: &'static str,
    },
    /// Preserves a stopped attempt and its object for recipient outcome and retry processing.
    Held {
        /// Stable reason for stopping the attempt.
        reason: &'static str,
        /// Adapter outcomes in envelope order, if the exchange ran.
        outcomes: Vec<RecipientOutcome>,
    },
}

/// Submission queue operations bound to one Worker and its claim limit.
#[derive(Debug)]
pub struct DeliveryQueue<'a> {
    registry: &'a PgPool,
    worker: Uuid,
    instance_claim_limit: i64,
}

impl<'a> DeliveryQueue<'a> {
    /// Uses the same Instance capacity as Test Sends.
    #[must_use]
    pub fn new(registry: &'a PgPool, worker: Uuid, instance_claim_limit: NonZeroU32) -> Self {
        Self {
            registry,
            worker,
            instance_claim_limit: i64::from(instance_claim_limit.get()),
        }
    }

    /// Claims a due Submission under the shared per-Instance live-claim limit.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the new claim cannot be confirmed.
    pub async fn claim(&self) -> Result<Option<DeliveryClaim>, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        let mut busy = Vec::new();
        while busy.len() < BUSY_INSTANCE_LIMIT {
            let Some((job, instance)) = candidate(
                &mut tx,
                &busy,
                self.instance_claim_limit,
                JobKind::Submission,
            )
            .await?
            else {
                break;
            };
            if reserve(&mut tx, job, instance).await?
                && let Some(claim) = self.allocate(&mut tx, job, instance).await?
            {
                tx.commit().await?;
                return Ok(Some(claim));
            }
            busy.push(instance);
        }
        Ok(None)
    }

    async fn allocate(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        job_id: Uuid,
        instance_id: Uuid,
    ) -> Result<Option<DeliveryClaim>, sqlx::Error> {
        sqlx::query(
            "UPDATE jobs AS j SET claim_generation = claim_generation + 1, claimed_by = $2,
                 claim_expires_at = clock_timestamp() + make_interval(secs => $3)
             WHERE j.job_id = $1 AND j.expires_at > clock_timestamp()
               AND (SELECT count(*) FROM jobs AS live WHERE live.instance_id = $4
                     AND live.completed_at IS NULL AND live.claim_expires_at > clock_timestamp()) < $5
             RETURNING domain, claim_generation, message_object, message_size, requires_8bit_mime,
                       envelope_sender, recipients -> 'addresses' AS addresses,
                       GREATEST(0, (extract(epoch FROM clock_timestamp() - created_at) * 1000)::bigint) AS queue_age_ms,
                       gen_random_uuid() AS attempt_id",
        )
        .bind(job_id)
        .bind(self.worker)
        .bind(claim_seconds())
        .bind(instance_id)
        .bind(self.instance_claim_limit)
        .try_map(|row: sqlx::postgres::PgRow| {
            Ok(DeliveryClaim {
                job_id,
                instance_id,
                domain: row.try_get("domain")?,
                generation: row.try_get("claim_generation")?,
                message_object: row.try_get("message_object")?,
                message_size: row.try_get("message_size")?,
                requires_8bit_mime: row.try_get("requires_8bit_mime")?,
                envelope_sender: row.try_get("envelope_sender")?,
                recipients: row.try_get::<Json<_>, _>("addresses")?.0,
                queue_age_ms: row.try_get("queue_age_ms")?,
                attempt_id: row.try_get("attempt_id")?,
            })
        })
        .fetch_optional(&mut **tx)
        .await
    }

    /// Checks the current route before starting a delivery batch.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when ownership cannot be checked.
    pub async fn owns_domain(&self, claim: &DeliveryClaim) -> Result<bool, JobRegistryError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM domain_routes WHERE domain = $1 AND instance_id = $2)",
        )
        .bind(&claim.domain)
        .bind(claim.instance_id)
        .fetch_one(self.registry)
        .await?)
    }

    /// Records the accepted RCPT subset before Worker may release the DATA terminator.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the possible handoff cannot be confirmed.
    pub async fn record_handoff(
        &self,
        claim: &DeliveryClaim,
        recipients: &[usize],
    ) -> Result<bool, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        let row = sqlx::query(
            "SELECT job_id FROM jobs
             WHERE job_id = $1 AND claim_generation = $2 AND claimed_by = $3
               AND completed_at IS NULL AND possible_handoff IS NULL FOR UPDATE",
        )
        .bind(claim.job_id)
        .bind(claim.generation)
        .bind(self.worker)
        .fetch_optional(&mut *tx)
        .await?;
        if row.is_none() || !owns_domain(&mut tx, &claim.domain, claim.instance_id).await? {
            return Ok(false);
        }
        let recorded = sqlx::query(
            "UPDATE jobs SET possible_handoff = jsonb_build_object(
                 'attempt_id', $2::uuid, 'recipients', $3::jsonb)
             WHERE job_id = $1 AND claim_expires_at > clock_timestamp()",
        )
        .bind(claim.job_id)
        .bind(claim.attempt_id)
        .bind(Json(recipients))
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        tx.commit().await?;
        Ok(recorded)
    }

    /// Saves the attempt and releases the claim, even after expiry if it is still the same generation.
    ///
    /// A replay after an unacknowledged result succeeds when that attempt is already checkpointed.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the checkpoint cannot be confirmed.
    pub async fn checkpoint(
        &self,
        claim: &DeliveryClaim,
        outcome: &AttemptOutcome,
    ) -> Result<bool, JobRegistryError> {
        let changed = match outcome {
            AttemptOutcome::Delivered => self.complete(claim).await?,
            AttemptOutcome::DeferredNotReady { reason } => {
                self.suspend(
                    claim,
                    json!({"outcome": "deferred_not_ready", "reason": reason}),
                    false,
                )
                .await?
            }
            AttemptOutcome::Held { reason, outcomes } => {
                self.suspend(
                    claim,
                    json!({"reason": reason, "adapter_outcomes": outcomes}),
                    true,
                )
                .await?
            }
        };
        if changed {
            return Ok(true);
        }
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_id = $1 AND checkpointed_attempt_id = $2)",
        )
        .bind(claim.job_id)
        .bind(claim.attempt_id)
        .fetch_one(self.registry)
        .await?)
    }

    async fn complete(&self, claim: &DeliveryClaim) -> Result<bool, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        // A publish snapshot that predates the tombstone must see the active Job.
        // Sharing the publication lock keeps this true even if diagnostics are pruned.
        lock_publication(&mut tx, claim.instance_id).await?;
        let indices: Vec<_> = (0..claim.recipients.len()).collect();
        let summary = json!({"outcome": "accepted_by_remote", "recipient_count": indices.len()});
        let completed = sqlx::query(
            "WITH finished AS (
                 UPDATE jobs SET completed_at = clock_timestamp(), checkpointed_attempt_id = $4,
                     possible_handoff = NULL, claimed_by = NULL, claim_expires_at = NULL,
                     message_object = NULL, message_size = NULL, envelope_sender = NULL,
                     recipients = jsonb_build_object('last_attempt', $6::jsonb)
                 WHERE job_id = $1 AND claim_generation = $2 AND claimed_by = $3
                   AND possible_handoff ->> 'attempt_id' = $4::uuid::text
                   AND possible_handoff -> 'recipients' = $5::jsonb
                 RETURNING job_id, instance_id, outbox_version
             )
             INSERT INTO completed_jobs (job_id, instance_id, outbox_version)
             SELECT job_id, instance_id, outbox_version FROM finished",
        )
        .bind(claim.job_id)
        .bind(claim.generation)
        .bind(self.worker)
        .bind(claim.attempt_id)
        .bind(Json(indices))
        .bind(Json(summary))
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        tx.commit().await?;
        Ok(completed)
    }

    async fn suspend(
        &self,
        claim: &DeliveryClaim,
        result: Value,
        hold: bool,
    ) -> Result<bool, sqlx::Error> {
        Ok(sqlx::query(
            "UPDATE jobs SET checkpointed_attempt_id = $4, possible_handoff = NULL,
                 claimed_by = NULL, claim_expires_at = NULL,
                 recipients = jsonb_set(recipients, '{last_attempt}', $5::jsonb),
                 due_at = CASE WHEN $6 THEN 'infinity'::timestamptz ELSE
                     LEAST(expires_at, clock_timestamp() + make_interval(secs => $7)) END
             WHERE job_id = $1 AND claim_generation = $2 AND claimed_by = $3
               AND ($6 OR possible_handoff IS NULL)",
        )
        .bind(claim.job_id)
        .bind(claim.generation)
        .bind(self.worker)
        .bind(claim.attempt_id)
        .bind(Json(result))
        .bind(hold)
        .bind(f64::from(READINESS_DELAY_SECONDS))
        .execute(self.registry)
        .await?
        .rows_affected()
            == 1)
    }
}
