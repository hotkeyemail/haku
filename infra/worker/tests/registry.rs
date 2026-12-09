//! Exercises the sending migrations against PostgreSQL.

use std::env;

use anyhow::{Context, Result};
use sqlx::PgPool;
use uuid::Uuid;

const QUEUE_TEST_SEND: &str =
    "INSERT INTO test_send_results (test_id, domain, instance_id, connection_name,
                                    connection_kind, connection_settings)
     VALUES ($1, 'queue.test', $2, 'provider', 'external_smtp', '{}')
     RETURNING state::text";

#[tokio::test]
async fn queues_one_test_send_per_domain_before_worker_sets_the_fingerprint() -> Result<()> {
    let Ok(registry_url) = env::var("HAKU_TEST_REGISTRY_URL") else {
        return Ok(());
    };
    let registry = PgPool::connect(&registry_url).await?;
    let mut transaction = registry.begin().await?;
    let instance = Uuid::new_v4();
    sqlx::query("INSERT INTO instances (id) VALUES ($1)")
        .bind(instance)
        .execute(&mut *transaction)
        .await?;

    let state: String = sqlx::query_scalar(QUEUE_TEST_SEND)
        .bind(Uuid::new_v4())
        .bind(instance)
        .fetch_one(&mut *transaction)
        .await?;
    assert_eq!(state, "queued");

    let competing_send = sqlx::query_scalar::<_, String>(QUEUE_TEST_SEND)
        .bind(Uuid::new_v4())
        .bind(instance)
        .fetch_one(&mut *transaction)
        .await;
    let Err(error) = competing_send else {
        anyhow::bail!("a second Test Send was queued for the Domain");
    };
    assert_eq!(
        error
            .as_database_error()
            .context("expected a constraint violation")?
            .constraint(),
        Some("test_send_results_open_domain")
    );
    transaction.rollback().await?;
    Ok(())
}
