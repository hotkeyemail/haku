//! Single-attempt Test Send claim and activation handling in the Platform Registry.

use std::{borrow::Cow, fmt, num::NonZeroU32};

use haku_delivery::{DeliveryFailure, DeliveryReason, RecipientOutcome};
use haku_telemetry::redact::ReplyStage;
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction, types::Json};
use uuid::Uuid;

mod claims;

/// Default live claim duration in seconds.
pub const CLAIM_SECONDS: u64 = 120;
/// Default registry cap on simultaneous live claims for one Instance.
pub const DEFAULT_INSTANCE_CLAIM_LIMIT: NonZeroU32 =
    NonZeroU32::new(4).expect("the default Instance claim limit is positive");
/// Limit registry work per pass so recovery cannot monopolize the queue.
const RECOVERY_BATCH: i64 = 32;

/// A Test Send Job and the generation that owns its attempt.
pub struct TestClaim {
    /// Stable Job ID.
    pub job_id: Uuid,
    /// Stable Test Send ID.
    pub test_id: Uuid,
    /// Owning Instance when the test was queued.
    pub instance_id: Uuid,
    /// The Domain being tested.
    pub domain: String,
    /// The claim generation returned by PostgreSQL.
    pub generation: i64,
    /// The candidate connection name.
    pub connection: String,
    /// The non-secret settings from the catalog when the Job was queued.
    pub settings: Value,
    /// Key of the prepared Message Object.
    pub message_object: String,
    /// Exact octet count of the prepared Message Object.
    pub message_size: i64,
    /// Whether the prepared body needs 8BITMIME.
    pub requires_8bit_mime: bool,
    /// The SMTP reverse-path.
    pub envelope_sender: String,
    /// The one explicit test recipient (encoded as the Job recipient array).
    pub recipients: Vec<String>,
}

impl fmt::Debug for TestClaim {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TestClaim")
            .field("job_id", &self.job_id)
            .field("test_id", &self.test_id)
            .field("instance_id", &self.instance_id)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

/// Credential evidence for a candidate Sending Connection loaded by Worker.
#[derive(Clone)]
pub struct CredentialFingerprint {
    /// Argon2id digest of the SMTP secret using the given salt.
    pub digest: String,
    /// The random salt, encoded for storage.
    pub salt: String,
    /// Canonical non-secret settings, compared alongside the digest.
    pub settings: Value,
}

impl fmt::Debug for CredentialFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialFingerprint")
            .finish_non_exhaustive()
    }
}

/// The result of the sole Test Send attempt.
#[derive(Clone, Debug)]
pub enum TestOutcome {
    /// Confirmed acceptance with the fingerprint of the connection used for handoff.
    Passed(CredentialFingerprint),
    /// The SMTP exchange failed or acceptance remains unconfirmed.
    DeliveryFailed {
        /// Redacted adapter diagnostic.
        failure: DeliveryFailure,
        /// Whether the recipient may have received the Message.
        uncertain: bool,
    },
    /// A Worker-side failure that occurred before SMTP returned an outcome.
    Failed {
        /// Stage where the failure occurred.
        stage: ReplyStage,
        /// Machine-readable diagnostic that contains no provider or envelope text.
        reason: &'static str,
    },
    /// Worker lost authority before it could finish the attempt.
    Interrupted,
}

impl TestOutcome {
    /// Translates the adapter's classification, retaining any ambiguity and redacted diagnostic.
    #[must_use]
    pub fn from_delivery(outcome: RecipientOutcome, fingerprint: CredentialFingerprint) -> Self {
        match outcome {
            RecipientOutcome::Accepted => Self::Passed(fingerprint),
            RecipientOutcome::Temporary(failure) | RecipientOutcome::Permanent(failure) => {
                Self::DeliveryFailed {
                    failure,
                    uncertain: false,
                }
            }
            RecipientOutcome::Unconfirmed(failure) => Self::DeliveryFailed {
                failure,
                uncertain: true,
            },
        }
    }
}

/// Whether the single attempt may reach the SMTP server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartOutcome {
    /// The attempt is recorded as running.
    Started,
    /// The claim expired or was taken over.
    ClaimLost,
    /// The Domain no longer belongs to the Instance that queued the test.
    OwnershipChanged,
}

impl StartOutcome {
    /// The result to checkpoint when the attempt must not run.
    #[must_use]
    pub fn refusal(self) -> Option<TestOutcome> {
        match self {
            Self::Started => None,
            Self::ClaimLost => Some(TestOutcome::Interrupted),
            Self::OwnershipChanged => Some(TestOutcome::Failed {
                stage: ReplyStage::Connect,
                reason: "domain_ownership_changed",
            }),
        }
    }
}

