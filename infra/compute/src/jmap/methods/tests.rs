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
                    imap_metadata: haku_core::message::ImapMetadata::default(),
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
            registry: None,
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
async fn email_query_matches_content_and_nested_conditions() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    fixture.deliver(2, "Second", 200).await?;
    let account = fixture.account();
    let responses = fixture.request(json!([
        ["Email/query", {"accountId": account, "filter": {"operator": "AND", "conditions": [
            {"from": "sender@outside.test"}, {"body": "second"},
            {"header": ["Subject", "second"]}, {"notKeyword": "$seen"}
        ]}}, "a"],
        ["Email/query", {"accountId": account, "filter": {"operator": "NOT", "conditions": [{"text": "First"}]}}, "b"],
        ["Email/get", {"accountId": account, "properties": ["subject"]}, "c"],
        ["Thread/get", {"accountId": account}, "d"]
    ])).await?;
    let second = MessageId::from(uuid::Uuid::from_u128(2)).to_string();
    assert_eq!(responses[0][1]["ids"], json!([second]));
    assert_eq!(responses[1][1]["ids"], json!([second]));
    assert_eq!(responses[2][1]["list"].as_array().map(Vec::len), Some(2));
    assert_eq!(responses[3][1]["list"].as_array().map(Vec::len), Some(2));
    Ok(())
}

#[tokio::test]
async fn email_query_matches_keyword_filters() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    fixture.deliver(2, "Second", 200).await?;
    let first = MessageId::from(uuid::Uuid::from_u128(1)).to_string();
    let second = MessageId::from(uuid::Uuid::from_u128(2)).to_string();
    let account = fixture.account();
    let responses = fixture.request(json!([
        ["Email/set", {"accountId": account, "update": {first.clone(): {"keywords/$seen": true}}}, "set"],
        ["Email/query", {"accountId": account, "filter": {"hasKeyword": "$SEEN"}}, "has"],
        ["Email/query", {"accountId": account, "filter": {"notKeyword": "$seen"}}, "not"],
        ["Email/query", {"accountId": account, "filter": {"someInThreadHaveKeyword": "$SEEN"}}, "thread"]
    ])).await?;
    assert_eq!(responses[1][1]["ids"], json!([first]));
    assert_eq!(responses[2][1]["ids"], json!([second]));
    assert_eq!(responses[3][1]["ids"], json!([first]));
    assert_eq!(responses[3][1]["canCalculateChanges"], false);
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
            ["Email/query", {"accountId": account, "filter": {"unknownCondition": "$seen"}}, "q"],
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

#[tokio::test]
async fn mailbox_set_create_update_query_and_destroy_work_end_to_end() -> Result<()> {
    let fixture = Fixture::new().await?;
    let account = fixture.account();
    let created = fixture
        .request(json!([
            ["Mailbox/set", {
                "accountId": account,
                "ifInState": "0",
                "create": {
                    "child": {"name": "Projects", "parentId": "#parent", "sortOrder": 2},
                    "parent": {"name": "Work", "role": "archive", "sortOrder": 1, "isSubscribed": true}
                }
            }, "s1"],
            ["Mailbox/query", {
                "accountId": account,
                "sort": [{"property": "sortOrder", "isAscending": true}],
                "sortAsTree": true
            }, "q1"],
            ["Mailbox/get", {
                "accountId": account,
                "#ids": {"resultOf": "q1", "name": "Mailbox/query", "path": "/ids"}
            }, "g1"]
        ]))
        .await?;

    assert_eq!(created[0][1]["oldState"], "0");
    assert_eq!(created[0][1]["newState"], "1");
    let parent_id = created[0][1]["created"]["parent"]["id"]
        .as_str()
        .context("parent id")?
        .to_owned();
    let child_id = created[0][1]["created"]["child"]["id"]
        .as_str()
        .context("child id")?
        .to_owned();
    assert_eq!(created[0][1]["created"]["child"]["isSubscribed"], false);
    assert_eq!(created[2][1]["list"][1]["id"], parent_id);
    assert_eq!(created[2][1]["list"][2]["parentId"], parent_id);

    // Duplicate sibling name returns alreadyExists.
    let duplicate = fixture
        .request(json!([[
            "Mailbox/set",
            {"accountId": account, "create": {"dup": {"name": "Work"}}},
            "dup"
        ]]))
        .await?;
    assert_eq!(
        duplicate[0][1]["notCreated"]["dup"]["type"],
        "alreadyExists"
    );

    // State mismatch rejects before mutating.
    let mismatch = fixture
        .request(json!([[
            "Mailbox/set",
            {"accountId": account, "ifInState": "0", "destroy": [child_id]},
            "m"
        ]]))
        .await?;
    assert_eq!(mismatch[0][1]["type"], "stateMismatch");

    // Update name and destroy child then parent.
    let updated = fixture
        .request(json!([
            ["Mailbox/set", {
                "accountId": account,
                "update": { &child_id: {"name": "Active"} },
                "destroy": [&parent_id, &child_id]
            }, "u1"]
        ]))
        .await?;
    assert_eq!(
        updated[0][1]["notUpdated"][&child_id]["type"],
        "willDestroy"
    );
    assert_eq!(updated[0][1]["destroyed"], json!([child_id, parent_id]));
    Ok(())
}

async fn seed_upload(fixture: &Fixture, raw: &[u8]) -> Result<String> {
    let blob_key = fixture.message_storage.put(instance(), raw).await?;
    let now = crate::delivery::received_at().context("system clock")?;
    fixture
        .databases
        .record_upload(
            instance(),
            &fixture.mail_account_id,
            &blob_key,
            u64::try_from(raw.len())?,
            "message/rfc822",
            now,
        )
        .await?;
    Ok(blob_key.as_str().to_owned())
}

