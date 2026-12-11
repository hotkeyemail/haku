//! Runs one-shot Test Send Jobs through the candidate Sending Connection.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHasher};
use haku_contract::{RELEASE_TEST_SEND_PATH, TEST_SEND_DIRECTORY, TestSendId};
use haku_core::email_address::EmailAddress;
use haku_delivery::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch, RecipientOutcome, relay::Correlation,
};
use haku_jobs::{
    authority::ClaimAuthority,
    progress::stage_name,
    test_send::{
        CredentialFingerprint, JobRegistryError, RecoveredTest, TestClaim, TestOutcome, TestQueue,
    },
};
use haku_storage::MessageStorage;
use haku_telemetry::redact::ReplyStage;
use secrecy::{ExposeSecret, SecretString};
use sqlx::PgPool;
use tokio::{
    task::JoinSet,
    time::{Instant, MissedTickBehavior},
};
use tracing::Instrument as _;
use uuid::Uuid;

use crate::{
    claim::log_claim_lost,
    config::{Config, ConnectionSettings, SendingConfig},
    external_smtp::{self, SmtpSetupError},
    submission::{self, SubmissionDelivery},
    updates::ComputeUpdates,
};

/// Bound the number of open SMTP exchanges per Worker in addition to the per-Instance limit.
const CONCURRENT_ATTEMPTS: usize = 16;
/// Keep administrator-facing tests responsive without repeatedly querying the registry.
const QUEUE_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// A cleanup call is idempotent and can be retried by a later Worker poll.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(5);
/// RFC 9106 recommends a fresh 128-bit random salt per credential.
const CREDENTIAL_SALT_LENGTH: usize = 16;

pub(crate) struct Worker {
    registry: PgPool,
    id: Uuid,
    config: Config,
    storage: MessageStorage,
    pub(crate) submissions: SubmissionDelivery,
    client: reqwest::Client,
    release_url: reqwest::Url,
    updates: ComputeUpdates,
}

impl Worker {
    pub(crate) fn new(
        registry: PgPool,
        id: Uuid,
        config: Config,
        verifier: haku_jobs::activation::ActivationVerifier,
    ) -> Result<Arc<Self>> {
        let client = reqwest::Client::builder()
            .timeout(RELEASE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .context("cannot initialize the Worker client")?;
        let release_url = config.compute_url.join(RELEASE_TEST_SEND_PATH)?;
        let storage = MessageStorage::new(config.message_directory.join(TEST_SEND_DIRECTORY));
        let submissions = SubmissionDelivery::new(
            config.message_directory.clone(),
            verifier,
            config.relay.clone(),
        );
        let updates = ComputeUpdates::new(&config.compute_url, config.compute_secret.clone())?;
        Ok(Arc::new(Self {
            registry,
            id,
            config,
            storage,
            submissions,
            client,
            release_url,
            updates,
        }))
    }

    pub(crate) fn sending(&self) -> &SendingConfig {
        &self.config.sending
    }

    fn queue(&self) -> TestQueue<'_> {
        TestQueue::new(&self.registry, self.id, self.config.instance_claim_limit)
    }

    pub(crate) async fn run(self: &Arc<Self>, wake: &tokio::sync::Notify) {
        let mut tick = tokio::time::interval(QUEUE_POLL_INTERVAL);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut attempts = JoinSet::new();
        let mut releases = JoinSet::new();
        // Apart from delivery, so a slow or absent Compute holds up no Job.
        let mut updates = JoinSet::new();
        loop {
            tokio::select! {
                () = next_poll(&mut tick, wake) => {
                    self.poll(&mut attempts).await;
                    self.poll_submissions(&mut attempts).await;
                    if releases.is_empty() {
                        let worker = Arc::clone(self);
                        releases.spawn(async move { worker.release_objects().await });
                    }
                    if updates.is_empty() {
                        let worker = Arc::clone(self);
                        updates.spawn(async move {
                            worker.updates.send(&worker.delivery_queue()).await;
                        });
                    }
                }
                Some(finished) = attempts.join_next() => report_task(finished),
                Some(finished) = releases.join_next() => report_task(finished),
                Some(finished) = updates.join_next() => report_task(finished),
            }
        }
    }

