//! Durable acceptance against a real Instance Database, Message Storage and Platform Registry.

use std::{
    io,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use anyhow::{Context, Result};
use haku_core::submission::{SubmissionOutcome, SubmissionRejection};
use haku_storage::{InstanceDatabases, MessageStorage, SendingLimits};
use sqlx::{AssertSqlSafe, Connection, PgPool, SqliteConnection, postgres::PgConnectOptions};
use tempfile::TempDir;
use uuid::Uuid;

use super::*;

const DOMAIN: &str = "example.test";
const ADDRESS: &str = "mail@example.test";
const NOW: i64 = 1_798_000_000;
const MESSAGE: &[u8] = b"From: mail@example.test\r\nBcc: blind@external.test\r\n\r\nsynthetic\xff";

const SIGNING_KEK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[tokio::test]
async fn a_signed_submission_survives_selector_demotion_before_commit() -> Result<()> {
    let Some(mut fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (kek, public_key) = fixture.activate_signing_selector().await?;
    fixture
        .compute
        .databases
        .dkim_set_mode(
            fixture.instance,
            DOMAIN,
            haku_storage::DkimMode::HakuManaged,
            kek.id(),
            NOW,
            0,
        )
        .await?;
    fixture.compute.dkim = crate::dkim::configured_for_test(Some(
        haku_auth::dkim::KeyEncryptionKey::from_hex(SIGNING_KEK)?,
    ));

    let id = Uuid::from_u128(1).into();
    let recipients = ["blind@external.test".parse()?];
    let envelope = || SubmissionEnvelope {
        instance_id: fixture.instance,
        mail_account_id: &account,
        id,
        sender: ADDRESS,
        recipients: &recipients,
    };
    // Hold the registry operation that follows the durable Message Object write.
    let mut registry_lock = fixture.compute.registry.begin().await?;
    sqlx::query("LOCK TABLE instance_outbox_flags IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *registry_lock)
        .await?;
    let (outcome, demotion) = tokio::join!(
        fixture
            .compute
            .accept_submission(envelope(), MESSAGE, "", NOW),
        async {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while !fixture.message_directory().is_dir() || fixture.message_object_count()? == 0
                {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                Ok::<_, anyhow::Error>(())
            })
            .await??;
            fixture
                .compute
                .databases
                .dkim_set_mode(
                    fixture.instance,
                    DOMAIN,
                    haku_storage::DkimMode::ProviderManaged,
                    kek.id(),
                    NOW + 1,
                    0,
                )
                .await?;
            registry_lock.commit().await?;
            Ok::<_, anyhow::Error>(())
        },
    );
    demotion?;
    assert_eq!(outcome, Ok(SubmissionOutcome::Accepted(id)));
    assert_eq!(
        fixture
            .compute
            .accept_submission(envelope(), MESSAGE, "", NOW + 1)
            .await,
        Ok(SubmissionOutcome::Accepted(id))
    );
    assert_eq!(fixture.committed().await?, 1);
    assert_eq!(fixture.message_object_count()?, 1);
    let mut sqlite = fixture.sqlite().await?;
    let (key, size, has_8bit_body): (String, i64, bool) =
        sqlx::query_as("SELECT message_object, message_size, has_8bit_body FROM submissions")
            .fetch_one(&mut sqlite)
            .await?;
    let bytes = fixture
        .compute
        .message_storage
        .get(fixture.instance, &key.parse()?)
        .await?;
    assert_signed_without_bcc(&bytes, &public_key).await?;
    assert_eq!(size, i64::try_from(bytes.len())?);
    assert!(has_8bit_body);
    fixture.cleanup().await
}

/// Asserts that `bytes` is the signed copy of [`MESSAGE`], without its Bcc header.
async fn assert_signed_without_bcc(bytes: &[u8], public_key: &[u8]) -> Result<()> {
    use haku_auth::dkim::testing::{DkimResult, verify};

    assert!(bytes.starts_with(b"DKIM-Signature: "));
    assert!(bytes.ends_with(b"From: mail@example.test\r\n\r\nsynthetic\xff\r\n"));
    assert!(
        !bytes
            .windows(4)
            .any(|window| window.eq_ignore_ascii_case(b"Bcc:"))
    );
    let verification = verify(bytes, "mail", DOMAIN, public_key)
        .await
        .map_err(|error| anyhow::anyhow!(error))?;
    assert_eq!(verification.result, DkimResult::Pass);
    assert!(
        verification
            .signed_headers
            .iter()
            .all(|name| !name.eq_ignore_ascii_case("Bcc"))
    );
    Ok(())
}

#[tokio::test]
async fn relay_refuses_unusable_selectors_before_writing_a_message_object() -> Result<()> {
    let Some(mut fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    sqlx::query("UPDATE sending_activations SET connection_kind = 'haku_relay'")
        .execute(&fixture.compute.registry)
        .await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let recipients = ["blind@external.test".parse()?];
    let accept = async |fixture: &Fixture| {
        let envelope = SubmissionEnvelope {
            instance_id: fixture.instance,
            mail_account_id: &account,
            id: Uuid::from_u128(1).into(),
            sender: ADDRESS,
            recipients: &recipients,
        };
        fixture
            .compute
            .accept_submission(envelope, MESSAGE, "", NOW)
            .await
    };

    assert_eq!(
        accept(&fixture).await,
        Err(SubmissionRejection::DkimNoActiveSelector)
    );
    fixture.activate_signing_selector().await?;
    fixture.compute.dkim = crate::dkim::configured_for_test(Some(
        haku_auth::dkim::KeyEncryptionKey::from_hex(&"ab".repeat(32))?,
    ));
    assert_eq!(
        accept(&fixture).await,
        Err(SubmissionRejection::DkimKekMismatch)
    );
    assert_eq!(fixture.committed().await?, 0);
    assert!(!fixture.message_directory().exists());
    fixture.cleanup().await
}

#[tokio::test]
async fn refuses_a_signature_that_expands_the_message_beyond_the_growth_allowance() -> Result<()> {
    let Some(mut fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (kek, _public_key) = fixture.activate_signing_selector().await?;
    fixture
        .compute
        .databases
        .dkim_set_mode(
            fixture.instance,
            DOMAIN,
            haku_storage::DkimMode::HakuManaged,
            kek.id(),
            NOW,
            0,
        )
        .await?;
    fixture.compute.dkim = crate::dkim::configured_for_test(Some(kek));
    let source = format!(
        "From: {ADDRESS}\r\n{}\r\ncontents\r\n",
        "Subject: synthetic\r\n".repeat(1200)
    );
    let outcome = fixture
        .compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id: Uuid::from_u128(1).into(),
                sender: ADDRESS,
                recipients: &["blind@external.test".parse()?],
            },
            source.as_bytes(),
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Err(SubmissionRejection::TooLarge));
    assert_eq!(fixture.committed().await?, 0);
    assert!(!fixture.message_directory().exists());
    fixture.cleanup().await
}

#[tokio::test]
async fn smtp_rejection_logs_use_stable_snake_case_reasons() -> Result<()> {
    use tracing::instrument::WithSubscriber as _;

    let (directory, compute) = crate::delivery::tests::test_compute(1).await?;
    let log_file = directory.path().join("submission.log");
    let subscriber = tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_writer(std::fs::File::create(&log_file)?)
        .finish();

    let mut headers = HeaderMap::new();
    let submission = SmtpSubmission {
        submission_id: Uuid::from_u128(1).into(),
        mail_account: haku_contract::MailAccountAccess {
            instance_id: Uuid::from_u128(2).to_string(),
            mail_account_id: Uuid::from_u128(3).simple().to_string(),
        },
        sender: ADDRESS.to_owned(),
        recipients: vec!["recipient@external.test".parse()?],
        client_ip: "192.0.2.1".parse()?,
        helo: "client.example.test".to_owned(),
        received_by: "mx.example.test".to_owned(),
    };
    headers.insert(
        SUBMISSION_ENVELOPE_HEADER,
        serde_json::to_string(&submission)?.parse()?,
    );
    headers.insert(RECEIVED_WITH_HEADER, "ESMTPSA".parse()?);
    let Json(outcome) = submit_smtp(State(compute), headers, Body::from(MESSAGE))
        .with_subscriber(subscriber)
        .await
        .map_err(|status| anyhow::anyhow!("Submission handler returned {status}"))?;
    assert_eq!(
        outcome,
        SubmissionOutcome::Rejected(SubmissionRejection::TooLarge)
    );
    let event: serde_json::Value = serde_json::from_slice(&std::fs::read(log_file)?)?;
    assert_eq!(event["event"], "submission.rejected");
    assert_eq!(event["reason"], "too_large");
    Ok(())
}

#[tokio::test]
async fn a_bare_line_ending_is_refused_before_anything_is_stored() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    for source in [
        &b"From: mail@example.test\r\n\r\nbody\n.\r\nMAIL FROM:<a@b.test>\r\n"[..],
        &b"From: mail@example.test\nSubject: hi\r\n\r\nbody\r\n"[..],
        &b"From: mail@example.test\r\n\r\nbody\r.\r\n"[..],
    ] {
        let outcome = fixture
            .compute
            .accept_submission(
                SubmissionEnvelope {
                    instance_id: fixture.instance,
                    mail_account_id: &account,
                    id: Uuid::from_u128(1).into(),
                    sender: ADDRESS,
                    recipients: &["blind@external.test".parse()?],
                },
                source,
                "",
                NOW,
            )
            .await;
        assert_eq!(outcome, Err(SubmissionRejection::BareLineEnding));
    }
    assert_eq!(fixture.committed().await?, 0);
    assert!(!fixture.message_directory().exists());
    fixture.cleanup().await
}

#[tokio::test]
async fn readiness_and_message_durability_precede_acceptance() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    let address: EmailAddress = ADDRESS.parse()?;
    let account = fixture.mail_account(&address).await?;
    let id = Uuid::from_u128(1).into();
    let recipients = ["blind@external.test".parse()?];
    let envelope = || SubmissionEnvelope {
        instance_id: fixture.instance,
        mail_account_id: &account,
        id,
        sender: ADDRESS,
        recipients: &recipients,
    };
    let accept = || {
        fixture
            .compute
            .accept_submission(envelope(), MESSAGE, "", NOW)
    };

    assert_eq!(accept().await, Err(SubmissionRejection::NoActivation));
    assert_eq!(fixture.committed().await?, 0);
    assert!(!fixture.message_directory().exists());
    fixture.activate().await?;

    let prepared = b"From: mail@example.test\r\n\r\nsynthetic\xff\r\n";
    let key = fixture
        .compute
        .message_storage
        .put(fixture.instance, prepared)
        .await?;
    let directory = fixture.message_directory();
    // Another writer may already have linked the object while its directory still needs syncing.
    let permissions = tokio::fs::metadata(&directory).await?.permissions();
    tokio::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o300)).await?;
    let refused = accept().await;
    tokio::fs::set_permissions(&directory, permissions).await?;
    assert_eq!(refused, Err(SubmissionRejection::Unavailable));
    assert_eq!(fixture.committed().await?, 0);

    let (first, second) = tokio::join!(
        accept(),
        fixture.compute.accept_submission(
            SubmissionEnvelope {
                id: Uuid::from_u128(2).into(),
                ..envelope()
            },
            MESSAGE,
            "",
            NOW,
        ),
    );
    assert_eq!(first, Ok(SubmissionOutcome::Accepted(id)));
    assert_eq!(
        second,
        Ok(SubmissionOutcome::Accepted(Uuid::from_u128(2).into()))
    );
    assert_eq!(fixture.committed().await?, 2);
    let mut sqlite = fixture.sqlite().await?;
    let (object, octets, is_8bit, recipient): (String, i64, bool, String) = sqlx::query_as(
        "SELECT s.message_object, s.message_size, s.has_8bit_body, r.address
         FROM submissions s JOIN submission_recipients r ON r.submission_id = s.id
         WHERE s.id = ?",
    )
    .bind(id.to_string())
    .fetch_one(&mut sqlite)
    .await?;
    assert_eq!(object, key.as_str());
    assert_eq!(octets, i64::try_from(prepared.len())?);
    assert!(is_8bit);
    assert_eq!(recipient, "blind@external.test");
    assert_eq!(
        fixture
            .compute
            .message_storage
            .get(fixture.instance, &key)
            .await?,
        prepared
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn concurrent_mail_accounts_share_the_instance_quota() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 2,
        instance: 1,
    })
    .await?
    else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let other_address = "other@example.test";
    let other_account = fixture.mail_account(&other_address.parse()?).await?;
    let recipients = ["someone@outside.test".parse()?];
    let (first, second) = tokio::join!(
        fixture.compute.accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id: Uuid::from_u128(1).into(),
                sender: ADDRESS,
                recipients: &recipients,
            },
            MESSAGE,
            "",
            NOW,
        ),
        fixture.compute.accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &other_account,
                id: Uuid::from_u128(2).into(),
                sender: other_address,
                recipients: &recipients,
            },
            b"From: other@example.test\r\n\r\nother\r\n",
            "",
            NOW,
        ),
    );
    assert!(matches!(
        (first, second),
        (
            Ok(SubmissionOutcome::Accepted(_)),
            Err(SubmissionRejection::RateLimit)
        ) | (
            Err(SubmissionRejection::RateLimit),
            Ok(SubmissionOutcome::Accepted(_))
        )
    ));
    assert_eq!(fixture.committed().await?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn the_mail_account_quota_refuses_before_writing_a_message_object() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 1,
        instance: 10,
    })
    .await?
    else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let outcome = fixture
        .compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id: Uuid::from_u128(1).into(),
                sender: ADDRESS,
                recipients: &[
                    "first@outside.test".parse()?,
                    "second@outside.test".parse()?,
                ],
            },
            MESSAGE,
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Err(SubmissionRejection::RateLimit));
    assert_eq!(fixture.committed().await?, 0);
    assert!(!fixture.message_directory().exists());
    fixture.cleanup().await
}

