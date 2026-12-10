//! Exercises claim renewal, takeover and the per-Instance claim limit against PostgreSQL.

use std::{
    future::Future,
    time::{Duration, SystemTime},
};

use haku_core::delivery::{Outcome, TerminalReason};
use haku_delivery::{DeliveryFailure, DeliveryReason, RecipientOutcome};
use haku_jobs::{
    progress::RecipientProgress,
    retry::RetryPolicy,
    submission::{AttemptOutcome, Checkpointed, DeliveryClaim, DeliveryQueue, HandoffRecord},
    test_send::{
        CredentialFingerprint, DEFAULT_INSTANCE_CLAIM_LIMIT, JobRegistryError, TestClaim,
        TestOutcome, TestQueue,
    },
};
use haku_telemetry::redact::ReplyStage;
use sqlx::{
    AssertSqlSafe, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
    types::Json,
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const MINUTE: Duration = Duration::from_mins(1);
const SETTINGS: &str = r#"{"kind":"external_smtp"}"#;
/// Concurrent allocators, several times the claim limit.
const ALLOCATORS: usize = 16;

#[tokio::test]
async fn a_takeover_before_the_handoff_record_adds_no_uncertainty() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let job = fixture.submission(&["one@example.net"]).await?;
    let worker = Uuid::new_v4();
    let old = fixture.claim(worker).await?;
    let old_queue = fixture.queue(worker);
    fixture.expire_claim(job).await?;

    let now = SystemTime::now();
    let recovered = fixture.queue(Uuid::new_v4()).at(now).recover().await?;
    let [takeover] = recovered.as_slice() else {
        return Err(format!("the expired claim was not taken over: {recovered:?}").into());
    };
    assert_eq!(
        (takeover.job_id, takeover.claim_generation),
        (job, old.generation)
    );
    assert_eq!(takeover.unconfirmed_recipients, 0);
    assert_eq!(fixture.progress(job).await?, [None]);
    assert_eq!(fixture.queue(worker).due_updates().await?, []);

    // Recovery makes the Job immediately available, even to the same Worker.
    let retry = fixture.claim(worker).await?;
    assert_eq!(retry.generation, old.generation + 2);
    assert_eq!(retry.recipients, ["one@example.net"]);
    assert!(!old_queue.renew(&old).await?);
    assert_eq!(
        old_queue.record_handoff(&old, &[0]).await?,
        HandoffRecord::Denied
    );
    assert!(old_queue.checkpoint(&old, &failed()).await?.is_none());
    assert_eq!(fixture.progress(job).await?, [None]);
    assert_eq!(
        old_queue.record_handoff(&retry, &[0]).await?,
        HandoffRecord::Recorded
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_takeover_marks_only_the_recorded_recipients_unconfirmed_and_backs_off() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let job = fixture
        .submission(&[
            "delivered@example.net",
            "refused@example.net",
            "accepted@example.net",
        ])
        .await?;
    let worker = Uuid::new_v4();
    let start = SystemTime::now();
    let first_queue = fixture.queue(worker).at(start);
    let first = first_queue.claim().await?.ok_or("the Job is not due")?;
    assert_eq!(
        first_queue.record_handoff(&first, &[0]).await?,
        HandoffRecord::Recorded
    );
    let refused = RecipientOutcome::Temporary(DeliveryFailure {
        stage: ReplyStage::Rcpt,
        reason: DeliveryReason::Rejected,
        smtp_code: Some(451),
        enhanced_status: None,
        smtp_reply_summary: None,
    });
    first_queue
        .checkpoint(
            &first,
            &AttemptOutcome::Recipients(vec![RecipientOutcome::Accepted, refused.clone(), refused]),
        )
        .await?;
    let first_updates = first_queue.due_updates().await?;
    let [first_update] = first_updates.as_slice() else {
        return Err("the first checkpoint did not queue an update".into());
    };

    let now = start + 31 * MINUTE;
    let old_queue = fixture.queue(worker).at(now);
    let old = old_queue
        .claim()
        .await?
        .ok_or("the first retry is not due")?;
    assert_eq!(
        old.recipients,
        ["refused@example.net", "accepted@example.net"]
    );
    // The server refused the first at RCPT, so only the second could receive the Message.
    assert_eq!(
        old_queue.record_handoff(&old, &[1]).await?,
        HandoffRecord::Recorded
    );
    fixture.expire_claim(job).await?;

    let recovering = fixture.queue(Uuid::new_v4()).at(now);
    let recovered = recovering.recover().await?;
    let [takeover] = recovered.as_slice() else {
        return Err(format!("the expired claim was not taken over: {recovered:?}").into());
    };
    assert_eq!(takeover.unconfirmed_recipients, 1);
    assert_eq!(takeover.attempt_id, Some(old.attempt_id()));
    let Checkpointed::Scheduled(retry) = &takeover.saved else {
        return Err(format!("the Job was not rescheduled: {takeover:?}").into());
    };
    assert_eq!(retry.retry_delay, 60 * MINUTE);

    // A Compute acknowledgement may race recovery. It must leave the new status pending.
    recovering.acknowledge_update(first_update).await?;
    let updates = recovering.due_updates().await?;
    let [update] = updates.as_slice() else {
        return Err(format!("takeover did not queue a status update: {updates:?}").into());
    };
    assert_eq!(update.submission_id, job.into());
    assert!(update.version > first_update.version);
    assert_eq!(
        update
            .recipients
            .iter()
            .map(|recipient| (recipient.position, recipient.delivery.outcome))
            .collect::<Vec<_>>(),
        [
            (0, Outcome::AcceptedByRemote),
            (1, Outcome::TemporaryFailed),
            (2, Outcome::HandoffUnconfirmedRetrying)
        ]
    );

    // The old Worker's late reply cannot overwrite what the takeover recorded.
    assert!(old_queue.checkpoint(&old, &accepted(2)).await?.is_none());
    assert_eq!(recovering.due_updates().await?, updates);

    let early = fixture.queue(worker).at(now + 59 * MINUTE);
    assert!(early.claim().await?.is_none());
    let later = fixture.queue(worker).at(now + 61 * MINUTE);
    let claim = later.claim().await?.ok_or("the retry is not due")?;
    assert_eq!(
        claim.recipients,
        ["refused@example.net", "accepted@example.net"]
    );
    // The record was closed, so this attempt can write its own.
    assert_eq!(
        later.record_handoff(&claim, &[0, 1]).await?,
        HandoffRecord::Recorded
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_takeover_after_the_retry_window_ends_the_job_unconfirmed() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let job = fixture
        .submission(&["sent@example.net", "unsent@example.net"])
        .await?;
    let worker = Uuid::new_v4();
    let old = fixture.claim(worker).await?;
    assert_eq!(
        fixture.queue(worker).record_handoff(&old, &[0]).await?,
        HandoffRecord::Recorded
    );
    fixture.expire_claim(job).await?;

    let past_window = SystemTime::now() + RetryPolicy::default().window + MINUTE;
    let queue = fixture.queue(Uuid::new_v4()).at(past_window);
    // Expiry leaves a claimed Job to the takeover, which knows about the record.
    assert!(queue.expire().await?.is_empty());
    let recovered = queue.recover().await?;
    let Some(Checkpointed::Completed(completion)) =
        recovered.first().map(|takeover| &takeover.saved)
    else {
        return Err(format!("the Job did not complete: {recovered:?}").into());
    };
    assert_eq!((completion.unconfirmed, completion.retry_exhausted), (1, 1));
    let updates = queue.due_updates().await?;
    let [update] = updates.as_slice() else {
        return Err(format!("completion did not queue a status update: {updates:?}").into());
    };
    assert_eq!(update.submission_id, job.into());
    assert_eq!(update.recipients[0].delivery.outcome, Outcome::Unconfirmed);
    assert_eq!(
        update.recipients[1].delivery.outcome,
        Outcome::RetryExhausted
    );
    let progress = fixture.progress(job).await?;
    let sent = progress[0].as_ref().ok_or("no progress was saved")?;
    assert_eq!(
        (sent.outcome, sent.terminal_reason),
        (
            Outcome::Unconfirmed,
            Some(TerminalReason::RetryWindowExpired)
        )
    );
    let released: bool = sqlx::query_scalar(
        "SELECT message_object IS NULL AND possible_handoff IS NULL AND claimed_by IS NULL
                AND EXISTS (SELECT 1 FROM completed_jobs WHERE job_id = $1)
         FROM jobs WHERE job_id = $1",
    )
    .bind(job)
    .fetch_one(&fixture.registry)
    .await?;
    assert!(released);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_takeover_without_handoff_after_the_retry_window_exhausts_retries() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let job = fixture.submission(&["one@example.net"]).await?;
    let worker = Uuid::new_v4();
    let claim = fixture.claim(worker).await?;
    fixture.expire_claim(job).await?;

    let past_window = SystemTime::now() + RetryPolicy::default().window + MINUTE;
    let queue = fixture.queue(worker).at(past_window);
    assert!(queue.checkpoint(&claim, &failed()).await?.is_none());
    let recovered = queue.recover().await?;
    let Some(Checkpointed::Completed(completion)) = recovered.first().map(|job| &job.saved) else {
        return Err(format!("the Job did not complete: {recovered:?}").into());
    };
    assert_eq!((completion.unconfirmed, completion.retry_exhausted), (0, 1));
    let updates = queue.due_updates().await?;
    let [update] = updates.as_slice() else {
        return Err(format!("completion did not queue a status update: {updates:?}").into());
    };
    assert_eq!(update.submission_id, job.into());
    assert_eq!(
        update.recipients[0].delivery.outcome,
        Outcome::RetryExhausted
    );
    let generation: i64 = sqlx::query_scalar("SELECT claim_generation FROM jobs WHERE job_id = $1")
        .bind(job)
        .fetch_one(&fixture.registry)
        .await?;
    assert_eq!(generation, claim.generation + 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_live_claim_is_not_taken_over_and_a_renewal_keeps_it_live() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let job = fixture.submission(&["one@example.net"]).await?;
    let worker = Uuid::new_v4();
    let claim = fixture.claim(worker).await?;
    // Close to expiry, as after several lost renewals.
    fixture.expire_claim_in(job, Duration::from_secs(5)).await?;
    assert!(!fixture.queue(Uuid::new_v4()).renew(&claim).await?);
    assert!(fixture.queue(worker).renew(&claim).await?);
    let remaining: f64 = sqlx::query_scalar(
        "SELECT extract(epoch FROM claim_expires_at - clock_timestamp())::double precision
         FROM jobs WHERE job_id = $1",
    )
    .bind(job)
    .fetch_one(&fixture.registry)
    .await?;
    assert!(remaining > 100.0, "{remaining}");
    assert!(fixture.queue(Uuid::new_v4()).recover().await?.is_empty());

    // A final reply is still saved after expiry, while nobody has taken over.
    assert_eq!(
        fixture.queue(worker).record_handoff(&claim, &[0]).await?,
        HandoffRecord::Recorded
    );
    fixture.expire_claim(job).await?;
    assert!(!fixture.queue(worker).renew(&claim).await?);
    let cancelled =
        AttemptOutcome::Recipients(vec![RecipientOutcome::Temporary(DeliveryFailure {
            stage: ReplyStage::Data,
            reason: DeliveryReason::Cancelled,
            smtp_code: None,
            enhanced_status: None,
            smtp_reply_summary: None,
        })]);
    // The adapter can still cancel between permission and sending the terminator.
    assert!(
        fixture
            .queue(worker)
            .checkpoint(&claim, &cancelled)
            .await?
            .is_none()
    );
    assert!(matches!(
        fixture
            .queue(worker)
            .checkpoint(&claim, &accepted(1))
            .await?,
        Some(Checkpointed::Completed(_))
    ));
    assert!(fixture.queue(worker).recover().await?.is_empty());
    fixture.cleanup().await
}

#[tokio::test]
async fn expiry_during_a_row_lock_wait_rejects_submission_writes() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let worker = Uuid::new_v4();
    let queue = fixture.queue(worker);
    for expires in [false, true] {
        let job = fixture.submission(&["one@example.net"]).await?;
        let claim = fixture.claim(worker).await?;
        let renewed = fixture
            .behind_a_row_lock(job, expires, queue.renew(&claim))
            .await??;
        assert_eq!(renewed, !expires, "renewal");

        let job = fixture.submission(&["one@example.net"]).await?;
        let claim = fixture.claim(worker).await?;
        let recorded = fixture
            .behind_a_row_lock(job, expires, queue.record_handoff(&claim, &[0]))
            .await??;
        let expected = if expires {
            HandoffRecord::Denied
        } else {
            HandoffRecord::Recorded
        };
        assert_eq!(recorded, expected, "possible handoff");

        let job = fixture.submission(&["one@example.net"]).await?;
        let claim = fixture.claim(worker).await?;
        let saved = fixture
            .behind_a_row_lock(job, expires, queue.checkpoint(&claim, &failed()))
            .await??;
        assert_eq!(saved.is_some(), !expires, "pre-handoff checkpoint");
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn expiry_during_a_row_lock_wait_rejects_test_send_writes() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        Uuid::new_v4(),
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let fingerprint = CredentialFingerprint {
        digest: "digest".to_owned(),
        salt: "salt".to_owned(),
        settings: serde_json::from_str(SETTINGS)?,
    };
    for expires in [false, true] {
        let claim = fixture.claimed_test(&queue).await?;
        let renewed = fixture
            .behind_a_row_lock(claim.job_id, expires, queue.renew(&claim))
            .await??;
        assert_eq!(renewed, !expires, "renewal");

        let claim = fixture.claimed_test(&queue).await?;
        let started = fixture
            .behind_a_row_lock(claim.job_id, expires, queue.start(&claim, &fingerprint))
            .await??;
        assert_eq!(started.refusal().is_none(), !expires, "start");

        let claim = fixture.claimed_test(&queue).await?;
        assert!(queue.start(&claim, &fingerprint).await?.refusal().is_none());
        let recorded = fixture
            .behind_a_row_lock(claim.job_id, expires, queue.record_handoff(&claim, &[0]))
            .await??;
        assert_eq!(recorded, !expires, "possible handoff");

        let claim = fixture.claimed_test(&queue).await?;
        let outcome = TestOutcome::Failed {
            stage: ReplyStage::Connect,
            reason: "timeout",
        };
        let saved = fixture
            .behind_a_row_lock(claim.job_id, expires, queue.checkpoint(&claim, outcome))
            .await??;
        assert_eq!(saved, !expires, "pre-handoff checkpoint");
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn an_expired_claim_frees_capacity_before_recovery() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let worker = Uuid::new_v4();
    let delivery = fixture.queue(worker);
    let tests = TestQueue::new(&fixture.registry, worker, DEFAULT_INSTANCE_CLAIM_LIMIT);
    for _ in 0..DEFAULT_INSTANCE_CLAIM_LIMIT.get() {
        fixture.submission(&["one@example.net"]).await?;
        fixture.claim(worker).await?;
    }
    let test = fixture.test_send().await?;
    assert!(tests.claim().await?.is_none());
    let expired: Uuid = sqlx::query_scalar("SELECT job_id FROM jobs WHERE claimed_by = $1 LIMIT 1")
        .bind(worker)
        .fetch_one(&fixture.registry)
        .await?;
    fixture.expire_claim(expired).await?;
    assert_eq!(
        tests
            .claim()
            .await?
            .ok_or("the expired claim held capacity")?
            .job_id,
        test
    );
    let recovered = delivery.recover().await?;
    assert_eq!(recovered.first().map(|job| job.job_id), Some(expired));
    fixture.cleanup().await
}

#[tokio::test]
async fn a_renewal_holds_the_instance_lock_before_waiting_for_the_job() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let worker = Uuid::new_v4();
    let delivery = fixture.queue(worker);
    let tests = TestQueue::new(&fixture.registry, worker, DEFAULT_INSTANCE_CLAIM_LIMIT);
    let test = fixture.claimed_test(&tests).await?;
    fixture.submission(&["one@example.net"]).await?;
    let claim = fixture.claim(worker).await?;
    fixture.submission(&["two@example.net"]).await?;
    fixture
        .assert_allocator_excluded(test.job_id, tests.renew(&test), &delivery)
        .await?;
    fixture
        .assert_allocator_excluded(claim.job_id, delivery.renew(&claim), &delivery)
        .await?;
    assert!(delivery.claim().await?.is_some());
    fixture.cleanup().await
}

#[tokio::test]
async fn concurrent_allocation_never_exceeds_the_instance_claim_limit() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    // Submissions and Test Sends draw on the same limit.
    for _ in 0..12 {
        fixture.submission(&["one@example.net"]).await?;
        fixture.test_send().await?;
    }
    for round in 0..10 {
        let mut allocators = tokio::task::JoinSet::new();
        for allocator in 0..ALLOCATORS {
            let registry = fixture.registry.clone();
            allocators.spawn(async move {
                let worker = Uuid::new_v4();
                for _ in 0..4 {
                    if allocator % 2 == 0 {
                        DeliveryQueue::new(
                            &registry,
                            worker,
                            DEFAULT_INSTANCE_CLAIM_LIMIT,
                            RetryPolicy::default(),
                        )
                        .claim()
                        .await?;
                    } else {
                        TestQueue::new(&registry, worker, DEFAULT_INSTANCE_CLAIM_LIMIT)
                            .claim()
                            .await?;
                    }
                }
                Result::Ok(())
            });
        }
        while let Some(allocator) = allocators.join_next().await {
            allocator??;
        }
        let live: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE claim_expires_at > clock_timestamp()",
        )
        .fetch_one(&fixture.registry)
        .await?;
        assert_eq!(live, 4, "round {round}");
        sqlx::query("UPDATE jobs SET claimed_by = NULL, claim_expires_at = NULL")
            .execute(&fixture.registry)
            .await?;
    }
    fixture.cleanup().await
}

fn failed() -> AttemptOutcome {
    AttemptOutcome::Failed {
        stage: ReplyStage::Connect,
        reason: "timeout",
    }
}

fn accepted(recipients: usize) -> AttemptOutcome {
    AttemptOutcome::Recipients(vec![RecipientOutcome::Accepted; recipients])
}

/// A private queue in which every Job belongs to one Instance.
struct Fixture {
    registry: PgPool,
    schema: String,
    instance: Uuid,
}

impl Fixture {
    async fn new() -> Result<Option<Self>> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(None);
        };
        let admin = PgPool::connect(&url).await?;
        let schema = format!("recovery_{}", Uuid::new_v4().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await?;
        let options: PgConnectOptions = url.parse()?;
        let registry = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(
                options
                    .application_name(&schema)
                    .options([("search_path", format!("{schema},public"))]),
            )
            .await?;
        for table in ["domains", "jobs", "completed_jobs", "test_send_results"] {
            sqlx::query(AssertSqlSafe(format!(
                "CREATE TABLE {table} (LIKE public.{table} INCLUDING ALL)"
            )))
            .execute(&registry)
            .await?;
        }
        sqlx::query(
            "CREATE FUNCTION lock_sending_domain(domain_name text) RETURNS uuid LANGUAGE sql
             AS $$ SELECT instance_id FROM domains WHERE name = domain_name FOR SHARE $$",
        )
        .execute(&registry)
        .await?;
        Ok(Some(Self {
            registry,
            schema,
            instance: Uuid::new_v4(),
        }))
    }

    async fn domain(&self, name: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO domains (name, instance_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(name)
        .bind(self.instance)
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    async fn submission(&self, recipients: &[&str]) -> Result<Uuid> {
        self.domain("claims.example.test").await?;
        let job = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                               outbox_version, message_object, message_size, envelope_sender,
                               recipients, expires_at)
             VALUES ($1, $2, 'claims.example.test', 'synthetic', $1::uuid::text, 1, 'object', 12,
                     'from@claims.example.test', jsonb_build_object('addresses', $3::jsonb),
                     clock_timestamp() + interval '5 days')",
        )
        .bind(job)
        .bind(self.instance)
        .bind(Json(recipients))
        .execute(&self.registry)
        .await?;
        Ok(job)
    }

    async fn test_send(&self) -> Result<Uuid> {
        let test = Uuid::new_v4();
        let domain = format!("{}.example.test", test.simple());
        self.domain(&domain).await?;
        sqlx::query(
            "INSERT INTO test_send_results (test_id, domain, instance_id, connection_name,
                                            connection_kind, connection_settings)
             VALUES ($1, $2, $3, 'provider', 'external_smtp', $4::jsonb)",
        )
        .bind(test)
        .bind(&domain)
        .bind(self.instance)
        .bind(SETTINGS)
        .execute(&self.registry)
        .await?;
        sqlx::query(
            "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, test_id,
                               message_object, message_size, envelope_sender, recipients,
                               expires_at)
             VALUES ($1, $2, $3, 'synthetic', $1, 'object', 12, 'from@claims.example.test',
                     '[\"one@example.net\"]', clock_timestamp() + interval '15 minutes')",
        )
        .bind(test)
        .bind(self.instance)
        .bind(&domain)
        .execute(&self.registry)
        .await?;
        Ok(test)
    }

    /// Queues and claims a Test Send, with no other claim left to count against the limit.
    async fn claimed_test(&self, queue: &TestQueue<'_>) -> Result<TestClaim> {
        sqlx::query("DELETE FROM jobs")
            .execute(&self.registry)
            .await?;
        self.test_send().await?;
        Ok(queue.claim().await?.ok_or("the Test Send is not due")?)
    }

    fn queue(&self, worker: Uuid) -> DeliveryQueue<'_> {
        DeliveryQueue::new(
            &self.registry,
            worker,
            DEFAULT_INSTANCE_CLAIM_LIMIT,
            RetryPolicy::default(),
        )
    }

    async fn claim(&self, worker: Uuid) -> Result<DeliveryClaim> {
        Ok(self
            .queue(worker)
            .claim()
            .await?
            .ok_or("the Submission is not due")?)
    }

    async fn expire_claim(&self, job: Uuid) -> Result<()> {
        self.expire_claim_in(job, Duration::ZERO).await
    }

    async fn expire_claim_in(&self, job: Uuid, remaining: Duration) -> Result<()> {
        sqlx::query(
            "UPDATE jobs SET claim_expires_at = clock_timestamp() + make_interval(secs => $2)
             WHERE job_id = $1",
        )
        .bind(job)
        .bind(remaining.as_secs_f64())
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    async fn assert_allocator_excluded(
        &self,
        job: Uuid,
        renew: impl Future<Output = std::result::Result<bool, JobRegistryError>>,
        allocator: &DeliveryQueue<'_>,
    ) -> Result<()> {
        let mut holder = self.registry.begin().await?;
        sqlx::query("SELECT job_id FROM jobs WHERE job_id = $1 FOR UPDATE")
            .bind(job)
            .execute(&mut *holder)
            .await?;
        let allocate = async {
            self.wait_for_lock_while_live(job).await?;
            let allocated = allocator.claim().await?;
            holder.rollback().await?;
            Result::Ok(allocated)
        };
        let (renewed, allocated) = tokio::join!(renew, tokio::time::timeout(MINUTE, allocate));
        assert!(
            allocated??.is_none(),
            "allocated while renewal held the Instance lock"
        );
        assert!(renewed?);
        Ok(())
    }

    async fn wait_for_lock_while_live(&self, job: Uuid) -> Result<()> {
        loop {
            let waiting_while_live: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                                WHERE application_name = $1 AND wait_event_type = 'Lock')
                        AND claim_expires_at > clock_timestamp()
                 FROM jobs WHERE job_id = $2",
            )
            .bind(&self.schema)
            .bind(job)
            .fetch_one(&self.registry)
            .await?;
            if waiting_while_live {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Runs `write` while another transaction holds the Job's row, and releases the row only
    /// once the write is waiting for it, after the claim expired if `expires`.
    async fn behind_a_row_lock<T>(
        &self,
        job: Uuid,
        expires: bool,
        write: impl Future<Output = T>,
    ) -> Result<T> {
        let remaining = if expires { 2 } else { 60 };
        self.expire_claim_in(job, Duration::from_secs(remaining))
            .await?;
        let mut holder = self.registry.begin().await?;
        sqlx::query("SELECT job_id FROM jobs WHERE job_id = $1 FOR UPDATE")
            .bind(job)
            .execute(&mut *holder)
            .await?;
        let release = async {
            self.wait_for_lock_while_live(job).await?;
            if expires {
                tokio::time::sleep(Duration::from_secs(remaining)).await;
            }
            holder.rollback().await?;
            Result::Ok(())
        };
        let release = tokio::time::timeout(Duration::from_secs(20), release);
        let (written, released) = tokio::join!(write, release);
        released.map_err(|_elapsed| "the write never waited for the row")??;
        Ok(written)
    }

    async fn progress(&self, job: Uuid) -> Result<Vec<Option<RecipientProgress>>> {
        let progress: Option<Json<Vec<Option<RecipientProgress>>>> =
            sqlx::query_scalar("SELECT recipients -> 'progress' FROM jobs WHERE job_id = $1")
                .bind(job)
                .fetch_one(&self.registry)
                .await?;
        let recipients: i32 = sqlx::query_scalar(
            "SELECT coalesce(jsonb_array_length(recipients -> 'addresses'), 0)
             FROM jobs WHERE job_id = $1",
        )
        .bind(job)
        .fetch_one(&self.registry)
        .await?;
        let mut progress = progress.map_or_else(Vec::new, |Json(progress)| progress);
        progress.resize(progress.len().max(usize::try_from(recipients)?), None);
        Ok(progress)
    }

    async fn cleanup(self) -> Result<()> {
        sqlx::query(AssertSqlSafe(format!(
            "DROP SCHEMA {} CASCADE",
            self.schema
        )))
        .execute(&self.registry)
        .await?;
        Ok(())
    }
}