    async fn poll(self: &Arc<Self>, attempts: &mut JoinSet<()>) {
        let queue = self.queue();
        match queue.recover().await {
            Ok(recovered) => recovered.iter().for_each(log_takeover),
            Err(error) => report_registry_error("sending.test_recovery_failed", &error),
        }
        while attempts.len() < CONCURRENT_ATTEMPTS {
            let claiming_at = Instant::now();
            let claim = match queue.claim().await {
                Ok(Some(claim)) => claim,
                Ok(None) => break,
                Err(error) => {
                    report_registry_error("sending.test_claim_failed", &error);
                    break;
                }
            };
            let worker = Arc::clone(self);
            attempts.spawn(async move { worker.attempt(claim, claiming_at).await });
        }
    }

    async fn poll_submissions(self: &Arc<Self>, attempts: &mut JoinSet<()>) {
        let queue = self.delivery_queue();
        submission::recover(&queue).await;
        submission::expire(&queue).await;
        if let Err(error) = queue
            .prune_diagnostics(self.config.diagnostic_retention)
            .await
        {
            report_registry_error("job.diagnostic_prune_failed", &error);
        }
        while attempts.len() < CONCURRENT_ATTEMPTS {
            let claiming_at = Instant::now();
            let claim = match queue.claim().await {
                Ok(Some(claim)) => claim,
                Ok(None) => break,
                Err(error) => {
                    report_registry_error("job.claim_failed", &error);
                    break;
                }
            };
            let worker = Arc::clone(self);
            attempts.spawn(async move {
                worker
                    .submissions
                    .attempt(
                        &worker.delivery_queue(),
                        &worker.config.sending,
                        claim,
                        claiming_at,
                    )
                    .await;
            });
        }
    }