/// A registry operation could not be completed or confirmed.
#[derive(Debug, thiserror::Error)]
#[error("Test Send registry operation failed")]
pub struct JobRegistryError(#[from] sqlx::Error);

impl JobRegistryError {
    /// Returns only the PostgreSQL error code, without row contents or connection details.
    #[must_use]
    pub fn sqlstate(&self) -> Option<Cow<'_, str>> {
        self.0
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
    }
}

/// Test Send registry access for a single Worker.
#[derive(Debug)]
pub struct TestQueue<'a> {
    registry: &'a PgPool,
    worker: Uuid,
    instance_claim_limit: i64,
}

impl<'a> TestQueue<'a> {
    /// Binds registry operations to the Worker that must own each write.
    #[must_use]
    pub fn new(registry: &'a PgPool, worker: Uuid, instance_claim_limit: NonZeroU32) -> Self {
        Self {
            registry,
            worker,
            instance_claim_limit: i64::from(instance_claim_limit.get()),
        }
    }

    /// Starts the single attempt under a live claim and records the candidate fingerprint.
    ///
    /// Starts nothing when Domain ownership or claim authority has changed, and says which.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the guarded write cannot be confirmed.
    pub async fn start(
        &self,
        claim: &TestClaim,
        fingerprint: &CredentialFingerprint,
    ) -> Result<StartOutcome, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        if self.lock_claim(&mut tx, claim).await?.is_none() {
            return Ok(StartOutcome::ClaimLost);
        }
        if !owns_domain(&mut tx, claim).await? {
            return Ok(StartOutcome::OwnershipChanged);
        }
        let started = sqlx::query(
            "UPDATE test_send_results AS t
             SET state = 'running', credential_fingerprint = $2, credential_salt = $3
             FROM jobs AS j
             WHERE t.test_id = $1 AND j.job_id = $4 AND t.state = 'queued'
               AND j.claim_expires_at > clock_timestamp() AND t.connection_settings = $5",
        )
        .bind(claim.test_id)
        .bind(&fingerprint.digest)
        .bind(&fingerprint.salt)
        .bind(claim.job_id)
        .bind(Json(&fingerprint.settings))
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        tx.commit().await?;
        // Worker has already matched the settings, so only an expired claim leaves the row alone.
        Ok(if started {
            StartOutcome::Started
        } else {
            StartOutcome::ClaimLost
        })
    }

    /// Commits the accepted recipient subset before Worker releases the DATA terminator.
    ///
    /// Returns false after a claim or Domain ownership change, or after a previous record.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the handoff record cannot be confirmed.
    pub async fn record_handoff(
        &self,
        claim: &TestClaim,
        recipients: &[usize],
    ) -> Result<bool, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        if self.lock_claim(&mut tx, claim).await?.is_none() || !owns_domain(&mut tx, claim).await? {
            return Ok(false);
        }
        let recorded = sqlx::query(
            "UPDATE jobs SET possible_handoff = jsonb_build_object(
                'attempt_id', $2::uuid, 'recipients', $3::jsonb)
             WHERE job_id = $1 AND claim_expires_at > clock_timestamp() AND possible_handoff IS NULL
               AND EXISTS (SELECT 1 FROM test_send_results WHERE test_id = $2 AND state = 'running')",
        )
        .bind(claim.job_id)
        .bind(claim.test_id)
        .bind(Json(recipients))
        .execute(&mut *tx)
        .await?
        .rows_affected() == 1;
        tx.commit().await?;
        Ok(recorded)
    }

    /// Saves the terminal result, optionally activates the connection and closes the claim.
    ///
    /// A final reply can be checkpointed by the same generation even after expiry. Repeating a
    /// checkpoint after a lost commit reply returns true if the first checkpoint committed.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error when the result cannot be confirmed.
    pub async fn checkpoint(
        &self,
        claim: &TestClaim,
        outcome: TestOutcome,
    ) -> Result<bool, JobRegistryError> {
        let mut tx = self.registry.begin().await?;
        let Some(handoff_recorded) = self.lock_claim(&mut tx, claim).await? else {
            tx.rollback().await?;
            return Ok(self.checkpointed(claim).await?);
        };
        let result = match outcome {
            TestOutcome::Passed(fingerprint) if handoff_recorded => {
                let reason = self.activate(&mut tx, claim, &fingerprint).await?;
                Checkpoint {
                    state: "passed",
                    activation_failure: reason,
                    ..Checkpoint::default()
                }
            }
            TestOutcome::Passed(_) => Checkpoint {
                state: "failed",
                stage: Some("final_reply"),
                reason: Some("handoff_not_recorded"),
                ..Checkpoint::default()
            },
            TestOutcome::DeliveryFailed { failure, uncertain } => {
                Checkpoint::from_failure(failure, uncertain)
            }
            TestOutcome::Failed { stage, reason } => Checkpoint {
                state: "failed",
                stage: Some(stage_name(stage)),
                reason: Some(reason),
                ..Checkpoint::default()
            },
            TestOutcome::Interrupted => Checkpoint {
                state: "interrupted",
                reason: Some("claim_lost"),
                uncertain: handoff_recorded,
                ..Checkpoint::default()
            },
        };
        result.save(&mut tx, claim.test_id).await?;
        sqlx::query(
            "UPDATE jobs SET completed_at = clock_timestamp(), checkpointed_attempt_id = $2,
                 possible_handoff = NULL, claim_expires_at = NULL, claimed_by = NULL,
                 envelope_sender = NULL, recipients = '[]'
             WHERE job_id = $1",
        )
        .bind(claim.job_id)
        .bind(claim.test_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Returns a bounded batch of completed Test Sends whose Message Objects still need release.
    ///
    /// # Errors
    ///
    /// Returns a PostgreSQL error if cleanup candidates cannot be read.
    pub async fn objects_to_release(&self) -> Result<Vec<Uuid>, JobRegistryError> {
        Ok(sqlx::query_scalar(
            "SELECT test_id FROM jobs
             WHERE test_id IS NOT NULL AND completed_at IS NOT NULL AND message_object IS NOT NULL
             ORDER BY completed_at LIMIT $1",
        )
        .bind(RECOVERY_BATCH)
        .fetch_all(self.registry)
        .await?)
    }

    async fn checkpointed(&self, claim: &TestClaim) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_id = $1 AND test_id = $2
                             AND claim_generation = $3 AND checkpointed_attempt_id = $2)",
        )
        .bind(claim.job_id)
        .bind(claim.test_id)
        .bind(claim.generation)
        .fetch_one(self.registry)
        .await
    }

    async fn activate(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        claim: &TestClaim,
        fingerprint: &CredentialFingerprint,
    ) -> Result<Option<&'static str>, sqlx::Error> {
        if !owns_domain(tx, claim).await? {
            return Ok(Some("domain_ownership_changed"));
        }
        let current_catalog: Option<(Uuid, Option<Json<Value>>)> = sqlx::query_as(
            "SELECT worker_id, connections -> $1 FROM sending_catalog WHERE singleton FOR SHARE",
        )
        .bind(&claim.connection)
        .fetch_optional(&mut **tx)
        .await?;
        // A catalog from another Worker cannot attest to the same secret, even with equal settings.
        if current_catalog != Some((self.worker, Some(Json(fingerprint.settings.clone())))) {
            return Ok(Some("candidate_changed"));
        }
        let (unchanged, starting_generation): (bool, Option<i64>) = sqlx::query_as(
            "SELECT coalesce(credential_fingerprint = $2 AND credential_salt = $3, false)
                       AND connection_settings = $4, starting_activation_generation
             FROM test_send_results WHERE test_id = $1 FOR UPDATE",
        )
        .bind(claim.test_id)
        .bind(&fingerprint.digest)
        .bind(&fingerprint.salt)
        .bind(Json(&fingerprint.settings))
        .fetch_one(&mut **tx)
        .await?;
        if !unchanged {
            return Ok(Some("candidate_changed"));
        }
        activate_generation(tx, claim, starting_generation, self.worker).await
    }
}

