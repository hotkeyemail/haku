//! Exercise message delivery against real SQLite files and a real directory.

use std::collections::BTreeSet;

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, ThreadId},
};
use haku_storage::{
    DeliveryFingerprint, InstanceDatabases, InstanceId, MessageStorage, NewMessage,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const INSTANCE: u128 = 1;

fn instance(id: u128) -> InstanceId {
    InstanceId::from(uuid::Uuid::from_u128(id))
}

fn address() -> EmailAddress {
    "mail@example.test".parse().expect("test address is valid")
}

fn message(id: u128, subject: &str, message_id: &str, references: &[&str]) -> NewMessage {
    NewMessage {
        id: MessageId::from(uuid::Uuid::from_u128(id)),
        message_object: "a".repeat(64).parse().expect("test key is valid"),
        fingerprint: DeliveryFingerprint::of(message_id.as_bytes()),
        imap_metadata: haku_core::message::ImapMetadata::default(),
        size: 100,
        received_at: 1_700_000_000,
        subject: Some(subject.to_owned()),
        header_message_id: Some(message_id.to_owned()),
        references: references.iter().map(|&id| id.to_owned()).collect(),
        headers: Vec::new(),
        sent_date: None,
    }
}

async fn seeded() -> Result<(tempfile::TempDir, InstanceDatabases), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let databases = InstanceDatabases::new(directory.path().to_owned());
    databases
        .create_mail_account(instance(INSTANCE), &address(), "hash")
        .await?;
    Ok((directory, databases))
}

#[tokio::test]
async fn delivered_message_enters_the_inbox_with_increasing_uids() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let first = databases
        .deliver_message(
            instance(INSTANCE),
            &address(),
            &message(1, "a", "<1@x>", &[]),
        )
        .await?
        .ok_or("mail account exists")?;
    let second = databases
        .deliver_message(
            instance(INSTANCE),
            &address(),
            &message(2, "b", "<2@x>", &[]),
        )
        .await?
        .ok_or("mail account exists")?;
    assert_eq!(first.uid.get(), 1);
    assert_eq!(second.uid.get(), 2);
    assert_eq!(first.id, MessageId::from(uuid::Uuid::from_u128(1)));
    assert_eq!(first.change, 1);
    assert_eq!(second.change, 2);
    Ok(())
}