#[tokio::test]
async fn the_instance_quota_refuses_before_writing_a_message_object() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 10,
        instance: 1,
    })
    .await?
    else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let other_address = "other@example.test";
    let other_account = fixture.mail_account(&other_address.parse()?).await?;
    let recipients = ["someone@outside.test".parse()?];
    let first = Uuid::from_u128(1).into();
    assert_eq!(
        fixture
            .compute
            .accept_submission(
                SubmissionEnvelope {
                    instance_id: fixture.instance,
                    mail_account_id: &account,
                    id: first,
                    sender: ADDRESS,
                    recipients: &recipients,
                },
                MESSAGE,
                "",
                NOW,
            )
            .await,
        Ok(SubmissionOutcome::Accepted(first))
    );
    assert_eq!(fixture.message_object_count()?, 1);
    let outcome = fixture
        .compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &other_account,
                id: Uuid::from_u128(2).into(),
                sender: other_address,
                recipients: &recipients,
            },
            b"From: other@example.test\r\n\r\nother\r\n",
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Err(SubmissionRejection::RateLimit));
    assert_eq!(fixture.committed().await?, 1);
    assert_eq!(fixture.message_object_count()?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn the_guarded_write_rechecks_the_instance_quota() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 10,
        instance: 1,
    })
    .await?
    else {
        return Ok(());
    };
    let compute = &fixture.compute;
    let instance = fixture.instance;
    let sender: EmailAddress = ADDRESS.parse()?;
    let account = fixture.mail_account(&sender).await?;
    let other_sender: EmailAddress = "other@example.test".parse()?;
    let other_account = fixture.mail_account(&other_sender).await?;
    let key = compute
        .message_storage
        .put(instance, b"synthetic\r\n")
        .await?;
    let recipients = ["someone@outside.test".parse()?];
    // Skips the precheck, so only the guarded write can refuse the second charge.
    let first = NewSubmission {
        id: Uuid::from_u128(1).into(),
        mail_account_id: &account,
        sender: &sender,
        recipients: &recipients,
        message_object: &key,
        message_size: 11,
        has_8bit_body: false,
        haku_dkim_signed: false,
        accepted_at: NOW,
        original_message_id: None,
        original_subject: None,
    };
    let second = NewSubmission {
        id: Uuid::from_u128(2).into(),
        mail_account_id: &other_account,
        sender: &other_sender,
        recipients: &recipients,
        message_object: &key,
        message_size: 11,
        has_8bit_body: false,
        haku_dkim_signed: false,
        accepted_at: NOW,
        original_message_id: None,
        original_subject: None,
    };
    compute
        .databases
        .record_submission(instance, &first, 1, compute.sending_limits)
        .await?;
    let refused = compute
        .databases
        .record_submission(instance, &second, 1, compute.sending_limits)
        .await;
    assert!(matches!(refused, Err(RecordSubmissionError::RateLimit)));
    assert_eq!(fixture.committed().await?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn the_guarded_write_rechecks_the_mail_account_quota() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 1,
        instance: 10,
    })
    .await?
    else {
        return Ok(());
    };
    let compute = &fixture.compute;
    let instance = fixture.instance;
    let sender: EmailAddress = ADDRESS.parse()?;
    let account = fixture.mail_account(&sender).await?;
    let key = compute
        .message_storage
        .put(instance, b"synthetic\r\n")
        .await?;
    let recipients = ["someone@outside.test".parse()?];
    // Skips the precheck, so only the guarded write can refuse the second charge.
    let first = NewSubmission {
        id: Uuid::from_u128(1).into(),
        mail_account_id: &account,
        sender: &sender,
        recipients: &recipients,
        message_object: &key,
        message_size: 11,
        has_8bit_body: false,
        haku_dkim_signed: false,
        accepted_at: NOW,
        original_message_id: None,
        original_subject: None,
    };
    let second = NewSubmission {
        id: Uuid::from_u128(2).into(),
        ..first
    };
    compute
        .databases
        .record_submission(instance, &first, 1, compute.sending_limits)
        .await?;
    let refused = compute
        .databases
        .record_submission(instance, &second, 1, compute.sending_limits)
        .await;
    assert!(matches!(refused, Err(RecordSubmissionError::RateLimit)));
    assert_eq!(fixture.committed().await?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_retry_of_a_committed_submission_is_not_charged_again() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 1,
        instance: 1,
    })
    .await?
    else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let recipients = ["blind@external.test".parse()?];
    let id = Uuid::from_u128(1).into();
    let accept = || {
        fixture.compute.accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id,
                sender: ADDRESS,
                recipients: &recipients,
            },
            MESSAGE,
            "",
            NOW,
        )
    };
    assert_eq!(accept().await, Ok(SubmissionOutcome::Accepted(id)));
    // The quota is now full, so only the committed ID lookup can accept this retry.
    assert_eq!(accept().await, Ok(SubmissionOutcome::Accepted(id)));
    assert_eq!(fixture.committed().await?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn quota_charges_expire_at_exactly_twenty_four_hours() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 1,
        instance: 1,
    })
    .await?
    else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let recipients = ["someone@outside.test".parse()?];
    let accept = |id, time| {
        fixture.compute.accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id,
                sender: ADDRESS,
                recipients: &recipients,
            },
            MESSAGE,
            "",
            time,
        )
    };
    let first = Uuid::from_u128(1).into();
    let next = Uuid::from_u128(2).into();
    assert_eq!(
        accept(first, NOW).await,
        Ok(SubmissionOutcome::Accepted(first))
    );
    assert_eq!(
        accept(next, NOW + 86_399).await,
        Err(SubmissionRejection::RateLimit)
    );
    assert_eq!(
        accept(next, NOW + 86_400).await,
        Ok(SubmissionOutcome::Accepted(next))
    );
    assert_eq!(fixture.committed().await?, 2);
    fixture.cleanup().await
}