async fn owns_domain(
    tx: &mut Transaction<'_, Postgres>,
    claim: &TestClaim,
) -> Result<bool, sqlx::Error> {
    let owner: Option<Uuid> = sqlx::query_scalar("SELECT lock_sending_domain($1)")
        .bind(&claim.domain)
        .fetch_one(&mut **tx)
        .await?;
    Ok(owner == Some(claim.instance_id))
}

async fn activate_generation(
    tx: &mut Transaction<'_, Postgres>,
    claim: &TestClaim,
    starting_generation: Option<i64>,
    worker: Uuid,
) -> Result<Option<&'static str>, sqlx::Error> {
    let current_generation = sqlx::query_scalar(
        "SELECT activation_generation FROM sending_activations
         WHERE domain = $1 AND instance_id = $2 FOR UPDATE",
    )
    .bind(&claim.domain)
    .bind(claim.instance_id)
    .fetch_optional(&mut **tx)
    .await?;
    if current_generation != starting_generation {
        return Ok(Some("activation_generation_changed"));
    }

    let changed = sqlx::query(
        "INSERT INTO sending_activations (domain, instance_id, connection_name, connection_kind,
             connection_settings, credential_fingerprint, credential_salt, activation_generation,
             verified_generation, verified_status, verified_at, verified_worker_id)
         SELECT domain, instance_id, connection_name, connection_kind, connection_settings,
                credential_fingerprint, credential_salt, coalesce($2::bigint, 0) + 1,
                coalesce($2, 0) + 1, 'ready', clock_timestamp(), $3
         FROM test_send_results
         WHERE test_id = $1
         ON CONFLICT (domain, instance_id) DO UPDATE SET
             connection_name = EXCLUDED.connection_name, connection_kind = EXCLUDED.connection_kind,
             connection_settings = EXCLUDED.connection_settings,
             credential_fingerprint = EXCLUDED.credential_fingerprint,
             credential_salt = EXCLUDED.credential_salt, activated_at = clock_timestamp(),
             activation_generation = EXCLUDED.activation_generation,
             verified_generation = EXCLUDED.verified_generation, verified_status = 'ready',
             verified_at = EXCLUDED.verified_at, verified_worker_id = EXCLUDED.verified_worker_id
         WHERE sending_activations.activation_generation = $2",
    )
    .bind(claim.test_id)
    .bind(starting_generation)
    .bind(worker)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok((changed != 1).then_some("activation_generation_changed"))
}

