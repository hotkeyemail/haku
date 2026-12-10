//! Exercises Worker's startup verification of Sending Activations through the binary and PostgreSQL.

use std::{env, fs, process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use argon2::{Argon2, PasswordHasher};
use serde_json::json;
use sqlx::PgPool;
use tempfile::TempDir;
use tokio::process::{Child, Command};
use uuid::Uuid;

const WORKER_SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PASSWORD_FILE: &str = "password";
const FIRST_PASSWORD: &str = "first-smtp-password";
const ROTATED_PASSWORD: &str = "rotated-smtp-password";

fn worker(directory: &TempDir, registry: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_haku-worker"));
    command
        .kill_on_drop(true)
        .env("HAKU_REGISTRY_URL", registry)
        .env("HAKU_WORKER_SECRET", WORKER_SECRET)
        .env("HAKU_COMPUTE_URL", "http://127.0.0.1:8082")
        .env("HAKU_MESSAGE_DIRECTORY", directory.path())
        .env(
            "HAKU_SENDING_CONFIG",
            directory.path().join("connections.json"),
        );
    command
}

fn write_password(directory: &TempDir, password: &str) -> Result<()> {
    fs::write(
        directory.path().join(PASSWORD_FILE),
        format!("{password}\n"),
    )?;
    fs::write(
        directory.path().join("connections.json"),
        json!({
            "connections": {
                "provider": {
                    "kind": "external_smtp",
                    "host": "smtp.example.test",
                    "port": 587,
                    "tls": "starttls",
                    "username": "mailer",
                    "password_file": PASSWORD_FILE
                }
            },
            "assignments": {}
        })
        .to_string(),
    )?;
    Ok(())
}

/// Stores the activation the way a passing Test Send does, for the first password.
async fn insert_activation(registry: &PgPool, domain: &str, instance: Uuid) -> Result<()> {
    let salt = Uuid::new_v4();
    let digest = Argon2::default()
        .hash_password_with_salt(FIRST_PASSWORD.as_bytes(), salt.as_bytes())
        .map_err(|_hash_error| anyhow::anyhow!("cannot hash the fixture secret"))?
        .to_string();
    sqlx::query("INSERT INTO instances (id) VALUES ($1)")
        .bind(instance)
        .execute(registry)
        .await?;
    sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
        .bind(domain)
        .bind(instance)
        .execute(registry)
        .await?;
    sqlx::query(
        "INSERT INTO sending_activations (domain, instance_id, connection_name, connection_kind,
             connection_settings, credential_fingerprint, credential_salt, activation_generation)
         VALUES ($1, $2, 'provider', 'external_smtp', $3, $4, $5, 1)",
    )
    .bind(domain)
    .bind(instance)
    .bind(sqlx::types::Json(json!({
        "kind": "external_smtp", "host": "smtp.example.test", "port": 587,
        "tls": "starttls", "username": "mailer"
    })))
    .bind(digest)
    .bind(salt.simple().to_string())
    .execute(registry)
    .await?;
    Ok(())
}

/// Waits until the Domain's readiness reaches the expected reason, which only Worker's verdict can set.
async fn wait_for_readiness(
    registry: &PgPool,
    child: &mut Child,
    domain: &str,
    readiness: &str,
) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            ensure!(
                child.try_wait()?.is_none(),
                "Worker exited before verifying its activation"
            );
            let current: Option<String> =
                sqlx::query_scalar("SELECT readiness FROM sending_readiness WHERE domain = $1")
                    .bind(domain)
                    .fetch_optional(registry)
                    .await?;
            if current.as_deref() == Some(readiness) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("Worker did not verify the activation in time")?
}

async fn queue_submission(registry: &PgPool, domain: &str, instance: Uuid) -> Result<Uuid> {
    let job_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                           outbox_version, message_object, message_size, envelope_sender,
                           recipients, expires_at)
         VALUES ($1, $2, $3, 'synthetic', $1::uuid::text, 1, 'object', 12, 'from@example.test',
                 jsonb_build_object('addresses', jsonb_build_array('one@example.net')),
                 clock_timestamp() + interval '1 day')",
    )
    .bind(job_id)
    .bind(instance)
    .bind(domain)
    .execute(registry)
    .await?;
    Ok(job_id)
}

async fn wait_for_deferral(registry: &PgPool, job_id: Uuid) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (attempt, retained, delayed): (Option<serde_json::Value>, bool, bool) =
                sqlx::query_as(
                    "SELECT recipients -> 'last_attempt', message_object = 'object',
                            due_at > clock_timestamp() AND claimed_by IS NULL
                            AND possible_handoff IS NULL AND completed_at IS NULL
                     FROM jobs WHERE job_id = $1",
                )
                .bind(job_id)
                .fetch_one(registry)
                .await?;
            if let Some(attempt) = attempt {
                assert_eq!(attempt["outcome"], "deferred_not_ready");
                assert_eq!(attempt["reason"], "secret_mismatch");
                assert!(retained && delayed);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("Worker did not defer the Submission in time")?
}

/// Diagnostics for one attempt are tied together by the ID its checkpoint stores.
async fn assert_claim_names_the_attempt(registry: &PgPool, job_id: Uuid, log: &[u8]) -> Result<()> {
    let attempt: Uuid =
        sqlx::query_scalar("SELECT checkpointed_attempt_id FROM jobs WHERE job_id = $1")
            .bind(job_id)
            .fetch_one(registry)
            .await?;
    let claimed = std::str::from_utf8(log)?
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|event| {
            event["event"] == "job.claimed" && event["span"]["job_id"] == job_id.to_string()
        })
        .context("Worker did not log the claim")?;
    assert_eq!(claimed["span"]["attempt_id"], attempt.to_string());
    Ok(())
}

#[tokio::test]
async fn a_restart_with_a_changed_secret_defers_the_queued_submission() -> Result<()> {
    let (Ok(registry_url), Ok(worker_url)) = (
        env::var("HAKU_TEST_REGISTRY_URL"),
        env::var("HAKU_TEST_WORKER_REGISTRY_URL"),
    ) else {
        return Ok(());
    };
    let registry = PgPool::connect(&registry_url).await?;
    let domain = format!("activation-{}.example.test", Uuid::new_v4().simple());
    let instance = Uuid::new_v4();
    insert_activation(&registry, &domain, instance).await?;

    let directory = TempDir::new()?;
    write_password(&directory, FIRST_PASSWORD)?;
    let mut child = worker(&directory, &worker_url).spawn()?;
    wait_for_readiness(&registry, &mut child, &domain, "ready").await?;
    child.kill().await?;

    let job_id = queue_submission(&registry, &domain, instance).await?;

    // A restart loads the rotated secret, and the stored digest no longer matches it.
    write_password(&directory, ROTATED_PASSWORD)?;
    let mut child = worker(&directory, &worker_url)
        .env("HAKU_LOG_FORMAT", "json")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .spawn()?;
    wait_for_readiness(&registry, &mut child, &domain, "secret_mismatch").await?;
    wait_for_deferral(&registry, job_id).await?;
    child.start_kill()?;
    assert_claim_names_the_attempt(&registry, job_id, &child.wait_with_output().await?.stdout)
        .await?;

    sqlx::query("DELETE FROM jobs WHERE job_id = $1")
        .bind(job_id)
        .execute(&registry)
        .await?;

    sqlx::query("DELETE FROM domains WHERE name = $1")
        .bind(&domain)
        .execute(&registry)
        .await?;
    sqlx::query("DELETE FROM instances WHERE id = $1")
        .bind(instance)
        .execute(&registry)
        .await?;
    Ok(())
}