#[tokio::test]
async fn lost_commit_reply_reads_the_same_id_before_any_retry() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 1,
        instance: 1,
    })
    .await?
    else {
        return Ok(());
    };
    let compute = &fixture.compute;
    let instance = fixture.instance;
    let sender = ADDRESS.parse()?;
    let account = fixture.mail_account(&sender).await?;
    let key = compute
        .message_storage
        .put(instance, b"synthetic\r\n")
        .await?;
    let submission = NewSubmission {
        id: Uuid::from_u128(1).into(),
        mail_account_id: &account,
        sender: &sender,
        recipients: &["someone@outside.test".parse()?],
        message_object: &key,
        message_size: 11,
        has_8bit_body: false,
        haku_dkim_signed: false,
        accepted_at: NOW,
        original_message_id: None,
        original_subject: None,
    };
    let writes = AtomicUsize::new(0);
    let outcome = compute
        .record_submission(instance, &submission, |flag| {
            let submission = &submission;
            let writes = &writes;
            async move {
                writes.fetch_add(1, Ordering::SeqCst);
                compute
                    .databases
                    .record_submission(instance, submission, flag, compute.sending_limits)
                    .await?;
                Err(RecordSubmissionError::Commit(sqlx::Error::Io(
                    io::Error::other("ack lost"),
                )))
            }
        })
        .await;
    assert_eq!(outcome, Ok(SubmissionOutcome::Accepted(submission.id)));
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.committed().await?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn sweep_recovers_a_committed_submission_and_replays_an_unacknowledged_publish() -> Result<()>
{
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let compute = &fixture.compute;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let job_id = Uuid::new_v4();
    let outcome = compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id: job_id.into(),
                sender: ADDRESS,
                recipients: &["blind@external.test".parse()?],
            },
            MESSAGE,
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Ok(SubmissionOutcome::Accepted(job_id.into())));

    let mut sqlite = fixture.sqlite().await?;
    sqlx::query(
        "CREATE TRIGGER lose_publish_ack BEFORE DELETE ON outbox
         BEGIN SELECT RAISE(ABORT, 'outbox acknowledgement unavailable'); END",
    )
    .execute(&mut sqlite)
    .await?;
    let mut listener = sqlx::postgres::PgListener::connect_with(&compute.registry).await?;
    listener.listen("haku_jobs_queued").await?;
    compute.sweep_outbox().await?;
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while listener.recv().await?.payload() != fixture.instance.to_string() {}
        Ok::<(), sqlx::Error>(())
    })
    .await??;
    drop(listener);
    let version: i64 = sqlx::query_scalar(
        "SELECT outbox_version FROM jobs WHERE job_id = $1 AND requires_8bit_mime",
    )
    .bind(job_id)
    .fetch_one(&compute.registry)
    .await?;
    assert_eq!(fixture.committed().await?, 1);

    // Reproduce Worker completion while Compute still has the Outbox entry.
    sqlx::query(
        "WITH finished AS (DELETE FROM jobs WHERE job_id = $1 RETURNING *)
         INSERT INTO completed_jobs (job_id, instance_id, outbox_version)
         SELECT job_id, instance_id, outbox_version FROM finished",
    )
    .bind(job_id)
    .execute(&compute.registry)
    .await?;
    sqlx::query("DROP TRIGGER lose_publish_ack")
        .execute(&mut sqlite)
        .await?;
    compute.sweep_outbox().await?;
    let (active, closed): (i64, bool) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM jobs), flagged_at IS NULL
         FROM instance_outbox_flags WHERE version = $1",
    )
    .bind(version)
    .fetch_one(&compute.registry)
    .await?;
    assert_eq!((active, closed), (0, true));
    let outbox: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
        .fetch_one(&mut sqlite)
        .await?;
    assert_eq!(outbox, 0);
    fixture.cleanup().await
}

