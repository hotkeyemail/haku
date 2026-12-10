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

pub(crate) async fn candidate(
    tx: &mut Transaction<'_, Postgres>,
    skipped: &[Uuid],
    instance_limit: i64,
    kind: JobKind,
) -> Result<Option<(Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT j.job_id, j.instance_id FROM jobs AS j
         WHERE (CASE WHEN $3 THEN j.test_id IS NOT NULL
                     ELSE j.submission_id IS NOT NULL AND j.format_version = 1 END)
           AND j.completed_at IS NULL AND j.claimed_by IS NULL
           AND j.due_at <= clock_timestamp() AND j.expires_at > clock_timestamp()
           AND j.instance_id <> ALL($2)
           AND (SELECT count(*) FROM jobs AS live WHERE live.instance_id = j.instance_id
                 AND live.completed_at IS NULL AND live.claim_expires_at > clock_timestamp()) < $1
         ORDER BY j.due_at, j.job_id LIMIT 1",
    )
    .bind(instance_limit)
    .bind(skipped)
    .bind(matches!(kind, JobKind::TestSend))
    .fetch_optional(&mut **tx)
    .await
}

pub(crate) async fn reserve(
    tx: &mut Transaction<'_, Postgres>,
    job_id: Uuid,
    instance: Uuid,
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
    Ok(sqlx::query(
        "SELECT job_id FROM jobs WHERE job_id = $1 AND claimed_by IS NULL
           AND completed_at IS NULL FOR UPDATE SKIP LOCKED",
    )
    .bind(job_id)
    .fetch_optional(&mut **tx)
    .await?
    .is_some())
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
