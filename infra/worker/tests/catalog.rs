//! Exercises Worker startup and refresh through the binary and the real Platform Registry.

use std::{env, fs, time::Duration};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sqlx::PgPool;
use tempfile::TempDir;
use tokio::process::{Child, Command};

const INSTANCE: &str = "ddd38c02-be36-4a2e-a537-b104ddebeea0";
const SECRET_FILE: &str = "password-file-sentinel";
const SMTP_PASSWORD: &str = "smtp-password-sentinel";
const WORKER_SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn worker(directory: &TempDir, registry: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_haku-worker"));
    command
        .kill_on_drop(true)
        .env("HAKU_REGISTRY_URL", registry)
        .env("HAKU_WORKER_SECRET", WORKER_SECRET)
        .env("HAKU_COMPUTE_URL", "http://127.0.0.1:8081")
        .env("HAKU_MESSAGE_DIRECTORY", directory.path())
        .env(
            "HAKU_SENDING_CONFIG",
            directory.path().join("connections.json"),
        );
    command
}

fn write_config(directory: &TempDir, assignment: &str) -> Result<()> {
    fs::write(
        directory.path().join(SECRET_FILE),
        format!("{SMTP_PASSWORD}\r\n"),
    )?;
    let configuration = json!({
        "connections": {
            "provider": {
                "kind": "external_smtp",
                "host": "smtp.example.test",
                "port": 587,
                "tls": "starttls",
                "username": "mailer",
                "password_file": SECRET_FILE
            },
            "relay": { "kind": "haku_relay" }
        },
        "assignments": { INSTANCE: { "default": assignment, "domains": { "relay.test": "relay" } } }
    });
    fs::write(
        directory.path().join("connections.json"),
        configuration.to_string(),
    )?;
    Ok(())
}

async fn wait_for_snapshot(
    registry: &PgPool,
    child: &mut Child,
    previous_refresh: Option<&Value>,
) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(40), async {
        loop {
            ensure!(
                child.try_wait()?.is_none(),
                "Worker exited before publishing its catalog"
            );
            let row =
                sqlx::query_scalar::<_, Value>("SELECT to_jsonb(s) FROM sending_catalog AS s")
                    .fetch_optional(registry)
                    .await?;
            if let Some(row) = row
                && Some(&row["refreshed_at"]) != previous_refresh
            {
                return Ok(row);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("Worker did not refresh its catalog in time")?
}

#[tokio::test]
async fn publishes_only_public_settings_and_refreshes_the_startup_snapshot() -> Result<()> {
    let Ok(registry_url) = env::var("HAKU_TEST_REGISTRY_URL") else {
        return Ok(());
    };
    let worker_url = env::var("HAKU_TEST_WORKER_REGISTRY_URL")?;
    let registry = PgPool::connect(&registry_url).await?;
    sqlx::query("DELETE FROM sending_catalog")
        .execute(&registry)
        .await?;

    let directory = TempDir::new()?;
    write_config(&directory, "provider")?;
    let mut child = worker(&directory, &worker_url).spawn()?;
    let initial = wait_for_snapshot(&registry, &mut child, None).await?;
    let expected_connections = json!({
        "provider": { "kind": "external_smtp", "host": "smtp.example.test",
            "port": 587, "tls": "starttls", "username": "mailer" },
        "relay": { "kind": "haku_relay" }
    });
    assert_eq!(initial["connections"], expected_connections);
    assert_eq!(
        initial["assignments"],
        json!({ INSTANCE: {
        "default": "provider", "domains": { "relay.test": "relay" }
    } })
    );
    assert!(
        uuid::Uuid::parse_str(initial["worker_id"].as_str().context("missing worker ID")?).is_ok()
    );

    fs::remove_file(directory.path().join("connections.json"))?;
    fs::remove_file(directory.path().join(SECRET_FILE))?;
    let refreshed =
        wait_for_snapshot(&registry, &mut child, Some(&initial["refreshed_at"])).await?;
    child.kill().await?;

    for column in ["connections", "assignments", "worker_id"] {
        assert_eq!(refreshed[column], initial[column]);
    }
    for snapshot in [initial, refreshed] {
        let row = snapshot.to_string();
        for secret in [SMTP_PASSWORD, SECRET_FILE, WORKER_SECRET] {
            assert!(!row.contains(secret));
        }
    }
    Ok(())
}

#[tokio::test]
async fn rejects_an_unknown_connection_without_printing_config_values() -> Result<()> {
    let directory = TempDir::new()?;
    let unknown = "invalid-assignment-sentinel";
    write_config(&directory, unknown)?;

    let result = worker(&directory, "postgres://127.0.0.1:1/postgres")
        .output()
        .await?;
    assert!(!result.status.success());
    let stderr = String::from_utf8(result.stderr)?;
    assert!(stderr.contains("assignment refers to an unknown Sending Connection"));
    let stdout = String::from_utf8(result.stdout)?;
    for sentinel in [unknown, SECRET_FILE, SMTP_PASSWORD, WORKER_SECRET] {
        assert!(!stderr.contains(sentinel) && !stdout.contains(sentinel));
    }
    Ok(())
}