#[tokio::test]
async fn publication_failures_log_a_fixed_reason_and_only_the_sqlstate() -> Result<()> {
    use tracing::instrument::WithSubscriber as _;

    let Some(mut fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let id = Uuid::new_v4().into();
    let outcome = fixture
        .compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id,
                sender: ADDRESS,
                recipients: &["blind@external.test".parse()?],
            },
            MESSAGE,
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Ok(SubmissionOutcome::Accepted(id)));
    // Give up on a held publication lock quickly.
    let options: PgConnectOptions = std::env::var("HAKU_TEST_REGISTRY_URL")?.parse()?;
    fixture.compute.registry = PgPool::connect_with(options.options([
        ("search_path", format!("{},public", fixture.schema)),
        ("lock_timeout", "100ms".to_owned()),
    ]))
    .await?;
    let compute = &fixture.compute;

    let log_file = fixture.directory.path().join("outbox.log");
    let subscriber = tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_writer(std::fs::File::create(&log_file)?)
        .finish();
    let subscriber = tracing::Dispatch::new(subscriber);
    // With a second dispatcher alive, a parallel test cannot cache these callsites as disabled.
    let _other = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let sweep = || compute.sweep_outbox().with_subscriber(subscriber.clone());

    let mut holder = compute.registry.begin().await?;
    haku_jobs::submission::lock_publication(&mut holder, fixture.instance.into()).await?;
    sweep().await?;
    holder.rollback().await?;

    sqlx::query("ALTER TABLE jobs ADD CONSTRAINT refuse_jobs CHECK (false)")
        .execute(&compute.registry)
        .await?;
    sweep().await?;
    sqlx::query("ALTER TABLE jobs DROP CONSTRAINT refuse_jobs")
        .execute(&compute.registry)
        .await?;

    sqlx::query(
        "CREATE TRIGGER lose_publish_ack BEFORE DELETE ON outbox
         BEGIN SELECT RAISE(ABORT, 'synthetic driver detail'); END",
    )
    .execute(&mut fixture.sqlite().await?)
    .await?;
    sweep().await?;

    let output = std::fs::read_to_string(log_file)?;
    let correlated = output
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?;
    let job_failures: Vec<_> = correlated
        .iter()
        .filter(|event| event["event"] == "outbox.publish_failed" && !event["job_id"].is_null())
        .collect();
    assert_eq!(job_failures.len(), 2);
    for event in job_failures {
        assert_eq!(event["job_id"], id.to_string());
        assert_eq!(event["submission_id"], id.to_string());
        assert_eq!(event["instance_id"], fixture.instance.to_string());
    }
    let failures = output
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .filter(|event| {
            event.as_ref().map_or(true, |event| {
                event["event"] == "outbox.publish_failed" && event["job_id"].is_null()
            })
        })
        .map(|event| event.map(|event| (event["error"].clone(), event["sqlstate"].clone())))
        .collect::<Result<Vec<_>, _>>()?;
    let null = serde_json::Value::Null;
    assert_eq!(
        failures,
        [
            ("cannot lock Outbox publication".into(), "55P03".into()),
            ("cannot enqueue the Outbox Job".into(), "23514".into()),
            ("cannot acknowledge the published Outbox batch".into(), null),
        ]
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn publishing_an_old_version_leaves_a_reopened_flag_set() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let compute = &fixture.compute;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let id = Uuid::new_v4().into();
    let outcome = compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id,
                sender: ADDRESS,
                recipients: &["blind@external.test".parse()?],
            },
            MESSAGE,
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Ok(SubmissionOutcome::Accepted(id)));

    // Reopen the flag after the publisher has read the closed entries and before its clear.
    sqlx::raw_sql(
        "CREATE FUNCTION reopen_flag() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             UPDATE instance_outbox_flags SET version = DEFAULT WHERE instance_id = NEW.instance_id;
             RETURN NEW;
         END $$;
         CREATE TRIGGER reopen_flag AFTER INSERT ON jobs
         FOR EACH ROW EXECUTE FUNCTION reopen_flag();",
    )
    .execute(&compute.registry)
    .await?;
    compute.sweep_outbox().await?;
    let flag_survived: bool = sqlx::query_scalar(
        "SELECT f.version > j.outbox_version AND f.flagged_at IS NOT NULL
         FROM instance_outbox_flags f JOIN jobs j USING (instance_id)",
    )
    .fetch_one(&compute.registry)
    .await?;
    assert!(flag_survived);
    fixture.cleanup().await
}

