//! Checks Submission ownership boundaries against PostgreSQL and a scripted SMTP server.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHasher};
use haku_core::delivery::{Outcome, TerminalReason};
use haku_delivery::{
    DeliveryFailure, DeliveryReason, RecipientOutcome,
    external_smtp::{ExternalSmtp, ExternalTls, SmtpCredentials, SmtpEndpoint},
};
use haku_jobs::{
    activation::{ActivationVerifier, LoadedConnection},
    retry::RetryPolicy,
    submission::{AttemptOutcome, DeliveryClaim, HandoffRecord},
    test_send::DEFAULT_INSTANCE_CLAIM_LIMIT,
};
use haku_telemetry::redact::ReplyStage;
use rustls::{RootCertStore, ServerConfig, pki_types::PrivatePkcs8KeyDer};
use serde_json::json;
use sqlx::{AssertSqlSafe, postgres::PgConnectOptions, types::Json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufStream},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use uuid::Uuid;

use super::super::{
    Checkpointed, ClaimAuthority, DeliveryQueue, Instant, PgPool, SendingConfig, SubmissionDelivery,
};

#[tokio::test]
async fn a_domain_move_before_the_batch_ends_delivery() -> Result<()> {
    with_ownership_registry(|registry| async move {
        setup_ownership_job(&registry, &["one@example.net"]).await?;
        let worker = Uuid::new_v4();
        let sending = SendingConfig::default();
        let directory = tempfile::tempdir()?;
        let verifier =
            ActivationVerifier::new(registry.clone(), worker, sending.loaded_connections(false));
        let delivery = SubmissionDelivery::new(directory.path().to_owned(), verifier, None);
        let queue = DeliveryQueue::new(
            &registry,
            worker,
            DEFAULT_INSTANCE_CLAIM_LIMIT,
            RetryPolicy::default(),
        );
        let claim = queue.claim().await?.context("the Job is not due")?;
        move_domain(&registry, Uuid::new_v4()).await?;

        delivery
            .attempt(&queue, &sending, claim, Instant::now())
            .await;

        let updates = queue.due_updates().await?;
        let [update] = updates.as_slice() else {
            anyhow::bail!("expected one status update, got {updates:?}");
        };
        let delivery = &update.recipients[0].delivery;
        assert_eq!(delivery.outcome, Outcome::ConfirmedFailed);
        assert_eq!(delivery.reason.as_deref(), Some("domain_ownership_changed"));
        assert!(delivery.outcome.needs_failure_notice());
        Ok(())
    })
    .await
}

#[tokio::test]
async fn a_domain_move_before_relay_handoff_denies_the_entire_batch() -> Result<()> {
    with_ownership_registry(|registry| async move {
        setup_ownership_job(&registry, &["one@example.net", "two@example.net"]).await?;
        let queue = DeliveryQueue::new(
            &registry,
            Uuid::new_v4(),
            DEFAULT_INSTANCE_CLAIM_LIMIT,
            RetryPolicy::default(),
        );
        let claim = queue.claim().await?.context("the Job is not due")?;
        let (batch, _) = claim.relay_batch().context("missing relay batch")?;
        assert_eq!(
            queue.record_handoff(&batch, &[0]).await?,
            HandoffRecord::Denied
        );
        move_domain(&registry, Uuid::new_v4()).await?;
        assert_eq!(
            queue.record_handoff(&batch, &[0, 1]).await?,
            HandoffRecord::DomainOwnershipLost
        );
        Ok(())
    })
    .await
}

async fn with_ownership_registry<F, Fut>(test: F) -> Result<()>
where
    F: FnOnce(PgPool) -> Fut,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
        return Ok(());
    };
    let admin = PgPool::connect(&url).await?;
    let schema = format!("worker_ownership_{}", Uuid::new_v4().simple());
    sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await?;
    let options: PgConnectOptions = url.parse()?;
    let registry =
        PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
            .await?;
    let result = tokio::spawn(test(registry.clone())).await;
    registry.close().await;
    let cleanup = sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await;
    result??;
    cleanup?;
    Ok(())
}

const SENDER_DOMAIN: &str = "ownership.example.test";
const SMTP_NAME: &str = "smtp.example.test";
const SMTP_PASSWORD: &str = "fixture-password";
const MESSAGE: &str = "Hello\r\n";
const OBJECT: &str = "0000000000000000000000000000000000000000000000000000000000000156";

