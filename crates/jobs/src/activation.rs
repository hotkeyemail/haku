//! Verifies Sending Activations against the connections Worker loaded, and reads their readiness.

use std::collections::{BTreeMap, HashMap, HashSet};

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use sqlx::{PgPool, types::Json};
use uuid::Uuid;

/// A Sending Activation row, read for verification.
type ActivationRow = (String, Uuid, i64, String, Json<Value>, String, String);

/// A Sending Activation could not be read or recorded in the Platform Registry.
#[derive(Debug, thiserror::Error)]
#[error("Sending Activation registry operation failed")]
pub struct ActivationRegistryError(#[from] sqlx::Error);

/// What Worker found when it compared a stored Sending Activation with its loaded connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verification {
    /// The stored settings match and, for external SMTP, the secret reproduces the stored digest.
    Ready,
    /// The loaded configuration no longer declares the activation's connection.
    MissingConnection,
    /// The non-secret settings differ from the stored ones.
    SettingsMismatch,
    /// The loaded secret does not reproduce the stored digest.
    SecretMismatch,
}

impl Verification {
    /// The value stored in `sending_verification_status`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::MissingConnection => "missing_connection",
            Self::SettingsMismatch => "settings_mismatch",
            Self::SecretMismatch => "secret_mismatch",
        }
    }
}

/// Whether a Domain's Sending Activation can carry Submissions now.
///
/// Compute refuses every reason except `Ready`. A stale `verified_at` never changes the answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    /// The activation is verified for its current generation.
    Ready,
    /// The Domain has no Sending Activation under its owning Instance.
    NoActivation,
    /// The current generation has no verification recorded.
    NotVerified,
    /// The loaded configuration no longer declares the connection.
    MissingConnection,
    /// The stored non-secret settings differ from the loaded ones.
    SettingsMismatch,
    /// The loaded secret does not match the stored credential.
    SecretMismatch,
}

impl Readiness {
    /// The reason name shown by `sending status` and used in Compute's refusals.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NoActivation => "no_activation",
            Self::NotVerified => "not_verified",
            Self::MissingConnection => "missing_connection",
            Self::SettingsMismatch => "settings_mismatch",
            Self::SecretMismatch => "secret_mismatch",
        }
    }

    /// Reads the `readiness` column of the `sending_readiness` view.
    fn from_view(text: &str) -> Option<Self> {
        Some(match text {
            "ready" => Self::Ready,
            "not_verified" => Self::NotVerified,
            "missing_connection" => Self::MissingConnection,
            "settings_mismatch" => Self::SettingsMismatch,
            "secret_mismatch" => Self::SecretMismatch,
            _ => return None,
        })
    }
}

impl From<Verification> for Readiness {
    fn from(verification: Verification) -> Self {
        match verification {
            Verification::Ready => Self::Ready,
            Verification::MissingConnection => Self::MissingConnection,
            Verification::SettingsMismatch => Self::SettingsMismatch,
            Verification::SecretMismatch => Self::SecretMismatch,
        }
    }
}

/// Reads one Domain's readiness under the Instance that owns it.
///
/// This is the decision Compute makes before it accepts a Submission, and `sending status` shows.
///
/// # Errors
///
/// Returns an error when the readiness cannot be read from the Platform Registry.
pub async fn readiness(
    registry: &PgPool,
    domain: &str,
    instance_id: Uuid,
) -> Result<Readiness, ActivationRegistryError> {
    let view: Option<String> = sqlx::query_scalar(
        "SELECT readiness FROM sending_readiness WHERE domain = $1 AND instance_id = $2",
    )
    .bind(domain)
    .bind(instance_id)
    .fetch_optional(registry)
    .await?;
    match view {
        None => Ok(Readiness::NoActivation),
        Some(text) => Readiness::from_view(&text).ok_or_else(|| {
            ActivationRegistryError(sqlx::Error::Protocol(
                "unknown Sending Activation readiness".to_owned(),
            ))
        }),
    }
}

/// A Sending Connection as Worker loaded it at startup.
#[derive(Debug)]
pub struct LoadedConnection {
    /// The canonical non-secret settings, as published in the catalog.
    pub settings: Value,
    /// The SMTP password. A connection without a secret has none.
    pub password: Option<SecretString>,
}

