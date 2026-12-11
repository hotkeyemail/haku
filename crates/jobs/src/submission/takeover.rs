//! Takes Jobs back from claims that expired, keeping what the interrupted attempt may have done.

use std::time::Duration;

use haku_telemetry::redact::ReplyStage;
use sqlx::types::Json;
use uuid::Uuid;

use super::{
    AttemptOutcome, Checkpointed, DeliveryQueue,
    checkpoint::{DeliveryState, PossibleHandoff, Release},
    lock_publication,
};
use crate::{
    claims::{now_sql, window_end_sql},
    progress::{Diagnostic, Observation, RecipientProgress},
    test_send::JobRegistryError,
};

/// Limit registry work per pass so recovery cannot monopolize the queue.
const RECOVERY_BATCH: i64 = 32;

/// An expired claim's recipients, possible-handoff record and generation, then the scheduling
/// time and the end of the retry window in microseconds since the Unix epoch.
type ExpiredClaim = (
    Json<DeliveryState>,
    Option<Json<PossibleHandoff>>,
    i64,
    i64,
    i64,
);

/// A Job taken back from an expired claim.
#[derive(Debug)]
pub struct RecoveredJob {
    /// Stable Job ID, also used as the Submission ID.
    pub job_id: Uuid,
    /// Instance that owns the Submission.
    pub instance_id: Uuid,
    /// Generation of the claim that was interrupted.
    pub claim_generation: i64,
    /// The interrupted attempt, known only if it recorded a possible handoff.
    pub attempt_id: Option<Uuid>,
    /// Recipients the unresolved record leaves possibly delivered.
    pub unconfirmed_recipients: usize,
    /// Whether the Job was scheduled again or had to be completed.
    pub saved: Checkpointed,
}

impl DeliveryQueue<'_> {
    /// Takes over Submissions whose claim expired, which fences the Worker that held them.
    ///
    /// An unresolved possible-handoff record leaves its recipients unconfirmed and backs off
    /// like a failed attempt. Without one the attempt cannot have delivered anything, so the
    /// Job is due at once.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when a takeover cannot be confirmed.
    pub async fn recover(&self) -> Result<Vec<RecoveredJob>, JobRegistryError> {
        // Claims expire by the database clock, whatever time schedules the retries.
        let candidates: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT job_id, instance_id FROM jobs
             WHERE submission_id IS NOT NULL AND format_version = 1
               AND completed_at IS NULL AND claim_expires_at <= clock_timestamp()
             ORDER BY claim_expires_at LIMIT $1",
        )
        .bind(RECOVERY_BATCH)
        .fetch_all(self.registry)
        .await?;
        let mut recovered = Vec::new();
        for (job_id, instance_id) in candidates {
            if let Some(job) = self.take_over(job_id, instance_id).await? {
                recovered.push(job);
            }
        }
        Ok(recovered)
    }

    async fn take_over(
        &self,
        job_id: Uuid,
        instance_id: Uuid,
    ) -> Result<Option<RecoveredJob>, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        lock_publication(&mut tx, instance_id).await?;
        // The holder may have renewed or checkpointed since the batch was read.
        let row: Option<ExpiredClaim> = sqlx::query_as(concat!(
            "SELECT recipients, possible_handoff, claim_generation,
                    (extract(epoch FROM ",
            now_sql!("$2"),
            ") * 1000000)::bigint,
                    (extract(epoch FROM ",
            window_end_sql!("$3"),
            ") * 1000000)::bigint
             FROM jobs
             WHERE job_id = $1 AND completed_at IS NULL AND claim_expires_at <= clock_timestamp()
             FOR UPDATE SKIP LOCKED"
        ))
        .bind(job_id)
        .bind(self.now)
        .bind(self.policy.window.as_secs_f64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((Json(mut state), possible_handoff, claim_generation, now, window_end)) = row
        else {
            return Ok(None);
        };
        state.progress.resize(state.addresses.len(), None);
        let previous = state.progress.clone();
        let handoff = possible_handoff.map(|Json(handoff)| handoff);
        let mut unconfirmed_recipients = 0;
        if let Some(handoff) = &handoff {
            let eligible = state.eligible();
            for &position in handoff.recipients.iter().filter(|at| eligible.contains(at)) {
                let lost = Diagnostic::at(ReplyStage::FinalReply, "claim_lost");
                state.progress[position] = Some(RecipientProgress::after(
                    state.progress[position].as_ref(),
                    Observation::LostReply(lost),
                ));
                unconfirmed_recipients += 1;
            }
        }
        let delay = match &handoff {
            Some(handoff) if handoff.relay_batch || !state.retries.is_empty() => {
                let positions: Vec<_> = state
                    .eligible()
                    .into_iter()
                    .filter(|position| handoff.recipients.contains(position))
                    .collect();
                let interrupted = AttemptOutcome::Failed {
                    stage: ReplyStage::FinalReply,
                    reason: "claim_lost",
                };
                state.retry_batch(&positions, &interrupted, &self.policy, now);
                state.next_batch_delay(now)
            }
            Some(_) => {
                state.failed_attempts = state.failed_attempts.saturating_add(1);
                self.policy.delay_after(state.failed_attempts)
            }
            None => Duration::ZERO,
        };
        let attempt_id = handoff.map(|handoff| handoff.attempt_id);
        let remaining = Duration::from_micros(u64::try_from(window_end - now).unwrap_or(0));
        if remaining.is_zero() {
            state.expire();
        }
        let update = state.pending_update(&previous);
        let saved = if state.eligible().is_empty() {
            Checkpointed::Completed(
                self.complete(&mut tx, job_id, Release::Takeover, state, update)
                    .await?,
            )
        } else {
            let delay = delay.min(remaining);
            Checkpointed::Scheduled(
                self.schedule(
                    &mut tx,
                    (job_id, Release::Takeover),
                    state,
                    update,
                    now,
                    delay,
                )
                .await?,
            )
        };
        tx.commit().await?;
        Ok(Some(RecoveredJob {
            job_id,
            instance_id,
            claim_generation,
            attempt_id,
            unconfirmed_recipients,
            saved,
        }))
    }
}