#[derive(Clone, Copy)]
enum DuringData {
    Move,
    RegistryError,
}

#[tokio::test]
async fn a_domain_move_during_smtp_blocks_the_data_terminator_and_ends_delivery() -> Result<()> {
    with_ownership_registry(|registry| exercise_handoff_check(registry, DuringData::Move)).await
}

#[tokio::test]
async fn an_unavailable_handoff_check_blocks_the_terminator_and_defers_delivery() -> Result<()> {
    with_ownership_registry(|registry| exercise_handoff_check(registry, DuringData::RegistryError))
        .await
}

async fn exercise_handoff_check(registry: PgPool, change: DuringData) -> Result<()> {
    let instance = setup_ownership_job(
        &registry,
        &[
            "delivered@example.net",
            "uncertain@example.net",
            "one@example.net",
            "refused@example.net",
        ],
    )
    .await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (tls, roots) = smtp_tls()?;
    let address = listener.local_addr()?;
    let connection = insert_ownership_activation(&registry, instance, address.port()).await?;
    let worker = Uuid::new_v4();
    let now = std::time::SystemTime::now() + Duration::from_secs(1);
    let queue_at = |now| {
        DeliveryQueue::new(
            &registry,
            worker,
            DEFAULT_INSTANCE_CLAIM_LIMIT,
            RetryPolicy::default(),
        )
        .at(now)
    };
    let queue = queue_at(now);
    let claim = queue.claim().await?.context("the Job is not due")?;
    seed_earlier_attempt(&queue, &claim).await?;
    let queue = queue_at(now + RetryPolicy::default().first_delay);
    let claim = queue
        .claim()
        .await?
        .context("the Job is not due for retry")?;
    let verifier = ActivationVerifier::new(
        registry.clone(),
        worker,
        BTreeMap::from([("provider".to_owned(), connection)]),
    );
    let directory = tempfile::tempdir()?;
    let storage = directory.path().join(instance.to_string());
    std::fs::create_dir(&storage)?;
    std::fs::write(storage.join(OBJECT), MESSAGE)?;
    let delivery = SubmissionDelivery::new(directory.path().to_owned(), verifier, None);
    assert_eq!(
        delivery
            .batch_connection(&queue, &claim)
            .await
            .map_err(|error| anyhow::anyhow!("{error:?}"))?,
        "provider"
    );

    let adapter = ExternalSmtp::with_roots(
        SmtpEndpoint {
            address,
            tls_name: SMTP_NAME.try_into()?,
            ehlo_name: "worker.example.test".try_into()?,
        },
        ExternalTls::Implicit,
        SmtpCredentials::new("mailer".into(), SMTP_PASSWORD.into()),
        roots,
    );
    let authority = ClaimAuthority::new(Instant::now());
    let (outcome, received) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            delivery.exchange(&queue, &claim, &adapter, &authority),
            receive_until_handoff(&registry, listener, tls, change),
        )
    })
    .await?;
    received?;
    assert!(!authority.crossed_handoff());
    let saved = queue.checkpoint(&claim, &outcome).await?;
    assert_handoff_status(&queue, saved, change).await
}