#[tokio::test]
async fn closing_a_flag_while_acceptance_is_in_flight_requires_a_new_version() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    let compute = &fixture.compute;
    let instance = fixture.instance;
    let sender = ADDRESS.parse()?;
    let account = fixture.mail_account(&sender).await?;
    let key = compute
        .message_storage
        .put(instance, b"synthetic\r\n")
        .await?;
    let submission = NewSubmission {
        id: Uuid::from_u128(1).into(),
        mail_account_id: &account,
        sender: &sender,
        recipients: &["someone@outside.test".parse()?],
        message_object: &key,
        message_size: 11,
        has_8bit_body: false,
        haku_dkim_signed: false,
        accepted_at: NOW,
        original_message_id: None,
        original_subject: None,
    };
    let first_flag = std::sync::OnceLock::new();
    let earlier = NewSubmission {
        id: Uuid::from_u128(2).into(),
        ..submission
    };
    let outcome = compute
        .record_submission(instance, &submission, |flag| {
            let submission = &submission;
            let first_flag = &first_flag;
            let earlier = &earlier;
            async move {
                if first_flag.set(flag).is_ok() {
                    compute
                        .databases
                        .record_submission(instance, earlier, flag, compute.sending_limits)
                        .await?;
                    compute.sweep_outbox().await.map_err(|error| {
                        sqlx::Error::Protocol(format!("could not sweep fixture: {error:#}"))
                    })?;
                }
                compute
                    .databases
                    .record_submission(instance, submission, flag, compute.sending_limits)
                    .await
            }
        })
        .await;
    assert_eq!(outcome, Ok(SubmissionOutcome::Accepted(submission.id)));
    let queued: Vec<Uuid> = sqlx::query_scalar("SELECT job_id FROM jobs")
        .fetch_all(&compute.registry)
        .await?;
    assert_eq!(queued, [Uuid::from_u128(2)]);
    let mut sqlite = fixture.sqlite().await?;
    let recorded: i64 = sqlx::query_scalar("SELECT flag_version FROM outbox")
        .fetch_one(&mut sqlite)
        .await?;
    assert!(recorded > *first_flag.get().context("first flag was not obtained")?);
    fixture.cleanup().await
}

