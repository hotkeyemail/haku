//! Exercise IMAP write and search operations against real SQLite files.

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, ThreadId, Uid},
};
use haku_storage::{
    AppendMessage, AppendResult, DataType, DeliveryFingerprint, ExpungeResult, FlagUpdateMode,
    InstanceDatabases, InstanceId, MailAccountId, MailboxMutationOutcome, MailboxSearch,
    NewMessage, StoreFlagsResult, StoredMessageFlags, SubscribedMailbox, TransferOutcome,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn instance(id: u128) -> InstanceId {
    InstanceId::from(uuid::Uuid::from_u128(id))
}

fn address() -> EmailAddress {
    "mail@example.test".parse().expect("test address is valid")
}

fn uid(value: u32) -> Uid {
    Uid::new(value).expect("valid UID")
}

fn message(id: u128, subject: &str, received_at: i64) -> NewMessage {
    NewMessage {
        id: MessageId::from(uuid::Uuid::from_u128(id)),
        message_object: format!("{id:064x}").parse().expect("test key is valid"),
        fingerprint: DeliveryFingerprint::of(&id.to_be_bytes()),
        imap_metadata: haku_core::message::ImapMetadata::default(),
        size: u64::try_from(id).expect("small id") * 100,
        received_at,
        subject: Some(subject.to_owned()),
        header_message_id: Some(format!("{id}@example.test")),
        references: Vec::new(),
        headers: vec![
            ("from".into(), format!("Sender{id} <s{id}@outside.test>")),
            ("to".into(), "mail@example.test".into()),
            ("subject".into(), subject.to_owned()),
            ("x-tag".into(), format!("tag-{id}")),
        ],
        sent_date: Some(format!("2026-12-0{id}")),
    }
}

async fn setup()
-> Result<(tempfile::TempDir, InstanceDatabases, MailAccountId), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let databases = InstanceDatabases::new(directory.path().to_owned());
    databases
        .create_mail_account(instance(1), &address(), "hash")
        .await?;
    let account = databases
        .mail_account_credential(instance(1), &address())
        .await?
        .ok_or("mail account exists")?
        .id;
    Ok((directory, databases, account))
}

#[tokio::test]
async fn create_and_rename_mailboxes_update_change_log() -> TestResult {
    let (_dir, db, account) = setup().await?;

    assert_eq!(
        db.create_mailbox(instance(1), &account, "INBOX").await?,
        MailboxMutationOutcome::CannotCreateInbox
    );
    assert_eq!(
        db.create_mailbox(instance(1), &account, "").await?,
        MailboxMutationOutcome::InvalidName
    );
    assert_eq!(
        db.create_mailbox(instance(1), &account, "Work/Projects/2026/")
            .await?,
        MailboxMutationOutcome::Ok
    );
    assert_eq!(
        db.mailbox_names(instance(1), &account).await?,
        ["INBOX", "Work", "Work/Projects", "Work/Projects/2026"]
    );
    assert_eq!(
        db.create_mailbox(instance(1), &account, "Work/Projects")
            .await?,
        MailboxMutationOutcome::AlreadyExists
    );

    assert_eq!(
        db.rename_mailbox(instance(1), &account, "Work", "Work/Sub")
            .await?,
        MailboxMutationOutcome::InvalidName
    );
    assert_eq!(
        db.rename_mailbox(instance(1), &account, "Work", "INBOX")
            .await?,
        MailboxMutationOutcome::CannotRenameToInbox
    );
    assert_eq!(
        db.rename_mailbox(instance(1), &account, "Work", "Archive/Work")
            .await?,
        MailboxMutationOutcome::Ok
    );
    assert_eq!(
        db.mailbox_names(instance(1), &account).await?,
        [
            "INBOX",
            "Archive",
            "Archive/Work",
            "Archive/Work/Projects",
            "Archive/Work/Projects/2026",
        ]
    );

    let changes = db
        .changes(instance(1), &account, DataType::Mailbox, 0)
        .await?;
    assert!(changes.change_counter > 0);
    assert_ne!(changes.entries, []);
    Ok(())
}