    fn delivery_queue(&self) -> haku_jobs::submission::DeliveryQueue<'_> {
        haku_jobs::submission::DeliveryQueue::new(
            &self.registry,
            self.id,
            self.config.instance_claim_limit,
            self.config.retry,
        )
    }

    async fn attempt(&self, claim: TestClaim, claiming_at: Instant) {
        let span = tracing::info_span!(
            "test_send_delivery",
            job_id = %claim.job_id,
            test_id = %claim.test_id,
            instance_id = %claim.instance_id,
            claim_generation = claim.generation,
            attempt_id = %claim.test_id,
            destination_domain = claim.recipients.first().and_then(|address| address.parse::<EmailAddress>().ok()).map(|address| address.domain().to_owned()),
        );
        async {
            log_claimed(&claim);
            let queue = self.queue();
            let authority = ClaimAuthority::new(claiming_at);
            let outcome = authority
                .hold(
                    || renew(&queue, &claim),
                    self.deliver(&queue, &claim, &authority),
                )
                .await;
            let crossed_handoff = authority.crossed_handoff() && outcome.has_handoff_result();
            let lost = !authority.has_authority() || matches!(&outcome, TestOutcome::Interrupted);
            let stage = lost_stage(crossed_handoff, &outcome);
            if lost {
                log_claim_lost(stage, !crossed_handoff);
                if !crossed_handoff {
                    return;
                }
            }
            log_attempt(&outcome);
            let save = checkpoint(&queue, &claim, outcome, claiming_at);
            let saved = if crossed_handoff {
                save.await
            } else {
                authority.checkpoint_while_live(save).await == Some(true)
            };
            if !saved && !lost {
                log_claim_lost(stage, !crossed_handoff);
            }
        }
        .instrument(span)
        .await;
    }

    async fn deliver(
        &self,
        queue: &TestQueue<'_>,
        claim: &TestClaim,
        authority: &ClaimAuthority,
    ) -> TestOutcome {
        let Some(connection) = self.config.sending.connection(&claim.connection) else {
            return failed(ReplyStage::Connect, "missing_connection");
        };
        let Ok(settings) = serde_json::to_value(&connection.settings) else {
            return failed(ReplyStage::Connect, "invalid_connection_settings");
        };
        if claim.settings != settings {
            return failed(ReplyStage::Connect, "settings_mismatch");
        }
        let fingerprint = tokio::select! {
            biased;
            () = authority.cancellation().cancelled() => return TestOutcome::Interrupted,
            result = start_claim(queue, claim, authority, connection.password.clone(), settings) => match result {
                Ok(fingerprint) => fingerprint,
                Err(outcome) => return outcome,
            },
        };
        let Ok(envelope) = TestEnvelope::from_claim(claim) else {
            return failed(ReplyStage::Mail, "invalid_test_envelope");
        };
        let adapter: Box<dyn DeliveryAdapter> = match connection.settings {
            ConnectionSettings::ExternalSmtp { .. } => tokio::select! {
                biased;
                () = authority.cancellation().cancelled() => return TestOutcome::Interrupted,
                result = external_smtp::connect(connection) => match result {
                    Ok(adapter) => Box::new(adapter),
                    Err(SmtpSetupError(stage, reason)) => return failed(stage, reason),
                },
            },
            ConnectionSettings::HakuRelay => {
                let Some(relay) = &self.config.relay else {
                    return failed(ReplyStage::Connect, "relay_unconfigured");
                };
                Box::new(relay.attempt(
                    envelope.recipients[0].domain(),
                    Correlation {
                        submission_id: claim.test_id.to_string(),
                        job_id: claim.job_id.to_string(),
                        attempt_id: claim.test_id.to_string(),
                    },
                ))
            }
        };
        self.exchange(queue, claim, &*adapter, authority, fingerprint, &envelope)
            .await
    }

    async fn exchange(
        &self,
        queue: &TestQueue<'_>,
        claim: &TestClaim,
        adapter: &dyn DeliveryAdapter,
        authority: &ClaimAuthority,
        fingerprint: CredentialFingerprint,
        envelope: &TestEnvelope,
    ) -> TestOutcome {
        let Ok(key) = claim.message_object.parse() else {
            return failed(ReplyStage::Data, "invalid_message_object_key");
        };
        let Ok(message_length) = u64::try_from(claim.message_size) else {
            return failed(ReplyStage::Data, "invalid_message_size");
        };
        let path = self.storage.object_path(claim.instance_id.into(), &key);
        let Ok(mut message) = tokio::fs::File::open(path).await else {
            return failed(ReplyStage::Data, "message_object_unavailable");
        };
        let batch = DeliveryBatch {
            envelope_sender: Some(&envelope.sender),
            recipients: &envelope.recipients,
            message: &mut message,
            message_length,
            has_8bit_body: claim.requires_8bit_mime,
            handoff_permission: Box::new(|recipients| {
                Box::pin(async move {
                    authority
                        .authorize_handoff(record_handoff(queue, claim, &recipients))
                        .await
                })
            }),
            cancellation: authority.cancellation(),
        };
        match adapter.deliver(batch).await {
            BatchOutcome::Recipients(outcomes) => {
                if let Ok([outcome]) = <[RecipientOutcome; 1]>::try_from(outcomes) {
                    TestOutcome::from_delivery(outcome, fingerprint)
                } else {
                    failed(ReplyStage::FinalReply, "invalid_delivery_result")
                }
            }
            BatchOutcome::RelaySaturated => failed(ReplyStage::Connect, "relay_saturated"),
        }
    }

    async fn release_objects(&self) {
        let ids = match self.queue().objects_to_release().await {
            Ok(ids) => ids,
            Err(error) => {
                report_registry_error("sending.test_cleanup_query_failed", &error);
                return;
            }
        };
        for test_id in ids {
            let released = self
                .client
                .post(self.release_url.clone())
                .bearer_auth(self.config.compute_secret.expose_secret())
                .json(&TestSendId { test_id })
                .send()
                .await
                .is_ok_and(|response| response.status() == reqwest::StatusCode::NO_CONTENT);
            if !released {
                tracing::warn!(event = "sending.test_release_failed", %test_id, "could not release Test Send object");
            }
        }
    }
}

async fn next_poll(tick: &mut tokio::time::Interval, wake: &tokio::sync::Notify) {
    tokio::select! {
        _tick = tick.tick() => {}
        () = wake.notified() => {}
    }
}

