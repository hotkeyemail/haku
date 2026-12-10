//! Sends pending Mail Account updates to Compute until it acknowledges them.

use std::time::Duration;

use anyhow::{Context, Result};
use haku_contract::{SUBMISSION_STATUS_PATH, SubmissionStatusUpdate};
use haku_jobs::{submission::DeliveryQueue, test_send::JobRegistryError};
use secrecy::{ExposeSecret, SecretString};

/// Compute may have a notice to make durable for every recipient of a Submission.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(30);

/// Worker's side of Compute's status operation.
pub(crate) struct ComputeUpdates {
    client: reqwest::Client,
    url: reqwest::Url,
    secret: SecretString,
}

impl ComputeUpdates {
    pub(crate) fn new(compute_url: &reqwest::Url, secret: SecretString) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(UPDATE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .context("cannot initialize the status update client")?;
        Ok(Self {
            client,
            url: compute_url.join(SUBMISSION_STATUS_PATH)?,
            secret,
        })
    }

    /// Offers Compute each due update once. Delivery runs on without regard to the result.
    pub(crate) async fn send(&self, queue: &DeliveryQueue<'_>) {
        let updates = match queue.due_updates().await {
            Ok(updates) => updates,
            Err(error) => return log_registry_error(&error),
        };
        for update in updates {
            let reached = match self.offer(&update).await {
                Ok(()) => {
                    if let Err(error) = queue.acknowledge_update(&update).await {
                        // Compute ignores the repeat, since it has applied this version.
                        log_registry_error(&error);
                    }
                    true
                }
                Err(refusal) => {
                    log_failure(&update, &refusal);
                    if let Err(error) = queue.defer_update(&update).await {
                        log_registry_error(&error);
                    }
                    refusal.status.is_some()
                }
            };
            // The rest would fail the same way.
            if !reached {
                break;
            }
        }
    }

    async fn offer(&self, update: &SubmissionStatusUpdate) -> Result<(), Refusal> {
        let response = self
            .client
            .post(self.url.clone())
            .bearer_auth(self.secret.expose_secret())
            .json(update)
            .send()
            .await
            .map_err(|error| Refusal {
                reason: if error.is_timeout() {
                    "timeout"
                } else {
                    "unreachable"
                },
                status: None,
            })?;
        if response.status() == reqwest::StatusCode::NO_CONTENT {
            Ok(())
        } else {
            Err(Refusal {
                reason: "refused",
                status: Some(response.status().as_u16()),
            })
        }
    }
}

/// Why Compute did not acknowledge an update.
struct Refusal {
    reason: &'static str,
    /// The HTTP status, when Compute answered.
    status: Option<u16>,
}

fn log_failure(update: &SubmissionStatusUpdate, refusal: &Refusal) {
    tracing::warn!(
        event = "job.compute_update_failed",
        job_id = %update.submission_id,
        submission_id = %update.submission_id,
        instance_id = %update.instance_id,
        version = update.version,
        reason = refusal.reason,
        status = refusal.status,
        "could not update the Mail Account"
    );
}

fn log_registry_error(error: &JobRegistryError) {
    tracing::warn!(
        event = "job.compute_update_registry_failed",
        sqlstate = error.sqlstate().as_deref(),
        "could not read or save pending Mail Account updates"
    );
}

#[cfg(test)]
mod tests {
    use std::{
        num::NonZeroU32,
        time::{Duration, SystemTime},
    };

    use haku_jobs::{retry::RetryPolicy, submission::DeliveryQueue};
    use secrecy::SecretString;
    use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    use uuid::Uuid;

    use super::ComputeUpdates;

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

    #[tokio::test]
    async fn an_update_stays_pending_until_compute_acknowledges_it() -> Result<()> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(());
        };
        let admin = PgPool::connect(&url).await?;
        // A private queue keeps other tests' updates away from this endpoint.
        let schema = format!("updates_{}", Uuid::new_v4().simple());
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
        let job = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                               recipients, pending_compute_updates, expires_at, completed_at)
             VALUES ($1, $2, 'jobs.example.test', 'synthetic', $1::uuid::text,
                     '{\"progress\": [null]}', '[{\"version\": 1, \"retry_at\": 0}]',
                     clock_timestamp(), clock_timestamp())",
        )
        .bind(job)
        .bind(Uuid::new_v4())
        .execute(&registry)
        .await?;
        let policy = RetryPolicy {
            first_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(1),
            saturation_delay: Duration::from_secs(1),
            window: Duration::from_secs(60),
        };
        let queue = |later: u64| {
            DeliveryQueue::new(&registry, Uuid::new_v4(), NonZeroU32::MIN, policy)
                .at(SystemTime::now() + Duration::from_secs(later))
        };
        let pending = async || {
            sqlx::query_scalar::<_, bool>("SELECT pending_compute_updates <> '[]' FROM jobs")
                .fetch_one(&registry)
                .await
        };

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for status in ["503 Service Unavailable", "204 No Content"] {
                let (mut stream, _) = listener.accept().await?;
                let mut request = Vec::new();
                // The body is the last thing sent and ends the JSON object and its array.
                while !request.ends_with(b"]}") {
                    if stream.read_buf(&mut request).await? == 0 {
                        break;
                    }
                }
                let response =
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                stream.write_all(response.as_bytes()).await?;
                requests.push(String::from_utf8_lossy(&request).into_owned());
            }
            Ok::<_, std::io::Error>(requests)
        });
        let secret = SecretString::from("a".repeat(64));
        let down = ComputeUpdates::new(&"http://127.0.0.1:1".parse()?, secret.clone())?;
        let compute = ComputeUpdates::new(&format!("http://{address}").parse()?, secret)?;

        down.send(&queue(0)).await;
        assert!(pending().await?);
        compute.send(&queue(60)).await;
        assert!(pending().await?);
        compute.send(&queue(120)).await;
        assert!(!pending().await?);
        let requests = server.await??;
        for request in requests {
            assert!(request.starts_with("POST /internal/worker/sending/status "));
            assert!(request.contains(&format!("\"submission_id\":\"{job}\"")));
        }

        registry.close().await;
        sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&admin)
            .await?;
        Ok(())
    }
}
