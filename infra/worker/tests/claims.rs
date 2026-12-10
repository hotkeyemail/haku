//! Exercises claim loss and takeover through the Worker binary and PostgreSQL.

use std::{env, fs, process::Stdio, time::Duration};

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHasher};
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    net::TcpListener,
    process::{ChildStdout, Command},
};
use uuid::Uuid;

const WORKER_SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PASSWORD: &str = "smtp-password";
/// A SHA-256 digest in the shape of a Message Object key.
const OBJECT: &str = "0000000000000000000000000000000000000000000000000000000000000155";
const MESSAGE: &str = "Hello\r\n";

/// One Worker, so this stays a single test: a second would claim the first one's Jobs.
#[tokio::test]
async fn worker_takes_over_an_expired_claim_and_stops_a_delivery_it_lost() -> Result<()> {
    let (Ok(registry_url), Ok(worker_url)) = (
        env::var("HAKU_TEST_REGISTRY_URL"),
        env::var("HAKU_TEST_WORKER_REGISTRY_URL"),
    ) else {
        return Ok(());
    };
    let registry = PgPool::connect(&registry_url).await?;
    let instance = Uuid::new_v4();
    let result = tokio::spawn(exercise_worker(registry.clone(), worker_url, instance)).await;
    let cleanup = delete_instance(&registry, instance).await;
    result??;
    cleanup
}

async fn exercise_worker(registry: PgPool, worker_url: String, instance: Uuid) -> Result<()> {
    // Accepts the connection and then says nothing, so the delivery waits before any handoff.
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let port = server.local_addr()?.port();
    tokio::spawn(async move {
        let mut connections = Vec::new();
        while let Ok((connection, _)) = server.accept().await {
            connections.push(connection);
        }
    });

    let domain = format!("claims-{}.example.test", Uuid::new_v4().simple());
    insert_activation(&registry, &domain, instance, port).await?;
    let directory = TempDir::new()?;
    write_configuration(&directory, port)?;
    let objects = directory.path().join(instance.to_string());
    fs::create_dir(&objects)?;
    fs::write(objects.join(OBJECT), MESSAGE)?;

    let interrupted = queue_submission(&registry, &domain, instance).await?;
    interrupt_after_handoff_record(&registry, interrupted).await?;
    let stalled = queue_submission(&registry, &domain, instance).await?;

    let mut child = Command::new(env!("CARGO_BIN_EXE_haku-worker"))
        .kill_on_drop(true)
        .env("HAKU_REGISTRY_URL", worker_url)
        .env("HAKU_WORKER_SECRET", WORKER_SECRET)
        .env("HAKU_COMPUTE_URL", "http://127.0.0.1:8082")
        .env("HAKU_MESSAGE_DIRECTORY", directory.path())
        .env(
            "HAKU_SENDING_CONFIG",
            directory.path().join("connections.json"),
        )
        .env("HAKU_LOG_FORMAT", "json")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().context("Worker has no stdout")?;
    let checked = check_worker(&registry, instance, interrupted, stalled, stdout).await;
    let stopped = child.kill().await;
    checked?;
    stopped?;
    Ok(())
}

async fn check_worker(
    registry: &PgPool,
    instance: Uuid,
    interrupted: Uuid,
    stalled: Uuid,
    stdout: ChildStdout,
) -> Result<()> {
    let mut log = BufReader::new(stdout).lines();
    let takeover = next_event(&mut log, "job.takeover_recovered", interrupted).await?;
    assert_eq!(takeover["added_uncertainty"], true);
    assert_eq!(takeover["span"]["claim_generation"], 1);
    assert_eq!(takeover["span"]["instance_id"], instance.to_string());

    next_event(&mut log, "job.claimed", stalled).await?;
    // Another Worker takes the Job, which only the next renewal can tell this one.
    sqlx::query("UPDATE jobs SET claim_generation = claim_generation + 1 WHERE job_id = $1")
        .bind(stalled)
        .execute(registry)
        .await?;
    let lost = next_event(&mut log, "job.claim_lost", stalled).await?;
    assert_eq!(lost["stopped_before_handoff"], true);
    assert!(
        lost["stage"] == "connect" || lost["stage"] == "tls",
        "{lost}"
    );
    let untouched: bool = sqlx::query_scalar(
        "SELECT checkpointed_attempt_id IS NULL AND possible_handoff IS NULL
                AND completed_at IS NULL
         FROM jobs WHERE job_id = $1",
    )
    .bind(stalled)
    .fetch_one(registry)
    .await?;
    assert!(untouched);
    Ok(())
}