/// Says false when the claim no longer held the Job, so nothing was saved.
async fn checkpoint(
    queue: &TestQueue<'_>,
    claim: &TestClaim,
    outcome: TestOutcome,
    claiming_at: Instant,
) -> bool {
    // A lost checkpoint reply can be retried with the same outcome, never by redelivering.
    for _ in 0..2 {
        match queue.checkpoint(claim, outcome.clone()).await {
            Ok(true) => {
                log_checkpointed(claim);
                tracing::info!(
                    event = "job.completed",
                    queue_age_ms = claim.queue_age_ms.saturating_add(
                        i64::try_from(claiming_at.elapsed().as_millis()).unwrap_or(i64::MAX)
                    ),
                    "completed Test Send"
                );
                break;
            }
            Ok(false) => return false,
            Err(error) => report_registry_error("sending.test_checkpoint_failed", &error),
        }
    }
    true
}

async fn renew(queue: &TestQueue<'_>, claim: &TestClaim) -> Result<bool, JobRegistryError> {
    queue
        .renew(claim)
        .await
        .inspect_err(|error| report_registry_error("job.renewal_failed", error))
}

async fn record_handoff(queue: &TestQueue<'_>, claim: &TestClaim, recipients: &[usize]) -> bool {
    match queue.record_handoff(claim, recipients).await {
        Ok(recorded) => recorded,
        Err(error) => {
            report_registry_error("job.handoff_record_failed", &error);
            false
        }
    }
}

/// Where the exchange stood when authority was lost.
fn lost_stage(crossed_handoff: bool, outcome: &TestOutcome) -> &'static str {
    if crossed_handoff {
        return stage_name(ReplyStage::FinalReply);
    }
    stage_name(match outcome {
        TestOutcome::DeliveryFailed { failure, .. } => failure.stage,
        TestOutcome::Failed { stage, .. } => *stage,
        TestOutcome::Passed(_) | TestOutcome::Interrupted => ReplyStage::Connect,
    })
}

fn log_attempt(outcome: &TestOutcome) {
    use haku_jobs::progress::Diagnostic;
    let (result, diagnostic, uncertain) = match outcome {
        TestOutcome::Passed(_) => ("accepted_by_remote", Diagnostic::default(), false),
        TestOutcome::DeliveryFailed { failure, uncertain } => (
            if *uncertain { "unconfirmed" } else { "failed" },
            Diagnostic::from(failure.clone()),
            *uncertain,
        ),
        TestOutcome::Failed { stage, reason } => (
            "failed",
            Diagnostic {
                stage: Some(stage_name(*stage).to_owned()),
                reason: Some((*reason).to_owned()),
                ..Diagnostic::default()
            },
            false,
        ),
        TestOutcome::Interrupted => return,
    };
    tracing::info!(
        event = "delivery.attempt",
        outcome = result,
        delivery_uncertain = uncertain,
        stage = diagnostic.stage.as_deref(),
        smtp_code = diagnostic.smtp_code,
        enhanced_status = diagnostic.enhanced_status.as_deref(),
        reason = diagnostic.reason.as_deref(),
        recipient_count = 1,
        "attempted Test Send delivery"
    );
}

fn log_takeover(test: &RecoveredTest) {
    tracing::warn!(
        event = "job.takeover_recovered", job_id = %test.job_id, test_id = %test.test_id,
        instance_id = %test.instance_id, claim_generation = test.claim_generation,
        added_uncertainty = test.delivery_uncertain, "ended an interrupted Test Send"
    );
    tracing::info!(event = "job.completed", job_id = %test.job_id, test_id = %test.test_id,
        instance_id = %test.instance_id, claim_generation = test.claim_generation,
        "completed interrupted Test Send");
}

fn log_claimed(claim: &TestClaim) {
    tracing::info!(
        event = "job.claimed", job_id = %claim.job_id, test_id = %claim.test_id,
        instance_id = %claim.instance_id, claim_generation = claim.generation,
        attempt_id = %claim.test_id, "claimed Test Send"
    );
}

fn log_checkpointed(claim: &TestClaim) {
    tracing::info!(
        event = "job.checkpointed", job_id = %claim.job_id, test_id = %claim.test_id,
        instance_id = %claim.instance_id, claim_generation = claim.generation,
        "checkpointed Test Send"
    );
}

struct TestEnvelope {
    sender: EmailAddress,
    recipients: [EmailAddress; 1],
}

