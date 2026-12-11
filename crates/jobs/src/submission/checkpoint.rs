//! Saves what a claim did to its recipients, and ends Jobs whose retry window closed.

use std::{collections::BTreeMap, time::Duration};

use haku_core::delivery::Outcome;
use haku_delivery::{DeliveryReason, RecipientOutcome};
use haku_telemetry::redact::ReplyStage;
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use super::{DeliveryClaim, DeliveryQueue, lock_publication};
use crate::{
    claims::{now_sql, window_end_sql},
    progress::{Diagnostic, Observation, RecipientProgress},
    retry::RetryPolicy,
    test_send::JobRegistryError,
};

/// Limit registry work per pass so expiry cannot monopolize the queue.
const EXPIRY_BATCH: i64 = 32;

/// The delivery state kept in a Job's `recipients` column. Compute publishes `addresses` alone.
#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct DeliveryState {
    /// Envelope recipients, dropped when the Job completes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) addresses: Vec<String>,
    /// Destination domains in envelope order, retained after addresses are removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) destination_domains: Vec<String>,
    /// Progress by envelope position, absent until a recipient's first attempt or deferral.
    #[serde(default)]
    pub(super) progress: Vec<Option<RecipientProgress>>,
    /// Attempts that left recipients to retry, which sets the backoff.
    #[serde(default)]
    pub(super) failed_attempts: u32,
    /// Recipients on a separate retry schedule after batching a Submission.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) retries: BTreeMap<usize, RecipientRetry>,
    /// Counts the changes to `progress`, so Compute can apply them in order.
    #[serde(default)]
    pub(super) status_version: u64,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct RecipientRetry {
    at: i64,
    failed_attempts: u32,
}

impl DeliveryState {
    /// Envelope positions that Haku has not stopped trying.
    pub(super) fn eligible(&self) -> Vec<usize> {
        self.progress
            .iter()
            .enumerate()
            .filter(|(_, progress)| {
                progress
                    .as_ref()
                    .is_none_or(|progress| !progress.outcome.is_terminal())
            })
            .map(|(position, _)| position)
            .collect()
    }

    pub(super) fn due(&self, now: i64) -> Vec<usize> {
        self.eligible()
            .into_iter()
            .filter(|position| {
                self.retries
                    .get(position)
                    .is_none_or(|retry| retry.at <= now)
            })
            .collect()
    }

    /// Schedules this batch independently so a saturation or retry cannot hold back other domains.
    pub(super) fn retry_batch(
        &mut self,
        positions: &[usize],
        outcome: &AttemptOutcome,
        policy: &RetryPolicy,
        now: i64,
    ) {
        for &position in positions {
            if self.progress[position]
                .as_ref()
                .is_some_and(|progress| progress.outcome.is_terminal())
            {
                let _previous = self.retries.remove(&position);
                continue;
            }
            let retry = self.retries.entry(position).or_insert(RecipientRetry {
                at: now,
                failed_attempts: self.failed_attempts,
            });
            retry.failed_attempts = retry
                .failed_attempts
                .saturating_add(u32::from(outcome.attempted()));
            retry.at = retry_time(now, outcome.retry_delay(policy, retry.failed_attempts));
        }
    }

    pub(super) fn next_batch_delay(&self, now: i64) -> Duration {
        let next = self
            .eligible()
            .iter()
            .map(|position| self.retries.get(position).map_or(now, |retry| retry.at))
            .min()
            .unwrap_or(now);
        Duration::from_micros(u64::try_from(next.saturating_sub(now)).unwrap_or(0))
    }

    pub(super) fn expire(&mut self) {
        for position in self.eligible() {
            let expired = RecipientProgress::expired(self.progress[position].as_ref());
            self.progress[position] = Some(expired);
        }
    }

    /// Gives changed progress a new version and returns the `pending_compute_updates` value
    /// that asks for it to be sent. A newer status carries all of an older one, so it replaces
    /// whatever was still pending.
    pub(super) fn pending_update(
        &mut self,
        previous: &[Option<RecipientProgress>],
    ) -> Option<Json<[PendingUpdate; 1]>> {
        if self.progress == previous {
            return None;
        }
        self.status_version = self.status_version.saturating_add(1);
        Some(Json([PendingUpdate {
            version: self.status_version,
            retry_at: 0,
        }]))
    }

    fn count(&self, outcome: Outcome) -> usize {
        self.progress
            .iter()
            .flatten()
            .filter(|progress| progress.outcome == outcome)
            .count()
    }
}