async fn next_event(
    log: &mut Lines<BufReader<ChildStdout>>,
    name: &str,
    job: Uuid,
) -> Result<Value> {
    let found = async {
        while let Some(line) = log.next_line().await? {
            let event: Value = serde_json::from_str(&line)?;
            if event["event"] == name && event["span"]["job_id"] == job.to_string() {
                return Ok(event);
            }
        }
        anyhow::bail!("Worker stopped before logging {name}")
    };
    // The first renewal comes 30 seconds after the claim.
    tokio::time::timeout(Duration::from_secs(60), found)
        .await
        .with_context(|| format!("Worker did not log {name}"))?
}

/// Leaves the Job as a Worker that stopped while the Message might have been leaving.
async fn interrupt_after_handoff_record(registry: &PgPool, job_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET claim_generation = 1, claimed_by = gen_random_uuid(),
             claim_expires_at = clock_timestamp(),
             possible_handoff = jsonb_build_object('attempt_id', gen_random_uuid(),
                                                   'recipients', '[0]'::jsonb)
         WHERE job_id = $1",
    )
    .bind(job_id)
    .execute(registry)
    .await?;
    Ok(())
}

async fn delete_instance(registry: &PgPool, instance: Uuid) -> Result<()> {
    for statement in [
        "DELETE FROM jobs WHERE instance_id = $1",
        "DELETE FROM completed_jobs WHERE instance_id = $1",
        "DELETE FROM sending_activations WHERE instance_id = $1",
        "DELETE FROM domains WHERE instance_id = $1",
        "DELETE FROM instances WHERE id = $1",
    ] {
        sqlx::query(statement)
            .bind(instance)
            .execute(registry)
            .await?;
    }
    Ok(())
}

fn settings(port: u16) -> Value {
    json!({
        "kind": "external_smtp", "host": "127.0.0.1", "port": port,
        "tls": "implicit_tls", "username": "mailer"
    })
}

fn write_configuration(directory: &TempDir, port: u16) -> Result<()> {
    fs::write(directory.path().join("password"), PASSWORD)?;
    let mut connection = settings(port);
    connection["password_file"] = json!("password");
    fs::write(
        directory.path().join("connections.json"),
        json!({ "connections": { "provider": connection }, "assignments": {} }).to_string(),
    )?;
    Ok(())
}

/// Stores the activation the way a passing Test Send does.
async fn insert_activation(
    registry: &PgPool,
    domain: &str,
    instance: Uuid,
    port: u16,
) -> Result<()> {
    let salt = Uuid::new_v4();
    let digest = Argon2::default()
        .hash_password_with_salt(PASSWORD.as_bytes(), salt.as_bytes())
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
    .bind(Json(settings(port)))
    .bind(digest)
    .bind(salt.simple().to_string())
    .execute(registry)
    .await?;
    Ok(())
}

async fn queue_submission(registry: &PgPool, domain: &str, instance: Uuid) -> Result<Uuid> {
    let job_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                           outbox_version, message_object, message_size, envelope_sender,
                           recipients, expires_at)
         VALUES ($1, $2, $3, 'synthetic', $1::uuid::text, 1, $4, $5, 'from@example.test',
                 jsonb_build_object('addresses', jsonb_build_array('one@example.net')),
                 clock_timestamp() + interval '1 day')",
    )
    .bind(job_id)
    .bind(instance)
    .bind(domain)
    .bind(OBJECT)
    .bind(i64::try_from(MESSAGE.len())?)
    .execute(registry)
    .await?;
    Ok(job_id)
}
