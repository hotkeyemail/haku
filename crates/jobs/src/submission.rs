//! Registry claims, handoff fences and checkpoints for Submission delivery Jobs.

use std::{fmt, num::NonZeroU32, time::SystemTime};

use haku_core::email_address::EmailAddress;
use haku_delivery::relay::MAX_RECIPIENTS;
use sqlx::{PgPool, Postgres, Row, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    claims::{
        BUSY_INSTANCE_LIMIT, Eligibility, JobKind, candidate, claim_seconds, lock_renewal, now_sql,
        owns_domain, reserve, window_end_sql,
    },
    progress::RecipientProgress,
    retry::RetryPolicy,
    test_send::JobRegistryError,
};

mod checkpoint;
mod takeover;
mod updates;

use checkpoint::DeliveryState;
pub use checkpoint::{
    AttemptOutcome, Checkpointed, Completion, DomainCheckFailure, ExpiredJob, Retry,
};
pub use takeover::RecoveredJob;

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

/// A claimed Submission and the envelope and object reference needed to send it.
#[derive(Clone)]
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
    /// Whether Compute signed the exact bytes with Haku-managed DKIM.
    pub haku_dkim_signed: bool,
    /// Authenticated envelope sender.
    pub envelope_sender: String,
    /// Recipients without a final outcome, in envelope order.
    pub recipients: Vec<String>,
    /// Age of the Submission at claim time.
    pub queue_age_ms: i64,
    attempt_id: Uuid,
    state: DeliveryState,
    /// The envelope position of each entry in `recipients`.
    positions: Vec<usize>,
    relay_batch: bool,
}

impl DeliveryClaim {
    /// Names this claim's one delivery attempt, in the registry and in diagnostics.
    #[must_use]
    pub fn attempt_id(&self) -> Uuid {
        self.attempt_id
    }

    /// Selects the first due destination's Relay batch in envelope order.
    ///
    /// The batch keeps the original envelope positions for handoff and checkpointing.
    /// Returns `None` if there is no valid address to start the batch.
    #[must_use]
    pub fn relay_batch(&self) -> Option<(Self, String)> {
        let first = self.recipients.first()?.parse::<EmailAddress>().ok()?;
        let domain = first.domain();
        let mut batch = self.clone();
        (batch.positions, batch.recipients) = self
            .positions
            .iter()
            .copied()
            .zip(&self.recipients)
            .filter(|(_, address)| {
                address
                    .rsplit_once('@')
                    .is_some_and(|(_, destination)| destination.eq_ignore_ascii_case(domain))
            })
            .take(MAX_RECIPIENTS)
            .map(|(position, address)| (position, address.clone()))
            .unzip();
        batch.relay_batch = true;
        Some((batch, domain.to_owned()))
    }

    /// Where an outcome leaves each claimed recipient, in the order of `recipients`.
    #[must_use]
    pub fn assess(&self, outcome: &AttemptOutcome) -> Vec<RecipientProgress> {
        self.positions
            .iter()
            .enumerate()
            .map(|(index, &position)| {
                let previous = self.state.progress[position].as_ref();
                let observation = outcome.observation(index, self.positions.len());
                RecipientProgress::after(previous, observation)
            })
            .collect()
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

/// What the Registry confirmed at the handoff boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandoffRecord {
    /// The possible handoff was committed under a live claim and current Domain ownership.
    Recorded,
    /// No new record could be made for this claim and recipient subset.
    Denied,
    /// The sending Instance no longer owns the Domain.
    DomainOwnershipLost,
}

/// Submission queue operations bound to one Worker, its claim limit and its retry policy.
#[derive(Debug)]
pub struct DeliveryQueue<'a> {
    registry: &'a PgPool,
    worker: Uuid,
    instance_claim_limit: i64,
    policy: RetryPolicy,
    now: Option<i64>,
}

impl<'a> DeliveryQueue<'a> {
    /// Uses the same Instance capacity as Test Sends, and the database clock for scheduling.
    #[must_use]
    pub fn new(
        registry: &'a PgPool,
        worker: Uuid,
        instance_claim_limit: NonZeroU32,
        policy: RetryPolicy,
    ) -> Self {
        Self {
            registry,
            worker,
            instance_claim_limit: i64::from(instance_claim_limit.get()),
            policy,
            now: None,
        }
    }

    /// Schedules against the given time instead of the database clock. Claims still expire by
    /// the database clock.
    #[must_use]
    pub fn at(mut self, now: SystemTime) -> Self {
        let since_epoch = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        self.now = Some(i64::try_from(since_epoch.as_micros()).unwrap_or(i64::MAX));
        self
    }

