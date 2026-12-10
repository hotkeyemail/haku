//! Exercises Sending Activation verification and readiness against PostgreSQL.

use std::collections::BTreeMap;

use argon2::{Argon2, PasswordHasher};
use haku_jobs::activation::{
    ActivationVerifier, BatchActivation, LoadedConnection, Readiness, Verdict, Verification,
    readiness,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const PASSWORD: &str = "current-smtp-password";
const DOMAIN: &str = "activation.example.test";

fn settings() -> Value {
    json!({
        "kind": "external_smtp", "host": "smtp.example.test", "port": 587,
        "tls": "starttls", "username": "mailer"
    })
}

fn loaded(password: &str) -> BTreeMap<String, LoadedConnection> {
    BTreeMap::from([(
        "provider".to_owned(),
        LoadedConnection {
            settings: settings(),
            password: Some(SecretString::from(password.to_owned())),
        },
    )])
}

/// Hashes the secret the way Worker's Test Send does, returning the digest and the stored salt.
fn credential(password: &str) -> Result<(String, String)> {
    let salt = Uuid::new_v4();
    let digest = Argon2::default()
        .hash_password_with_salt(password.as_bytes(), salt.as_bytes())?
        .to_string();
    Ok((digest, salt.simple().to_string()))
}

#[tokio::test]
async fn a_domain_without_an_activation_is_not_ready() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::NoActivation
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn moving_a_domain_voids_its_activation_even_if_it_returns() -> Result<()> {
    let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
        return Ok(());
    };
    let registry = PgPool::connect(&url).await?;
    // Use the migrated Registry's trigger. The fixture stays invisible to other Workers.
    let mut tx = registry.begin().await?;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let domain = format!("move-{}.example.test", Uuid::new_v4().simple());
    sqlx::query("INSERT INTO instances (id) VALUES ($1), ($2)")
        .bind(first)
        .bind(second)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
        .bind(&domain)
        .bind(first)
        .execute(&mut *tx)
        .await?;
    let (digest, salt) = credential(PASSWORD)?;
    sqlx::query(
        "INSERT INTO sending_activations (domain, instance_id, connection_name, connection_kind,
             connection_settings, credential_fingerprint, credential_salt, activation_generation,
             verified_generation, verified_status)
         VALUES ($1, $2, 'provider', 'external_smtp', $3, $4, $5, 1, 1, 'ready')",
    )
    .bind(&domain)
    .bind(first)
    .bind(sqlx::types::Json(settings()))
    .bind(digest)
    .bind(salt)
    .execute(&mut *tx)
    .await?;

    for (owner, expected) in [(first, Some("ready")), (second, None), (first, None)] {
        sqlx::query("UPDATE domains SET instance_id = $1 WHERE name = $2")
            .bind(owner)
            .bind(&domain)
            .execute(&mut *tx)
            .await?;
        let readiness: Option<String> = sqlx::query_scalar(
            "SELECT s.readiness FROM domain_routes r JOIN sending_readiness s
               USING (domain, instance_id) WHERE r.domain = $1",
        )
        .bind(&domain)
        .fetch_optional(&mut *tx)
        .await?;
        assert_eq!(readiness.as_deref(), expected, "owner {owner}");
    }
    tx.rollback().await?;
    Ok(())
}