/// A Sending Activation verdict made since the last refresh.
#[derive(Debug, Eq, PartialEq)]
pub struct Verdict {
    /// The Domain whose activation was verified.
    pub domain: String,
    /// The Instance that owns the Domain.
    pub instance_id: Uuid,
    /// The activation generation the verdict applies to.
    pub activation_generation: i64,
    /// The connection the activation names.
    pub connection: String,
    /// What the comparison found.
    pub verification: Verification,
}

/// The connection selection for one delivery batch.
#[derive(Debug, Eq, PartialEq)]
pub enum BatchActivation {
    /// The named connection matches this Worker's loaded configuration.
    Ready(String),
    /// The batch must wait until the activation is ready.
    NotReady(Readiness),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ActivationKey {
    domain: String,
    instance_id: Uuid,
    generation: i64,
    // A replacement after removal or a Domain move can start again at generation one.
    salt: String,
}

/// Compares stored Sending Activations with the connections Worker loaded.
///
/// Each generation is verified once per process, so Argon2id runs once per activation per start.
#[derive(Debug)]
pub struct ActivationVerifier {
    registry: PgPool,
    worker: Uuid,
    connections: BTreeMap<String, LoadedConnection>,
    verdicts: HashMap<ActivationKey, Verification>,
}

impl ActivationVerifier {
    /// Binds the verifier to the connections this Worker loaded and the identity it records.
    #[must_use]
    pub fn new(
        registry: PgPool,
        worker: Uuid,
        connections: BTreeMap<String, LoadedConnection>,
    ) -> Self {
        Self {
            registry,
            worker,
            connections,
            verdicts: HashMap::new(),
        }
    }

    /// Verifies every active activation, then records each verdict with a fresh `verified_at`.
    ///
    /// The returned verdicts are the ones made by this call, so the caller can report them.
    /// The write is guarded on the generation and salt, so a newer activation keeps its verdict.
    ///
    /// # Errors
    ///
    /// Returns an error when the activations or verdicts cannot be read or recorded.
    pub async fn refresh(&mut self) -> Result<Vec<Verdict>, ActivationRegistryError> {
        let rows = self.activations().await?;
        let mut made = Vec::new();
        let mut fresh = Vec::new();
        let mut recorded = Vec::with_capacity(rows.len());
        for row in &rows {
            let key = row.key();
            let verification = if let Some(known) = self.verdicts.get(&key) {
                *known
            } else {
                let verification = self.verify(row).await;
                fresh.push((key.clone(), verification));
                made.push(row.verdict(verification));
                verification
            };
            recorded.push((key, verification));
        }
        self.record(&recorded).await?;
        // Cache only what the registry holds, so a failed write is verified and reported again.
        self.verdicts.extend(fresh);
        let active: HashSet<ActivationKey> = rows.iter().map(Activation::key).collect();
        self.verdicts.retain(|key, _| active.contains(key));
        Ok(made)
    }

    /// Reads the current activation and verifies it on a cache miss before starting a batch.
    ///
    /// The optional verdict is returned only when this call verified a new generation.
    ///
    /// # Errors
    ///
    /// Returns an error when the activation or verdict cannot be read or recorded.
    pub async fn for_batch(
        &mut self,
        domain: &str,
        instance_id: Uuid,
    ) -> Result<(BatchActivation, Option<Verdict>), ActivationRegistryError> {
        let row: Option<ActivationRow> = sqlx::query_as(
            "SELECT domain, instance_id, activation_generation, connection_name,
                    connection_settings, credential_fingerprint, credential_salt
             FROM sending_activations WHERE domain = $1 AND instance_id = $2",
        )
        .bind(domain)
        .bind(instance_id)
        .fetch_optional(&self.registry)
        .await?;
        let Some(row) = row.map(Activation::from) else {
            return Ok((BatchActivation::NotReady(Readiness::NoActivation), None));
        };
        let key = row.key();
        let (verification, verdict) = if let Some(known) = self.verdicts.get(&key) {
            (*known, None)
        } else {
            let verification = self.verify(&row).await;
            if self.record(&[(key.clone(), verification)]).await? == 0 {
                return Ok((BatchActivation::NotReady(Readiness::NotVerified), None));
            }
            self.verdicts.insert(key, verification);
            (verification, Some(row.verdict(verification)))
        };
        let activation = match verification {
            Verification::Ready => BatchActivation::Ready(row.connection_name),
            other @ (Verification::MissingConnection
            | Verification::SettingsMismatch
            | Verification::SecretMismatch) => BatchActivation::NotReady(other.into()),
        };
        Ok((activation, verdict))
    }

