//! JMAP calls against a real instance database and message storage.

use anyhow::{Context, Result};
use haku_core::{email_address::EmailAddress, message::MessageId};
use haku_protocol::jmap::{Limits, request::parse_request};
use haku_storage::{
    DeliveryFingerprint, InstanceDatabases, InstanceId, MailAccountId, MessageStorage, NewMessage,
};
use serde_json::{Value, json};

use super::{Reader, execute};

struct Fixture {
    _directory: tempfile::TempDir,
    databases: InstanceDatabases,
    message_storage: MessageStorage,
    mail_account_id: MailAccountId,
}

const INSTANCE: u128 = 7;

fn instance() -> InstanceId {
    InstanceId::from(uuid::Uuid::from_u128(INSTANCE))
}

fn address() -> Result<EmailAddress> {
    Ok("reader@example.test".parse()?)
}

impl Fixture {
    async fn new() -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let databases = InstanceDatabases::new(directory.path().join("instances"));
        tokio::fs::create_dir_all(directory.path().join("instances")).await?;
        let message_storage = MessageStorage::new(directory.path().join("messages"));
        databases
            .create_mail_account(instance(), &address()?, "hash")
            .await?;
        let mail_account_id = databases
            .mail_account_credential(instance(), &address()?)
            .await?
            .context("mail account exists")?
            .id;
        Ok(Self {
            _directory: directory,
            databases,
            message_storage,
            mail_account_id,
        })
    }

    async fn deliver(&self, id: u128, subject: &str, received_at: i64) -> Result<()> {
        let bytes = format!(
            "From: Sender <sender@outside.test>\r\nSubject: {subject}\r\n\
             Message-ID: <{id}@outside.test>\r\n\r\nBody of {subject}\r\n"
        );
        let key = self
            .message_storage
            .put(instance(), bytes.as_bytes())
            .await?;
        self.databases
            .deliver_message(
                instance(),
                &address()?,
                &NewMessage {
                    id: MessageId::from(uuid::Uuid::from_u128(id)),
                    message_object: key,
                    fingerprint: DeliveryFingerprint::of(bytes.as_bytes()),
                    size: u64::try_from(bytes.len())?,
                    received_at,
                    subject: Some(subject.to_owned()),
                    header_message_id: Some(format!("{id}@outside.test")),
                    references: Vec::new(),
                    headers: Vec::new(),
                    sent_date: None,
                },
            )
            .await?
            .context("mail account exists")?;
        Ok(())
    }

    /// Sends one request and returns the method responses.
    async fn request(&self, calls: Value) -> Result<Vec<Value>> {
        self.request_using(
            json!(["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"]),
            calls,
        )
        .await
    }

    async fn request_using(&self, using: Value, calls: Value) -> Result<Vec<Value>> {
        let body = serde_json::to_vec(&json!({"using": using, "methodCalls": calls}))?;
        let request = parse_request(&body, &Limits::DEFAULT)?;
        let mail = Reader {
            databases: &self.databases,
            message_storage: &self.message_storage,
            instance_id: instance(),
            mail_account_id: &self.mail_account_id,
            limits: &Limits::DEFAULT,
        };
        let response = serde_json::to_value(execute(&mail, request, "s".into()).await)?;
        Ok(response["methodResponses"]
            .as_array()
            .context("method responses")?
            .clone())
    }

    fn account(&self) -> &str {
        self.mail_account_id.as_str()
    }
}

#[tokio::test]
async fn client_reads_new_mail_through_result_references() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    fixture.deliver(2, "Second", 200).await?;
    let account = fixture.account();
    let responses = fixture
        .request(json!([
            ["Email/query", {"accountId": account,
                             "sort": [{"property": "receivedAt", "isAscending": false}],
                             "calculateTotal": true}, "q"],
            ["Email/get", {"accountId": account, "properties": ["subject", "threadId", "preview"],
                           "#ids": {"resultOf": "q", "name": "Email/query", "path": "/ids"}}, "g"],
            ["Thread/get", {"accountId": account,
                            "#ids": {"resultOf": "g", "name": "Email/get", "path": "/list/*/threadId"}}, "t"]
        ]))
        .await?;
    assert_eq!(responses[0][1]["total"], 2);
    assert_eq!(responses[0][1]["queryState"], "2");
    let subjects: Vec<_> = responses[1][1]["list"]
        .as_array()
        .context("list")?
        .iter()
        .map(|email| email["subject"].clone())
        .collect();
    assert_eq!(subjects, [json!("Second"), json!("First")]);
    assert_eq!(responses[1][1]["list"][0]["preview"], "Body of Second");
    assert_eq!(responses[2][1]["list"].as_array().map(Vec::len), Some(2));
    Ok(())
}