fn retry_time(now: i64, delay: Duration) -> i64 {
    now.saturating_add(i64::try_from(delay.as_micros()).unwrap_or(i64::MAX))
}

/// A status Compute has not acknowledged, in a Job's `pending_compute_updates`.
#[derive(Serialize)]
pub(super) struct PendingUpdate {
    version: u64,
    /// When to try again, in microseconds since the Unix epoch.
    retry_at: i64,
}

/// The result of one claim of a Submission.
#[derive(Debug)]
pub enum AttemptOutcome {
    /// The adapter's outcome for each claimed recipient, in claim order.
    Recipients(Vec<RecipientOutcome>),
    /// Worker could not run the exchange, which fails every claimed recipient for now.
    Failed {
        /// Stage where the failure occurred.
        stage: ReplyStage,
        /// Machine-readable diagnostic that contains no provider or envelope text.
        reason: &'static str,
    },
    /// The batch could not start because its connection was not ready.
    DeferredNotReady {
        /// Stable readiness reason for this deferral.
        reason: &'static str,
    },
    /// Worker could not confirm the sender Domain still belonged to the Instance.
    DomainCheckFailed {
        /// When ownership was checked.
        stage: ReplyStage,
        /// Why the check blocked delivery.
        failure: DomainCheckFailure,
        /// Any exchange results in claim order. Confirmed rejections still apply.
        outcomes: Vec<RecipientOutcome>,
    },
    /// The Relay was at capacity and guaranteed it started no attempt.
    RelaySaturated,
}

/// Why an ownership check stopped a batch or denied handoff.
#[derive(Clone, Copy, Debug)]
pub enum DomainCheckFailure {
    /// The Registry confirmed the Instance no longer owns the Domain.
    OwnershipLost,
    /// The Registry could not confirm whether the Instance still owns the Domain.
    RegistryUnavailable,
}

impl DomainCheckFailure {
    /// The machine-readable reason sent to Compute and written to diagnostics.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OwnershipLost => "domain_ownership_changed",
            Self::RegistryUnavailable => "registry_unavailable",
        }
    }
}

impl AttemptOutcome {
    /// Whether an adapter outcome puts at least one recipient past the handoff boundary.
    #[must_use]
    pub fn has_handoff_result(&self) -> bool {
        match self {
            Self::Recipients(outcomes) => outcomes.iter().any(|outcome| match outcome {
                RecipientOutcome::Accepted | RecipientOutcome::Unconfirmed(_) => true,
                RecipientOutcome::Temporary(failure) | RecipientOutcome::Permanent(failure) => {
                    failure.stage == ReplyStage::FinalReply
                        && failure.reason == DeliveryReason::Rejected
                }
            }),
            Self::Failed { .. }
            | Self::DeferredNotReady { .. }
            | Self::DomainCheckFailed { .. }
            | Self::RelaySaturated => false,
        }
    }

    pub(super) fn observation(&self, index: usize, claimed: usize) -> Observation {
        match self {
            // An adapter owes one outcome per recipient. Without that, none can be ruled out.
            Self::Recipients(outcomes) if outcomes.len() != claimed => Observation::LostReply(
                Diagnostic::at(ReplyStage::FinalReply, "invalid_delivery_result"),
            ),
            Self::Recipients(outcomes) => match outcomes[index].clone() {
                RecipientOutcome::Accepted => Observation::Accepted,
                RecipientOutcome::Temporary(failure) => {
                    Observation::TemporaryFailure(failure.into())
                }
                RecipientOutcome::Permanent(failure) => {
                    Observation::PermanentFailure(failure.into())
                }
                RecipientOutcome::Unconfirmed(failure) => Observation::LostReply(failure.into()),
            },
            Self::Failed { stage, reason } => {
                Observation::TemporaryFailure(Diagnostic::at(*stage, reason))
            }
            Self::DeferredNotReady { reason } => Observation::NotReady(Diagnostic {
                reason: Some((*reason).to_owned()),
                ..Diagnostic::default()
            }),
            Self::DomainCheckFailed {
                stage,
                failure,
                outcomes,
            } => {
                if outcomes.len() == claimed
                    && let RecipientOutcome::Permanent(rejection) = &outcomes[index]
                {
                    return Observation::PermanentFailure(rejection.clone().into());
                }
                let diagnostic = Diagnostic::at(*stage, failure.as_str());
                match failure {
                    DomainCheckFailure::OwnershipLost => Observation::PermanentFailure(diagnostic),
                    DomainCheckFailure::RegistryUnavailable => Observation::NotReady(diagnostic),
                }
            }
            Self::RelaySaturated => Observation::RelaySaturated,
        }
    }