async fn assert_imported_searchable(fixture: &Fixture, mailbox_id: &str) -> Result<()> {
    for criteria in [
        haku_storage::MailboxSearch::Header {
            name: "From".into(),
            value: "ada@outside.test".into(),
        },
        haku_storage::MailboxSearch::Header {
            name: "Subject".into(),
            value: "Imported thread".into(),
        },
        haku_storage::MailboxSearch::SentOn("2026-12-05".into()),
    ] {
        let found = fixture
            .databases
            .search_mailbox(instance(), &fixture.mail_account_id, mailbox_id, &criteria)
            .await?;
        assert_eq!(found.uids.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn email_import_indexes_headers_and_sent_date_for_imap_search() -> Result<()> {
    let fixture = Fixture::new().await?;
    let account = fixture.account();
    let raw = b"From: Ada <ada@outside.test>\r\n\
          Subject: Imported thread\r\n\
          Date: Sat, 5 Dec 2026 10:00:00 +0000\r\n\
          Message-ID: <imp-search@outside.test>\r\n\r\nHello import\r\n";
    let blob_key = seed_upload(&fixture, raw).await?;
    let responses = fixture
        .request(json!([
            ["Mailbox/set", {
                "accountId": account,
                "create": { "arch": {"name": "Archive", "role": "archive"} }
            }, "m1"],
            ["Email/import", {
                "accountId": account,
                "emails": {
                    "e1": { "blobId": blob_key, "mailboxIds": { "#arch": true } }
                }
            }, "i1"]
        ]))
        .await?;
    let archive_id = responses[0][1]["created"]["arch"]["id"]
        .as_str()
        .context("archive id")?;
    assert_imported_searchable(&fixture, archive_id).await?;
    let mailbox = fixture
        .databases
        .mailbox_contents(instance(), &fixture.mail_account_id, "Archive")
        .await?
        .context("archive exists")?;
    let expected = haku_protocol::imap::message_metadata(raw);
    assert_eq!(
        mailbox.messages[0].envelope.as_ref(),
        Some(&expected.envelope)
    );
    assert_eq!(
        mailbox.messages[0].body_structure.as_ref(),
        Some(&expected.body_structure)
    );
    Ok(())
}

#[tokio::test]
async fn blob_upload_email_import_and_email_set_update_and_destroy() -> Result<()> {
    let fixture = Fixture::new().await?;
    let account = fixture.account();
    let blob_key = seed_upload(
        &fixture,
        b"From: Ada <ada@outside.test>\r\n\
          Subject: Imported thread\r\n\
          Message-ID: <imp-1@outside.test>\r\n\r\nHello import\r\n",
    )
    .await?;

    let responses = fixture
        .request(json!([
            ["Mailbox/set", {
                "accountId": account,
                "create": { "arch": {"name": "Archive", "role": "archive"} }
            }, "m1"],
            ["Email/import", {
                "accountId": account,
                "emails": {
                    "e1": {
                        "blobId": blob_key,
                        "mailboxIds": { "#arch": true },
                        "keywords": { "$seen": true }
                    },
                    "bad": {
                        "blobId": "0".repeat(64),
                        "mailboxIds": { "#arch": true }
                    }
                }
            }, "i1"],
            ["Email/get", {
                "accountId": account,
                "ids": ["#e1"],
                "properties": ["subject", "keywords", "mailboxIds"]
            }, "g1"]
        ]))
        .await?;

    let archive_id = responses[0][1]["created"]["arch"]["id"]
        .as_str()
        .context("archive id")?
        .to_owned();
    let imported_id = responses[1][1]["created"]["e1"]["id"]
        .as_str()
        .context("imported id")?
        .to_owned();
    assert_eq!(
        responses[1][1]["notCreated"]["bad"]["type"],
        "invalidProperties"
    );
    assert_eq!(
        responses[1][1]["notCreated"]["bad"]["properties"],
        json!(["blobId"])
    );
    assert_eq!(responses[2][1]["list"][0]["subject"], "Imported thread");
    assert_eq!(
        responses[2][1]["list"][0]["keywords"],
        json!({"$seen": true})
    );
    assert_eq!(
        responses[2][1]["list"][0]["mailboxIds"],
        json!({ &archive_id: true })
    );

    let state_before_set = responses[1][1]["newState"]
        .as_str()
        .context("state")?
        .to_owned();
    let patched = fixture
        .request(json!([
            ["Email/set", {
                "accountId": account,
                "ifInState": state_before_set,
                "update": {
                    &imported_id: {
                        "keywords/$seen": null,
                        "keywords/$flagged": true
                    }
                }
            }, "p1"],
            ["Email/get", {
                "accountId": account,
                "ids": [&imported_id],
                "properties": ["keywords"]
            }, "g2"],
            ["Email/set", {
                "accountId": account,
                "destroy": [&imported_id]
            }, "d1"],
            ["Email/changes", {
                "accountId": account,
                "sinceState": state_before_set
            }, "c1"]
        ]))
        .await?;

    assert_eq!(
        patched[1][1]["list"][0]["keywords"],
        json!({"$flagged": true})
    );
    assert_eq!(patched[2][1]["destroyed"], json!([imported_id]));
    assert_eq!(patched[3][1]["destroyed"], json!([imported_id]));
    Ok(())
}

mod query_changes;
