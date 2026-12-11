//! Publishes committed Instance Outbox entries and wakes Worker through the Platform Registry.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use haku_core::email_address::EmailAddress;
use haku_jobs::{
    submission::{QUEUE_CHANNEL, lock_publication},
    test_send::JobRegistryError,
};
use haku_storage::{InstanceId, outbox::OutboxEntry};
use sqlx::{Postgres, Transaction};
use tokio::{sync::Notify, time::MissedTickBehavior};
use uuid::Uuid;

use crate::Compute;

/// Sweep after crashes and registry outages, even if no requests are arriving.
const SWEEP_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) struct OutboxPublisher {
    wake: Notify,
    retry_window_days: u32,
}

impl OutboxPublisher {
    pub(crate) fn new(retry_window_days: u32) -> Self {
        Self {
            wake: Notify::new(),
            retry_window_days,
        }
    }

    pub(crate) fn submission_committed(&self) {
        self.wake.notify_one();
    }
}

#[cfg(test)]
impl Default for OutboxPublisher {
    fn default() -> Self {
        Self::new(haku_contract::DEFAULT_MAX_RETRY_WINDOW_DAYS)
    }
}

pub(crate) async fn publish(compute: Arc<Compute>) {
    let mut tick = tokio::time::interval(SWEEP_INTERVAL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _tick = tick.tick() => {}
            () = compute.outbox.wake.notified() => {}
        }
        if let Err(error) = compute.sweep_outbox().await {
            tracing::warn!(
                event = "outbox.publish_failed",
                error = %error,
                sqlstate = sqlstate(&error).as_deref(),
                "could not list Outbox flags"
            );
        }
    }
}

impl Compute {
    pub(crate) async fn sweep_outbox(&self) -> Result<()> {
        let flags: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT instance_id, version FROM instance_outbox_flags
             WHERE flagged_at IS NOT NULL ORDER BY flagged_at, instance_id",
        )
        .fetch_all(&self.registry)
        .await
        .context("cannot read open Outbox flags")?;
        for (instance, version) in flags {
            if let Err(error) = self.drain_outbox(instance.into(), version).await {
                tracing::warn!(
                    event = "outbox.publish_failed", instance_id = %instance, flag_version = version, error = %error,
                    sqlstate = sqlstate(&error).as_deref(),
                    "could not drain the Instance Outbox"
                );
            }
        }
        Ok(())
    }

    async fn drain_outbox(&self, instance: InstanceId, version: i64) -> Result<()> {
        self.databases
            .close_outbox(instance, version)
            .await
            .context("cannot close the Outbox version")?;
        loop {
            let entries = self
                .databases
                .outbox_batch(instance, version)
                .await
                .context("cannot read the Outbox batch")?;
            let Some(last) = entries.last() else { break };
            if let Err(error) = self.publish_outbox_batch(instance, &entries).await {
                for entry in &entries {
                    tracing::warn!(event = "outbox.publish_failed", instance_id = %instance,
                        job_id = %entry.job_id, submission_id = %entry.job_id,
                        sqlstate = sqlstate(&error).as_deref(), "could not publish Outbox Job");
                }
                return Err(error);
            }
            self.databases
                .acknowledge_outbox(instance, last)
                .await
                .context("cannot acknowledge the published Outbox batch")?;
        }
        sqlx::query(
            "UPDATE instance_outbox_flags SET flagged_at = NULL
             WHERE instance_id = $1 AND version = $2 AND flagged_at IS NOT NULL",
        )
        .bind(Uuid::from(instance))
        .bind(version)
        .execute(&self.registry)
        .await
        .context("cannot clear the drained Outbox flag")?;
        Ok(())
    }

    async fn publish_outbox_batch(
        &self,
        instance: InstanceId,
        entries: &[OutboxEntry],
    ) -> Result<()> {
        let mut tx = self
            .registry
            .begin()
            .await
            .context("cannot start Outbox publication")?;
        lock_publication(&mut tx, instance.into())
            .await
            .context("cannot lock Outbox publication")?;
        let mut queued = 0;
        for entry in entries {
            queued += enqueue(&mut tx, instance, entry, self.outbox.retry_window_days).await?;
        }
        if queued > 0 {
            sqlx::query("SELECT pg_notify($1, $2)")
                .bind(QUEUE_CHANNEL)
                .bind(instance.to_string())
                .execute(&mut *tx)
                .await
                .context("cannot notify Workers of queued Jobs")?;
        }
        tx.commit()
            .await
            .context("cannot confirm Outbox publication")?;
        log_published(instance, entries);
        Ok(())
    }
}

fn log_published(instance: InstanceId, entries: &[OutboxEntry]) {
    for entry in entries {
        tracing::debug!(event = "outbox.published", instance_id = %instance,
            job_id = %entry.job_id, submission_id = %entry.job_id,
            "published Outbox Job");
    }
}

/// The PostgreSQL error code under a failure's context, the only driver detail safe to log.
fn sqlstate(error: &anyhow::Error) -> Option<String> {
    // Neither lookup reaches into a SQLite error's sources, whose codes are not SQLSTATEs.
    let code = match error.downcast_ref::<JobRegistryError>() {
        Some(error) => error.sqlstate(),
        None => error
            .downcast_ref::<sqlx::Error>()?
            .as_database_error()?
            .code(),
    };
    code.map(std::borrow::Cow::into_owned)
}

async fn enqueue(
    tx: &mut Transaction<'_, Postgres>,
    instance: InstanceId,
    entry: &OutboxEntry,
    retry_window_days: u32,
) -> Result<u64> {
    let job_id: Uuid = entry.job_id.parse().context("invalid Outbox Job ID")?;
    let sender: EmailAddress = entry
        .envelope_sender
        .parse()
        .context("invalid Outbox sender")?;
    Ok(sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                           outbox_version, message_object, message_size, requires_8bit_mime,
                           envelope_sender, recipients, created_at, expires_at, haku_dkim_signed)
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, jsonb_build_object('addresses', $11::jsonb),
                to_timestamp($12::bigint),
                to_timestamp($12::bigint) + make_interval(secs => $13::bigint), $14
         WHERE NOT EXISTS (SELECT 1 FROM completed_jobs WHERE job_id = $1)
         ON CONFLICT (job_id) DO NOTHING",
    )
    .bind(job_id)
    .bind(Uuid::from(instance))
    .bind(sender.domain())
    .bind(&entry.mail_account_id)
    .bind(&entry.job_id)
    .bind(entry.flag_version)
    .bind(&entry.message_object)
    .bind(entry.message_size)
    .bind(entry.has_8bit_body)
    .bind(sender.as_str())
    .bind(sqlx::types::Json(&entry.recipients))
    .bind(entry.accepted_at)
    .bind(i64::from(retry_window_days) * crate::config::SECONDS_PER_DAY)
    .bind(entry.haku_dkim_signed)
    .execute(&mut **tx)
    .await
    .context("cannot enqueue the Outbox Job")?
    .rows_affected())
}