#[tokio::test]
async fn mailbox_changes_report_count_updates_after_delivery() -> Result<()> {
    let fixture = Fixture::new().await?;
    let account = fixture.account();
    let before = fixture
        .request(json!([["Mailbox/get", {"accountId": account}, "m"]]))
        .await?;
    let state = before[0][1]["state"].as_str().context("state")?.to_owned();
    let inbox = &before[0][1]["list"][0];
    assert_eq!(inbox["role"], "inbox");
    assert_eq!(inbox["totalEmails"], 0);
    fixture.deliver(1, "Hello", 100).await?;
    let after = fixture
        .request(json!([
            ["Mailbox/changes", {"accountId": account, "sinceState": state}, "c"],
            ["Mailbox/get", {"accountId": account, "properties": ["totalEmails"],
                             "#ids": {"resultOf": "c", "name": "Mailbox/changes", "path": "/updated"}}, "g"],
            ["Email/changes", {"accountId": account, "sinceState": state}, "e"]
        ]))
        .await?;
    assert_eq!(after[0][1]["updated"], json!([inbox["id"]]));
    assert_eq!(
        after[0][1]["updatedProperties"],
        json!([
            "totalEmails",
            "unreadEmails",
            "totalThreads",
            "unreadThreads"
        ])
    );
    assert_eq!(after[1][1]["list"][0]["totalEmails"], 1);
    assert_eq!(after[2][1]["created"].as_array().map(Vec::len), Some(1));
    assert_eq!(after[2][1]["newState"], "1");
    Ok(())
}

#[tokio::test]
async fn calls_outside_the_account_or_capabilities_fail_alone() -> Result<()> {
    let fixture = Fixture::new().await?;
    let account = fixture.account();
    let responses = fixture
        .request_using(
            json!(["urn:ietf:params:jmap:core"]),
            json!([
                ["Core/echo", {"hello": true}, "e"],
                ["Mailbox/get", {"accountId": account}, "m"],
                ["Email/set", {"accountId": account}, "s"]
            ]),
        )
        .await?;
    assert_eq!(responses[0], json!(["Core/echo", {"hello": true}, "e"]));
    assert_eq!(responses[1][1]["type"], "unknownMethod");
    assert_eq!(responses[2][1]["type"], "unknownMethod");
    let other_account = fixture
        .request(json!([
            ["Mailbox/get", {"accountId": "0".repeat(32)}, "m"],
            ["Email/query", {"accountId": account, "filter": {"hasKeyword": "$seen"}}, "q"],
            ["Email/changes", {"accountId": account, "sinceState": "99"}, "c"]
        ]))
        .await?;
    assert_eq!(other_account[0][1]["type"], "accountNotFound");
    assert_eq!(other_account[1][1]["type"], "unsupportedFilter");
    assert_eq!(other_account[2][1]["type"], "cannotCalculateChanges");
    Ok(())
}

#[tokio::test]
async fn email_get_reports_unknown_ids_as_not_found() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "Only", 100).await?;
    let known = MessageId::from(uuid::Uuid::from_u128(1)).to_string();
    let missing = MessageId::from(uuid::Uuid::from_u128(2)).to_string();
    let responses = fixture
        .request(json!([["Email/get", {"accountId": fixture.account(),
            "ids": [known, missing, "not-an-id"], "properties": ["size"]}, "g"]]))
        .await?;
    assert_eq!(responses[0][1]["list"].as_array().map(Vec::len), Some(1));
    assert_eq!(responses[0][1]["notFound"], json!(["not-an-id", missing]));
    Ok(())
}
