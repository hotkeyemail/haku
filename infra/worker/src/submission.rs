//! Streams prepared Submissions through the active Sending Connection.

use std::{borrow::Cow, collections::BTreeMap, path::PathBuf, time::Duration};

use haku_core::{delivery::TerminalReason, email_address::EmailAddress};
use haku_delivery::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch,
    relay::{Correlation, RelayClient},
};
use haku_jobs::{
    activation::{ActivationRegistryError, ActivationVerifier, BatchActivation},
    authority::ClaimAuthority,
    progress::{RecipientProgress, stage_name},
    submission::{
        AttemptOutcome, Checkpointed, Completion, DeliveryClaim, DeliveryQueue, DomainCheckFailure,
        HandoffRecord, QUEUE_CHANNEL, RecoveredJob, Retry,
    },
    test_send::JobRegistryError,
};
use haku_storage::MessageStorage;
use haku_telemetry::redact::ReplyStage;
use sqlx::{PgPool, postgres::PgListener};
use tokio::{
    sync::{Mutex, Notify},
    time::Instant,
};
use tracing::Instrument as _;

use crate::{
    activation,
    claim::log_claim_lost,
    config::{ConnectionSettings, SendingConfig},
    external_smtp::{self, SmtpSetupError},
};

/// Pause before reconnecting after the queue listener's connection fails.
const LISTENER_RETRY: Duration = Duration::from_secs(2);

pub(crate) async fn listen(registry: &PgPool, wake: &Notify) {
    loop {
        if let Err(_error) = forward_notifications(registry, wake).await {
            tracing::warn!(
                event = "job.listener_disconnected",
                "queue listener disconnected"
            );
        }
        tokio::time::sleep(LISTENER_RETRY).await;
    }
}

async fn forward_notifications(registry: &PgPool, wake: &Notify) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(registry).await?;
    listener.listen(QUEUE_CHANNEL).await?;
    loop {
        let _notification = listener.recv().await?;
        wake.notify_one();
    }
}

pub(crate) struct SubmissionDelivery {
    storage: MessageStorage,
    verifier: Mutex<ActivationVerifier>,
    relay: Option<RelayClient>,
}

impl SubmissionDelivery {
    pub(crate) fn new(
        directory: PathBuf,
        verifier: ActivationVerifier,
        relay: Option<RelayClient>,
    ) -> Self {
        Self {
            storage: MessageStorage::new(directory),
            verifier: Mutex::new(verifier),
            relay,
        }
    }

    pub(crate) async fn refresh_activations(&self) -> Result<(), ActivationRegistryError> {
        activation::refresh(&mut *self.verifier.lock().await).await
    }

    pub(crate) async fn attempt(
        &self,
        queue: &DeliveryQueue<'_>,
        sending: &SendingConfig,
        claim: DeliveryClaim,
        claiming_at: Instant,
    ) {
        let span = tracing::info_span!(
            "submission_delivery",
            job_id = %claim.job_id,
            submission_id = %claim.job_id,
            instance_id = %claim.instance_id,
            claim_generation = claim.generation,
            attempt_id = %claim.attempt_id(),
            queue_age_ms = claim.queue_age_ms,
            destination_domain = tracing::field::Empty,
        );
        let authority = ClaimAuthority::new(claiming_at);
        async {
            tracing::info!(event = "job.claimed", "claimed Submission delivery Job");
            let (batch, outcome) = authority
                .hold(
                    || renew(queue, &claim),
                    self.deliver(queue, sending, &claim, &authority),
                )
                .await;
            let claim = batch.as_ref();
            let crossed_handoff = authority.crossed_handoff() && outcome.has_handoff_result();
            let lost = !authority.has_authority();
            if lost {
                log_claim_lost(
                    &lost_stage(crossed_handoff, claim, &outcome),
                    !crossed_handoff,
                );
                if !crossed_handoff {
                    return;
                }
            }
            log_attempt(claim, &outcome);
            let save = checkpoint(queue, claim, &outcome);
            let saved = if crossed_handoff {
                save.await
            } else {
                authority.checkpoint_while_live(save).await == Some(true)
            };
            if !saved && !lost {
                log_claim_lost(
                    &lost_stage(crossed_handoff, claim, &outcome),
                    !crossed_handoff,
                );
            }
        }
        .instrument(span)
        .await;
    }