#[tokio::test]
async fn delete_recreate_and_subscriptions_preserve_imap_rules() -> TestResult {
    let (_dir, db, account) = setup().await?;
    assert_eq!(
        db.create_mailbox(instance(1), &account, "Work/Projects")
            .await?,
        MailboxMutationOutcome::Ok
    );

    // Deleting a parent leaves its children intact and preserves subscriptions.
    assert_eq!(
        db.set_subscription(instance(1), &account, "Work", true)
            .await?,
        (MailboxMutationOutcome::Ok, true)
    );
    assert_eq!(
        db.set_subscription(instance(1), &account, "Work", true)
            .await?,
        (MailboxMutationOutcome::Ok, false)
    );
    assert_eq!(
        db.delete_mailbox(instance(1), &account, "INBOX").await?,
        MailboxMutationOutcome::CannotDeleteInbox
    );
    assert_eq!(
        db.delete_mailbox(instance(1), &account, "Work").await?,
        MailboxMutationOutcome::Ok
    );
    assert_eq!(
        db.mailbox_names(instance(1), &account).await?,
        ["INBOX", "Work/Projects"]
    );
    assert_eq!(
        db.subscribed_mailboxes(instance(1), &account).await?,
        [
            SubscribedMailbox {
                name: "INBOX".into(),
                selectable: true,
            },
            SubscribedMailbox {
                name: "Work".into(),
                selectable: false,
            },
        ]
    );

    // Recreating a deleted mailbox gets a strictly higher UIDVALIDITY.
    let before_recreate = db
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX exists")?;
    assert_eq!(
        db.create_mailbox(instance(1), &account, "Work").await?,
        MailboxMutationOutcome::Ok
    );
    let recreated = db
        .mailbox_contents(instance(1), &account, "Work")
        .await?
        .ok_or("Work exists")?;
    assert!(recreated.uid_validity > before_recreate.uid_validity);
    Ok(())
}

#[tokio::test]
async fn rename_inbox_moves_messages_and_leaves_inbox_empty() -> TestResult {
    let (_dir, db, account) = setup().await?;
    db.deliver_message(instance(1), &address(), &message(1, "One", 100))
        .await?;
    db.deliver_message(instance(1), &address(), &message(2, "Two", 200))
        .await?;
    db.create_mailbox(instance(1), &account, "INBOX/Keep")
        .await?;

    assert_eq!(
        db.rename_mailbox(instance(1), &account, "inbox", "OldInbox")
            .await?,
        MailboxMutationOutcome::Ok
    );
    let inbox = db
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX stays")?;
    assert_eq!(inbox.messages, []);
    let old = db
        .mailbox_contents(instance(1), &account, "OldInbox")
        .await?
        .ok_or("OldInbox exists")?;
    assert_eq!(old.messages.len(), 2);
    assert_eq!(old.messages[0].uid, uid(1));
    assert_eq!(old.messages[1].uid, uid(2));
    assert!(
        db.mailbox_names(instance(1), &account)
            .await?
            .contains(&"INBOX/Keep".to_owned())
    );
    Ok(())
}