    async fn activations(&self) -> Result<Vec<Activation>, ActivationRegistryError> {
        let rows: Vec<ActivationRow> = sqlx::query_as(
            "SELECT domain, instance_id, activation_generation, connection_name,
                    connection_settings, credential_fingerprint, credential_salt
             FROM sending_activations ORDER BY domain, instance_id",
        )
        .fetch_all(&self.registry)
        .await?;
        Ok(rows.into_iter().map(Activation::from).collect())
    }

    async fn verify(&self, activation: &Activation) -> Verification {
        let Some(connection) = self.connections.get(&activation.connection_name) else {
            return Verification::MissingConnection;
        };
        if connection.settings != activation.settings {
            return Verification::SettingsMismatch;
        }
        let Some(password) = connection.password.clone() else {
            // Only a relay connection has no secret to attest to. Any other connection without
            // a password cannot match the secret its Test Send proved.
            return if connection.settings.get("kind") == Some(&Value::from("haku_relay")) {
                Verification::Ready
            } else {
                Verification::SecretMismatch
            };
        };
        let digest = activation.digest.clone();
        let salt = activation.salt.clone();
        match tokio::task::spawn_blocking(move || secret_matches(&password, &digest, &salt)).await {
            Ok(true) => Verification::Ready,
            // A verification that cannot finish is never ready.
            Ok(false) | Err(_) => Verification::SecretMismatch,
        }
    }

    async fn record(
        &self,
        verdicts: &[(ActivationKey, Verification)],
    ) -> Result<u64, ActivationRegistryError> {
        let mut tx = self.registry.begin().await?;
        let mut recorded = 0;
        for (key, verification) in verdicts {
            recorded += sqlx::query(
                "UPDATE sending_activations SET verified_generation = $3,
                     verified_status = $4::text::sending_verification_status,
                     verified_at = clock_timestamp(), verified_worker_id = $5
                 WHERE domain = $1 AND instance_id = $2 AND activation_generation = $3
                   AND credential_salt = $6",
            )
            .bind(&key.domain)
            .bind(key.instance_id)
            .bind(key.generation)
            .bind(verification.as_str())
            .bind(self.worker)
            .bind(&key.salt)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        tx.commit().await?;
        Ok(recorded)
    }
}

struct Activation {
    domain: String,
    instance_id: Uuid,
    generation: i64,
    connection_name: String,
    settings: Value,
    digest: String,
    salt: String,
}

impl From<ActivationRow> for Activation {
    fn from(row: ActivationRow) -> Self {
        let (domain, instance_id, generation, connection_name, Json(settings), digest, salt) = row;
        Self {
            domain,
            instance_id,
            generation,
            connection_name,
            settings,
            digest,
            salt,
        }
    }
}

impl Activation {
    fn verdict(&self, verification: Verification) -> Verdict {
        Verdict {
            domain: self.domain.clone(),
            instance_id: self.instance_id,
            activation_generation: self.generation,
            connection: self.connection_name.clone(),
            verification,
        }
    }

    fn key(&self) -> ActivationKey {
        ActivationKey {
            domain: self.domain.clone(),
            instance_id: self.instance_id,
            generation: self.generation,
            salt: self.salt.clone(),
        }
    }
}

/// Checks the stored PHC digest against the secret, using the salt recorded for the activation.
///
/// A malformed digest or a salt that differs from the recorded one never matches.
fn secret_matches(password: &SecretString, digest: &str, salt: &str) -> bool {
    let Ok(hash) = PasswordHash::new(digest) else {
        return false;
    };
    let Ok(recorded_salt) = Uuid::try_parse(salt) else {
        return false;
    };
    let Some(encoded_salt) = hash.salt.as_ref() else {
        return false;
    };
    if AsRef::<[u8]>::as_ref(encoded_salt) != recorded_salt.as_bytes() {
        return false;
    }
    PasswordVerifier::verify_password(
        &Argon2::default(),
        password.expose_secret().as_bytes(),
        &hash,
    )
    .is_ok()
}
