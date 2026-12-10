//! Registry-side fencing and recovery for the single Test Send attempt.

use sqlx::{Postgres, Row, Transaction, types::Json};
use uuid::Uuid;

use super::{CLAIM_SECONDS, JobRegistryError, RECOVERY_BATCH, TestClaim, TestQueue};

/// How many busy Instances one claim passes over before leaving the rest to the next poll.
const BUSY_INSTANCE_LIMIT: usize = 16;
/// Every Job claim allocator shares this per-Instance advisory lock namespace.
const INSTANCE_CLAIM_LOCK_NAMESPACE: i64 = 147;

impl TestQueue<'_> {
    /// Claims a due Test Send while reserving capacity against the Instance live-claim limit.
    ///
    /// An expired Test Send claim is handled by recovery, never allocated for a further attempt.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the new claim cannot be confirmed.
    pub async fn claim(&self) -> Result<Option<TestClaim>, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        // Instances this pass cannot claim from, so a busy one doesn't hold up the others.
        let mut busy = Vec::new();
        while busy.len() < BUSY_INSTANCE_LIMIT {
            let Some((job, instance)) = self.candidate(&mut tx, &busy).await? else {
                break;
            };
            if let Some(claim) = self.claim_candidate(&mut tx, job, instance).await? {
                tx.commit().await?;
                return Ok(Some(claim));
            }
            busy.push(instance);
        }
        Ok(None)
    }

    /// The Test Send due first among Instances with capacity, outside the ones to skip.
    async fn candidate(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        skipped: &[Uuid],
    ) -> Result<Option<(Uuid, Uuid)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT j.job_id, j.instance_id FROM jobs AS j
             WHERE j.test_id IS NOT NULL AND j.completed_at IS NULL AND j.claimed_by IS NULL
               AND j.due_at <= clock_timestamp() AND j.expires_at > clock_timestamp()
               AND j.instance_id <> ALL($2)
               AND (SELECT count(*) FROM jobs AS live WHERE live.instance_id = j.instance_id
                     AND live.completed_at IS NULL AND live.claim_expires_at > clock_timestamp()) < $1
             ORDER BY j.due_at, j.job_id LIMIT 1",
        )
        .bind(self.instance_claim_limit)
        .bind(skipped)
        .fetch_optional(&mut **tx)
        .await
    }

    /// Claims the candidate unless another allocator is working on its Instance or Job.
    async fn claim_candidate(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        job: Uuid,
        instance: Uuid,
    ) -> Result<Option<TestClaim>, sqlx::Error> {
        // Claim allocators for a given Instance must all use this advisory lock before taking
        // any Job row lock. Recount after acquiring it, using a fresh read-committed snapshot.
        let locked: bool = sqlx::query_scalar(
            "SELECT pg_try_advisory_xact_lock(hashtextextended($1::uuid::text, $2))",
        )
        .bind(instance)
        .bind(INSTANCE_CLAIM_LOCK_NAMESPACE)
        .fetch_one(&mut **tx)
        .await?;
        if !locked {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT job_id FROM jobs WHERE job_id = $1 AND claimed_by IS NULL
               AND completed_at IS NULL FOR UPDATE SKIP LOCKED",
        )
        .bind(job)
        .fetch_optional(&mut **tx)
        .await?;
        if row.is_none() {
            return Ok(None);
        }
        match self.allocate(tx, job, instance).await {
            Ok(claim) => Ok(Some(claim)),
            Err(sqlx::Error::RowNotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn allocate(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        job: Uuid,
        instance: Uuid,
    ) -> Result<TestClaim, sqlx::Error> {
        let row = sqlx::query(
            "UPDATE jobs AS j SET claim_generation = claim_generation + 1, claimed_by = $2,
                 claim_expires_at = clock_timestamp() + make_interval(secs => $3)
             FROM test_send_results AS t
             WHERE j.job_id = $1 AND t.test_id = j.test_id AND t.state = 'queued'
               AND t.instance_id = j.instance_id AND t.domain = j.domain
               AND j.expires_at > clock_timestamp()
               AND (SELECT count(*) FROM jobs AS live WHERE live.instance_id = $4
                     AND live.completed_at IS NULL AND live.claim_expires_at > clock_timestamp()) < $5
             RETURNING j.test_id, j.domain, j.claim_generation, t.connection_name, t.connection_settings,
                       j.message_object, j.message_size, j.requires_8bit_mime, j.envelope_sender, j.recipients",
        )
        .bind(job)
        .bind(self.worker)
        .bind(claim_seconds())
        .bind(instance)
        .bind(self.instance_claim_limit)
        .fetch_one(&mut **tx)
        .await?;
        Ok(TestClaim {
            job_id: job,
            test_id: row.try_get("test_id")?,
            instance_id: instance,
            domain: row.try_get("domain")?,
            generation: row.try_get("claim_generation")?,
            connection: row.try_get("connection_name")?,
            settings: row.try_get("connection_settings")?,
            message_object: row.try_get("message_object")?,
            message_size: row.try_get("message_size")?,
            requires_8bit_mime: row.try_get("requires_8bit_mime")?,
            envelope_sender: row.try_get("envelope_sender")?,
            recipients: row.try_get::<Json<_>, _>("recipients")?.0,
        })
    }

    /// Extends a live claim and returns false once its generation no longer has authority.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the renewal cannot be confirmed.
    pub async fn renew(&self, claim: &TestClaim) -> Result<bool, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        if self.lock_claim(&mut tx, claim).await?.is_none() {
            return Ok(false);
        }
        let renewed = sqlx::query(
            "UPDATE jobs SET claim_expires_at = clock_timestamp() + make_interval(secs => $2)
             WHERE job_id = $1 AND claim_expires_at > clock_timestamp()",
        )
        .bind(claim.job_id)
        .bind(claim_seconds())
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        tx.commit().await?;
        Ok(renewed)
    }

    /// Finishes expired claims as interrupted and expires unclaimed Test Sends left in the queue.
    ///
    /// Preserves uncertainty when the expired claim left a possible-handoff record.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error if recovery cannot be confirmed.
    pub async fn recover(&self) -> Result<u64, JobRegistryError> {
        let recovered = sqlx::query(
            "WITH expired AS MATERIALIZED (
                 SELECT job_id, claimed_by IS NOT NULL AS interrupted,
                        possible_handoff IS NOT NULL AS uncertain
                 FROM jobs WHERE test_id IS NOT NULL AND completed_at IS NULL
                   AND (claim_expires_at <= clock_timestamp()
                     OR (claimed_by IS NULL AND expires_at <= clock_timestamp()))
                 ORDER BY due_at LIMIT $1 FOR UPDATE SKIP LOCKED
             ), finished AS (
                 UPDATE jobs AS j SET completed_at = clock_timestamp(), claim_generation = claim_generation + 1,
                     claim_expires_at = NULL, claimed_by = NULL, possible_handoff = NULL,
                     envelope_sender = NULL, recipients = '[]'
                 FROM expired AS e WHERE j.job_id = e.job_id
                 RETURNING j.test_id, e.interrupted, e.uncertain
             )
             UPDATE test_send_results AS t SET
               state = CASE WHEN f.interrupted THEN 'interrupted' ELSE 'failed' END::test_send_state,
               failed_stage = CASE WHEN NOT f.interrupted THEN 'queue' END,
               failure_reason = CASE WHEN f.interrupted THEN 'claim_lost' ELSE 'queue_expired' END,
               delivery_uncertain = f.uncertain, completed_at = clock_timestamp()
             FROM finished AS f WHERE t.test_id = f.test_id",
        )
        .bind(RECOVERY_BATCH)
        .execute(self.registry)
        .await?
        .rows_affected();
        Ok(recovered)
    }

    pub(super) async fn lock_claim(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        claim: &TestClaim,
    ) -> Result<Option<bool>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT possible_handoff IS NOT NULL FROM jobs
             WHERE job_id = $1 AND claim_generation = $2 AND claimed_by = $3
               AND completed_at IS NULL AND instance_id = $4 AND test_id = $5
             FOR UPDATE",
        )
        .bind(claim.job_id)
        .bind(claim.generation)
        .bind(self.worker)
        .bind(claim.instance_id)
        .bind(claim.test_id)
        .fetch_optional(&mut **tx)
        .await
    }
}

fn claim_seconds() -> f64 {
    std::time::Duration::from_secs(CLAIM_SECONDS).as_secs_f64()
}