#[tokio::test]
async fn a_recreated_activation_does_not_inherit_the_previous_verdict() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(loaded(PASSWORD));
    verifier.refresh().await?;
    sqlx::query("DELETE FROM sending_activations")
        .execute(&fixture.registry)
        .await?;
    fixture
        .insert_activation(1, "rotated-smtp-password")
        .await?;
    let (decision, _) = verifier.for_batch(DOMAIN, fixture.instance).await?;
    assert_eq!(
        decision,
        BatchActivation::NotReady(Readiness::SecretMismatch)
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn an_activation_is_not_verified_until_its_current_generation_is_verified() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::NotVerified
    );
    fixture.record_verification(1, "ready", 0).await?;
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::Ready
    );
    // A verdict from an older generation never makes a newer one ready.
    fixture.bump_generation(2, PASSWORD).await?;
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::NotVerified
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_stale_verification_of_the_current_generation_stays_ready() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    fixture.record_verification(1, "ready", 600).await?;
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::Ready
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn refresh_verifies_a_matching_activation_and_records_its_timestamp() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(loaded(PASSWORD));

    let made = verifier.refresh().await?;
    assert_eq!(made, [fixture.verdict(1, Verification::Ready)]);
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::Ready
    );
    let first = fixture.verified_at().await?;

    // A later refresh of an unchanged generation makes no new verdict but moves verified_at.
    assert_eq!(verifier.refresh().await?, Vec::new());
    assert!(fixture.verified_at().await? > first);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_batch_verifies_a_new_generation_using_the_same_cache_as_the_refresh() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(loaded(PASSWORD));
    verifier.refresh().await?;
    fixture.bump_generation(2, "rotated-smtp-password").await?;
    let (decision, verdict) = verifier.for_batch(DOMAIN, fixture.instance).await?;
    assert_eq!(
        decision,
        BatchActivation::NotReady(Readiness::SecretMismatch)
    );
    assert_eq!(
        verdict,
        Some(fixture.verdict(2, Verification::SecretMismatch))
    );
    assert_eq!(verifier.refresh().await?, Vec::new());
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::SecretMismatch
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_changed_secret_is_a_secret_mismatch() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(loaded("rotated-smtp-password"));

    assert_eq!(
        verifier.refresh().await?,
        [fixture.verdict(1, Verification::SecretMismatch)]
    );
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::SecretMismatch
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn an_external_smtp_connection_without_a_password_is_a_secret_mismatch() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(BTreeMap::from([(
        "provider".to_owned(),
        LoadedConnection {
            settings: settings(),
            password: None,
        },
    )]));

    assert_eq!(
        verifier.refresh().await?,
        [fixture.verdict(1, Verification::SecretMismatch)]
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_salt_that_differs_from_the_stored_digest_is_a_secret_mismatch() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    fixture
        .set_salt(&Uuid::new_v4().simple().to_string())
        .await?;
    let mut verifier = fixture.verifier(loaded(PASSWORD));

    assert_eq!(
        verifier.refresh().await?,
        [fixture.verdict(1, Verification::SecretMismatch)]
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn changed_settings_are_a_settings_mismatch() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut changed = loaded(PASSWORD);
    if let Some(connection) = changed.get_mut("provider") {
        connection.settings = json!({
            "kind": "external_smtp", "host": "smtp.example.test", "port": 465,
            "tls": "implicit_tls", "username": "mailer"
        });
    }
    let mut verifier = fixture.verifier(changed);

    assert_eq!(
        verifier.refresh().await?,
        [fixture.verdict(1, Verification::SettingsMismatch)]
    );
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::SettingsMismatch
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_removed_connection_is_a_missing_connection() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(BTreeMap::new());

    assert_eq!(
        verifier.refresh().await?,
        [fixture.verdict(1, Verification::MissingConnection)]
    );
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::MissingConnection
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn a_new_generation_is_verified_once_and_older_verdicts_are_dropped() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    fixture.insert_activation(1, PASSWORD).await?;
    let mut verifier = fixture.verifier(loaded(PASSWORD));
    assert_eq!(verifier.refresh().await?.len(), 1);

    // A new generation with a rotated secret is verified as its own verdict, once.
    fixture.bump_generation(2, "rotated-smtp-password").await?;
    assert_eq!(
        verifier.refresh().await?,
        [fixture.verdict(2, Verification::SecretMismatch)]
    );
    assert_eq!(verifier.refresh().await?, Vec::new());
    assert_eq!(
        readiness(&fixture.registry, DOMAIN, fixture.instance).await?,
        Readiness::SecretMismatch
    );
    fixture.cleanup().await
}

struct Fixture {
    registry: PgPool,
    instance: Uuid,
    worker: Uuid,
}

impl Fixture {
    async fn new() -> Result<Option<Self>> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(None);
        };
        let registry = PgPool::connect(&url).await?;
        // Each test isolates its activations while using the production view definition.
        let schema = format!("activation_{}", Uuid::new_v4().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&registry)
            .await?;
        let options: sqlx::postgres::PgConnectOptions = url.parse()?;
        let scoped =
            PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
                .await?;
        for table in ["instances", "domains", "sending_activations"] {
            sqlx::query(AssertSqlSafe(format!(
                "CREATE TABLE {table} (LIKE public.{table} INCLUDING ALL)"
            )))
            .execute(&scoped)
            .await?;
        }
        let definition: String =
            sqlx::query_scalar("SELECT pg_get_viewdef('public.sending_readiness'::regclass)")
                .fetch_one(&registry)
                .await?;
        sqlx::query(AssertSqlSafe(format!(
            "CREATE VIEW sending_readiness AS {definition}"
        )))
        .execute(&scoped)
        .await?;
        let fixture = Self {
            registry: scoped,
            instance: Uuid::new_v4(),
            worker: Uuid::new_v4(),
        };
        sqlx::query("INSERT INTO instances (id) VALUES ($1)")
            .bind(fixture.instance)
            .execute(&fixture.registry)
            .await?;
        sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
            .bind(DOMAIN)
            .bind(fixture.instance)
            .execute(&fixture.registry)
            .await?;
        Ok(Some(fixture))
    }

    fn verifier(&self, connections: BTreeMap<String, LoadedConnection>) -> ActivationVerifier {
        ActivationVerifier::new(self.registry.clone(), self.worker, connections)
    }

    fn verdict(&self, generation: i64, verification: Verification) -> Verdict {
        Verdict {
            domain: DOMAIN.to_owned(),
            instance_id: self.instance,
            activation_generation: generation,
            connection: "provider".to_owned(),
            verification,
        }
    }

    /// Stores an activation the way a passing Test Send does, with the secret's digest and salt.
    async fn insert_activation(&self, generation: i64, password: &str) -> Result<()> {
        let (digest, salt) = credential(password)?;
        sqlx::query(
            "INSERT INTO sending_activations (domain, instance_id, connection_name, connection_kind,
                 connection_settings, credential_fingerprint, credential_salt, activation_generation)
             VALUES ($1, $2, 'provider', 'external_smtp', $3, $4, $5, $6)",
        )
        .bind(DOMAIN)
        .bind(self.instance)
        .bind(sqlx::types::Json(settings()))
        .bind(digest)
        .bind(salt)
        .bind(generation)
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    /// Moves the activation to a new generation with a new credential, keeping old verdicts.
    async fn bump_generation(&self, generation: i64, password: &str) -> Result<()> {
        let (digest, salt) = credential(password)?;
        sqlx::query(
            "UPDATE sending_activations SET activation_generation = $1,
                 credential_fingerprint = $2, credential_salt = $3",
        )
        .bind(generation)
        .bind(digest)
        .bind(salt)
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    async fn set_salt(&self, salt: &str) -> Result<()> {
        sqlx::query("UPDATE sending_activations SET credential_salt = $1")
            .bind(salt)
            .execute(&self.registry)
            .await?;
        Ok(())
    }

    /// Records a verdict as Worker would, `age_seconds` ago.
    async fn record_verification(
        &self,
        generation: i64,
        status: &str,
        age_seconds: i32,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE sending_activations SET verified_generation = $1,
                 verified_status = $2::text::sending_verification_status,
                 verified_at = clock_timestamp() - make_interval(secs => $3), verified_worker_id = $4",
        )
        .bind(generation)
        .bind(status)
        .bind(age_seconds)
        .bind(self.worker)
        .execute(&self.registry)
        .await?;
        Ok(())
    }

    /// The recorded verification time, in microseconds since the epoch.
    async fn verified_at(&self) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT (extract(epoch FROM verified_at) * 1000000)::bigint
             FROM sending_activations WHERE domain = $1",
        )
        .bind(DOMAIN)
        .fetch_one(&self.registry)
        .await?)
    }

    async fn cleanup(self) -> Result<()> {
        let schema: String = sqlx::query_scalar("SELECT current_schema()::text")
            .fetch_one(&self.registry)
            .await?;
        sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&self.registry)
            .await?;
        Ok(())
    }
}