    /// Whether the claim tried to deliver, which counts towards the backoff.
    fn attempted(&self) -> bool {
        match self {
            Self::Recipients(_) | Self::Failed { .. } => true,
            Self::DeferredNotReady { .. }
            | Self::DomainCheckFailed { .. }
            | Self::RelaySaturated => false,
        }
    }

    fn retry_delay(&self, policy: &RetryPolicy, failed_attempts: u32) -> Duration {
        match self {
            Self::Recipients(_) | Self::Failed { .. } => policy.delay_after(failed_attempts),
            Self::DeferredNotReady { .. } | Self::DomainCheckFailed { .. } => policy.first_delay,
            Self::RelaySaturated => policy.saturation_delay,
        }
    }
}

/// What saving an outcome did to the Job.
#[derive(Debug)]
pub enum Checkpointed {
    /// Recipients remain, and the Job is due again.
    Scheduled(Retry),
    /// Every recipient has a final outcome.
    Completed(Completion),
    /// An earlier call saved this attempt and its reply was lost.
    Repeated,
}

/// When a Job with remaining recipients is tried again.
#[derive(Debug)]
pub struct Retry {
    /// UTC time the Job is due.
    pub next_retry_at: String,
    /// Wait from the checkpoint to that time.
    pub retry_delay: Duration,
    /// UTC end of the retry window.
    pub expires_at: String,
    /// Age of the Submission at the checkpoint.
    pub queue_age_ms: i64,
    /// Recipients the next attempt carries.
    pub eligible_recipients: usize,
}

/// The final outcome counts of a completed Job.
#[derive(Debug)]
pub struct Completion {
    /// Recipients the remote server accepted.
    pub accepted_by_remote: usize,
    /// Recipients that failed for certain.
    pub confirmed_failed: usize,
    /// Recipients the retry window ran out for.
    pub retry_exhausted: usize,
    /// Recipients that may have the Message.
    pub unconfirmed: usize,
    /// Age of the Submission at completion.
    pub queue_age_ms: i64,
}

/// A Job the retry window closed while no Worker held it.
#[derive(Debug)]
pub struct ExpiredJob {
    /// Stable Job ID, also used as the Submission ID.
    pub job_id: Uuid,
    /// Instance that owns the Submission.
    pub instance_id: Uuid,
    /// The final outcome counts.
    pub completion: Completion,
}

/// How a Job releases its claim and whether it fences an interrupted generation.
pub(super) enum Release {
    Checkpoint(Uuid),
    Takeover,
    Expiry,
}

impl Release {
    fn attempt_id(&self) -> Option<Uuid> {
        match self {
            Self::Checkpoint(id) => Some(*id),
            Self::Takeover | Self::Expiry => None,
        }
    }

    fn generation_increment(&self) -> i64 {
        i64::from(matches!(self, Self::Takeover))
    }
}