    async fn deliver<'a>(
        &self,
        queue: &DeliveryQueue<'_>,
        sending: &SendingConfig,
        claim: &'a DeliveryClaim,
        authority: &ClaimAuthority,
    ) -> (Cow<'a, DeliveryClaim>, AttemptOutcome) {
        let whole_claim = |outcome| (Cow::Borrowed(claim), outcome);
        let connection = tokio::select! {
            biased;
            () = authority.cancellation().cancelled() => return whole_claim(failed(ReplyStage::Connect, "claim_lost")),
            result = self.batch_connection(queue, claim) => match result {
                Ok(connection) => connection,
                Err(outcome) => return whole_claim(outcome),
            },
        };
        let Some(connection) = sending.connection(&connection) else {
            return whole_claim(AttemptOutcome::DeferredNotReady {
                reason: "missing_connection",
            });
        };
        match connection.settings {
            ConnectionSettings::ExternalSmtp { .. } => {
                let adapter = tokio::select! {
                    biased;
                    () = authority.cancellation().cancelled() => return whole_claim(failed(ReplyStage::Connect, "claim_lost")),
                    result = external_smtp::connect(connection) => match result {
                        Ok(adapter) => adapter,
                        Err(SmtpSetupError(stage, reason)) => return whole_claim(failed(stage, reason)),
                    },
                };
                whole_claim(self.exchange(queue, claim, &adapter, authority).await)
            }
            ConnectionSettings::HakuRelay => {
                if !claim.haku_dkim_signed {
                    return whole_claim(AttemptOutcome::DeferredNotReady {
                        reason: "dkim_required_for_relay",
                    });
                }
                let Some(relay) = &self.relay else {
                    return whole_claim(AttemptOutcome::DeferredNotReady {
                        reason: "relay_unconfigured",
                    });
                };
                let Some((batch, destination)) = claim.relay_batch() else {
                    return whole_claim(failed(ReplyStage::Rcpt, "invalid_envelope_recipient"));
                };
                let adapter = relay.attempt(
                    &destination,
                    Correlation {
                        submission_id: claim.job_id.to_string(),
                        job_id: claim.job_id.to_string(),
                        attempt_id: claim.attempt_id().to_string(),
                    },
                );
                tracing::Span::current().record("destination_domain", destination.as_str());
                let outcome = self.exchange(queue, &batch, &adapter, authority).await;
                (Cow::Owned(batch), outcome)
            }
        }
    }

    async fn batch_connection(
        &self,
        queue: &DeliveryQueue<'_>,
        claim: &DeliveryClaim,
    ) -> Result<String, AttemptOutcome> {
        let failure = match queue.owns_domain(claim).await {
            Ok(true) => None,
            Ok(false) => Some(DomainCheckFailure::OwnershipLost),
            Err(_error) => Some(DomainCheckFailure::RegistryUnavailable),
        };
        if let Some(failure) = failure {
            return Err(AttemptOutcome::DomainCheckFailed {
                stage: ReplyStage::Connect,
                failure,
                outcomes: Vec::new(),
            });
        }
        let (decision, verdict) = self
            .verifier
            .lock()
            .await
            .for_batch(&claim.domain, claim.instance_id)
            .await
            .map_err(|_error| AttemptOutcome::DeferredNotReady {
                reason: "registry_unavailable",
            })?;
        if let Some(verdict) = verdict {
            activation::log_verdict(&verdict);
        }
        match decision {
            BatchActivation::Ready(connection) => Ok(connection),
            BatchActivation::NotReady(reason) => Err(AttemptOutcome::DeferredNotReady {
                reason: reason.as_str(),
            }),
        }
    }

    async fn exchange(
        &self,
        queue: &DeliveryQueue<'_>,
        claim: &DeliveryClaim,
        adapter: &dyn DeliveryAdapter,
        authority: &ClaimAuthority,
    ) -> AttemptOutcome {
        let Ok(sender) = claim.envelope_sender.parse() else {
            return failed(ReplyStage::Mail, "invalid_envelope_sender");
        };
        let Ok(recipients) = claim
            .recipients
            .iter()
            .map(|address| address.parse::<EmailAddress>())
            .collect::<Result<Vec<_>, _>>()
        else {
            return failed(ReplyStage::Rcpt, "invalid_envelope_recipient");
        };
        let (Ok(key), Ok(message_length)) = (
            claim.message_object.parse(),
            u64::try_from(claim.message_size),
        ) else {
            return failed(ReplyStage::Data, "invalid_message_object_reference");
        };
        let path = self.storage.object_path(claim.instance_id.into(), &key);
        let Ok(mut message) = tokio::fs::File::open(path).await else {
            return failed(ReplyStage::Data, "message_object_unavailable");
        };
        let mut domain_check_failure = None;
        let failure = &mut domain_check_failure;
        let batch = DeliveryBatch {
            envelope_sender: Some(&sender),
            recipients: &recipients,
            message: &mut message,
            message_length,
            has_8bit_body: claim.requires_8bit_mime,
            handoff_permission: Box::new(|indices| {
                Box::pin(async move {
                    authority
                        .authorize_handoff(async {
                            match record_handoff(queue, claim, &indices).await {
                                Ok(recorded) => recorded,
                                Err(reason) => {
                                    *failure = Some(reason);
                                    false
                                }
                            }
                        })
                        .await
                })
            }),
            cancellation: authority.cancellation(),
        };
        match adapter.deliver(batch).await {
            BatchOutcome::Recipients(outcomes) => match domain_check_failure {
                Some(failure) => AttemptOutcome::DomainCheckFailed {
                    stage: ReplyStage::Data,
                    failure,
                    outcomes,
                },
                None => AttemptOutcome::Recipients(outcomes),
            },
            BatchOutcome::RelaySaturated => AttemptOutcome::RelaySaturated,
        }
    }
}

