//! Exercise the reads behind JMAP against real SQLite files.

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, ThreadId},
};
use haku_storage::{
    DataType, DeliveryFingerprint, EmailFilter, EmailQuery, EmailSort, EmailSortProperty,
    InstanceDatabases, InstanceId, MailAccountId, NewMessage,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn instance(id: u128) -> InstanceId {
    InstanceId::from(uuid::Uuid::from_u128(id))
}

fn address() -> EmailAddress {
    "mail@example.test".parse().expect("test address is valid")
}

fn id(value: u128) -> MessageId {
    MessageId::from(uuid::Uuid::from_u128(value))
}

fn message(value: u128, subject: &str, received_at: i64, references: &[&str]) -> NewMessage {
    NewMessage {
        id: id(value),
        message_object: format!("{value:064x}").parse().expect("test key is valid"),
        fingerprint: DeliveryFingerprint::of(&value.to_be_bytes()),
        imap_metadata: haku_core::message::ImapMetadata::default(),
        size: u64::try_from(value).expect("small test ID") * 100,
        received_at,
        subject: Some(subject.to_owned()),
        header_message_id: Some(format!("{value}@x")),
        references: references.iter().map(|&id| id.to_owned()).collect(),
        headers: Vec::new(),
        sent_date: None,
    }
}

struct Seeded {
    _directory: tempfile::TempDir,
    databases: InstanceDatabases,
    mail_account_id: MailAccountId,
}

/// A mail account with three messages: 1 and 3 in one thread, 2 in another.
async fn seeded() -> Result<Seeded, Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let databases = InstanceDatabases::new(directory.path().to_owned());
    databases
        .create_mail_account(instance(1), &address(), "hash")
        .await?;
    for message in [
        message(1, "Plans", 300, &[]),
        message(2, "Other", 100, &[]),
        message(3, "Re: Plans", 200, &["1@x"]),
    ] {
        databases
            .deliver_message(instance(1), &address(), &message)
            .await?
            .ok_or("mail account exists")?;
    }
    let credential = databases
        .mail_account_credential(instance(1), &address())
        .await?
        .ok_or("mail account exists")?;
    assert_eq!(credential.password_hash, "hash");
    Ok(Seeded {
        _directory: directory,
        databases,
        mail_account_id: credential.id,
    })
}

#[tokio::test]
async fn mailboxes_count_messages_and_threads() -> TestResult {
    let seeded = seeded().await?;
    let snapshot = seeded
        .databases
        .mailboxes(instance(1), &seeded.mail_account_id)
        .await?;
    assert_eq!(snapshot.change_counter, 3);
    let [inbox] = snapshot.mailboxes.as_slice() else {
        return Err("one mailbox".into());
    };
    assert_eq!(inbox.role.as_deref(), Some("inbox"));
    assert_eq!((inbox.total_emails, inbox.total_threads), (3, 2));
    Ok(())
}

#[tokio::test]
async fn emails_carry_their_thread_mailboxes_and_object() -> TestResult {
    let seeded = seeded().await?;
    let snapshot = seeded
        .databases
        .emails(instance(1), &seeded.mail_account_id, &[id(3), id(9)])
        .await?;
    let [email] = snapshot.emails.as_slice() else {
        return Err("only the existing email".into());
    };
    assert_eq!(email.thread_id, ThreadId::from(id(1)));
    assert_eq!(email.mailbox_ids.len(), 1);
    assert_eq!(email.message_object.as_str(), format!("{:064x}", 3));
    assert_eq!((email.size, email.received_at), (300, 200));
    Ok(())
}

#[tokio::test]
async fn threads_list_emails_in_received_order() -> TestResult {
    let seeded = seeded().await?;
    let snapshot = seeded
        .databases
        .threads(
            instance(1),
            &seeded.mail_account_id,
            &[ThreadId::from(id(1))],
        )
        .await?;
    let [(thread, emails)] = snapshot.threads.as_slice() else {
        return Err("one thread".into());
    };
    assert_eq!(*thread, ThreadId::from(id(1)));
    assert_eq!(emails, &[id(3), id(1)]);
    Ok(())
}