#[tokio::test]
async fn exhausted_uid_range_rejects_delivery_without_writing() -> TestResult {
    use sqlx::Connection;

    let (directory, databases) = seeded().await?;
    let path = directory
        .path()
        .join(format!("{}.sqlite3", instance(INSTANCE)));
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path);
    let mut connection = sqlx::SqliteConnection::connect_with(&options).await?;
    sqlx::query("UPDATE mailboxes SET uid_next = ? WHERE role = 'inbox'")
        .bind(i64::from(u32::MAX) + 1)
        .execute(&mut connection)
        .await?;
    assert!(
        databases
            .deliver_message(
                instance(INSTANCE),
                &address(),
                &message(1, "a", "<1@x>", &[])
            )
            .await
            .is_err()
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM messages")
        .fetch_one(&mut connection)
        .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[tokio::test]
async fn unknown_mail_account_is_not_delivered() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let stranger: EmailAddress = "nobody@example.test".parse()?;
    assert!(
        !databases
            .mail_account_exists(instance(INSTANCE), &stranger)
            .await?
    );
    assert!(
        databases
            .mail_account_exists(instance(INSTANCE), &address())
            .await?
    );
    assert!(
        databases
            .deliver_message(
                instance(INSTANCE),
                &stranger,
                &message(1, "a", "<1@x>", &[])
            )
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn another_instance_does_not_see_the_mail_account() -> TestResult {
    let (_directory, databases) = seeded().await?;
    assert!(
        !databases
            .mail_account_exists(instance(2), &address())
            .await?
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_deliveries_get_distinct_consecutive_uids_and_changes() -> TestResult {
    const DELIVERIES: u128 = 24;
    let (_directory, databases) = seeded().await?;
    let databases = std::sync::Arc::new(databases);
    let tasks: Vec<_> = (1..=DELIVERIES)
        .map(|id| {
            let databases = std::sync::Arc::clone(&databases);
            tokio::spawn(async move {
                databases
                    .deliver_message(
                        instance(INSTANCE),
                        &address(),
                        &message(id, &format!("s{id}"), &format!("<{id}@x>"), &[]),
                    )
                    .await
            })
        })
        .collect();
    let mut uids = BTreeSet::new();
    let mut changes = BTreeSet::new();
    for task in tasks {
        let stored = task.await??.ok_or("mail account exists")?;
        uids.insert(stored.uid.get());
        changes.insert(stored.change);
    }
    let expected = 1..=u32::try_from(DELIVERIES)?;
    assert_eq!(uids, expected.clone().collect());
    assert_eq!(changes, expected.map(u64::from).collect());
    Ok(())
}

#[tokio::test]
async fn a_reply_joins_the_thread_of_the_message_it_references() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let deliver = |message: NewMessage| {
        let databases = &databases;
        async move {
            databases
                .deliver_message(instance(INSTANCE), &address(), &message)
                .await
                .map(|stored| stored.map(|stored| stored.thread_id))
        }
    };
    let original = deliver(message(1, "Plan", "<1@x>", &[])).await?;
    assert_eq!(
        original,
        Some(ThreadId::from(MessageId::from(uuid::Uuid::from_u128(1))))
    );
    let reply = deliver(message(2, "Re: plan", "<2@x>", &["<1@x>"])).await?;
    let late_reply = deliver(message(3, "RE: Plan", "<3@x>", &["<1@x>", "<2@x>"])).await?;
    let other_subject = deliver(message(4, "Something else", "<4@x>", &["<1@x>"])).await?;
    let unrelated = deliver(message(5, "Plan", "<5@x>", &[])).await?;
    assert_eq!(reply, original);
    assert_eq!(late_reply, original);
    assert_ne!(other_subject, original);
    assert_ne!(unrelated, original);
    Ok(())
}

#[tokio::test]
async fn message_object_is_stored_once_per_content() -> TestResult {
    let directory = tempfile::tempdir()?;
    let storage = MessageStorage::new(directory.path().to_owned());
    let first = storage
        .put(instance(INSTANCE), b"Subject: a\r\n\r\nx\r\n")
        .await?;
    let again = storage
        .put(instance(INSTANCE), b"Subject: a\r\n\r\nx\r\n")
        .await?;
    let other = storage
        .put(instance(INSTANCE), b"Subject: b\r\n\r\nx\r\n")
        .await?;
    assert_eq!(first, again);
    assert_ne!(first, other);
    assert_eq!(
        storage.get(instance(INSTANCE), &first).await?,
        b"Subject: a\r\n\r\nx\r\n"
    );
    assert!(storage.get(instance(2), &first).await.is_err());
    Ok(())
}

/// One day longer than any sender keeps retrying.
const AFTER_RETRY_WINDOW: i64 = 6 * 24 * 60 * 60;

fn attempt(id: u128, received_at: i64) -> NewMessage {
    NewMessage {
        received_at,
        ..message(id, "Plan", "<retried@x>", &[])
    }
}

#[tokio::test]
async fn retried_delivery_stores_one_copy_per_recipient() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let other: EmailAddress = "other@example.test".parse()?;
    let first = attempt(1, 1_700_000_000);
    let stored = databases
        .deliver_message(instance(INSTANCE), &address(), &first)
        .await?
        .ok_or("mail account exists")?;
    // Storing fails for the second recipient, so the sender retries both.
    assert!(
        databases
            .deliver_message(instance(INSTANCE), &other, &first)
            .await?
            .is_none()
    );
    databases
        .create_mail_account(instance(INSTANCE), &other, "hash")
        .await?;
    let retry = attempt(2, 1_700_000_600);
    let again = databases
        .deliver_message(instance(INSTANCE), &address(), &retry)
        .await?
        .ok_or("mail account exists")?;
    let other_stored = databases
        .deliver_message(instance(INSTANCE), &other, &retry)
        .await?
        .ok_or("mail account exists")?;
    assert_eq!(again, stored);
    assert_eq!(other_stored.uid.get(), 1);
    assert_eq!(other_stored.id, retry.id);
    let next = databases
        .deliver_message(
            instance(INSTANCE),
            &address(),
            &message(3, "b", "<3@x>", &[]),
        )
        .await?
        .ok_or("mail account exists")?;
    assert_eq!(next.uid.get(), 2);
    assert_eq!(next.change, 2);
    Ok(())
}

#[tokio::test]
async fn same_message_after_the_retry_window_is_a_new_copy() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let first = databases
        .deliver_message(instance(INSTANCE), &address(), &attempt(1, 1_700_000_000))
        .await?
        .ok_or("mail account exists")?;
    let later = databases
        .deliver_message(
            instance(INSTANCE),
            &address(),
            &attempt(2, 1_700_000_000 + AFTER_RETRY_WINDOW),
        )
        .await?
        .ok_or("mail account exists")?;
    assert_eq!(first.uid.get(), 1);
    assert_eq!(later.uid.get(), 2);
    Ok(())
}

#[tokio::test]
async fn removing_one_mail_account_keeps_the_other_delivery_and_shared_object() -> TestResult {
    let (directory, databases) = seeded().await?;
    let instance_id = instance(INSTANCE);
    let removed = address();
    let remaining: EmailAddress = "remaining@example.test".parse()?;
    databases
        .create_mail_account(instance_id, &remaining, "other hash")
        .await?;
    let storage = MessageStorage::new(directory.path().join("messages"));
    let bytes = b"Subject: Shared message\r\n\r\nShared body\r\n";
    let key = storage.put(instance_id, bytes).await?;
    for (id, recipient) in [(1, &removed), (2, &remaining)] {
        let mut delivery = message(id, "Shared message", "<shared@example.test>", &[]);
        delivery.message_object = key.clone();
        assert!(
            databases
                .deliver_message(instance_id, recipient, &delivery)
                .await?
                .is_some()
        );
    }

    let removed_id = databases
        .mail_account_credential(instance_id, &removed)
        .await?
        .ok_or("removed account exists before deletion")?
        .id;
    assert!(databases.remove_mail_account(instance_id, &removed).await?);
    assert!(!databases.remove_mail_account(instance_id, &removed).await?);
    assert!(
        databases
            .mail_account_credential(instance_id, &removed)
            .await?
            .is_none()
    );
    let credential = databases
        .mail_account_credential(instance_id, &remaining)
        .await?
        .ok_or("remaining account exists")?;
    let inbox = databases
        .mailbox_contents(instance_id, &credential.id, "INBOX")
        .await?
        .ok_or("remaining INBOX exists")?;
    assert_eq!(inbox.messages.len(), 1);
    assert!(
        databases
            .mailbox_contents(instance_id, &removed_id, "INBOX")
            .await?
            .is_none()
    );
    assert_eq!(
        databases
            .mailbox_message(
                instance_id,
                &credential.id,
                &inbox.id,
                inbox.messages[0].uid
            )
            .await?,
        Some(key.clone())
    );
    assert_eq!(storage.get(instance_id, &key).await?, bytes);
    Ok(())
}