#[derive(Default)]
struct Checkpoint {
    state: &'static str,
    stage: Option<&'static str>,
    reason: Option<&'static str>,
    code: Option<i32>,
    enhanced_status: Option<String>,
    summary: Option<String>,
    uncertain: bool,
    activation_failure: Option<&'static str>,
}

impl Checkpoint {
    fn from_failure(failure: DeliveryFailure, uncertain: bool) -> Self {
        let summary = if let DeliveryReason::SizeLimit(limit) = failure.reason {
            Some(format!("Server SIZE limit is {limit} octets"))
        } else {
            failure.smtp_reply_summary
        };
        Self {
            state: "failed",
            stage: Some(stage_name(failure.stage)),
            reason: Some(reason_name(failure.reason)),
            code: failure.smtp_code.map(i32::from),
            enhanced_status: failure
                .enhanced_status
                .map(|[a, b, c]| format!("{a}.{b}.{c}")),
            summary,
            uncertain,
            ..Self::default()
        }
    }

    async fn save(&self, tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE test_send_results SET state = $2::text::test_send_state, failed_stage = $3,
                 failure_reason = $4, smtp_code = $5, enhanced_status = $6, smtp_reply_summary = $7,
                 delivery_uncertain = $8, activation_failure_reason = $9, activated = $10,
                 completed_at = clock_timestamp() WHERE test_id = $1",
        )
        .bind(id)
        .bind(self.state)
        .bind(self.stage)
        .bind(self.reason)
        .bind(self.code)
        .bind(&self.enhanced_status)
        .bind(&self.summary)
        .bind(self.uncertain)
        .bind(self.activation_failure)
        .bind(self.state == "passed" && self.activation_failure.is_none())
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}

fn stage_name(stage: ReplyStage) -> &'static str {
    match stage {
        ReplyStage::Connect => "connect",
        ReplyStage::Tls => "tls",
        ReplyStage::Auth => "auth",
        ReplyStage::Mail => "mail",
        ReplyStage::Rcpt => "rcpt",
        ReplyStage::Data => "data",
        ReplyStage::FinalReply => "final_reply",
    }
}

fn reason_name(reason: DeliveryReason) -> &'static str {
    match reason {
        DeliveryReason::DnsUnavailable => "dns_unavailable",
        DeliveryReason::NoSuchDomain => "no_such_domain",
        DeliveryReason::NullMx => "null_mx",
        DeliveryReason::NoUsableAddress => "no_usable_address",
        DeliveryReason::NoAddressForFamily => "no_address_for_family",
        DeliveryReason::DestinationNotPublic => "destination_not_public",
        DeliveryReason::AllCandidatesFailed => "all_candidates_failed",
        DeliveryReason::Rejected => "rejected",
        DeliveryReason::InvalidReply => "invalid_reply",
        DeliveryReason::Io => "io",
        DeliveryReason::Timeout => "timeout",
        DeliveryReason::StartTlsUnavailable => "starttls_unavailable",
        DeliveryReason::CertificateNameMismatch => "certificate_name_mismatch",
        DeliveryReason::CertificateInvalid => "certificate_invalid",
        DeliveryReason::TlsFailed => "tls_failed",
        DeliveryReason::AuthenticationFailed => "authentication_failed",
        DeliveryReason::AuthenticationUnavailable => "authentication_unavailable",
        DeliveryReason::SizeLimit(_) => "size_limit",
        DeliveryReason::EightBitMimeUnavailable => "8bitmime_unavailable",
        DeliveryReason::MessageLengthMismatch => "message_length_mismatch",
        DeliveryReason::MessageMissingFinalCrlf => "message_missing_final_crlf",
        DeliveryReason::HandoffDenied => "handoff_denied",
        DeliveryReason::Cancelled => "cancelled",
    }
}