async fn assert_handoff_status(
    queue: &DeliveryQueue<'_>,
    saved: Option<Checkpointed>,
    change: DuringData,
) -> Result<()> {
    let updates = queue.due_updates().await?;
    let [update] = updates.as_slice() else {
        anyhow::bail!("expected one status update, got {updates:?}");
    };
    let [accepted, uncertain, remaining, refused] = update.recipients.as_slice() else {
        anyhow::bail!("expected all four recipients, got {update:?}");
    };
    assert_eq!(accepted.delivery.outcome, Outcome::AcceptedByRemote);
    assert_eq!(refused.delivery.outcome, Outcome::ConfirmedFailed);
    assert_eq!(refused.delivery.smtp_code, Some(550));
    assert_eq!(refused.delivery.stage.as_deref(), Some("rcpt"));
    let (uncertain_outcome, remaining_outcome, reason, notice) = match change {
        DuringData::Move => {
            assert!(matches!(saved, Some(Checkpointed::Completed(_))));
            (
                Outcome::Unconfirmed,
                Outcome::ConfirmedFailed,
                "domain_ownership_changed",
                Some(TerminalReason::PermanentFailure),
            )
        }
        DuringData::RegistryError => {
            let Some(Checkpointed::Scheduled(retry)) = saved else {
                anyhow::bail!("expected a retry inside the window, got {saved:?}");
            };
            assert_eq!(retry.retry_delay, RetryPolicy::default().first_delay);
            assert_eq!(retry.eligible_recipients, 2);
            (
                Outcome::HandoffUnconfirmedRetrying,
                Outcome::DeferredNotReady,
                "registry_unavailable",
                None,
            )
        }
    };
    assert_eq!(uncertain.delivery.outcome, uncertain_outcome);
    assert_eq!(remaining.delivery.outcome, remaining_outcome);
    for recipient in [uncertain, remaining] {
        assert_eq!(recipient.delivery.reason.as_deref(), Some(reason));
        assert_eq!(recipient.delivery.stage.as_deref(), Some("data"));
        assert_eq!(recipient.delivery.terminal_reason, notice);
        assert_eq!(
            recipient.delivery.outcome.needs_failure_notice(),
            notice.is_some()
        );
    }
    Ok(())
}

async fn seed_earlier_attempt(queue: &DeliveryQueue<'_>, claim: &DeliveryClaim) -> Result<()> {
    assert_eq!(
        queue.record_handoff(claim, &[0, 1]).await?,
        HandoffRecord::Recorded
    );
    let outcome = AttemptOutcome::Recipients(vec![
        RecipientOutcome::Accepted,
        RecipientOutcome::Unconfirmed(DeliveryFailure {
            stage: ReplyStage::FinalReply,
            reason: DeliveryReason::Io,
            smtp_code: None,
            enhanced_status: None,
            smtp_reply_summary: None,
        }),
        RecipientOutcome::Temporary(temporary_rejection()),
        RecipientOutcome::Temporary(temporary_rejection()),
    ]);
    assert!(matches!(
        queue.checkpoint(claim, &outcome).await?,
        Some(Checkpointed::Scheduled(_))
    ));
    Ok(())
}

fn temporary_rejection() -> DeliveryFailure {
    DeliveryFailure {
        stage: ReplyStage::Rcpt,
        reason: DeliveryReason::Rejected,
        smtp_code: Some(451),
        enhanced_status: None,
        smtp_reply_summary: None,
    }
}

async fn receive_until_handoff(
    registry: &PgPool,
    listener: TcpListener,
    tls: TlsAcceptor,
    change: DuringData,
) -> Result<()> {
    let (socket, _) = listener.accept().await?;
    let mut stream = BufStream::new(tls.accept(socket).await?);
    script_envelope(&mut stream).await?;

    let mut line = String::new();
    stream.read_line(&mut line).await?;
    assert_eq!(line, "DATA\r\n");
    match change {
        DuringData::Move => move_domain(registry, Uuid::new_v4()).await?,
        DuringData::RegistryError => {
            sqlx::query(
                "CREATE OR REPLACE FUNCTION lock_sending_domain(domain_name text) RETURNS uuid
                 LANGUAGE plpgsql AS $$
                 BEGIN
                     RAISE EXCEPTION 'ownership lookup failed' USING ERRCODE = '55P03';
                 END;
                 $$",
            )
            .execute(registry)
            .await?;
        }
    }
    stream.write_all(b"354 send Message\r\n").await?;
    stream.flush().await?;
    assert_closed_without_terminator(&mut stream).await
}

async fn assert_closed_without_terminator(
    stream: &mut BufStream<TlsStream<TcpStream>>,
) -> Result<()> {
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    assert_eq!(line, MESSAGE);
    line.clear();
    let closed = stream.read_line(&mut line).await;
    match closed {
        Ok(length) => assert_eq!(length, 0, "Worker sent the DATA terminator"),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof),
    }
    assert!(line.is_empty(), "Worker sent part of a terminator");
    Ok(())
}