async fn renew(queue: &DeliveryQueue<'_>, claim: &DeliveryClaim) -> Result<bool, JobRegistryError> {
    queue.renew(claim).await.inspect_err(|error| {
        tracing::warn!(
            event = "job.renewal_failed",
            sqlstate = error.sqlstate().as_deref(),
            "could not renew the claim"
        );
    })
}

/// Where the exchange stood when authority was lost.
fn lost_stage(crossed_handoff: bool, claim: &DeliveryClaim, outcome: &AttemptOutcome) -> String {
    if crossed_handoff {
        return stage_name(ReplyStage::FinalReply).to_owned();
    }
    let diagnostics: Vec<_> = claim
        .assess(outcome)
        .into_iter()
        .map(|progress| progress.diagnostic)
        .collect();
    // Recipients refused earlier keep their own stage, so prefer the one that was stopped.
    diagnostics
        .iter()
        .find(|diagnostic| {
            matches!(
                diagnostic.reason.as_deref(),
                Some(
                    "cancelled"
                        | "claim_lost"
                        | "handoff_denied"
                        | "domain_ownership_changed"
                        | "registry_unavailable"
                )
            )
        })
        .or_else(|| diagnostics.first())
        .and_then(|diagnostic| diagnostic.stage.clone())
        .unwrap_or_else(|| stage_name(ReplyStage::Connect).to_owned())
}

