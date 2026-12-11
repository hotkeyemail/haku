//! `EmailSubmission` calls against a real Platform Registry. Without one they return early.

use anyhow::{Context, Result};
use haku_core::{email_address::EmailAddress, message::MessageId};
use haku_protocol::jmap::{Limits, request::parse_request};
use haku_storage::{
    MailAccountId, NewJmapSubmission, NewSubmission, RecordSubmissionError, SendingLimits,
    SubmissionGuard, SubmissionSource,
};
use serde_json::{Value, json};
use sqlx::Connection;
use tracing::instrument::WithSubscriber as _;

use super::{Reader, execute};
use crate::submission::tests::Fixture;

const ADDRESS: &str = "reader@example.test";

/// Runs one request as the Mail Account and returns the method responses.
pub(super) async fn request(
    fixture: &Fixture,
    account: &MailAccountId,
    calls: Value,
) -> Result<Vec<Value>> {
    let body = json!({
        "using": [
            "urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail",
            "urn:ietf:params:jmap:submission"
        ],
        "methodCalls": calls,
    });
    let mail = Reader {
        compute: Some(&fixture.compute),
        databases: &fixture.compute.databases,
        message_storage: &fixture.compute.message_storage,
        registry: Some(&fixture.compute.registry),
        instance_id: fixture.instance,
        mail_account_id: account,
        limits: &Limits::DEFAULT,
    };
    let request = parse_request(&serde_json::to_vec(&body)?, &Limits::DEFAULT)?;
    let response = serde_json::to_value(execute(&mail, request, "s".into()).await)?;
    Ok(response["methodResponses"]
        .as_array()
        .context("method responses")?
        .clone())
}

/// Saves a draft to one recipient and returns its Email ID and Mailbox ID.
pub(super) async fn draft(
    fixture: &Fixture,
    account: &MailAccountId,
    from: &str,
) -> Result<(String, String)> {
    let mailbox = fixture
        .compute
        .databases
        .mailboxes(fixture.instance, account)
        .await?
        .mailboxes
        .remove(0)
        .id;
    let mut mailboxes = serde_json::Map::new();
    mailboxes.insert(mailbox.clone(), Value::Bool(true));
    let responses = request(
        fixture,
        account,
        json!([["Email/set", {"accountId": account.as_str(), "create": {"draft": {
            "mailboxIds": mailboxes,
            "from": [{"email": from}],
            "to": [{"email": "someone@example.net"}],
        }}}, "e"]]),
    )
    .await?;
    let id = responses[0][1]["created"]["draft"]["id"]
        .as_str()
        .with_context(|| format!("no draft in {responses:?}"))?;
    Ok((id.to_owned(), mailbox))
}

/// Submits the Email once per creation ID and returns the `EmailSubmission/set` response.
async fn send(
    fixture: &Fixture,
    account: &MailAccountId,
    email: &str,
    creation_ids: &[&str],
) -> Result<Value> {
    let create: serde_json::Map<_, _> = creation_ids
        .iter()
        .map(|key| {
            let create = json!({"identityId": account.as_str(), "emailId": email});
            ((*key).to_owned(), create)
        })
        .collect();
    let mut responses = request(
        fixture,
        account,
        json!([["EmailSubmission/set", {"accountId": account.as_str(), "create": create}, "s"]]),
    )
    .await?;
    Ok(responses.remove(0))
}

async fn committed(fixture: &Fixture, account: &MailAccountId) -> Result<usize> {
    let (_, rows) = fixture
        .compute
        .databases
        .jmap_submissions(fixture.instance, account, None, 100)
        .await?;
    Ok(rows.len())
}