#[tokio::test]
async fn store_flags_and_copy_isolate_deleted_per_mailbox() -> TestResult {
    let (_dir, db, account) = setup().await?;
    let m1 = db
        .deliver_message(instance(1), &address(), &message(1, "Alpha", 100))
        .await?
        .ok_or("delivered")?;
    let m2 = db
        .deliver_message(instance(1), &address(), &message(2, "Beta", 200))
        .await?
        .ok_or("delivered")?;
    db.create_mailbox(instance(1), &account, "Archive").await?;
    let inbox = db
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX exists")?;

    let stored = db
        .store_flags(
            instance(1),
            &account,
            &inbox.id,
            &[m1.uid],
            FlagUpdateMode::Add,
            false,
            &["$seen".into(), "$Forwarded".into()],
        )
        .await?;
    assert_eq!(
        stored,
        StoreFlagsResult {
            found: true,
            changed: true,
            change_counter: 4,
            messages: vec![StoredMessageFlags {
                uid: m1.uid,
                deleted: false,
                keywords: vec!["$Forwarded".into(), "$seen".into()],
            }],
        }
    );

    let copied = db
        .copy_messages(
            instance(1),
            &account,
            &inbox.id,
            "Archive",
            &[m1.uid, m2.uid],
            &[],
        )
        .await?;
    assert!(matches!(
        copied,
        TransferOutcome::Completed {
            ref source_uids,
            ref destination_uids,
            changed: true,
            ..
        } if source_uids == &[m1.uid, m2.uid] && destination_uids == &[uid(1), uid(2)]
    ));

    db.store_flags(
        instance(1),
        &account,
        &inbox.id,
        &[m1.uid],
        FlagUpdateMode::Add,
        true,
        &[],
    )
    .await?;
    let expunged = db
        .expunge_mailbox(instance(1), &account, &inbox.id, None)
        .await?;
    assert_eq!(
        expunged,
        ExpungeResult {
            found: true,
            change_counter: 7,
            expunged_uids: vec![m1.uid],
        }
    );

    let archive = db
        .mailbox_contents(instance(1), &account, "Archive")
        .await?
        .ok_or("Archive exists")?;
    assert_eq!(archive.messages.len(), 2);
    assert!(!archive.messages[0].deleted);
    assert_eq!(archive.messages[0].keywords, ["$Forwarded", "$seen"]);
    Ok(())
}

#[tokio::test]
async fn move_and_delete_cleanup_orphaned_messages() -> TestResult {
    let (_dir, db, account) = setup().await?;
    let m1 = db
        .deliver_message(instance(1), &address(), &message(1, "Alpha", 100))
        .await?
        .ok_or("delivered")?;
    let m2 = db
        .deliver_message(instance(1), &address(), &message(2, "Beta", 200))
        .await?
        .ok_or("delivered")?;
    db.create_mailbox(instance(1), &account, "Archive").await?;
    db.create_mailbox(instance(1), &account, "Trash").await?;
    let inbox = db
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX exists")?;

    let moved = db
        .move_messages(
            instance(1),
            &account,
            &inbox.id,
            "Trash",
            &[m2.uid],
            &[MessageId::from(uuid::Uuid::from_u128(99))],
        )
        .await?;
    assert!(matches!(
        moved,
        TransferOutcome::Completed {
            ref source_uids,
            ref destination_uids,
            changed: true,
            ..
        } if source_uids == &[m2.uid] && destination_uids == &[uid(1)]
    ));
    let inbox_after = db
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX exists")?;
    assert_eq!(inbox_after.messages.len(), 1);
    assert_eq!(inbox_after.messages[0].uid, m1.uid);

    db.delete_mailbox(instance(1), &account, "Archive").await?;
    db.store_flags(
        instance(1),
        &account,
        &inbox.id,
        &[m1.uid],
        FlagUpdateMode::Replace,
        true,
        &[],
    )
    .await?;
    db.expunge_mailbox(instance(1), &account, &inbox.id, Some(&[m1.uid]))
        .await?;
    let emails = db.emails(instance(1), &account, &[m1.id, m2.id]).await?;
    assert_eq!(emails.emails.len(), 1);
    assert_eq!(emails.emails[0].id, m2.id);
    Ok(())
}

fn append_sample(id: u128) -> AppendMessage {
    AppendMessage {
        imap_metadata: haku_core::message::ImapMetadata::default(),
        id: MessageId::from(uuid::Uuid::from_u128(id)),
        message_object: format!("{id:064x}").parse().expect("test key is valid"),
        size: 512,
        received_at: 1_796_500_000,
        subject: Some("Re: Quarterly Plan".into()),
        header_message_id: Some(format!("{id}@example.test")),
        references: vec!["1@example.test".into()],
        headers: vec![
            ("from".into(), "Bob <bob@outside.test>".into()),
            ("to".into(), "mail@example.test".into()),
            ("subject".into(), "Re: Quarterly Plan".into()),
            ("x-empty".into(), String::new()),
        ],
        sent_date: Some("2026-12-06".into()),
        deleted: false,
        keywords: vec!["$seen".into(), "Important".into()],
    }
}