async fn record_handoff(
    queue: &DeliveryQueue<'_>,
    claim: &DeliveryClaim,
    indices: &[usize],
) -> Result<bool, DomainCheckFailure> {
    match queue.record_handoff(claim, indices).await {
        Ok(HandoffRecord::Recorded) => Ok(true),
        Ok(HandoffRecord::Denied) => Ok(false),
        Ok(HandoffRecord::DomainOwnershipLost) => Err(DomainCheckFailure::OwnershipLost),
        Err(error) => {
            tracing::warn!(
                event = "job.handoff_record_failed",
                sqlstate = error.sqlstate().as_deref(),
                "could not confirm possible handoff"
            );
            Err(DomainCheckFailure::RegistryUnavailable)
        }
    }
}

fn failed(stage: ReplyStage, reason: &'static str) -> AttemptOutcome {
    AttemptOutcome::Failed { stage, reason }
}

/// Takes back the Jobs whose claim expired, from this Worker or another.
pub(crate) async fn recover(queue: &DeliveryQueue<'_>) {
    let recovered = match queue.recover().await {
        Ok(recovered) => recovered,
        Err(error) => {
            tracing::warn!(
                event = "job.recovery_failed",
                sqlstate = error.sqlstate().as_deref(),
                "could not take over expired Submission claims"
            );
            return;
        }
    };
    for job in recovered {
        log_takeover(job);
    }
}

fn log_takeover(job: RecoveredJob) {
    let _span = tracing::info_span!(
        "submission_delivery",
        job_id = %job.job_id,
        submission_id = %job.job_id,
        instance_id = %job.instance_id,
        claim_generation = job.claim_generation,
        attempt_id = job.attempt_id.map(tracing::field::display),
    )
    .entered();
    tracing::warn!(
        event = "job.takeover_recovered",
        added_uncertainty = job.unconfirmed_recipients > 0,
        recipient_count = job.unconfirmed_recipients,
        "took over an expired claim"
    );
    match job.saved {
        Checkpointed::Scheduled(retry) => log_scheduled(None, None, &retry),
        Checkpointed::Completed(completion) => log_completed(&completion),
        Checkpointed::Repeated => log_repeated(),
    }
}

/// Ends the Jobs whose retry window closed while they waited.
pub(crate) async fn expire(queue: &DeliveryQueue<'_>) {
    let expired = match queue.expire().await {
        Ok(expired) => expired,
        Err(error) => {
            tracing::warn!(
                event = "job.expiry_failed",
                sqlstate = error.sqlstate().as_deref(),
                "could not end expired Submission deliveries"
            );
            return;
        }
    };
    for job in expired {
        let _span = tracing::info_span!(
            "submission_delivery",
            job_id = %job.job_id,
            submission_id = %job.job_id,
            instance_id = %job.instance_id,
        )
        .entered();
        log_completed(&job.completion);
    }
}

/// Reports an exchange as one event for each distinct result, however many recipients share it.
fn log_attempt(claim: &DeliveryClaim, outcome: &AttemptOutcome) {
    match outcome {
        AttemptOutcome::Recipients(_)
        | AttemptOutcome::Failed { .. }
        | AttemptOutcome::DomainCheckFailed {
            failure: DomainCheckFailure::OwnershipLost,
            ..
        } => {
            for (progress, recipient_count) in groups(claim.assess(outcome)) {
                log_group(&progress, recipient_count);
            }
        }
        // The checkpoint reports these as deferrals.
        AttemptOutcome::DeferredNotReady { .. }
        | AttemptOutcome::DomainCheckFailed {
            failure: DomainCheckFailure::RegistryUnavailable,
            ..
        }
        | AttemptOutcome::RelaySaturated => {}
    }
}