    fn eligibility(&self) -> Eligibility {
        Eligibility {
            now: self.now,
            window: Some(self.policy.window.as_secs_f64()),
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
                self.eligibility(),
            )
            .await?
            else {
                break;
            };
            if reserve(&mut tx, job, instance, self.eligibility()).await?
                && let Some(claim) = self.allocate(&mut tx, job, instance).await?
            {
                tx.commit().await?;
                return Ok(Some(claim));
            }
            busy.push(instance);
        }
        Ok(None)
    }

    /// Claims the Job that [`reserve`] locked, unless the Instance is at its claim limit.
    async fn allocate(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        job_id: Uuid,
        instance_id: Uuid,
    ) -> Result<Option<DeliveryClaim>, sqlx::Error> {
        sqlx::query(concat!(
            "UPDATE jobs AS j SET claim_generation = claim_generation + 1, claimed_by = $2,
                 claim_expires_at = clock_timestamp() + make_interval(secs => $3)
             WHERE j.job_id = $1 AND ", window_end_sql!("$7"), " > ", now_sql!("$6"), "
               AND (SELECT count(*) FROM jobs AS live WHERE live.instance_id = $4
                     AND live.completed_at IS NULL AND live.claim_expires_at > clock_timestamp()) < $5
             RETURNING domain, claim_generation, message_object, message_size, requires_8bit_mime,
                       haku_dkim_signed, envelope_sender, recipients,
                       GREATEST(0, (extract(epoch FROM coalesce(
                           'epoch'::timestamptz + $6::bigint * interval '1 microsecond',
                           clock_timestamp()) - created_at) * 1000)::bigint) AS queue_age_ms,
                       gen_random_uuid() AS attempt_id,
                       (extract(epoch FROM ", now_sql!("$6"), ") * 1000000)::bigint AS claimed_at"
        ))
        .bind(job_id)
        .bind(self.worker)
        .bind(claim_seconds())
        .bind(instance_id)
        .bind(self.instance_claim_limit)
        .bind(self.now)
        .bind(self.policy.window.as_secs_f64())
        .try_map(|row: sqlx::postgres::PgRow| {
            let Json(mut state) = row.try_get::<Json<DeliveryState>, _>("recipients")?;
            state.progress.resize(state.addresses.len(), None);
            let positions = state.due(row.try_get("claimed_at")?);
            Ok(DeliveryClaim {
                job_id,
                instance_id,
                domain: row.try_get("domain")?,
                generation: row.try_get("claim_generation")?,
                message_object: row.try_get("message_object")?,
                message_size: row.try_get("message_size")?,
                requires_8bit_mime: row.try_get("requires_8bit_mime")?,
                haku_dkim_signed: row.try_get("haku_dkim_signed")?,
                envelope_sender: row.try_get("envelope_sender")?,
                recipients: positions
                    .iter()
                    .map(|&position| state.addresses[position].clone())
                    .collect(),
                queue_age_ms: row.try_get("queue_age_ms")?,
                attempt_id: row.try_get("attempt_id")?,
                state,
                positions,
                relay_batch: false,
            })
        })
        .fetch_optional(&mut **tx)
        .await
    }

    /// Extends a live claim, and returns false once it no longer holds the Job.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the renewal cannot be confirmed.
    pub async fn renew(&self, claim: &DeliveryClaim) -> Result<bool, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        lock_renewal(&mut tx, claim.instance_id).await?;
        if !self.lock_claim(&mut tx, claim).await? {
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

    /// Locks the Job's row while this claim holds it. Whether the claim is still live must be
    /// read in a later statement, after any wait for the lock.
    async fn lock_claim(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        claim: &DeliveryClaim,
    ) -> Result<bool, sqlx::Error> {
        Ok(sqlx::query(
            "SELECT job_id FROM jobs
             WHERE job_id = $1 AND claim_generation = $2 AND claimed_by = $3
               AND completed_at IS NULL FOR UPDATE",
        )
        .bind(claim.job_id)
        .bind(claim.generation)
        .bind(self.worker)
        .fetch_optional(&mut **tx)
        .await?
        .is_some())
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

    /// Records the accepted RCPT subset or entire Relay batch before Worker may release handoff.
    ///
    /// `accepted` indexes the claim's recipients. The record names envelope positions.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the possible handoff cannot be confirmed.
    pub async fn record_handoff(
        &self,
        claim: &DeliveryClaim,
        accepted: &[usize],
    ) -> Result<HandoffRecord, JobRegistryError> {
        if claim.relay_batch && !accepted.iter().copied().eq(0..claim.positions.len()) {
            return Ok(HandoffRecord::Denied);
        }
        let Some(positions) = accepted
            .iter()
            .map(|&index| claim.positions.get(index).copied())
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(HandoffRecord::Denied);
        };
        let mut tx = self.registry.begin().await?;
        if !self.lock_claim(&mut tx, claim).await? {
            return Ok(HandoffRecord::Denied);
        }
        if !owns_domain(&mut tx, &claim.domain, claim.instance_id).await? {
            let live: bool = sqlx::query_scalar(
                "SELECT claim_expires_at > clock_timestamp() AND possible_handoff IS NULL
                 FROM jobs WHERE job_id = $1",
            )
            .bind(claim.job_id)
            .fetch_one(&mut *tx)
            .await?;
            return Ok(if live {
                HandoffRecord::DomainOwnershipLost
            } else {
                HandoffRecord::Denied
            });
        }
        let recorded = sqlx::query(
            "UPDATE jobs SET possible_handoff = jsonb_build_object(
                 'attempt_id', $2::uuid, 'recipients', $3::jsonb, 'relay_batch', $4::bool)
             WHERE job_id = $1 AND claim_expires_at > clock_timestamp()
               AND possible_handoff IS NULL",
        )
        .bind(claim.job_id)
        .bind(claim.attempt_id)
        .bind(Json(positions))
        .bind(claim.relay_batch)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        tx.commit().await?;
        Ok(if recorded {
            HandoffRecord::Recorded
        } else {
            HandoffRecord::Denied
        })
    }
}