#[tokio::test]
async fn each_refused_create_names_its_reason() -> Result<()> {
    let Some(mut fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;

    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert_eq!(
        reply[1]["notCreated"]["a"],
        json!({"type": "forbiddenToSend", "description": "no_activation"}),
        "{reply}"
    );

    fixture.activate().await?;
    let (forged, _) = draft(&fixture, &account, "someone-else@example.test").await?;
    let reply = send(&fixture, &account, &forged, &["a"]).await?;
    assert_eq!(
        reply[1]["notCreated"]["a"],
        json!({"type": "forbiddenFrom"}),
        "{reply}"
    );

    let recipients: Vec<_> = (0..101)
        .map(|index| json!({"email": format!("user{index}@example.net")}))
        .collect();
    let responses = request(
        &fixture,
        &account,
        json!([["EmailSubmission/set", {"accountId": account.as_str(), "create": {"a": {
            "identityId": account.as_str(), "emailId": email,
            "envelope": {"mailFrom": {"email": ADDRESS}, "rcptTo": recipients},
        }}}, "s"]]),
    )
    .await?;
    assert_eq!(
        responses[0][1]["notCreated"]["a"],
        json!({"type": "tooManyRecipients", "maxRecipients": 100})
    );

    fixture.compute.max_message_size = 16;
    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert_eq!(
        reply[1]["notCreated"]["a"],
        json!({"type": "tooLarge", "maxSize": 16}),
        "{reply}"
    );
    assert_eq!(committed(&fixture, &account).await?, 0);
    fixture.cleanup().await
}

#[tokio::test]
async fn refused_creates_are_logged_by_reason_without_addresses() -> Result<()> {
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
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;
    let directory = tempfile::tempdir()?;
    let log_file = directory.path().join("jmap.log");
    let subscriber = tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_writer(std::fs::File::create(&log_file)?)
        .finish();
    let create = json!({"identityId": account.as_str(), "emailId": email});
    let invalid = json!({
        "identityId": account.as_str(), "emailId": email,
        "envelope": {
            "mailFrom": {"email": ADDRESS},
            "rcptTo": [{"email": "private.person@[192.0.2.9]"}],
        },
    });

    // The limit of one accepts `a`, leaving no room for `b`.
    let responses = request(
        &fixture,
        &account,
        json!([["EmailSubmission/set", {"accountId": account.as_str(), "create": {
            "a": create, "b": create, "c": invalid,
        }}, "s"]]),
    )
    .with_subscriber(subscriber)
    .await?;
    let not_created = &responses[0][1]["notCreated"];
    assert_eq!(not_created["b"]["type"], "rateLimit", "{responses:?}");
    assert_eq!(
        not_created["c"]["type"], "invalidRecipients",
        "{responses:?}"
    );

    let log = std::fs::read_to_string(log_file)?;
    let mut reasons = Vec::new();
    for line in log.lines() {
        let event: Value = serde_json::from_str(line)?;
        if event["event"] == "submission.rejected" {
            assert_eq!(event["instance_id"], fixture.instance.to_string());
            assert_eq!(event["mail_account_id"], account.as_str());
            assert_eq!(event["submission_id"], event["job_id"]);
            assert!(event["submission_id"].is_string(), "{event}");
            reasons.push(event["reason"].as_str().unwrap_or_default().to_owned());
        }
    }
    assert_eq!(reasons, ["rate_limit", "invalid_address"]);
    for private in ["private.person", "someone@example.net", ADDRESS] {
        assert!(!log.contains(private), "{log}");
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn an_imported_email_with_a_bare_line_ending_is_refused_and_nothing_is_queued() -> Result<()>
{
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let mailbox = fixture
        .compute
        .databases
        .mailboxes(fixture.instance, &account)
        .await?
        .mailboxes
        .remove(0)
        .id;
    let raw =
        format!("From: {ADDRESS}\nTo: someone@example.net\n\nbody\n.\nMAIL FROM:<x@y.test>\n");
    let blob = fixture
        .compute
        .message_storage
        .put(fixture.instance, raw.as_bytes())
        .await?;
    fixture
        .compute
        .databases
        .record_upload(
            fixture.instance,
            &account,
            &blob,
            u64::try_from(raw.len())?,
            "message/rfc822",
            crate::delivery::received_at().context("system clock")?,
        )
        .await?;
    let responses = request(
        &fixture,
        &account,
        json!([["Email/import", {"accountId": account.as_str(), "emails": {"i": {
            "blobId": blob.as_str(), "mailboxIds": {mailbox: true},
        }}}, "i"]]),
    )
    .await?;
    let email = responses[0][1]["created"]["i"]["id"]
        .as_str()
        .with_context(|| format!("not imported: {responses:?}"))?
        .to_owned();

    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert_eq!(reply[0], "EmailSubmission/set", "{reply}");
    let refusal = &reply[1]["notCreated"]["a"];
    assert_eq!(refusal["type"], "invalidEmail", "{reply}");
    assert!(refusal["description"].is_string(), "{reply}");
    assert_eq!(committed(&fixture, &account).await?, 0);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_dependency_failure_before_acceptance_leaves_nothing_behind() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;
    sqlx::query("DROP TABLE instance_outbox_flags")
        .execute(&fixture.compute.registry)
        .await?;

    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert_eq!(reply[0], "error", "{reply}");
    assert_eq!(reply[1]["type"], "serverUnavailable");
    assert_eq!(committed(&fixture, &account).await?, 0);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_commit_that_cannot_be_determined_is_a_partial_failure() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;
    // The deferred foreign key fails the commit, and reading the view fails the lookup.
    let mut database = fixture.sqlite().await?;
    sqlx::raw_sql(
        "CREATE TABLE parent (id INTEGER PRIMARY KEY);
         CREATE TABLE child (id INTEGER REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED);
         DROP TABLE jmap_submissions;
         CREATE VIEW jmap_submissions AS
             SELECT '' AS submission_id, '' AS email_id, '' AS thread_id, 1 AS created_change
             WHERE json('unreadable') IS NULL;
         CREATE TRIGGER lose_commit INSTEAD OF INSERT ON jmap_submissions
             BEGIN INSERT INTO child VALUES (1); END;",
    )
    .execute(&mut database)
    .await?;
    database.close().await?;

    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert_eq!(reply[0], "error", "{reply}");
    assert_eq!(reply[1]["type"], "serverPartialFail");
    fixture.cleanup().await
}

#[tokio::test]
async fn concurrent_batches_share_the_instance_quota() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits {
        mail_account: 10,
        instance: 3,
    })
    .await?
    else {
        return Ok(());
    };
    fixture.activate().await?;
    let first = fixture.mail_account(&ADDRESS.parse()?).await?;
    let second_address: EmailAddress = "second@example.test".parse()?;
    let second = fixture.mail_account(&second_address).await?;
    let (first_email, _) = draft(&fixture, &first, ADDRESS).await?;
    let (second_email, _) = draft(&fixture, &second, second_address.as_str()).await?;

    let (one, two) = tokio::join!(
        send(&fixture, &first, &first_email, &["a", "b"]),
        send(&fixture, &second, &second_email, &["a", "b"]),
    );
    let mut accepted = 0;
    for reply in [one?, two?] {
        assert_eq!(reply[0], "EmailSubmission/set", "{reply}");
        accepted += reply[1]["created"]
            .as_object()
            .map_or(0, serde_json::Map::len);
        for error in reply[1]["notCreated"].as_object().into_iter().flatten() {
            assert_eq!(error.1["type"], "rateLimit", "{reply}");
        }
    }
    assert_eq!(accepted, 3);
    fixture.cleanup().await
}

#[tokio::test]
async fn the_guarded_batch_write_fails_only_when_a_concurrent_send_changes_what_fits() -> Result<()>
{
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    let sender: EmailAddress = ADDRESS.parse()?;
    let account = fixture.mail_account(&sender).await?;
    let databases = &fixture.compute.databases;
    let instance = fixture.instance;
    let key = fixture
        .compute
        .message_storage
        .put(instance, b"synthetic\r\n")
        .await?;
    let recipients = ["someone@example.net".parse()?];
    let submission = |id| NewSubmission {
        id: uuid::Uuid::from_u128(id).into(),
        mail_account_id: &account,
        sender: &sender,
        recipients: &recipients,
        message_object: &key,
        message_size: 11,
        has_8bit_body: false,
        haku_dkim_signed: false,
        accepted_at: 1_800_000_000,
        original_message_id: None,
        original_subject: None,
    };
    let batch = |id| {
        [NewJmapSubmission {
            submission: submission(id),
            source: SubmissionSource {
                email_id: MessageId::from(uuid::Uuid::from_u128(100)),
                thread_id: uuid::Uuid::from_u128(101).into(),
            },
        }]
    };
    let guard = SubmissionGuard {
        limits: SendingLimits {
            mail_account: 3,
            instance: 3,
        },
        if_in_state: None,
    };
    // A send that committed after preflight, leaving room for the batch.
    databases
        .record_submission(instance, &submission(1), 1, guard.limits)
        .await?;
    databases
        .record_jmap_submissions(instance, &account, &batch(2), 1, &guard)
        .await?;
    // Another one takes the last place, so the batch no longer fits.
    databases
        .record_submission(instance, &submission(3), 1, guard.limits)
        .await?;
    let result = databases
        .record_jmap_submissions(instance, &account, &batch(4), 1, &guard)
        .await;
    assert!(
        matches!(result, Err(RecordSubmissionError::QuotaChanged)),
        "{result:?}"
    );
    assert_eq!(committed(&fixture, &account).await?, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn created_reports_the_server_set_properties() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;
    let id = account.as_str();
    let envelope = json!({
        "mailFrom": {"email": ADDRESS},
        "rcptTo": [{"email": "chosen@example.net"}],
    });

    let responses = request(
        &fixture,
        &account,
        json!([
            ["EmailSubmission/set", {"accountId": id, "create": {
                "omitted": {"identityId": id, "emailId": email},
                "null": {"identityId": id, "emailId": email, "envelope": null},
                "given": {"identityId": id, "emailId": email, "envelope": envelope},
            }}, "s"],
            ["EmailSubmission/get", {"accountId": id, "ids": ["#omitted", "#null", "#given"]}, "g"]
        ]),
    )
    .await?;

    for (position, key) in ["omitted", "null", "given"].into_iter().enumerate() {
        let stored = &responses[1][1]["list"][position];
        let mut expected = serde_json::Map::new();
        for property in [
            "id",
            "threadId",
            "sendAt",
            "undoStatus",
            "deliveryStatus",
            "dsnBlobIds",
            "mdnBlobIds",
        ] {
            expected.insert(property.to_owned(), stored[property].clone());
        }
        if key != "given" {
            expected.insert("envelope".to_owned(), stored["envelope"].clone());
        }
        assert_eq!(
            responses[0][1]["created"][key],
            Value::Object(expected),
            "{responses:?}"
        );
    }
    assert_eq!(
        responses[0][1]["created"]["omitted"]["envelope"]["rcptTo"][0]["email"],
        "someone@example.net"
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn no_implicit_email_set_when_there_is_nothing_to_change() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;
    let id = account.as_str();

    for (create, update, destroy) in [
        // The only create is refused.
        (
            json!({"a": {"identityId": id, "emailId": "unknown"}}),
            json!({"#a": {"keywords/$draft": null}}),
            json!(["#a"]),
        ),
        // Nothing refers to the accepted create.
        (
            json!({"a": {"identityId": id, "emailId": email}}),
            json!({}),
            json!(["#other"]),
        ),
    ] {
        let responses = request(
            &fixture,
            &account,
            json!([["EmailSubmission/set", {"accountId": id, "create": create,
                "onSuccessUpdateEmail": update, "onSuccessDestroyEmail": destroy}, "s"]]),
        )
        .await?;
        assert_eq!(responses.len(), 1, "{responses:?}");
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn a_send_changes_nothing_the_client_did_not_ask_for() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, mailbox) = draft(&fixture, &account, ADDRESS).await?;
    let id = account.as_str();

    let responses = request(
        &fixture,
        &account,
        json!([["EmailSubmission/set", {"accountId": id, "ifInState": "0", "create": {
            "a": {"identityId": id, "emailId": email},
        }}, "s"]]),
    )
    .await?;
    assert_eq!(responses[0][1]["type"], "stateMismatch", "{responses:?}");
    assert_eq!(committed(&fixture, &account).await?, 0);

    let responses = request(
        &fixture,
        &account,
        json!([
            ["EmailSubmission/set", {"accountId": id, "create": {
                "a": {"identityId": id, "emailId": email},
            }}, "s"],
            ["Email/get", {"accountId": id, "ids": [email], "properties": ["mailboxIds"]}, "g"]
        ]),
    )
    .await?;
    assert_eq!(responses.len(), 2, "{responses:?}");
    assert_eq!(responses[1][1]["list"][0]["mailboxIds"][&mailbox], true);

    let submission = responses[0][1]["created"]["a"]["id"]
        .as_str()
        .context("no Submission")?;
    let responses = request(
        &fixture,
        &account,
        json!([
            ["EmailSubmission/set", {"accountId": id,
                "update": {submission: {"undoStatus": "canceled"}, "missing": {}},
                "destroy": ["missing"]}, "u"],
            ["EmailSubmission/get", {"accountId": id, "ids": [submission]}, "g"]
        ]),
    )
    .await?;
    assert_eq!(
        responses[0][1]["notUpdated"][submission]["type"], "cannotUnsend",
        "{responses:?}"
    );
    assert_eq!(responses[0][1]["notUpdated"]["missing"]["type"], "notFound");
    assert_eq!(
        responses[0][1]["notDestroyed"]["missing"]["type"],
        "notFound"
    );
    assert_eq!(responses[1][1]["list"][0]["id"], submission);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_jmap_send_stores_the_signed_copy_when_haku_signs() -> Result<()> {
    use haku_auth::dkim::testing::{DkimResult, verify};

    let Some(mut fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    // Mail through the Haku relay is always signed.
    sqlx::query("UPDATE sending_activations SET connection_kind = 'haku_relay'")
        .execute(&fixture.compute.registry)
        .await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let (email, _) = draft(&fixture, &account, ADDRESS).await?;

    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert_eq!(
        reply[1]["notCreated"]["a"],
        json!({"type": "forbiddenToSend", "description": "dkim_no_active_selector"}),
        "{reply}"
    );

    let (kek, public_key) = fixture.activate_signing_selector().await?;
    fixture.compute.dkim = crate::dkim::configured_for_test(Some(kek));
    let reply = send(&fixture, &account, &email, &["a"]).await?;
    assert!(reply[1]["created"]["a"]["id"].is_string(), "{reply}");

    let (key, size): (String, i64) =
        sqlx::query_as("SELECT message_object, message_size FROM submissions")
            .fetch_one(&mut fixture.sqlite().await?)
            .await?;
    let bytes = fixture
        .compute
        .message_storage
        .get(fixture.instance, &key.parse()?)
        .await?;
    assert_eq!(size, i64::try_from(bytes.len())?);
    assert!(bytes.starts_with(b"DKIM-Signature: "));
    let verification = verify(&bytes, "mail", "example.test", &public_key)
        .await
        .map_err(|error| anyhow::anyhow!(error))?;
    assert_eq!(verification.result, DkimResult::Pass);
    fixture.cleanup().await
}

#[tokio::test]
async fn a_jmap_send_keeps_what_a_failure_notice_names_the_email_by() -> Result<()> {
    let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
        return Ok(());
    };
    fixture.activate().await?;
    let account = fixture.mail_account(&ADDRESS.parse()?).await?;
    let mailbox = fixture
        .compute
        .databases
        .mailboxes(fixture.instance, &account)
        .await?
        .mailboxes
        .remove(0)
        .id;
    let responses = request(
        &fixture,
        &account,
        json!([["Email/set", {"accountId": account.as_str(), "create": {"draft": {
            "mailboxIds": {mailbox: true},
            "from": [{"email": ADDRESS}],
            "to": [{"email": "someone@example.net"}],
            "subject": "Quarterly plan",
        }}}, "e"]]),
    )
    .await?;
    let email = responses[0][1]["created"]["draft"]["id"]
        .as_str()
        .context("draft")?;
    let reply = send(&fixture, &account, email, &["a"]).await?;
    let submission_id = reply[1]["created"]["a"]["id"]
        .as_str()
        .with_context(|| format!("no Submission in {reply}"))?;

    let status = fixture
        .compute
        .databases
        .submission_status(fixture.instance, submission_id.parse()?)
        .await?
        .context("no Submission")?;
    assert_eq!(status.mail_account.as_deref(), Some(ADDRESS));
    assert_eq!(status.original_subject.as_deref(), Some("Quarterly plan"));
    assert!(status.original_message_id.is_some());
    assert_eq!(status.recipients[0].address, "someone@example.net");
    fixture.cleanup().await
}
