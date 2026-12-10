//! Registry locks and selection shared by Test Send and Submission Job claims.

use std::time::Duration;

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::test_send::CLAIM_SECONDS;

/// How many busy Instances one claim passes over before leaving the rest to the next poll.
pub(crate) const BUSY_INSTANCE_LIMIT: usize = 16;

/// Every Job allocator shares this per-Instance advisory lock namespace.
const INSTANCE_CLAIM_LOCK_NAMESPACE: i64 = 147;

pub(crate) enum JobKind {
    TestSend,
    Submission,
}

/// SQL for the current time: the injected time in microseconds (parameter `$p`) or the database
/// clock. Every query that decides eligibility builds it here so they cannot drift.
macro_rules! now_sql {
    ($p:literal) => {
        concat!(
            "coalesce('epoch'::timestamptz + ",
            $p,
            "::bigint * interval '1 microsecond', clock_timestamp())"
        )
    };
}

/// SQL for the end of a Job's retry window: the Job's own expiry or the Worker's window after
/// submission (parameter `$p`, in seconds), whichever is first.
macro_rules! window_end_sql {
    ($p:literal) => {
        concat!(
            "LEAST(expires_at, created_at + make_interval(secs => ",
            $p,
            "::double precision))"
        )
    };
}

pub(crate) use {now_sql, window_end_sql};

/// What decides whether a Job may start now. The default is the database clock and the Job's
/// own expiry. Claim expiry always follows the database clock.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Eligibility {
    /// An injected current time, in microseconds since the Unix epoch.
    pub(crate) now: Option<i64>,
    /// Seconds after submission when no further attempt may start.
    pub(crate) window: Option<f64>,
}

/// Picks a Job that looked eligible without locking it. This is only a hint: [`reserve`]
/// decides whether it can still be claimed.
pub(crate) async fn candidate(
    tx: &mut Transaction<'_, Postgres>,
    skipped: &[Uuid],
    instance_limit: i64,
    kind: JobKind,
    eligibility: Eligibility,
) -> Result<Option<(Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT j.job_id, j.instance_id FROM jobs AS j
         WHERE (CASE WHEN $3 THEN j.test_id IS NOT NULL
                     ELSE j.submission_id IS NOT NULL AND j.format_version = 1 END)
           AND j.completed_at IS NULL AND j.claimed_by IS NULL
           AND j.due_at <= ",
        now_sql!("$4"),
        "
           AND ",
        window_end_sql!("$5"),
        " > ",
        now_sql!("$4"),
        "
           AND j.instance_id <> ALL($2)
           AND (SELECT count(*) FROM jobs AS live WHERE live.instance_id = j.instance_id
                 AND live.completed_at IS NULL AND live.claim_expires_at > clock_timestamp()) < $1
         ORDER BY j.due_at, j.job_id LIMIT 1"
    ))
    .bind(instance_limit)
    .bind(skipped)
    .bind(matches!(kind, JobKind::TestSend))
    .bind(eligibility.now)
    .bind(eligibility.window)
    .fetch_optional(&mut **tx)
    .await
}

/// Locks a candidate for claiming. This check is authoritative: another transaction can hold,
/// defer, claim or complete the Job after [`candidate`] saw it, so every eligibility condition
/// of the row is checked again once both locks are held.
pub(crate) async fn reserve(
    tx: &mut Transaction<'_, Postgres>,
    job_id: Uuid,
    instance: Uuid,
    eligibility: Eligibility,
) -> Result<bool, sqlx::Error> {
    // All allocators for one Instance acquire this lock before the Job's row lock and
    // recount live claims with a fresh snapshot after locking.
    let locked: bool = sqlx::query_scalar(
        "SELECT pg_try_advisory_xact_lock(hashtextextended($1::uuid::text, $2))",
    )
    .bind(instance)
    .bind(INSTANCE_CLAIM_LOCK_NAMESPACE)
    .fetch_one(&mut **tx)
    .await?;
    if !locked {
        return Ok(false);
    }
    Ok(sqlx::query(concat!(
        "SELECT job_id FROM jobs WHERE job_id = $1 AND claimed_by IS NULL
           AND completed_at IS NULL
           AND due_at <= ",
        now_sql!("$2"),
        "
           AND ",
        window_end_sql!("$3"),
        " > ",
        now_sql!("$2"),
        "
         FOR UPDATE SKIP LOCKED"
    ))
    .bind(job_id)
    .bind(eligibility.now)
    .bind(eligibility.window)
    .fetch_optional(&mut **tx)
    .await?
    .is_some())
}