#[tokio::test]
async fn append_threads_with_existing_conversation() -> TestResult {
    let (_dir, db, account) = setup().await?;
    let first = db
        .deliver_message(
            instance(1),
            &address(),
            &message(1, "Quarterly Plan", 1_796_400_000),
        )
        .await?
        .ok_or("delivered")?;
    let appended_sample = append_sample(20);
    let appended = db
        .append_message(instance(1), &account, "INBOX", &appended_sample)
        .await?;
    assert!(matches!(appended, AppendResult::Appended { uid: u, .. } if u == uid(2)));
    let thread = db
        .threads(instance(1), &account, &[ThreadId::from(first.id)])
        .await?;
    assert_eq!(thread.threads[0].1, [first.id, appended_sample.id]);
    Ok(())
}

#[tokio::test]
async fn plain_sql_search_covers_metadata_and_headers() -> TestResult {
    let (_dir, db, account) = setup().await?;
    db.deliver_message(
        instance(1),
        &address(),
        &message(1, "Quarterly Plan", 1_796_400_000),
    )
    .await?;
    db.append_message(instance(1), &account, "INBOX", &append_sample(20))
        .await?;
    let inbox = db
        .mailbox_contents(instance(1), &account, "INBOX")
        .await?
        .ok_or("INBOX")?;

    let search = |criteria: MailboxSearch| {
        let db = &db;
        let account = &account;
        let inbox_id = &inbox.id;
        async move {
            db.search_mailbox(instance(1), account, inbox_id, &criteria)
                .await
        }
    };

    assert_eq!(search(MailboxSearch::All).await?.uids, [uid(1), uid(2)]);
    assert_eq!(
        search(MailboxSearch::Keyword {
            keyword: "$seen".into(),
            present: true,
        })
        .await?
        .uids,
        [uid(2)]
    );
    assert_eq!(
        search(MailboxSearch::Keyword {
            keyword: "important".into(),
            present: true,
        })
        .await?
        .uids,
        [uid(2)]
    );
    assert_eq!(
        search(MailboxSearch::Header {
            name: "From".into(),
            value: "bob".into(),
        })
        .await?
        .uids,
        [uid(2)]
    );
    assert_eq!(
        search(MailboxSearch::Header {
            name: "X-Empty".into(),
            value: String::new(),
        })
        .await?
        .uids,
        [uid(2)]
    );
    assert_eq!(
        search(MailboxSearch::SentOn("2026-12-06".into()))
            .await?
            .uids,
        [uid(2)]
    );
    assert_eq!(
        search(MailboxSearch::Not(Box::new(MailboxSearch::SentBefore(
            "2026-12-05".into()
        ))))
        .await?
        .uids,
        [uid(2)]
    );
    assert_eq!(
        search(MailboxSearch::And(vec![
            MailboxSearch::Larger(200),
            MailboxSearch::UidRanges(vec![(1, 2)]),
        ]))
        .await?
        .uids,
        [uid(2)]
    );
    Ok(())
}

#[tokio::test]
async fn another_mail_account_cannot_mutate_or_search_mailbox() -> TestResult {
    let (_dir, db, owner) = setup().await?;
    db.deliver_message(instance(1), &address(), &message(1, "Secret", 100))
        .await?;
    let other: EmailAddress = "other@example.test".parse()?;
    db.create_mail_account(instance(1), &other, "hash").await?;
    let intruder = db
        .mail_account_credential(instance(1), &other)
        .await?
        .ok_or("other exists")?
        .id;
    let owner_inbox = db
        .mailbox_contents(instance(1), &owner, "INBOX")
        .await?
        .ok_or("INBOX")?;

    assert!(
        !db.store_flags(
            instance(1),
            &intruder,
            &owner_inbox.id,
            &[uid(1)],
            FlagUpdateMode::Add,
            false,
            &["$seen".into()],
        )
        .await?
        .found
    );
    assert!(
        !db.search_mailbox(instance(1), &intruder, &owner_inbox.id, &MailboxSearch::All)
            .await?
            .found
    );
    assert_eq!(
        db.copy_messages(
            instance(1),
            &intruder,
            &owner_inbox.id,
            "INBOX",
            &[uid(1)],
            &[],
        )
        .await?,
        TransferOutcome::SourceNotFound
    );
    Ok(())
}