impl TestEnvelope {
    fn from_claim(claim: &TestClaim) -> Result<Self> {
        let [recipient] = claim.recipients.as_slice() else {
            anyhow::bail!("a Test Send must have one recipient");
        };
        Ok(Self {
            sender: claim.envelope_sender.parse()?,
            recipients: [recipient.parse()?],
        })
    }
}

async fn start_claim(
    queue: &TestQueue<'_>,
    claim: &TestClaim,
    authority: &ClaimAuthority,
    password: Option<SecretString>,
    settings: serde_json::Value,
) -> Result<CredentialFingerprint, TestOutcome> {
    if !authority.has_authority() {
        return Err(TestOutcome::Interrupted);
    }
    let fingerprint = match password {
        Some(password) => fingerprint(password, settings)
            .await
            .map_err(|_error| failed(ReplyStage::Connect, "fingerprint_failed"))?,
        // The Relay transport credential is deployment-wide, outside the Sending Connection.
        None => CredentialFingerprint {
            digest: String::new(),
            salt: String::new(),
            settings,
        },
    };
    if !authority.has_authority() {
        return Err(TestOutcome::Interrupted);
    }
    let started = queue.start(claim, &fingerprint).await.map_err(|error| {
        report_registry_error("sending.test_start_failed", &error);
        failed(ReplyStage::Connect, "registry_unavailable")
    })?;
    match started.refusal() {
        Some(outcome) => Err(outcome),
        None => Ok(fingerprint),
    }
}

async fn fingerprint(
    password: SecretString,
    settings: serde_json::Value,
) -> Result<CredentialFingerprint> {
    let mut salt = [0; CREDENTIAL_SALT_LENGTH];
    getrandom::fill(&mut salt).context("cannot generate a Sending Connection salt")?;
    let digest = tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password_with_salt(password.expose_secret().as_bytes(), &salt)
            .map(|hash| hash.to_string())
    })
    .await
    .context("connection hashing task failed")?
    .map_err(|_details| anyhow::anyhow!("could not hash the Sending Connection secret"))?;
    Ok(CredentialFingerprint {
        digest,
        salt: Uuid::from_bytes(salt).simple().to_string(),
        settings,
    })
}

fn failed(stage: ReplyStage, reason: &'static str) -> TestOutcome {
    TestOutcome::Failed { stage, reason }
}

fn report_registry_error(event: &'static str, error: &JobRegistryError) {
    tracing::warn!(
        event,
        sqlstate = error.sqlstate().as_deref(),
        "Job registry operation failed"
    );
}

fn report_task(result: Result<(), tokio::task::JoinError>) {
    if let Err(_error) = result {
        tracing::error!(event = "job.task_failed", "Job task failed");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use haku_jobs::test_send::TestClaim;
    use uuid::Uuid;

    use super::{log_checkpointed, log_claimed};

    #[derive(Clone, Default)]
    struct LogBuffer(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Ok(mut buffer) = self.0.lock() {
                buffer.extend_from_slice(bytes);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn job_events_carry_the_correlation_fields() -> anyhow::Result<()> {
        let claim = TestClaim {
            job_id: Uuid::from_u128(1),
            test_id: Uuid::from_u128(2),
            instance_id: Uuid::from_u128(3),
            domain: "example.test".to_owned(),
            generation: 4,
            queue_age_ms: 0,
            connection: "provider".to_owned(),
            settings: serde_json::Value::Null,
            message_object: String::new(),
            message_size: 0,
            requires_8bit_mime: false,
            envelope_sender: String::new(),
            recipients: Vec::new(),
        };
        let buffer = LogBuffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .flatten_event(true)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            log_claimed(&claim);
            log_checkpointed(&claim);
        });

        let written = buffer.0.lock().expect("the log buffer").clone();
        let events = String::from_utf8(written)?
            .lines()
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(events.len(), 2);
        for (event, name) in events.iter().zip(["job.claimed", "job.checkpointed"]) {
            assert_eq!(event["event"], name);
            assert_eq!(event["job_id"], claim.job_id.to_string());
            assert_eq!(event["instance_id"], claim.instance_id.to_string());
            assert_eq!(event["claim_generation"], 4);
        }
        Ok(())
    }
}
