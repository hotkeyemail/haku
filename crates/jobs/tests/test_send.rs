//! Exercises Test Send claims and activation against PostgreSQL.

use haku_jobs::test_send::{
    CredentialFingerprint, DEFAULT_INSTANCE_CLAIM_LIMIT, StartOutcome, TestOutcome, TestQueue,
};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const SETTINGS: &str = r#"{"kind":"external_smtp","host":"smtp.example.net"}"#;

#[tokio::test]
async fn submission_completion_requires_handoff_and_releases_the_object_with_a_tombstone()
-> Result<()> {
    use haku_delivery::RecipientOutcome;
    use haku_jobs::{
        retry::RetryPolicy,
        submission::{AttemptOutcome, Checkpointed, DeliveryQueue, HandoffRecord},
    };

    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                           outbox_version, message_object, message_size, envelope_sender,
                           recipients, expires_at)
         VALUES ($1, $2, $3, 'synthetic', $1::uuid::text, 7, 'object', 12,
                 'from@jobs.example.test', jsonb_build_object('addresses', jsonb_build_array('one@example.net', 'two@example.net')),
                 clock_timestamp() + interval '15 minutes')",
    )
    .bind(id)
    .bind(fixture.instance)
    .bind(&fixture.domain)
    .execute(&fixture.registry)
    .await?;
    let queue = DeliveryQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
        RetryPolicy::default(),
    );
    let claim = queue.claim().await?.ok_or("Submission was not claimed")?;
    assert_eq!(claim.job_id, id);
    assert_eq!(claim.recipients, ["one@example.net", "two@example.net"]);
    let delivered = AttemptOutcome::Recipients(vec![RecipientOutcome::Accepted; 2]);
    assert!(queue.checkpoint(&claim, &delivered).await?.is_none());
    assert_eq!(
        queue.record_handoff(&claim, &[0, 1]).await?,
        HandoffRecord::Recorded
    );
    assert_eq!(
        queue.record_handoff(&claim, &[0]).await?,
        HandoffRecord::Denied
    );
    sqlx::query("UPDATE jobs SET claim_expires_at = clock_timestamp() WHERE job_id = $1")
        .bind(id)
        .execute(&fixture.registry)
        .await?;
    assert!(matches!(
        queue.checkpoint(&claim, &delivered).await?,
        Some(Checkpointed::Completed(_))
    ));
    assert!(matches!(
        queue.checkpoint(&claim, &delivered).await?,
        Some(Checkpointed::Repeated)
    ));
    assert!(queue.claim().await?.is_none());

    let (version, released, outcome): (i64, bool, String) = sqlx::query_as(
        "SELECT c.outbox_version, j.message_object IS NULL AND j.possible_handoff IS NULL,
                j.recipients #>> '{progress,1,outcome}'
         FROM jobs j JOIN completed_jobs c USING (job_id) WHERE j.job_id = $1",
    )
    .bind(id)
    .fetch_one(&fixture.registry)
    .await?;
    assert_eq!(
        (version, released, outcome.as_str()),
        (7, true, "accepted_by_remote")
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn takeover_fences_the_old_worker_and_keeps_uncertainty() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let claim = queue.claim().await?.ok_or("queued Test Send")?;
    assert_eq!(claim.generation, 1);
    let fingerprint = Fixture::fingerprint()?;
    assert_eq!(
        queue.start(&claim, &fingerprint).await?,
        StartOutcome::Started
    );
    assert!(queue.record_handoff(&claim, &[0]).await?);
    fixture.expire_claim().await?;
    assert!(!queue.renew(&claim).await?);
    assert!(!queue.record_handoff(&claim, &[0]).await?);
    let recovered = queue.recover().await?;
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        (
            recovered[0].claim_generation,
            recovered[0].delivery_uncertain
        ),
        (claim.generation, true)
    );
    assert!(
        !queue
            .checkpoint(&claim, TestOutcome::Passed(fingerprint))
            .await?
    );
    assert!(queue.claim().await?.is_none());
    assert_eq!(
        fixture.result().await?,
        ("interrupted".to_owned(), false, true, None)
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn domain_move_before_checkpoint_preserves_the_pass_without_activating() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let claim = queue.claim().await?.ok_or("queued Test Send")?;
    let fingerprint = Fixture::fingerprint()?;
    assert_eq!(
        queue.start(&claim, &fingerprint).await?,
        StartOutcome::Started
    );
    assert!(queue.record_handoff(&claim, &[0]).await?);
    fixture.move_domain().await?;
    assert!(
        queue
            .checkpoint(&claim, TestOutcome::Passed(fingerprint))
            .await?
    );
    assert_eq!(
        fixture.result().await?,
        (
            "passed".to_owned(),
            false,
            false,
            Some("domain_ownership_changed".to_owned())
        )
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn domain_move_before_start_fails_the_test_as_an_ownership_change() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let claim = queue.claim().await?.ok_or("queued Test Send")?;
    fixture.move_domain().await?;
    let started = queue.start(&claim, &Fixture::fingerprint()?).await?;
    assert_eq!(started, StartOutcome::OwnershipChanged);
    let refusal = started.refusal().ok_or("a refused start has an outcome")?;
    assert!(queue.checkpoint(&claim, refusal).await?);
    assert_eq!(
        fixture.failure().await?,
        (
            "failed".to_owned(),
            Some("domain_ownership_changed".to_owned())
        )
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn an_expired_claim_cannot_start_and_stays_a_lost_claim() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let claim = queue.claim().await?.ok_or("queued Test Send")?;
    fixture.expire_claim().await?;
    let started = queue.start(&claim, &Fixture::fingerprint()?).await?;
    assert_eq!(started, StartOutcome::ClaimLost);
    let refusal = started.refusal().ok_or("a refused start has an outcome")?;
    assert!(!queue.checkpoint(&claim, refusal).await?);
    assert_eq!(fixture.failure().await?, ("queued".to_owned(), None));
    let recovered = queue.recover().await?;
    assert_eq!(
        recovered.first().map(|test| test.test_id),
        Some(claim.test_id)
    );
    assert_eq!(
        fixture.failure().await?,
        ("interrupted".to_owned(), Some("claim_lost".to_owned()))
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn checkpoint_after_expiry_can_activate_if_the_claim_was_not_recovered() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let claim = queue.claim().await?.ok_or("queued Test Send")?;
    let fingerprint = Fixture::fingerprint()?;
    assert_eq!(
        queue.start(&claim, &fingerprint).await?,
        StartOutcome::Started
    );
    assert!(queue.renew(&claim).await?);
    assert!(queue.record_handoff(&claim, &[0]).await?);
    fixture.expire_claim().await?;
    assert!(
        queue
            .checkpoint(&claim, TestOutcome::Passed(fingerprint.clone()))
            .await?
    );
    assert!(
        queue
            .checkpoint(&claim, TestOutcome::Passed(fingerprint))
            .await?
    );
    assert_eq!(
        fixture.result().await?,
        ("passed".to_owned(), true, false, None)
    );
    let activation: (i64, i64, String, Uuid, bool) = sqlx::query_as(
        "SELECT activation_generation, verified_generation, verified_status::text,
                verified_worker_id, verified_at IS NOT NULL
         FROM sending_activations WHERE domain = $1 AND instance_id = $2",
    )
    .bind(&fixture.domain)
    .bind(fixture.instance)
    .fetch_one(&fixture.registry)
    .await?;
    assert_eq!(activation, (1, 1, "ready".to_owned(), fixture.worker, true));
    fixture.cleanup().await
}

#[tokio::test]
async fn credential_or_generation_changes_prevent_activation() -> Result<()> {
    for changed in ["candidate_changed", "activation_generation_changed"] {
        let Some(fixture) = Fixture::new().await? else {
            return Ok(());
        };
        let queue = TestQueue::new(
            &fixture.registry,
            fixture.worker,
            DEFAULT_INSTANCE_CLAIM_LIMIT,
        );
        let claim = queue.claim().await?.ok_or("queued Test Send")?;
        let fingerprint = Fixture::fingerprint()?;
        assert_eq!(
            queue.start(&claim, &fingerprint).await?,
            StartOutcome::Started
        );
        assert!(queue.record_handoff(&claim, &[0]).await?);
        if changed == "candidate_changed" {
            sqlx::query("UPDATE test_send_results SET credential_fingerprint = 'different'")
                .execute(&fixture.registry)
                .await?;
        } else {
            sqlx::query(
                "INSERT INTO sending_activations (domain, instance_id, connection_name,
                    connection_kind, connection_settings, credential_fingerprint, credential_salt,
                    activation_generation)
                 VALUES ($1, $2, 'existing', 'external_smtp', '{}', 'digest', 'salt', 1)",
            )
            .bind(&fixture.domain)
            .bind(fixture.instance)
            .execute(&fixture.registry)
            .await?;
        }
        assert!(
            queue
                .checkpoint(&claim, TestOutcome::Passed(fingerprint))
                .await?
        );
        assert_eq!(
            fixture.result().await?,
            ("passed".to_owned(), false, false, Some(changed.to_owned()))
        );
        fixture.cleanup().await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_instance_being_claimed_elsewhere_does_not_hold_up_the_others() -> Result<()> {
    let Some(fixture) = Fixture::new().await? else {
        return Ok(());
    };
    let queue = TestQueue::new(
        &fixture.registry,
        fixture.worker,
        DEFAULT_INSTANCE_CLAIM_LIMIT,
    );
    let later = Uuid::new_v4();
    fixture
        .insert_test(later, fixture.other_instance, "other.example.test")
        .await?;
    // Another claim allocator holds the Instance whose Test Send is due first.
    let mut allocator = fixture.registry.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::uuid::text, 147))")
        .bind(fixture.instance)
        .execute(&mut *allocator)
        .await?;

    let claim = queue
        .claim()
        .await?
        .ok_or("the other Instance's Test Send")?;
    assert_eq!(claim.test_id, later);
    assert!(queue.claim().await?.is_none());

    allocator.rollback().await?;
    let claim = queue.claim().await?.ok_or("the first Test Send")?;
    assert_eq!(claim.test_id, fixture.test_id);
    fixture.cleanup().await
}

struct Fixture {
    registry: PgPool,
    instance: Uuid,
    other_instance: Uuid,
    worker: Uuid,
    test_id: Uuid,
    domain: String,
}

impl Fixture {
    async fn new() -> Result<Option<Self>> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(None);
        };
        let registry = PgPool::connect(&url).await?;
        // Each test isolates its queue and catalog while using the production migrations.
        let schema = format!("test_send_{}", Uuid::new_v4().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&registry)
            .await?;
        let options: sqlx::postgres::PgConnectOptions = url.parse()?;
        let scoped =
            PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
                .await?;
        for table in [
            "instances",
            "domains",
            "sending_catalog",
            "sending_activations",
            "test_send_results",
            "jobs",
            "completed_jobs",
        ] {
            sqlx::query(AssertSqlSafe(format!(
                "CREATE TABLE {table} (LIKE public.{table} INCLUDING ALL)"
            )))
            .execute(&scoped)
            .await?;
        }
        sqlx::query(
            "CREATE FUNCTION lock_sending_domain(domain_name text) RETURNS uuid LANGUAGE sql
             AS $$ SELECT instance_id FROM domains WHERE name = domain_name FOR SHARE $$",
        )
        .execute(&scoped)
        .await?;
        let fixture = Self {
            registry: scoped,
            instance: Uuid::new_v4(),
            other_instance: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            test_id: Uuid::new_v4(),
            domain: "jobs.example.test".to_owned(),
        };
        fixture.insert_job().await?;
        Ok(Some(fixture))
    }

    async fn insert_job(&self) -> Result<()> {
        sqlx::query("INSERT INTO instances (id) VALUES ($1), ($2)")
            .bind(self.instance)
            .bind(self.other_instance)
            .execute(&self.registry)
            .await?;
        sqlx::query(
            "INSERT INTO sending_catalog (connections, assignments, worker_id, refreshed_at)
             VALUES (jsonb_build_object('provider', $1::jsonb), '{}', $2, clock_timestamp())",
        )
        .bind(SETTINGS)
        .bind(self.worker)
        .execute(&self.registry)
        .await?;
        self.insert_test(self.test_id, self.instance, &self.domain)
            .await
    }

    /// Queues a Test Send of a Domain that the Instance owns.
    async fn insert_test(&self, test_id: Uuid, instance: Uuid, domain: &str) -> Result<()> {
        sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
            .bind(domain)
            .bind(instance)
            .execute(&self.registry)
            .await?;
        sqlx::query(
            "INSERT INTO test_send_results (test_id, domain, instance_id, connection_name,
                                            connection_kind, connection_settings)
             VALUES ($1, $2, $3, 'provider', 'external_smtp', $4::jsonb)",
        )
        .bind(test_id)
        .bind(domain)
        .bind(instance)
        .bind(SETTINGS)
        .execute(&self.registry)
        .await?;
        sqlx::query(
            "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, test_id, message_object,
                               message_size, envelope_sender, recipients, expires_at)
             VALUES ($1, $2, $3, 'synthetic', $1, 'object', 12, 'from@jobs.example.test',
                     '[\"one@example.net\"]', clock_timestamp() + interval '15 minutes')",
        ).bind(test_id).bind(instance).bind(domain).execute(&self.registry).await?;
        Ok(())
    }

    async fn move_domain(&self) -> Result<()> {
        sqlx::query("UPDATE domains SET instance_id = $1 WHERE name = $2")
            .bind(self.other_instance)
            .bind(&self.domain)
            .execute(&self.registry)
            .await?;
        Ok(())
    }

    async fn failure(&self) -> Result<(String, Option<String>)> {
        Ok(sqlx::query_as(
            "SELECT state::text, failure_reason FROM test_send_results WHERE test_id = $1",
        )
        .bind(self.test_id)
        .fetch_one(&self.registry)
        .await?)
    }

    async fn expire_claim(&self) -> Result<()> {
        sqlx::query("UPDATE jobs SET claim_expires_at = clock_timestamp() WHERE job_id = $1")
            .bind(self.test_id)
            .execute(&self.registry)
            .await?;
        Ok(())
    }

    fn fingerprint() -> Result<CredentialFingerprint> {
        Ok(CredentialFingerprint {
            digest: "fixture-argon2id-digest".to_owned(),
            salt: "test-salt".to_owned(),
            settings: serde_json::from_str(SETTINGS)?,
        })
    }

    async fn result(&self) -> Result<(String, bool, bool, Option<String>)> {
        Ok(sqlx::query_as(
            "SELECT state::text, activated, delivery_uncertain, activation_failure_reason
             FROM test_send_results WHERE test_id = $1",
        )
        .bind(self.test_id)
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