/// Counts recipients with the same result. Reply text varies by recipient, so it is left out.
fn groups(progress: Vec<RecipientProgress>) -> Vec<(RecipientProgress, usize)> {
    let mut groups = BTreeMap::new();
    for mut recipient in progress {
        recipient.diagnostic.smtp_reply_summary = None;
        let key = (
            recipient.outcome.as_str(),
            recipient.diagnostic.stage.clone(),
            recipient.diagnostic.smtp_code,
            recipient.diagnostic.enhanced_status.clone(),
            recipient.diagnostic.reason.clone(),
        );
        groups.entry(key).or_insert((recipient, 0)).1 += 1;
    }
    groups.into_values().collect()
}

fn log_group(progress: &RecipientProgress, recipient_count: usize) {
    tracing::info!(
        event = "delivery.attempt",
        outcome = progress.outcome.as_str(),
        delivery_uncertain = progress.delivery_uncertain,
        terminal_reason = progress.terminal_reason.map(TerminalReason::as_str),
        stage = progress.diagnostic.stage.as_deref(),
        smtp_code = progress.diagnostic.smtp_code,
        enhanced_status = progress.diagnostic.enhanced_status.as_deref(),
        reason = progress.diagnostic.reason.as_deref(),
        recipient_count,
        "attempted Submission delivery"
    );
}

/// Says false when the claim no longer held the Job, so nothing was saved.
async fn checkpoint(
    queue: &DeliveryQueue<'_>,
    claim: &DeliveryClaim,
    outcome: &AttemptOutcome,
) -> bool {
    // A response lost after the commit is checked using the same attempt ID.
    let mut result = queue.checkpoint(claim, outcome).await;
    if let Err(error) = &result {
        log_checkpoint_error(error);
        result = queue.checkpoint(claim, outcome).await;
    }
    match result {
        Ok(Some(Checkpointed::Scheduled(retry))) => log_deferred(outcome, &retry),
        Ok(Some(Checkpointed::Completed(completion))) => log_completed(&completion),
        Ok(Some(Checkpointed::Repeated)) => log_repeated(),
        Ok(None) => return false,
        Err(error) => log_checkpoint_error(&error),
    }
    true
}

fn log_checkpoint_error(error: &JobRegistryError) {
    tracing::warn!(
        event = "job.checkpoint_failed",
        sqlstate = error.sqlstate().as_deref(),
        "could not checkpoint Submission delivery"
    );
}

fn log_repeated() {
    tracing::info!(
        event = "job.checkpointed",
        "an earlier checkpoint had saved the Submission delivery"
    );
}

fn log_completed(completion: &Completion) {
    tracing::info!(
        event = "job.completed",
        accepted_by_remote = completion.accepted_by_remote,
        confirmed_failed = completion.confirmed_failed,
        retry_exhausted = completion.retry_exhausted,
        unconfirmed = completion.unconfirmed,
        queue_age_ms = completion.queue_age_ms,
        "completed Submission delivery"
    );
}

fn log_deferred(outcome: &AttemptOutcome, retry: &Retry) {
    // A deferral applies to the whole batch. Attempt results are reported by `delivery.attempt`.
    let (deferral, reason) = match outcome {
        AttemptOutcome::DeferredNotReady { reason } => (Some("deferred_not_ready"), Some(*reason)),
        AttemptOutcome::DomainCheckFailed { failure, .. } => {
            (Some("deferred_not_ready"), Some(failure.as_str()))
        }
        AttemptOutcome::RelaySaturated => (Some("relay_saturated"), None),
        AttemptOutcome::Recipients(_) | AttemptOutcome::Failed { .. } => (None, None),
    };
    log_scheduled(deferral, reason, retry);
}

fn log_scheduled(deferral: Option<&str>, reason: Option<&str>, retry: &Retry) {
    tracing::info!(
        event = "job.deferred",
        outcome = deferral,
        reason,
        next_retry_at = retry.next_retry_at,
        retry_delay_s = retry.retry_delay.as_secs(),
        expires_at = retry.expires_at,
        queue_age_ms = retry.queue_age_ms,
        recipient_count = retry.eligible_recipients,
        "deferred Submission delivery"
    );
}

#[cfg(test)]
mod tests;
