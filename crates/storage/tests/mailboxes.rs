//! Read mailboxes and their messages the way IMAP serves them.

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, Uid},
};
use haku_storage::{DeliveryFingerprint, InstanceDatabases, InstanceId, NewMessage};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn instance(id: u128) -> InstanceId {
    InstanceId::from(uuid::Uuid::from_u128(id))
}

fn address() -> EmailAddress {
    "mail@example.test".parse().expect("test address is valid")
}

fn message(id: u128, size: u64) -> NewMessage {
    NewMessage {
        id: MessageId::from(uuid::Uuid::from_u128(id)),
        message_object: format!("{id:064x}").parse().expect("test key is valid"),
        fingerprint: DeliveryFingerprint::of(&id.to_be_bytes()),
        imap_metadata: haku_core::message::ImapMetadata::default(),
        size,
        received_at: 1_700_000_000 + i64::try_from(id).expect("small id"),
        subject: None,
        header_message_id: None,
        references: Vec::new(),
        headers: Vec::new(),
        sent_date: None,
    }
}

async fn seeded() -> Result<(tempfile::TempDir, InstanceDatabases), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let databases = InstanceDatabases::new(directory.path().to_owned());
    databases
        .create_mail_account(instance(1), &address(), "hash")
        .await?;
    for id in 1..=2 {
        databases
            .deliver_message(
                instance(1),
                &address(),
                &message(id, 10 * u64::try_from(id)?),
            )
            .await?;
    }
    Ok((directory, databases))
}

#[tokio::test]
async fn credential_identifies_the_mail_account() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let credential = databases
        .mail_account_credential(instance(1), &address())
        .await?
        .ok_or("mail account exists")?;
    assert_eq!(credential.password_hash, "hash");
    let stranger: EmailAddress = "nobody@example.test".parse()?;
    assert!(
        databases
            .mail_account_credential(instance(1), &stranger)
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn mailbox_contents_list_messages_by_uid() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let account = databases
        .mail_account_credential(instance(1), &address())
        .await?
        .ok_or("mail account exists")?
        .id;
    assert_eq!(
        databases.mailbox_names(instance(1), &account).await?,
        ["INBOX"]
    );
    let inbox = databases
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX exists")?;
    assert_eq!(inbox.uid_next, 3);
    assert!(inbox.uid_validity > 0);
    let uids: Vec<u32> = inbox.messages.iter().map(|entry| entry.uid.get()).collect();
    assert_eq!(uids, [1, 2]);
    assert_eq!(inbox.messages[1].size, 20);
    assert_eq!(inbox.messages[1].received_at, 1_700_000_002);
    assert!(
        databases
            .mailbox_contents(instance(1), &account, "Archive")
            .await?
            .is_none()
    );

    let uid = Uid::new(2).ok_or("valid UID")?;
    let stored = databases
        .mailbox_message(instance(1), &account, &inbox.id, uid)
        .await?
        .ok_or("message exists")?;
    assert_eq!(stored.as_str(), format!("{:064x}", 2));
    let missing = Uid::new(9).ok_or("valid UID")?;
    assert!(
        databases
            .mailbox_message(instance(1), &account, &inbox.id, missing)
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn another_mail_account_cannot_read_the_mailbox() -> TestResult {
    let (_directory, databases) = seeded().await?;
    let other: EmailAddress = "other@example.test".parse()?;
    databases
        .create_mail_account(instance(1), &other, "hash")
        .await?;
    let owner = databases
        .mail_account_credential(instance(1), &address())
        .await?
        .ok_or("mail account exists")?
        .id;
    let intruder = databases
        .mail_account_credential(instance(1), &other)
        .await?
        .ok_or("mail account exists")?
        .id;
    let inbox = databases
        .mailbox_contents(instance(1), &owner, "INBOX")
        .await?
        .ok_or("INBOX exists")?;
    let uid = Uid::new(1).ok_or("valid UID")?;
    assert!(
        databases
            .mailbox_message(instance(1), &intruder, &inbox.id, uid)
            .await?
            .is_none()
    );
    let own = databases
        .mailbox_contents(instance(1), &intruder, "INBOX")
        .await?
        .ok_or("INBOX exists")?;
    assert_eq!(own.messages, []);
    Ok(())
}