/// Shares the allocator's Instance lock before renewing under the Job row lock.
pub(crate) async fn lock_renewal(
    tx: &mut Transaction<'_, Postgres>,
    instance: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtextextended($1::uuid::text, $2))")
        .bind(instance)
        .bind(INSTANCE_CLAIM_LOCK_NAMESPACE)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(crate) fn claim_seconds() -> f64 {
    Duration::from_secs(CLAIM_SECONDS).as_secs_f64()
}

pub(crate) async fn owns_domain(
    tx: &mut Transaction<'_, Postgres>,
    domain: &str,
    instance: Uuid,
) -> Result<bool, sqlx::Error> {
    let owner: Option<Uuid> = sqlx::query_scalar("SELECT lock_sending_domain($1)")
        .bind(domain)
        .fetch_one(&mut **tx)
        .await?;
    Ok(owner == Some(instance))
}

#[cfg(test)]
mod tests {
    use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};
    use uuid::Uuid;

    use super::{Eligibility, JobKind, candidate, reserve};

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

    #[tokio::test]
    async fn reserve_refuses_a_candidate_that_stopped_being_eligible() -> Result<()> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(());
        };
        let admin = PgPool::connect(&url).await?;
        // A private queue keeps other tests' claims away from the Job.
        let schema = format!("claims_{}", Uuid::new_v4().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await?;
        let options: PgConnectOptions = url.parse()?;
        let registry =
            PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
                .await?;
        sqlx::query("CREATE TABLE jobs (LIKE public.jobs INCLUDING ALL)")
            .execute(&registry)
            .await?;

        // What another Worker or the clock can commit between selection and locking.
        for change in [
            "due_at = 'infinity', claimed_by = NULL, claim_expires_at = NULL",
            "due_at = clock_timestamp() + interval '30 minutes'",
            "expires_at = clock_timestamp()",
            "created_at = clock_timestamp() - interval '2 hours'",
        ] {
            let (job, instance) = (Uuid::new_v4(), Uuid::new_v4());
            sqlx::query(
                "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                                   message_object, message_size, envelope_sender, recipients,
                                   expires_at)
                 VALUES ($1, $2, 'jobs.example.test', 'synthetic', $1::uuid::text, 'object', 12,
                         'from@jobs.example.test', '{}', clock_timestamp() + interval '1 hour')",
            )
            .bind(job)
            .bind(instance)
            .execute(&registry)
            .await?;
            let eligibility = Eligibility {
                now: None,
                window: Some(3600.0),
            };
            let mut tx = registry.begin().await?;
            let picked = candidate(&mut tx, &[], 1, JobKind::Submission, eligibility).await?;
            assert_eq!(picked, Some((job, instance)), "{change}");
            sqlx::query(AssertSqlSafe(format!(
                "UPDATE jobs SET {change} WHERE job_id = $1"
            )))
            .bind(job)
            .execute(&registry)
            .await?;
            assert!(
                !reserve(&mut tx, job, instance, eligibility).await?,
                "{change}"
            );
            tx.rollback().await?;
            sqlx::query("DELETE FROM jobs").execute(&registry).await?;
        }

        registry.close().await;
        sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&admin)
            .await?;
        Ok(())
    }
}