#[tokio::test]
async fn submission_recovers_after_a_publisher_closes_a_flag_without_clearing_it() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let recipients = ["blind@external.test".parse()?];
    let accept = |id| {
        fixture.compute.accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id,
                sender: ADDRESS,
                recipients: &recipients,
            },
            MESSAGE,
            "",
            NOW,
        )
    };
    let first = Uuid::from_u128(1).into();
    assert_eq!(accept(first).await, Ok(SubmissionOutcome::Accepted(first)));
    let (version, flagged_at): (i64, String) =
        sqlx::query_as("SELECT version, flagged_at::text FROM instance_outbox_flags")
            .fetch_one(&fixture.compute.registry)
            .await?;

    let mut sqlite = fixture.sqlite().await?;
    sqlx::query("UPDATE outbox_state SET closed_through = ?")
        .bind(version)
        .execute(&mut sqlite)
        .await?;
    let next = Uuid::from_u128(2).into();
    assert_eq!(accept(next).await, Ok(SubmissionOutcome::Accepted(next)));
    let next_version: i64 =
        sqlx::query_scalar("SELECT flag_version FROM outbox WHERE submission_id = ?")
            .bind(next.to_string())
            .fetch_one(&mut sqlite)
            .await?;
    assert!(next_version > version);
    let flag_was_refreshed: bool = sqlx::query_scalar(
        "SELECT flagged_at > $1::text::timestamptz FROM instance_outbox_flags WHERE version = $2",
    )
    .bind(flagged_at)
    .bind(next_version)
    .fetch_one(&fixture.compute.registry)
    .await?;
    assert!(flag_was_refreshed);
    fixture.cleanup().await
}

