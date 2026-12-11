//! Runs the Worker's attempt against PostgreSQL with an earlier local deadline.

use std::time::Duration;

use anyhow::{Context, Result};
use haku_jobs::{
    activation::ActivationVerifier,
    retry::RetryPolicy,
    test_send::{CLAIM_SECONDS, DEFAULT_INSTANCE_CLAIM_LIMIT},
};
use sqlx::{AssertSqlSafe, postgres::PgConnectOptions};
use uuid::Uuid;

use super::{Checkpointed, DeliveryQueue, Instant, PgPool, SendingConfig, SubmissionDelivery};

#[tokio::test]
async fn local_expiry_before_handoff_leaves_the_job_to_recovery() -> Result<()> {
    let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
        return Ok(());
    };
    let admin = PgPool::connect(&url).await?;
    let schema = format!("worker_claims_{}", Uuid::new_v4().simple());
    sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await?;
    let result = tokio::spawn({
        let schema = schema.clone();
        async move { expire_attempt(&url, &schema).await }
    })
    .await;
    let cleanup = sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await;
    result??;
    cleanup?;
    Ok(())
}

async fn expire_attempt(url: &str, schema: &str) -> Result<()> {
    let options: PgConnectOptions = url.parse()?;
    let registry =
        PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
            .await?;
    sqlx::query("CREATE TABLE jobs (LIKE public.jobs INCLUDING ALL)")
        .execute(&registry)
        .await?;
    sqlx::query("CREATE TABLE domain_routes (domain text, instance_id uuid)")
        .execute(&registry)
        .await?;
    let (job, instance, worker) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                           message_object, message_size, envelope_sender, recipients, expires_at)
         VALUES ($1, $2, 'claims.example.test', 'synthetic', $1::uuid::text, 'object', 12,
                 'from@claims.example.test',
                 '{\"addresses\":[\"one@example.net\"],\"progress\":[null],\"failed_attempts\":2}',
                 clock_timestamp() + interval '1 day')",
    )
    .bind(job)
    .bind(instance)
    .execute(&registry)
    .await?;
    let queue = DeliveryQueue::new(
        &registry,
        worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
        RetryPolicy::default(),
    );
    let claim = queue.claim().await?.context("the Job is not due")?;
    let sending = SendingConfig::default();
    let directory = tempfile::tempdir()?;
    let verifier =
        ActivationVerifier::new(registry.clone(), worker, sending.loaded_connections(false));
    let delivery = SubmissionDelivery::new(directory.path().to_owned(), verifier, None);

    let mut blocker = registry.begin().await?;
    // Stall the ownership check and every renewal, as if their replies were delayed.
    sqlx::query("LOCK TABLE domain_routes IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::uuid::text, 147))")
        .bind(instance)
        .execute(&mut *blocker)
        .await?;
    // Simulate the last two seconds of the local claim (120 s less the 10 s margin).
    let claiming_at = Instant::now()
        .checked_sub(Duration::from_secs(CLAIM_SECONDS - 12))
        .context("the monotonic clock is too young to place the claim in the past")?;
    tokio::time::timeout(
        Duration::from_secs(8),
        delivery.attempt(&queue, &sending, claim, claiming_at),
    )
    .await
    .context("Worker did not stop the attempt at its local deadline")?;
    blocker.rollback().await?;

    assert_untouched_then_recovered(&registry, &queue, job).await
}

async fn assert_untouched_then_recovered(
    registry: &PgPool,
    queue: &DeliveryQueue<'_>,
    job: Uuid,
) -> Result<()> {
    let untouched: bool = sqlx::query_scalar(
        "SELECT claim_expires_at > clock_timestamp() AND checkpointed_attempt_id IS NULL
                AND possible_handoff IS NULL AND completed_at IS NULL AND due_at = created_at
                AND recipients->'failed_attempts' = '2'::jsonb AND recipients->'progress' = '[null]'
                AND pending_compute_updates = '[]'
         FROM jobs WHERE job_id = $1",
    )
    .bind(job)
    .fetch_one(registry)
    .await?;
    assert!(untouched, "the cancelled attempt wrote a checkpoint");
    sqlx::query("UPDATE jobs SET claim_expires_at = clock_timestamp() WHERE job_id = $1")
        .bind(job)
        .execute(registry)
        .await?;
    let recovered = queue.recover().await?;
    let [recovered] = recovered.as_slice() else {
        anyhow::bail!("expected one takeover, got {recovered:?}");
    };
    let Checkpointed::Scheduled(retry) = &recovered.saved else {
        anyhow::bail!("expected an immediate retry, got {recovered:?}");
    };
    assert_eq!(retry.retry_delay, Duration::ZERO);
    let failed_attempts: i32 = sqlx::query_scalar(
        "SELECT (recipients->>'failed_attempts')::int FROM jobs WHERE job_id = $1",
    )
    .bind(job)
    .fetch_one(registry)
    .await?;
    assert_eq!(failed_attempts, 2);
    assert_eq!(queue.due_updates().await?, []);
    assert_eq!(
        queue.claim().await?.context("the Job is not due")?.job_id,
        job
    );
    Ok(())
}

mod ownership;