#[tokio::test]
async fn change_log_marks_mailbox_count_updates() -> TestResult {
    let seeded = seeded().await?;
    let log = seeded
        .databases
        .changes(instance(1), &seeded.mail_account_id, DataType::Mailbox, 1)
        .await?;
    assert_eq!(log.change_counter, 3);
    let changes: Vec<_> = log.entries.iter().map(|entry| entry.change).collect();
    assert_eq!(changes, [2, 3]);
    assert!(log.entries.iter().all(|entry| entry.counts_only));
    let emails = seeded
        .databases
        .changes(instance(1), &seeded.mail_account_id, DataType::Email, 1)
        .await?;
    let created: Vec<_> = emails
        .entries
        .iter()
        .map(|entry| entry.created_at)
        .collect();
    assert_eq!(created, [Some(2), Some(3)]);
    assert!(log.entries.iter().all(|entry| entry.created_at.is_none()));
    let threads = seeded
        .databases
        .changes(instance(1), &seeded.mail_account_id, DataType::Thread, 0)
        .await?;
    let created: Vec<_> = threads
        .entries
        .iter()
        .map(|entry| entry.created_at)
        .collect();
    assert_eq!(created, [Some(1), Some(2), Some(1)]);
    assert!(emails.entries.iter().all(|entry| !entry.counts_only));
    Ok(())
}

#[tokio::test]
async fn email_query_filters_sorts_and_collapses() -> TestResult {
    let seeded = seeded().await?;
    let query = |filter, property, collapse_threads| EmailQuery {
        filter,
        sort: vec![EmailSort {
            property,
            is_ascending: true,
        }],
        collapse_threads,
    };
    let databases = &seeded.databases;
    let account = &seeded.mail_account_id;
    let by_date = databases
        .query_emails(
            instance(1),
            account,
            &query(None, EmailSortProperty::ReceivedAt, false),
        )
        .await?;
    assert_eq!(by_date.change_counter, 3);
    let ids =
        |results: &[(MessageId, ThreadId)]| results.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    assert_eq!(ids(&by_date.emails), [id(2), id(3), id(1)]);
    let subject = EmailFilter::Subject("plans".into());
    let matching = databases
        .query_emails(
            instance(1),
            account,
            &query(Some(subject), EmailSortProperty::Size, false),
        )
        .await?;
    assert_eq!(ids(&matching.emails), [id(1), id(3)]);
    let not_big = EmailFilter::Not(vec![EmailFilter::MinSize(200)]);
    let small = databases
        .query_emails(
            instance(1),
            account,
            &query(Some(not_big), EmailSortProperty::Size, false),
        )
        .await?;
    assert_eq!(ids(&small.emails), [id(1)]);
    let collapsed = databases
        .query_emails(
            instance(1),
            account,
            &query(None, EmailSortProperty::ReceivedAt, true),
        )
        .await?;
    assert_eq!(ids(&collapsed.emails), [id(2), id(3)]);
    Ok(())
}

#[tokio::test]
async fn another_instance_cannot_read_the_mail_account() -> TestResult {
    let seeded = seeded().await?;
    let other = instance(2);
    seeded
        .databases
        .create_mail_account(other, &address(), "other")
        .await?;
    let emails = seeded
        .databases
        .emails(other, &seeded.mail_account_id, &[id(1)])
        .await?;
    assert!(emails.emails.is_empty());
    assert!(
        !seeded
            .databases
            .mail_account_has_message_object(
                other,
                &seeded.mail_account_id,
                &format!("{:064x}", 1).parse()?
            )
            .await?
    );
    assert!(
        seeded
            .databases
            .mail_account_has_message_object(
                instance(1),
                &seeded.mail_account_id,
                &format!("{:064x}", 1).parse()?
            )
            .await?
    );
    Ok(())
}
