//! Exercises recipient progress and the retry policy against PostgreSQL with an injected clock.

use std::time::{Duration, SystemTime};

use haku_contract::SubmissionStatusUpdate;
use haku_core::delivery::{Outcome, TerminalReason};
use haku_delivery::{DeliveryFailure, DeliveryReason, RecipientOutcome};
use haku_jobs::{
    progress::RecipientProgress,
    retry::RetryPolicy,
    submission::{AttemptOutcome, Checkpointed, DeliveryClaim, DeliveryQueue, HandoffRecord},
    test_send::DEFAULT_INSTANCE_CLAIM_LIMIT,
};
use haku_telemetry::redact::ReplyStage;
use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions, types::Json};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);
const DAY: Duration = Duration::from_hours(24);
/// Distance from a due time at which the injected clock proves which side of it a Job is on.
const SLACK: Duration = Duration::from_secs(1);

#[tokio::test]
async fn diagnostics_wait_for_acknowledgement_before_retention_removes_them() -> Result<()> {
    let Some(fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let start = fixture.submitted;
    let claim = fixture.claim(start).await?;
    fixture
        .queue(start)
        .checkpoint(
            &claim,
            &AttemptOutcome::Recipients(vec![RecipientOutcome::Permanent(refused(550))]),
        )
        .await?;
    let pending = fixture.queue(start).due_updates().await?;
    let later = start + 8 * DAY;
    assert_eq!(fixture.queue(later).prune_diagnostics(7 * DAY).await?, 0);
    fixture
        .queue(later)
        .acknowledge_update(pending.first().ok_or("missing update")?)
        .await?;
    assert_eq!(fixture.queue(later).prune_diagnostics(7 * DAY).await?, 1);
    let tombstone: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM completed_jobs WHERE job_id = $1)")
            .bind(fixture.job)
            .fetch_one(&fixture.registry)
            .await?;
    assert!(tombstone);
    assert_eq!(fixture.queue(later).prune_diagnostics(7 * DAY).await?, 0);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_status_update_is_pending_until_acknowledged_and_names_envelope_positions() -> Result<()>
{
    let Some(fixture) = Fixture::new(&["first@example.net", "second@example.net"]).await? else {
        return Ok(());
    };
    let start = fixture.submitted;
    assert_eq!(fixture.queue(start).due_updates().await?, []);
    let claim = fixture.claim(start).await?;
    assert_eq!(
        fixture.queue(start).record_handoff(&claim, &[0]).await?,
        HandoffRecord::Recorded
    );
    fixture
        .queue(start)
        .checkpoint(
            &claim,
            &AttemptOutcome::Recipients(vec![
                RecipientOutcome::Accepted,
                RecipientOutcome::Temporary(refused(451)),
            ]),
        )
        .await?;
    let first = fixture.queue(start).due_updates().await?;
    let [update] = first.as_slice() else {
        return Err(format!("expected one pending update: {first:?}").into());
    };
    assert_eq!(update.submission_id, fixture.job.into());
    assert_eq!(
        summary(update),
        [
            (0, Outcome::AcceptedByRemote),
            (1, Outcome::TemporaryFailed)
        ]
    );

    // The next change replaces the unacknowledged update with a newer version.
    let retry_at = start + 30 * MINUTE + SLACK;
    let retry = fixture.claim(retry_at).await?;
    fixture
        .queue(retry_at)
        .checkpoint(
            &retry,
            &AttemptOutcome::Recipients(vec![RecipientOutcome::Permanent(refused(550))]),
        )
        .await?;
    let second = fixture.queue(retry_at).due_updates().await?;
    let [newer] = second.as_slice() else {
        return Err(format!("expected one pending update: {second:?}").into());
    };
    assert!(newer.version > update.version);
    assert_eq!(
        summary(newer),
        [
            (0, Outcome::AcceptedByRemote),
            (1, Outcome::ConfirmedFailed)
        ]
    );
    // The completed Job has dropped the addresses while the update is still pending.
    fixture.assert_released().await?;
    let domains: Json<Vec<String>> = sqlx::query_scalar(
        "SELECT recipients -> 'destination_domains' FROM jobs WHERE job_id = $1",
    )
    .bind(fixture.job)
    .fetch_one(&fixture.registry)
    .await?;
    assert_eq!(domains.0, ["example.net", "example.net"]);

    // Acknowledging the older version leaves the newer one pending.
    fixture.queue(retry_at).acknowledge_update(update).await?;
    assert_eq!(fixture.queue(retry_at).due_updates().await?, second);
    fixture.queue(retry_at).acknowledge_update(newer).await?;
    assert_eq!(fixture.queue(retry_at).due_updates().await?, []);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_refused_status_update_waits_without_causing_another_delivery() -> Result<()> {
    let Some(fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let start = fixture.submitted;
    let claim = fixture.claim(start).await?;
    assert_eq!(
        fixture.queue(start).record_handoff(&claim, &[0]).await?,
        HandoffRecord::Recorded
    );
    let accepted = AttemptOutcome::Recipients(vec![RecipientOutcome::Accepted]);
    fixture.queue(start).checkpoint(&claim, &accepted).await?;
    let pending = fixture.queue(start).due_updates().await?;
    // A lost checkpoint reply is repeated, which must neither resend nor add a version.
    assert!(matches!(
        fixture.queue(start).checkpoint(&claim, &accepted).await?,
        Some(Checkpointed::Repeated)
    ));
    assert_eq!(fixture.queue(start).due_updates().await?, pending);

    let [update] = pending.as_slice() else {
        return Err(format!("expected one pending update: {pending:?}").into());
    };
    fixture.queue(start).defer_update(update).await?;
    assert_eq!(fixture.queue(start).due_updates().await?, []);
    assert!(fixture.queue(start + DAY).claim().await?.is_none());
    assert_eq!(fixture.queue(start + MINUTE).due_updates().await?, pending);
    fixture.cleanup().await
}

#[tokio::test]
async fn expiry_leaves_a_status_update_and_a_repeated_deferral_adds_none() -> Result<()> {
    let Some(fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let not_ready = AttemptOutcome::DeferredNotReady {
        reason: "not_verified",
    };
    let mut now = fixture.submitted;
    let claim = fixture.claim(now).await?;
    fixture.queue(now).checkpoint(&claim, &not_ready).await?;
    let first = fixture.queue(now).due_updates().await?;
    fixture
        .queue(now)
        .acknowledge_update(first.first().ok_or("no update for the deferral")?)
        .await?;
    now += 30 * MINUTE + SLACK;
    let claim = fixture.claim(now).await?;
    fixture.queue(now).checkpoint(&claim, &not_ready).await?;
    assert_eq!(fixture.queue(now).due_updates().await?, []);

    let after_window = fixture.submitted + 6 * DAY;
    assert_eq!(fixture.queue(after_window).expire().await?.len(), 1);
    let expired = fixture.queue(after_window).due_updates().await?;
    let update = expired.first().ok_or("no update for the expiry")?;
    assert_eq!(summary(update), [(0, Outcome::RetryExhausted)]);
    fixture.cleanup().await
}

fn summary(update: &SubmissionStatusUpdate) -> Vec<(u32, Outcome)> {
    update
        .recipients
        .iter()
        .map(|recipient| (recipient.position, recipient.delivery.outcome))
        .collect()
}

#[tokio::test]
async fn temporary_failures_retry_after_30_minutes_doubling_to_a_4_hour_cap() -> Result<()> {
    let Some(fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let mut now = fixture.submitted;
    for delay in [30 * MINUTE, HOUR, 2 * HOUR, 4 * HOUR, 4 * HOUR] {
        let claim = fixture.claim(now).await?;
        let saved = fixture
            .queue(now)
            .checkpoint(&claim, &connection_refused())
            .await?;
        let Some(Checkpointed::Scheduled(schedule)) = saved else {
            return Err(format!("the Job was not rescheduled: {saved:?}").into());
        };
        assert_eq!(schedule.retry_delay, delay);
        assert!(fixture.queue(now + delay - SLACK).claim().await?.is_none());
        now += delay + SLACK;
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn relay_batches_keep_their_own_retry_times_and_envelope_positions() -> Result<()> {
    let Some(fixture) =
        Fixture::new(&["first@one.test", "other@two.test", "third@one.test"]).await?
    else {
        return Ok(());
    };
    let now = fixture.submitted;
    let (first, domain) = fixture
        .claim(now)
        .await?
        .relay_batch()
        .ok_or("missing first batch")?;
    assert_eq!(domain, "one.test");
    assert_eq!(first.recipients, ["first@one.test", "third@one.test"]);
    fixture
        .queue(now)
        .checkpoint(&first, &AttemptOutcome::RelaySaturated)
        .await?;

    let (other, domain) = fixture
        .claim(now)
        .await?
        .relay_batch()
        .ok_or("missing second batch")?;
    assert_eq!(domain, "two.test");
    assert_eq!(other.recipients, ["other@two.test"]);
    assert_eq!(
        fixture.queue(now).record_handoff(&other, &[0]).await?,
        HandoffRecord::Recorded
    );
    fixture
        .queue(now)
        .checkpoint(
            &other,
            &AttemptOutcome::Recipients(vec![RecipientOutcome::Unconfirmed(lost_reply())]),
        )
        .await?;

    assert!(fixture.queue(now + MINUTE - SLACK).claim().await?.is_none());
    let retry_at = now + MINUTE + SLACK;
    let (retry, _) = fixture
        .claim(retry_at)
        .await?
        .relay_batch()
        .ok_or("missing saturation retry")?;
    assert_eq!(retry.recipients, first.recipients);
    assert_eq!(
        fixture
            .queue(retry_at)
            .record_handoff(&retry, &[0, 1])
            .await?,
        HandoffRecord::Recorded
    );
    fixture
        .queue(retry_at)
        .checkpoint(
            &retry,
            &AttemptOutcome::Recipients(vec![
                RecipientOutcome::Accepted,
                RecipientOutcome::Accepted,
            ]),
        )
        .await?;
    assert!(
        fixture
            .queue(now + 30 * MINUTE - SLACK)
            .claim()
            .await?
            .is_none()
    );
    let last = fixture.claim(now + 30 * MINUTE + SLACK).await?;
    assert_eq!(last.recipients, ["other@two.test"]);
    assert_eq!(
        fixture.outcomes().await?,
        [
            Outcome::AcceptedByRemote,
            Outcome::HandoffUnconfirmedRetrying,
            Outcome::AcceptedByRemote,
        ]
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn only_recipients_without_a_final_outcome_are_retried() -> Result<()> {
    let Some(fixture) = Fixture::new(&[
        "accepted@example.net",
        "rejected@example.net",
        "later@example.net",
        "lost@example.net",
    ])
    .await?
    else {
        return Ok(());
    };
    let start = fixture.submitted;
    let claim = fixture.claim(start).await?;
    assert_eq!(
        fixture.queue(start).record_handoff(&claim, &[0, 3]).await?,
        HandoffRecord::Recorded
    );
    fixture
        .queue(start)
        .checkpoint(
            &claim,
            &AttemptOutcome::Recipients(vec![
                RecipientOutcome::Accepted,
                RecipientOutcome::Permanent(refused(550)),
                RecipientOutcome::Temporary(refused(451)),
                RecipientOutcome::Unconfirmed(lost_reply()),
            ]),
        )
        .await?;

    let retry_at = start + 30 * MINUTE + SLACK;
    let retry = fixture.claim(retry_at).await?;
    assert_eq!(retry.recipients, ["later@example.net", "lost@example.net"]);
    assert_eq!(
        fixture.queue(retry_at).record_handoff(&retry, &[1]).await?,
        HandoffRecord::Recorded
    );
    // A takeover has to know which envelope recipients the record names, not their place in a batch.
    let recorded: Json<Vec<usize>> =
        sqlx::query_scalar("SELECT possible_handoff -> 'recipients' FROM jobs WHERE job_id = $1")
            .bind(fixture.job)
            .fetch_one(&fixture.registry)
            .await?;
    assert_eq!(recorded.0, [3]);

    let saved = fixture
        .queue(retry_at)
        .checkpoint(
            &retry,
            &AttemptOutcome::Recipients(vec![
                RecipientOutcome::Permanent(refused(550)),
                RecipientOutcome::Accepted,
            ]),
        )
        .await?;
    let Some(Checkpointed::Completed(completion)) = saved else {
        return Err(format!("the Job did not complete: {saved:?}").into());
    };
    assert_eq!(
        (
            completion.accepted_by_remote,
            completion.confirmed_failed,
            completion.retry_exhausted,
            completion.unconfirmed
        ),
        (2, 2, 0, 0)
    );
    assert_eq!(
        fixture.outcomes().await?,
        [
            Outcome::AcceptedByRemote,
            Outcome::ConfirmedFailed,
            Outcome::ConfirmedFailed,
            Outcome::AcceptedByRemote,
        ]
    );
    fixture.assert_released().await?;
    fixture.cleanup().await
}

#[tokio::test]
async fn a_possible_handoff_keeps_a_later_failure_unconfirmed() -> Result<()> {
    let Some(fixture) = Fixture::new(&["refused@example.net", "stalled@example.net"]).await? else {
        return Ok(());
    };
    let start = fixture.submitted;
    let claim = fixture.claim(start).await?;
    assert_eq!(
        fixture.queue(start).record_handoff(&claim, &[0, 1]).await?,
        HandoffRecord::Recorded
    );
    let lost = AttemptOutcome::Recipients(vec![
        RecipientOutcome::Unconfirmed(lost_reply()),
        RecipientOutcome::Unconfirmed(lost_reply()),
    ]);
    fixture.queue(start).checkpoint(&claim, &lost).await?;
    assert_eq!(
        fixture.outcomes().await?,
        [Outcome::HandoffUnconfirmedRetrying; 2]
    );

    let retry_at = start + 30 * MINUTE + SLACK;
    let retry = fixture.claim(retry_at).await?;
    fixture
        .queue(retry_at)
        .checkpoint(
            &retry,
            &AttemptOutcome::Recipients(vec![
                RecipientOutcome::Permanent(refused(550)),
                RecipientOutcome::Temporary(refused(451)),
            ]),
        )
        .await?;
    let progress = fixture.progress().await?;
    assert_eq!(
        (progress[0].outcome, progress[0].terminal_reason),
        (Outcome::Unconfirmed, Some(TerminalReason::PermanentFailure))
    );
    assert_eq!(
        (progress[1].outcome, progress[1].delivery_uncertain),
        (Outcome::HandoffUnconfirmedRetrying, true)
    );
    assert_eq!(progress[1].diagnostic.smtp_code, Some(451));

    let window_end = start + 5 * DAY + SLACK;
    assert!(fixture.queue(window_end).claim().await?.is_none());
    fixture.queue(window_end).expire().await?;
    let progress = fixture.progress().await?;
    assert_eq!(
        (
            progress[1].outcome,
            progress[1].delivery_uncertain,
            progress[1].terminal_reason
        ),
        (
            Outcome::Unconfirmed,
            true,
            Some(TerminalReason::RetryWindowExpired)
        )
    );
    fixture.assert_released().await?;
    fixture.cleanup().await
}

#[tokio::test]
async fn no_attempt_starts_after_the_window_and_the_rest_is_retry_exhausted() -> Result<()> {
    let Some(mut fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    fixture.policy = RetryPolicy {
        first_delay: 4 * MINUTE,
        max_delay: 8 * MINUTE,
        window: 10 * MINUTE,
        ..RetryPolicy::default()
    };
    let start = fixture.submitted;
    let claim = fixture.claim(start).await?;
    fixture
        .queue(start)
        .checkpoint(&claim, &connection_refused())
        .await?;
    let second_at = start + 4 * MINUTE + SLACK;
    let second = fixture.claim(second_at).await?;
    let saved = fixture
        .queue(second_at)
        .checkpoint(&second, &connection_refused())
        .await?;
    // The next wait would be 8 minutes, so it stops at the end of the window.
    let Some(Checkpointed::Scheduled(schedule)) = saved else {
        return Err(format!("the Job was not rescheduled: {saved:?}").into());
    };
    assert_eq!(schedule.retry_delay, 5 * MINUTE + Duration::from_secs(59));

    assert!(
        fixture
            .queue(start + 10 * MINUTE - SLACK)
            .expire()
            .await?
            .is_empty()
    );
    let after = start + 10 * MINUTE + SLACK;
    assert!(fixture.queue(after).claim().await?.is_none());
    let expired = fixture.queue(after).expire().await?;
    assert_eq!(expired.len(), 1);
    assert_eq!(
        (expired[0].job_id, expired[0].completion.retry_exhausted),
        (fixture.job, 1)
    );
    let progress = fixture.progress().await?;
    assert_eq!(
        (progress[0].outcome, progress[0].delivery_uncertain),
        (Outcome::RetryExhausted, false)
    );
    assert_eq!(
        progress[0].diagnostic.reason.as_deref(),
        Some("host_resolution_failed")
    );
    fixture.assert_released().await?;
    fixture.cleanup().await
}

#[tokio::test]
async fn an_attempt_that_outlasts_the_window_ends_the_job_at_its_checkpoint() -> Result<()> {
    let Some(fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let started = fixture.submitted + 5 * DAY - MINUTE;
    let claim = fixture.claim(started).await?;
    let finished = fixture.submitted + 5 * DAY + SLACK;
    let saved = fixture
        .queue(finished)
        .checkpoint(&claim, &connection_refused())
        .await?;
    assert!(
        matches!(saved, Some(Checkpointed::Completed(_))),
        "{saved:?}"
    );
    assert_eq!(fixture.outcomes().await?, [Outcome::RetryExhausted]);
    // A reply lost after the commit must not turn into a lost claim.
    let repeated = fixture
        .queue(finished)
        .checkpoint(&claim, &connection_refused())
        .await?;
    assert!(
        matches!(repeated, Some(Checkpointed::Repeated)),
        "{repeated:?}"
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_claim_follows_the_injected_clock_not_the_database_clock() -> Result<()> {
    let Some(mut fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    // The Job's own expiry is long past by the database clock, but not by the injected one.
    fixture.submitted = SystemTime::now() - 30 * DAY;
    fixture.queue_submission_again().await?;
    let claim = fixture.claim(fixture.submitted + HOUR).await?;
    assert_eq!(claim.recipients, ["one@example.net"]);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_shortened_window_expires_a_job_scheduled_beyond_its_end() -> Result<()> {
    let Some(mut fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let start = fixture.submitted;
    let claim = fixture.claim(start).await?;
    let saved = fixture
        .queue(start)
        .checkpoint(&claim, &connection_refused())
        .await?;
    assert!(
        matches!(saved, Some(Checkpointed::Scheduled(_))),
        "{saved:?}"
    );
    // An Administrator lowers the window under the Job, which is due 30 minutes after start.
    fixture.policy.window = 10 * MINUTE;
    assert!(fixture.queue(start + 9 * MINUTE).expire().await?.is_empty());
    let after = start + 11 * MINUTE;
    assert!(fixture.queue(after).claim().await?.is_none());
    let expired = fixture.queue(after).expire().await?;
    assert_eq!(expired.len(), 1);
    assert_eq!(fixture.outcomes().await?, [Outcome::RetryExhausted]);
    fixture.assert_released().await?;
    fixture.cleanup().await
}

#[tokio::test]
async fn a_job_under_a_live_claim_is_never_expired() -> Result<()> {
    let Some(mut fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let start = fixture.submitted;
    let _claim = fixture.claim(start).await?;
    fixture.policy.window = 10 * MINUTE;
    assert!(
        fixture
            .queue(start + 11 * MINUTE)
            .expire()
            .await?
            .is_empty()
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn deferrals_add_no_uncertainty_and_do_not_lengthen_the_backoff() -> Result<()> {
    let Some(fixture) = Fixture::new(&["one@example.net"]).await? else {
        return Ok(());
    };
    let mut now = fixture.submitted;
    for (outcome, delay, expected) in [
        (
            AttemptOutcome::DeferredNotReady {
                reason: "secret_mismatch",
            },
            30 * MINUTE,
            Outcome::DeferredNotReady,
        ),
        (
            AttemptOutcome::RelaySaturated,
            MINUTE,
            Outcome::RelaySaturated,
        ),
        (connection_refused(), 30 * MINUTE, Outcome::TemporaryFailed),
    ] {
        let claim = fixture.claim(now).await?;
        let saved = fixture.queue(now).checkpoint(&claim, &outcome).await?;
        let Some(Checkpointed::Scheduled(schedule)) = saved else {
            return Err(format!("the Job was not rescheduled: {saved:?}").into());
        };
        assert_eq!(schedule.retry_delay, delay);
        let progress = fixture.progress().await?;
        assert_eq!(
            (progress[0].outcome, progress[0].delivery_uncertain),
            (expected, false)
        );
        now += delay + SLACK;
    }
    fixture.cleanup().await
}

fn connection_refused() -> AttemptOutcome {
    AttemptOutcome::Failed {
        stage: ReplyStage::Connect,
        reason: "host_resolution_failed",
    }
}

fn refused(code: u16) -> DeliveryFailure {
    DeliveryFailure {
        stage: ReplyStage::Rcpt,
        reason: DeliveryReason::Rejected,
        smtp_code: Some(code),
        enhanced_status: None,
        smtp_reply_summary: None,
    }
}

fn lost_reply() -> DeliveryFailure {
    DeliveryFailure {
        stage: ReplyStage::FinalReply,
        reason: DeliveryReason::Io,
        smtp_code: None,
        enhanced_status: None,
        smtp_reply_summary: None,
    }
}

/// One queued Submission in a private queue, so a moved clock reaches no other test's Jobs.
struct Fixture {
    registry: PgPool,
    schema: String,
    job: Uuid,
    worker: Uuid,
    policy: RetryPolicy,
    submitted: SystemTime,
}

impl Fixture {
    async fn new(recipients: &[&str]) -> Result<Option<Self>> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(None);
        };
        let admin = PgPool::connect(&url).await?;
        let schema = format!("retry_{}", Uuid::new_v4().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await?;
        let options: PgConnectOptions = url.parse()?;
        let registry =
            PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
                .await?;
        for table in ["domains", "jobs", "completed_jobs"] {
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
        let fixture = Self {
            registry,
            schema,
            job: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            policy: RetryPolicy::default(),
            submitted: SystemTime::now(),
        };
        fixture.queue_submission(recipients).await?;
        Ok(Some(fixture))
    }

    /// Queues the Submission the way Compute's Outbox publisher does.
    /// Moves the queued Job's timestamps to `submitted`.
    async fn queue_submission_again(&self) -> Result<()> {
        let submitted = self.submitted.duration_since(SystemTime::UNIX_EPOCH)?;
        sqlx::query(
            "UPDATE jobs SET created_at = t.submitted, due_at = t.submitted, expires_at = t.submitted + interval '5 days'
             FROM (SELECT 'epoch'::timestamptz + $2::bigint * interval '1 microsecond') AS t (submitted)
             WHERE job_id = $1",
        )
        .bind(self.job)
        .bind(micros(submitted)?)
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    async fn queue_submission(&self, recipients: &[&str]) -> Result<()> {
        let instance = Uuid::new_v4();
        sqlx::query("INSERT INTO domains (name, instance_id) VALUES ('retry.example.test', $1)")
            .bind(instance)
            .execute(&self.registry)
            .await?;
        let submitted = self.submitted.duration_since(SystemTime::UNIX_EPOCH)?;
        sqlx::query(
            "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                               outbox_version, message_object, message_size, envelope_sender,
                               recipients, created_at, due_at, expires_at)
             SELECT $1, $2, 'retry.example.test', 'synthetic', $1::uuid::text, 1, 'object', 12,
                    'from@retry.example.test', jsonb_build_object('addresses', $3::jsonb),
                    t.submitted, t.submitted, t.submitted + interval '5 days'
             FROM (SELECT 'epoch'::timestamptz + $4::bigint * interval '1 microsecond') AS t (submitted)",
        )
        .bind(self.job)
        .bind(instance)
        .bind(Json(recipients))
        .bind(micros(submitted)?)
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    fn queue(&self, now: SystemTime) -> DeliveryQueue<'_> {
        DeliveryQueue::new(
            &self.registry,
            self.worker,
            DEFAULT_INSTANCE_CLAIM_LIMIT,
            self.policy,
        )
        .at(now)
    }

    async fn claim(&self, now: SystemTime) -> Result<DeliveryClaim> {
        Ok(self
            .queue(now)
            .claim()
            .await?
            .ok_or("the Submission is not due")?)
    }

    async fn progress(&self) -> Result<Vec<RecipientProgress>> {
        let progress: Json<Vec<RecipientProgress>> =
            sqlx::query_scalar("SELECT recipients -> 'progress' FROM jobs WHERE job_id = $1")
                .bind(self.job)
                .fetch_one(&self.registry)
                .await?;
        Ok(progress.0)
    }

    async fn outcomes(&self) -> Result<Vec<Outcome>> {
        Ok(self
            .progress()
            .await?
            .iter()
            .map(|recipient| recipient.outcome)
            .collect())
    }

    /// A finished Job keeps its diagnostics and tombstone, and drops the mail and its addresses.
    async fn assert_released(&self) -> Result<()> {
        let released: bool = sqlx::query_scalar(
            "SELECT j.completed_at IS NOT NULL AND j.message_object IS NULL
                    AND j.envelope_sender IS NULL AND j.possible_handoff IS NULL
                    AND j.claimed_by IS NULL AND NOT j.recipients ? 'addresses'
                    AND c.outbox_version = 1
             FROM jobs j JOIN completed_jobs c USING (job_id) WHERE j.job_id = $1",
        )
        .bind(self.job)
        .fetch_one(&self.registry)
        .await?;
        assert!(released);
        Ok(())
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

/// Microseconds since the Unix epoch, truncated as `DeliveryQueue::at` truncates its clock, so a
/// Job stored at `submitted` is due when claimed at `submitted`.
fn micros(since_epoch: Duration) -> Result<i64> {
    Ok(i64::try_from(since_epoch.as_micros())?)
}