#[tokio::test]
async fn missing_current_flag_refuses_before_creating_an_outbox_entry() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    sqlx::query("ALTER TABLE instance_outbox_flags ADD CHECK (flagged_at IS NULL)")
        .execute(&fixture.compute.registry)
        .await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let outcome = fixture
        .compute
        .accept_submission(
            SubmissionEnvelope {
                instance_id: fixture.instance,
                mail_account_id: &account,
                id: Uuid::from_u128(1).into(),
                sender: ADDRESS,
                recipients: &["blind@external.test".parse()?],
            },
            MESSAGE,
            "",
            NOW,
        )
        .await;
    assert_eq!(outcome, Err(SubmissionRejection::Unavailable));
    assert_eq!(fixture.committed().await?, 0);
    fixture.cleanup().await
}

pub(crate) struct Fixture {
    directory: TempDir,
    registry: PgPool,
    schema: String,
    pub(crate) instance: InstanceId,
    pub(crate) compute: Compute,
}

impl Fixture {
    pub(crate) async fn new(sending_limits: SendingLimits) -> Result<Option<Self>> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(None);
        };
        let registry = PgPool::connect(&url).await?;
        let mut random = [0; 16];
        getrandom::fill(&mut random).context("could not create fixture ID")?;
        let id = Uuid::from_bytes(random);
        let schema = format!("test_submission_{}", id.simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&registry)
            .await?;
        let options: PgConnectOptions = url.parse()?;
        let scoped =
            PgPool::connect_with(options.options([("search_path", format!("{schema},public"))]))
                .await?;
        for table in [
            "domains",
            "sending_activations",
            "instance_outbox_flags",
            "jobs",
            "completed_jobs",
        ] {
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
        sqlx::query("CREATE VIEW domain_routes AS SELECT name AS domain, instance_id FROM domains")
            .execute(&scoped)
            .await?;
        sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
            .bind(DOMAIN)
            .bind(id)
            .execute(&scoped)
            .await?;

        let directory = tempfile::tempdir()?;
        let compute = Compute {
            credential_cache: crate::jmap::CredentialCache::new(
                &[0; crate::jmap::CREDENTIAL_CACHE_KEY_LENGTH],
            ),
            routing_revision: tokio::sync::watch::channel(Uuid::nil()).0,
            mail_changes: tokio::sync::broadcast::channel(8).0,
            registry: scoped,
            databases: InstanceDatabases::new(directory.path().to_path_buf()),
            message_storage: MessageStorage::new(directory.path().join("messages")),
            test_message_storage: MessageStorage::new(directory.path().join("test-sends")),
            max_message_size: haku_contract::DEFAULT_MAX_MESSAGE_SIZE,
            sending_limits,
            submission_retention: crate::config::DEFAULT_SUBMISSION_RETENTION,
            outbox: crate::outbox::OutboxPublisher::default(),
            stand_in_password_hash: String::new(),
            authenticator: haku_auth::Authenticator::with_name_servers(&[])?,
            dkim: crate::dkim::unconfigured(),
            jmap_concurrency: crate::jmap::ConcurrencyLimits::new(&crate::jmap::LIMITS),
        };
        Ok(Some(Self {
            directory,
            registry,
            schema,
            instance: id.into(),
            compute,
        }))
    }

    fn message_object_count(&self) -> Result<usize> {
        Ok(std::fs::read_dir(self.message_directory())?.count())
    }

    /// Activates the selector `mail` and returns its key-encryption key and public key.
    pub(crate) async fn activate_signing_selector(
        &self,
    ) -> Result<(haku_auth::dkim::KeyEncryptionKey, Vec<u8>)> {
        use haku_auth::dkim::{KeyBinding, KeyEncryptionKey, generate_rsa_2048, seal_private_key};

        let kek = KeyEncryptionKey::from_hex(SIGNING_KEK)?;
        let key = generate_rsa_2048()?;
        let sealed = seal_private_key(
            &kek,
            KeyBinding {
                instance_id: &self.instance.to_string(),
                domain: DOMAIN,
                selector: "mail",
            },
            key.private_key_pkcs8_der.expose(),
        )?;
        let selector = haku_storage::NewSelector {
            name: "mail".to_owned(),
            public_key_spki_der: key.public_key_spki_der.clone(),
            private_key_nonce: sealed.nonce.to_vec(),
            private_key_ciphertext: sealed.ciphertext,
            kek_id: kek.id().to_owned(),
        };
        self.compute
            .databases
            .dkim_stage(self.instance, DOMAIN, &selector, NOW)
            .await?;
        self.compute
            .databases
            .dkim_activate(self.instance, DOMAIN, "mail", kek.id(), NOW, 0)
            .await?;
        Ok((kek, key.public_key_spki_der))
    }

    pub(crate) async fn activate(&self) -> Result<()> {
        sqlx::query(
            "INSERT INTO sending_activations (domain, instance_id, connection_name,
                connection_kind, connection_settings, credential_fingerprint, credential_salt,
                activation_generation, verified_generation, verified_status,
                verified_at, verified_worker_id)
             VALUES ($1, $2, 'fixture', 'external_smtp', '{}', 'digest', 'salt',
                     1, 1, 'ready', now() - interval '1 hour', $3)",
        )
        .bind(DOMAIN)
        .bind(Uuid::from(self.instance))
        .bind(Uuid::from_u128(3))
        .execute(&self.compute.registry)
        .await?;
        Ok(())
    }

    pub(crate) async fn mail_account(&self, address: &EmailAddress) -> Result<MailAccountId> {
        self.compute
            .databases
            .create_mail_account(self.instance, address, "fixture")
            .await?;
        Ok(self
            .compute
            .databases
            .mail_account_credential(self.instance, address)
            .await?
            .context("new Mail Account missing")?
            .id)
    }

    fn message_directory(&self) -> PathBuf {
        self.directory
            .path()
            .join("messages")
            .join(self.instance.to_string())
    }

    pub(crate) async fn sqlite(&self) -> Result<SqliteConnection> {
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(
            self.directory
                .path()
                .join(format!("{}.sqlite3", self.instance)),
        );
        Ok(SqliteConnection::connect_with(&options).await?)
    }

    async fn committed(&self) -> Result<i64> {
        let mut connection = self.sqlite().await?;
        let (submissions, outbox): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM submissions), (SELECT count(*) FROM outbox)",
        )
        .fetch_one(&mut connection)
        .await?;
        assert_eq!(submissions, outbox);
        Ok(submissions)
    }

    pub(crate) async fn cleanup(self) -> Result<()> {
        self.compute.registry.close().await;
        sqlx::query(AssertSqlSafe(format!(
            "DROP SCHEMA {} CASCADE",
            self.schema
        )))
        .execute(&self.registry)
        .await?;
        Ok(())
    }
}