async fn script_envelope(stream: &mut BufStream<TlsStream<TcpStream>>) -> Result<()> {
    stream.write_all(b"220 provider.test ready\r\n").await?;
    stream.flush().await?;
    for (command, reply) in [
        (
            "EHLO worker.example.test\r\n",
            "250-provider.test\r\n250 AUTH PLAIN\r\n",
        ),
        ("AUTH PLAIN ", "235 logged in\r\n"),
        (
            "MAIL FROM:<sender@ownership.example.test>\r\n",
            "250 sender OK\r\n",
        ),
        (
            "RCPT TO:<uncertain@example.net>\r\n",
            "250 recipient OK\r\n",
        ),
        ("RCPT TO:<one@example.net>\r\n", "250 recipient OK\r\n"),
        (
            "RCPT TO:<refused@example.net>\r\n",
            "550 no such recipient\r\n",
        ),
    ] {
        let mut line = String::new();
        stream.read_line(&mut line).await?;
        assert!(line.starts_with(command), "expected {command:?}");
        stream.write_all(reply.as_bytes()).await?;
        stream.flush().await?;
    }

    Ok(())
}

fn smtp_tls() -> Result<(TlsAcceptor, RootCertStore)> {
    let identity = rcgen::generate_simple_self_signed(vec![SMTP_NAME.to_owned()])?;
    let certificate = identity.cert.der().clone();
    let mut roots = RootCertStore::empty();
    roots.add(certificate.clone())?;
    let server = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate],
            PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der()).into(),
        )?;
    Ok((TlsAcceptor::from(Arc::new(server)), roots))
}

async fn insert_ownership_activation(
    registry: &PgPool,
    instance: Uuid,
    port: u16,
) -> Result<LoadedConnection> {
    let salt = Uuid::new_v4();
    let digest = Argon2::default()
        .hash_password_with_salt(SMTP_PASSWORD.as_bytes(), salt.as_bytes())
        .map_err(|_error| anyhow::anyhow!("cannot hash the SMTP fixture password"))?
        .to_string();
    let settings = json!({
        "kind": "external_smtp", "host": SMTP_NAME, "port": port,
        "tls": "implicit_tls", "username": "mailer"
    });
    sqlx::query(
        "INSERT INTO sending_activations (domain, instance_id, connection_name, connection_kind,
             connection_settings, credential_fingerprint, credential_salt, activation_generation)
         VALUES ($1, $2, 'provider', 'external_smtp', $3, $4, $5, 1)",
    )
    .bind(SENDER_DOMAIN)
    .bind(instance)
    .bind(Json(&settings))
    .bind(digest)
    .bind(salt.simple().to_string())
    .execute(registry)
    .await?;
    Ok(LoadedConnection {
        settings,
        password: Some(SMTP_PASSWORD.into()),
    })
}

async fn setup_ownership_job(registry: &PgPool, addresses: &[&str]) -> Result<Uuid> {
    sqlx::raw_sql(
        "CREATE TABLE jobs (LIKE public.jobs INCLUDING ALL);
         CREATE TABLE completed_jobs (LIKE public.completed_jobs INCLUDING ALL);
         CREATE TABLE domains (LIKE public.domains INCLUDING ALL);
         CREATE TABLE sending_activations (LIKE public.sending_activations INCLUDING ALL);
         CREATE VIEW domain_routes AS SELECT name AS domain, instance_id FROM domains;
         CREATE FUNCTION lock_sending_domain(domain_name text) RETURNS uuid LANGUAGE sql
           AS $$ SELECT instance_id FROM domains WHERE name = domain_name FOR SHARE $$;",
    )
    .execute(registry)
    .await?;
    let (job, instance) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
        .bind(SENDER_DOMAIN)
        .bind(instance)
        .execute(registry)
        .await?;
    sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, submission_id,
                           outbox_version, message_object, message_size, envelope_sender,
                           recipients, expires_at)
         VALUES ($1, $2, $3, 'synthetic', $1::uuid::text, 1,
                 $4, $5, 'sender@ownership.example.test', $6,
                 clock_timestamp() + interval '1 day')",
    )
    .bind(job)
    .bind(instance)
    .bind(SENDER_DOMAIN)
    .bind(OBJECT)
    .bind(i64::try_from(MESSAGE.len())?)
    .bind(Json(json!({"addresses": addresses})))
    .execute(registry)
    .await?;
    Ok(instance)
}

async fn move_domain(registry: &PgPool, new_owner: Uuid) -> Result<()> {
    sqlx::query("UPDATE domains SET instance_id = $1 WHERE name = $2")
        .bind(new_owner)
        .bind(SENDER_DOMAIN)
        .execute(registry)
        .await?;
    Ok(())
}
