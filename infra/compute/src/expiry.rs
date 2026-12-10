//! Removes expired Submission records from every Instance Database.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use haku_storage::{ExpiredSubmissions, InstanceId, RecordSubmissionError};
use tokio::time::MissedTickBehavior;

use crate::{Compute, delivery::received_at};

/// Retention is counted in days, so an hour's delay is of no consequence.
const SWEEP_INTERVAL: Duration = Duration::from_hours(1);

/// Sweeps at startup and then every hour.
pub(crate) async fn run(compute: Arc<Compute>) {
    let mut tick = tokio::time::interval(SWEEP_INTERVAL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let swept = match received_at() {
            Some(now) => compute.expire_submissions(now).await,
            None => Err(anyhow::anyhow!("system clock is before the Unix epoch")),
        };
        if let Err(error) = swept {
            tracing::warn!(
                event = "submission.expiry_failed",
                error = %error,
                "could not expire Submissions"
            );
        }
    }
}

impl Compute {
    /// Expires finished Submissions as of `now`, in Unix seconds, and wakes the clients that
    /// see them disappear. An Instance that fails is left for the next sweep.
    pub(crate) async fn expire_submissions(&self, now: i64) -> Result<()> {
        let instances = self
            .databases
            .instance_ids()
            .await
            .context("cannot list the Instance Databases")?;
        for instance_id in instances {
            self.expire_instance_submissions(instance_id, now).await;
        }
        Ok(())
    }

    async fn expire_instance_submissions(&self, instance_id: InstanceId, now: i64) {
        match self
            .databases
            .expire_submissions(instance_id, now, self.submission_retention)
            .await
        {
            Ok(expired) => self.report_expired(instance_id, expired).await,
            Err(error) => report_failure(instance_id, &error),
        }
    }

    async fn report_expired(&self, instance_id: InstanceId, expired: ExpiredSubmissions) {
        if expired.changed {
            crate::changes::publish(&self.registry, instance_id).await;
        }
        if expired.removed > 0 {
            tracing::info!(
                event = "submission.expired",
                %instance_id,
                submission_count = expired.removed,
                "removed expired Submissions"
            );
        }
    }
}

fn report_failure(instance_id: InstanceId, error: &RecordSubmissionError) {
    tracing::warn!(
        event = "submission.expiry_failed",
        %instance_id,
        error = %error,
        "could not expire the Instance's Submissions"
    );
}