impl DeliveryQueue<'_> {
    /// Saves recipient progress, then schedules the retry or completes the Job, and releases the
    /// claim. After expiry only a recorded handoff's result can be saved by the same generation.
    ///
    /// Returns `None` when the result cannot be saved under this claim or confirms a recipient
    /// that has no possible-handoff record.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the checkpoint cannot be confirmed.
    pub async fn checkpoint(
        &self,
        claim: &DeliveryClaim,
        outcome: &AttemptOutcome,
    ) -> Result<Option<Checkpointed>, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        // A publish snapshot that predates a tombstone must see the active Job.
        // Sharing the publication lock keeps this true even if diagnostics are pruned.
        lock_publication(&mut tx, claim.instance_id).await?;
        if !self.lock_claim(&mut tx, claim).await? {
            tx.rollback().await?;
            return Ok(self
                .checkpointed(claim)
                .await?
                .then_some(Checkpointed::Repeated));
        }
        let (handoff, live, now, window_end): (Option<Json<PossibleHandoff>>, bool, i64, i64) =
            sqlx::query_as(concat!(
                "SELECT possible_handoff, claim_expires_at > clock_timestamp(),
                        (extract(epoch FROM ",
                now_sql!("$2"),
                ") * 1000000)::bigint,
                        (extract(epoch FROM ",
                window_end_sql!("$3"),
                ") * 1000000)::bigint FROM jobs WHERE job_id = $1"
            ))
            .bind(claim.job_id)
            .bind(self.now)
            .bind(self.policy.window.as_secs_f64())
            .fetch_one(&mut *tx)
            .await?;
        let handoff = handoff
            .map(|Json(handoff)| handoff)
            .filter(|handoff| handoff.attempt_id == claim.attempt_id);
        let settled_handoff = handoff.is_some() && outcome.has_handoff_result();
        if !live && !settled_handoff {
            return Ok(None);
        }
        let recorded = handoff.map_or_else(Vec::new, |handoff| handoff.recipients);
        let mut state = claim.state.clone();
        for (&position, progress) in claim.positions.iter().zip(claim.assess(outcome)) {
            // No server can have accepted bytes that were never allowed out.
            if progress.outcome == Outcome::AcceptedByRemote && !recorded.contains(&position) {
                return Ok(None);
            }
            state.progress[position] = Some(progress);
        }
        let delay = if claim.relay_batch || !state.retries.is_empty() {
            state.retry_batch(&claim.positions, outcome, &self.policy, now);
            state.next_batch_delay(now)
        } else {
            if outcome.attempted() {
                state.failed_attempts = state.failed_attempts.saturating_add(1);
            }
            outcome.retry_delay(&self.policy, state.failed_attempts)
        };
        let remaining = Duration::from_micros(u64::try_from(window_end - now).unwrap_or(0));
        if remaining.is_zero() {
            state.expire();
        }
        let update = state.pending_update(&claim.state.progress);
        let saved = if state.eligible().is_empty() {
            let completion = self
                .complete(
                    &mut tx,
                    claim.job_id,
                    Release::Checkpoint(claim.attempt_id),
                    state,
                    update,
                )
                .await?;
            Checkpointed::Completed(completion)
        } else {
            // Due at the end of the window at the latest, where expiry closes the Job.
            let delay = delay.min(remaining);
            Checkpointed::Scheduled(
                self.schedule(
                    &mut tx,
                    (claim.job_id, Release::Checkpoint(claim.attempt_id)),
                    state,
                    update,
                    now,
                    delay,
                )
                .await?,
            )
        };
        tx.commit().await?;
        Ok(Some(saved))
    }

    /// Ends Jobs whose retry window closed while no Worker held them.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when expiry cannot be confirmed.
    pub async fn expire(&self) -> Result<Vec<ExpiredJob>, JobRegistryError> {
        // Regardless of due_at: an Administrator can shorten the window under a scheduled Job.
        let candidates: Vec<(Uuid, Uuid)> = sqlx::query_as(concat!(
            "SELECT job_id, instance_id FROM jobs
             WHERE submission_id IS NOT NULL AND format_version = 1
               AND completed_at IS NULL AND claimed_by IS NULL
               AND ",
            window_end_sql!("$2"),
            " <= ",
            now_sql!("$1"),
            "
             ORDER BY due_at LIMIT $3"
        ))
        .bind(self.now)
        .bind(self.policy.window.as_secs_f64())
        .bind(EXPIRY_BATCH)
        .fetch_all(self.registry)
        .await?;
        let mut expired = Vec::new();
        for (job_id, instance_id) in candidates {
            if let Some(completion) = self.expire_job(job_id, instance_id).await? {
                expired.push(ExpiredJob {
                    job_id,
                    instance_id,
                    completion,
                });
            }
        }
        Ok(expired)
    }

    async fn expire_job(
        &self,
        job_id: Uuid,
        instance_id: Uuid,
    ) -> Result<Option<Completion>, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        lock_publication(&mut tx, instance_id).await?;
        // Another Worker may have claimed or closed it since the batch was read.
        let state: Option<Json<DeliveryState>> = sqlx::query_scalar(concat!(
            "SELECT recipients FROM jobs
             WHERE job_id = $1 AND completed_at IS NULL AND claimed_by IS NULL
               AND ",
            window_end_sql!("$3"),
            " <= ",
            now_sql!("$2"),
            "
             FOR UPDATE SKIP LOCKED"
        ))
        .bind(job_id)
        .bind(self.now)
        .bind(self.policy.window.as_secs_f64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(Json(mut state)) = state else {
            return Ok(None);
        };
        state.progress.resize(state.addresses.len(), None);
        let previous = state.progress.clone();
        state.expire();
        let update = state.pending_update(&previous);
        let completion = self
            .complete(&mut tx, job_id, Release::Expiry, state, update)
            .await?;
        tx.commit().await?;
        Ok(Some(completion))
    }

    async fn checkpointed(&self, claim: &DeliveryClaim) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_id = $1 AND checkpointed_attempt_id = $2)",
        )
        .bind(claim.job_id)
        .bind(claim.attempt_id)
        .fetch_one(self.registry)
        .await
    }

    pub(super) async fn schedule(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        (job_id, release): (Uuid, Release),
        state: DeliveryState,
        update: Option<Json<[PendingUpdate; 1]>>,
        now: i64,
        delay: Duration,
    ) -> Result<Retry, sqlx::Error> {
        let eligible_recipients = state.eligible().len();
        let due = retry_time(now, delay);
        let (next_retry_at, expires_at, queue_age_ms): (String, String, i64) = sqlx::query_as(
            "UPDATE jobs SET checkpointed_attempt_id = coalesce($2, checkpointed_attempt_id),
                 possible_handoff = NULL,
                 claimed_by = NULL, claim_expires_at = NULL, recipients = $3,
                 pending_compute_updates = coalesce($7, pending_compute_updates),
                 claim_generation = claim_generation + $8,
                 due_at = 'epoch'::timestamptz + $4::bigint * interval '1 microsecond'
             WHERE job_id = $1
             RETURNING to_char(due_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                       to_char(LEAST(expires_at,
                           created_at + make_interval(secs => $5::double precision))
                           AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                       GREATEST(0, (extract(epoch FROM 'epoch'::timestamptz
                           + $6::bigint * interval '1 microsecond' - created_at) * 1000)::bigint)",
        )
        .bind(job_id)
        .bind(release.attempt_id())
        .bind(Json(state))
        .bind(due)
        .bind(self.policy.window.as_secs_f64())
        .bind(now)
        .bind(update)
        .bind(release.generation_increment())
        .fetch_one(&mut **tx)
        .await?;
        Ok(Retry {
            next_retry_at,
            retry_delay: delay,
            expires_at,
            queue_age_ms,
            eligible_recipients,
        })
    }

    /// Releases the Message Object and the addresses, and writes the Job ID tombstone.
    pub(super) async fn complete(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        job_id: Uuid,
        release: Release,
        mut state: DeliveryState,
        update: Option<Json<[PendingUpdate; 1]>>,
    ) -> Result<Completion, sqlx::Error> {
        state.destination_domains = state
            .addresses
            .iter()
            .map(|address| {
                address
                    .rsplit_once('@')
                    .map_or("", |(_, domain)| domain)
                    .to_owned()
            })
            .collect();
        state.addresses.clear();
        state.retries.clear();
        let accepted_by_remote = state.count(Outcome::AcceptedByRemote);
        let confirmed_failed = state.count(Outcome::ConfirmedFailed);
        let retry_exhausted = state.count(Outcome::RetryExhausted);
        let unconfirmed = state.count(Outcome::Unconfirmed);
        let queue_age_ms = sqlx::query_scalar(
            "WITH finished AS (
                 UPDATE jobs SET completed_at = coalesce(
                         'epoch'::timestamptz + $4::bigint * interval '1 microsecond',
                         clock_timestamp()),
                     checkpointed_attempt_id = coalesce($2, checkpointed_attempt_id),
                     possible_handoff = NULL, claimed_by = NULL, claim_expires_at = NULL,
                     message_object = NULL, message_size = NULL, envelope_sender = NULL,
                     recipients = $3, claim_generation = claim_generation + $6,
                     pending_compute_updates = coalesce($5, pending_compute_updates)
                 WHERE job_id = $1
                 RETURNING job_id, instance_id, outbox_version, created_at, completed_at
             ), tombstone AS (
                 INSERT INTO completed_jobs (job_id, instance_id, outbox_version)
                 SELECT job_id, instance_id, outbox_version FROM finished
             )
             SELECT GREATEST(0, (extract(epoch FROM completed_at - created_at) * 1000)::bigint)
             FROM finished",
        )
        .bind(job_id)
        .bind(release.attempt_id())
        .bind(Json(state))
        .bind(self.now)
        .bind(update)
        .bind(release.generation_increment())
        .fetch_one(&mut **tx)
        .await?;
        Ok(Completion {
            accepted_by_remote,
            confirmed_failed,
            retry_exhausted,
            unconfirmed,
            queue_age_ms,
        })
    }
}

/// The record a Job keeps while the Message may be leaving for the recipients it names.
#[derive(Deserialize)]
pub(super) struct PossibleHandoff {
    pub(super) attempt_id: Uuid,
    pub(super) recipients: Vec<usize>,
    #[serde(default)]
    pub(super) relay_batch: bool,
}
