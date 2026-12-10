//! Exercise JMAP Mailbox/set, Email/set, Email/import and uploads against real SQLite files.

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, ThreadId},
};
use haku_storage::{
    CreateMailboxInput, DataType, DeliveryFingerprint, EmailPatchInput, EmailSetFailure,
    EmailSetRequest, ImportEmailInput, InstanceDatabases, InstanceId, MailAccountId,
    MailboxSetFailure, MailboxSetRequest, MessageObjectKey, NewMessage, UPLOAD_RETENTION_SECONDS,
    UpdateEmailInput, UpdateMailboxInput,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn instance(id: u128) -> InstanceId {
    InstanceId::from(uuid::Uuid::from_u128(id))
}

fn address(local: &str) -> EmailAddress {
    format!("{local}@example.test")
        .parse()
        .expect("test address is valid")
}

fn uuid_str(value: u128) -> String {
    uuid::Uuid::from_u128(value).to_string()
}

fn msg_id(value: u128) -> MessageId {
    MessageId::from(uuid::Uuid::from_u128(value))
}

fn key(value: u128) -> MessageObjectKey {
    format!("{value:064x}").parse().expect("valid key")
}

struct Seeded {
    _directory: tempfile::TempDir,
    databases: InstanceDatabases,
    account: MailAccountId,
    inbox_id: String,
}

async fn seeded() -> Result<Seeded, Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let databases = InstanceDatabases::new(directory.path().to_owned());
    let addr = address("user");
    databases
        .create_mail_account(instance(1), &addr, "hash")
        .await?;
    let account = databases
        .mail_account_credential(instance(1), &addr)
        .await?
        .ok_or("account exists")?
        .id;
    let mailboxes = databases.mailboxes(instance(1), &account).await?;
    let inbox_id = mailboxes.mailboxes[0].id.clone();
    Ok(Seeded {
        _directory: directory,
        databases,
        account,
        inbox_id,
    })
}

fn sample_message(id: u128, subject: &str, header_id: &str, refs: &[&str]) -> NewMessage {
    NewMessage {
        id: msg_id(id),
        message_object: key(id),
        fingerprint: DeliveryFingerprint::of(header_id.as_bytes()),
        imap_metadata: haku_core::message::ImapMetadata::default(),
        size: 128,
        received_at: 1_700_000_000 + i64::try_from(id).expect("small id"),
        subject: Some(subject.to_owned()),
        header_message_id: Some(header_id.to_owned()),
        references: refs.iter().map(|s| (*s).to_owned()).collect(),
        headers: Vec::new(),
        sent_date: None,
    }
}

fn create_mailbox_input(
    creation_id: &str,
    assigned_id: String,
    name: &str,
    parent_id: Option<&str>,
    role: Option<&str>,
) -> CreateMailboxInput {
    CreateMailboxInput {
        creation_id: creation_id.into(),
        assigned_id,
        name: name.into(),
        parent_id: parent_id.map(str::to_owned),
        role: role.map(str::to_owned),
        sort_order: 0,
        is_subscribed: false,
    }
}

fn mailbox_set(
    if_in_state: Option<u64>,
    creates: Vec<CreateMailboxInput>,
    updates: Vec<UpdateMailboxInput>,
    destroys: Vec<String>,
    on_destroy_remove_emails: bool,
) -> MailboxSetRequest {
    MailboxSetRequest {
        if_in_state,
        creates,
        updates,
        destroys,
        on_destroy_remove_emails,
    }
}

#[tokio::test]
async fn mailbox_set_creates_hierarchy_and_detects_cycles() -> TestResult {
    let s = seeded().await?;
    let parent_uuid = uuid_str(10);
    let child_uuid = uuid_str(11);

    let result = s
        .databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(
                Some(0),
                vec![
                    create_mailbox_input(
                        "child",
                        child_uuid.clone(),
                        "Archive",
                        Some("#parent"),
                        None,
                    ),
                    create_mailbox_input(
                        "parent",
                        parent_uuid.clone(),
                        "Work",
                        None,
                        Some("archive"),
                    ),
                    create_mailbox_input("ca", uuid_str(12), "CycleA", Some("#cb"), None),
                    create_mailbox_input("cb", uuid_str(13), "CycleB", Some("#ca"), None),
                ],
                Vec::new(),
                Vec::new(),
                false,
            ),
        )
        .await?;

    assert_eq!((result.old_state, result.new_state), (0, 1));
    assert_eq!(
        result.created,
        [
            ("parent".into(), parent_uuid.clone()),
            ("child".into(), child_uuid.clone()),
        ]
    );
    assert_eq!(result.not_created.len(), 2);

    let cycle_attempt = s
        .databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(
                Some(1),
                Vec::new(),
                vec![
                    UpdateMailboxInput {
                        id: parent_uuid.clone(),
                        name: None,
                        parent_id: Some(Some(child_uuid.clone())),
                        role: None,
                        sort_order: None,
                        is_subscribed: None,
                    },
                    UpdateMailboxInput {
                        id: s.inbox_id.clone(),
                        name: Some("NotInbox".into()),
                        parent_id: None,
                        role: None,
                        sort_order: None,
                        is_subscribed: None,
                    },
                ],
                Vec::new(),
                false,
            ),
        )
        .await?;
    assert_eq!((cycle_attempt.old_state, cycle_attempt.new_state), (1, 1));
    assert!(matches!(
        cycle_attempt.not_updated[0].1,
        MailboxSetFailure::InvalidParent(_)
    ));
    assert!(matches!(
        cycle_attempt.not_updated[1].1,
        MailboxSetFailure::Forbidden(_)
    ));
    Ok(())
}

#[tokio::test]
async fn mailbox_set_destroys_parent_and_child_bottom_up() -> TestResult {
    let s = seeded().await?;
    let parent_uuid = uuid_str(10);
    let child_uuid = uuid_str(11);
    s.databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(
                None,
                vec![
                    create_mailbox_input("parent", parent_uuid.clone(), "Work", None, None),
                    create_mailbox_input(
                        "child",
                        child_uuid.clone(),
                        "Archive",
                        Some("#parent"),
                        None,
                    ),
                ],
                Vec::new(),
                Vec::new(),
                false,
            ),
        )
        .await?;

    let has_child = s
        .databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(
                None,
                Vec::new(),
                Vec::new(),
                vec![parent_uuid.clone()],
                false,
            ),
        )
        .await?;
    assert_eq!(
        has_child.not_destroyed,
        [(parent_uuid.clone(), MailboxSetFailure::MailboxHasChild)]
    );

    let destroyed = s
        .databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(
                Some(1),
                Vec::new(),
                Vec::new(),
                vec![parent_uuid.clone(), child_uuid.clone()],
                false,
            ),
        )
        .await?;
    assert_eq!((destroyed.old_state, destroyed.new_state), (1, 2));
    assert_eq!(destroyed.destroyed, [child_uuid, parent_uuid]);
    Ok(())
}

async fn seed_archive_and_two_messages(s: &Seeded, archive_id: &str) -> TestResult {
    s.databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(
                None,
                vec![create_mailbox_input(
                    "arch",
                    archive_id.to_owned(),
                    "Archive",
                    None,
                    Some("archive"),
                )],
                Vec::new(),
                Vec::new(),
                false,
            ),
        )
        .await?;
    for (id, subj, hdr, refs) in [
        (1, "Plans", "1@x", &[][..]),
        (2, "Re: Plans", "2@x", &["1@x"][..]),
    ] {
        s.databases
            .deliver_message(
                instance(1),
                &address("user"),
                &sample_message(id, subj, hdr, refs),
            )
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn email_set_keywords_and_mailboxes_update_unread_counts() -> TestResult {
    let s = seeded().await?;
    let archive_id = uuid_str(20);
    seed_archive_and_two_messages(&s, &archive_id).await?;

    let updated = s
        .databases
        .set_emails(
            instance(1),
            &s.account,
            &EmailSetRequest {
                creates: Vec::new(),
                if_in_state: Some(3),
                updates: vec![
                    UpdateEmailInput {
                        id: msg_id(1).to_string(),
                        patch: EmailPatchInput {
                            set_keywords: vec!["$seen".into(), "$flagged".into()],
                            ..EmailPatchInput::default()
                        },
                    },
                    UpdateEmailInput {
                        id: msg_id(2).to_string(),
                        patch: EmailPatchInput {
                            add_mailboxes: vec![archive_id.clone()],
                            remove_mailboxes: vec![s.inbox_id.clone()],
                            ..EmailPatchInput::default()
                        },
                    },
                ],
                destroys: Vec::new(),
            },
        )
        .await?;
    assert_eq!((updated.old_state, updated.new_state), (3, 4));

    let after = s.databases.mailboxes(instance(1), &s.account).await?;
    let inbox = after
        .mailboxes
        .iter()
        .find(|m| m.id == s.inbox_id)
        .ok_or("inbox")?;
    let archive = after
        .mailboxes
        .iter()
        .find(|m| m.id == archive_id)
        .ok_or("archive")?;
    assert_eq!((inbox.total_emails, inbox.unread_emails), (1, 0));
    assert_eq!((inbox.total_threads, inbox.unread_threads), (1, 0));
    assert_eq!((archive.total_emails, archive.unread_emails), (1, 1));

    let emails = s
        .databases
        .emails(instance(1), &s.account, &[msg_id(1), msg_id(2)])
        .await?;
    assert_eq!(emails.emails[0].keywords, ["$flagged", "$seen"]);
    assert_eq!(
        emails.emails[1].mailbox_ids,
        std::slice::from_ref(&archive_id)
    );

    let empty_err = s
        .databases
        .set_emails(
            instance(1),
            &s.account,
            &EmailSetRequest {
                creates: Vec::new(),
                if_in_state: None,
                updates: vec![UpdateEmailInput {
                    id: msg_id(1).to_string(),
                    patch: EmailPatchInput {
                        remove_mailboxes: vec![s.inbox_id.clone()],
                        ..EmailPatchInput::default()
                    },
                }],
                destroys: Vec::new(),
            },
        )
        .await?;
    assert_eq!(
        empty_err.not_updated,
        [(msg_id(1).to_string(), EmailSetFailure::EmptyMailboxes)]
    );
    Ok(())
}

#[tokio::test]
async fn destroy_mailbox_and_email_emit_thread_and_email_tombstones() -> TestResult {
    let s = seeded().await?;
    let archive_id = uuid_str(20);
    seed_archive_and_two_messages(&s, &archive_id).await?;
    s.databases
        .set_emails(
            instance(1),
            &s.account,
            &EmailSetRequest {
                creates: Vec::new(),
                if_in_state: None,
                updates: vec![UpdateEmailInput {
                    id: msg_id(2).to_string(),
                    patch: EmailPatchInput {
                        replace_mailboxes: Some(vec![archive_id.clone()]),
                        ..EmailPatchInput::default()
                    },
                }],
                destroys: Vec::new(),
            },
        )
        .await?;

    let destroy_arch = s
        .databases
        .set_mailboxes(
            instance(1),
            &s.account,
            &mailbox_set(None, Vec::new(), Vec::new(), vec![archive_id.clone()], true),
        )
        .await?;
    assert_eq!(destroy_arch.destroyed, [archive_id]);

    let email_changes = s
        .databases
        .changes(instance(1), &s.account, DataType::Email, 4)
        .await?;
    assert!(
        email_changes
            .entries
            .iter()
            .any(|e| e.entity_id == msg_id(2).to_string() && e.destroyed)
    );
    let thread_changes = s
        .databases
        .changes(instance(1), &s.account, DataType::Thread, 4)
        .await?;
    assert!(
        thread_changes
            .entries
            .iter()
            .any(|e| e.entity_id == ThreadId::from(msg_id(1)).to_string() && !e.destroyed)
    );

    s.databases
        .set_emails(
            instance(1),
            &s.account,
            &EmailSetRequest {
                creates: Vec::new(),
                if_in_state: None,
                updates: Vec::new(),
                destroys: vec![msg_id(1).to_string()],
            },
        )
        .await?;
    let thread_changes = s
        .databases
        .changes(instance(1), &s.account, DataType::Thread, 5)
        .await?;
    assert!(
        thread_changes
            .entries
            .iter()
            .any(|e| e.entity_id == ThreadId::from(msg_id(1)).to_string() && e.destroyed)
    );
    Ok(())
}

#[tokio::test]
async fn uploads_expire_after_24_hours_and_email_import_threads() -> TestResult {
    let s = seeded().await?;
    let blob = key(99);
    let uploaded_at = 1_700_000_000;
    s.databases
        .record_upload(
            instance(1),
            &s.account,
            &blob,
            512,
            "message/rfc822",
            uploaded_at,
        )
        .await?;

    assert!(
        s.databases
            .mail_account_has_blob(instance(1), &s.account, &blob, uploaded_at + 10)
            .await?
    );
    assert!(
        !s.databases
            .mail_account_has_blob(
                instance(1),
                &s.account,
                &blob,
                uploaded_at + UPLOAD_RETENTION_SECONDS,
            )
            .await?
    );

    let import = s
        .databases
        .import_emails(
            instance(1),
            &s.account,
            Some(0),
            &[
                ImportEmailInput {
                    imap_metadata: haku_core::message::ImapMetadata::default(),
                    creation_id: "e1".into(),
                    assigned_id: msg_id(101),
                    blob_id: blob.clone(),
                    mailbox_ids: vec![s.inbox_id.clone()],
                    keywords: vec!["$seen".into()],
                    size: 512,
                    received_at: uploaded_at,
                    subject: Some("Imported".into()),
                    header_message_id: Some("101@import".into()),
                    references: Vec::new(),
                    headers: Vec::new(),
                    sent_date: None,
                },
                ImportEmailInput {
                    imap_metadata: haku_core::message::ImapMetadata::default(),
                    creation_id: "e2".into(),
                    assigned_id: msg_id(102),
                    blob_id: blob.clone(),
                    mailbox_ids: vec![s.inbox_id.clone()],
                    keywords: Vec::new(),
                    size: 512,
                    received_at: uploaded_at + 1,
                    subject: Some("Re: Imported".into()),
                    header_message_id: Some("102@import".into()),
                    references: vec!["101@import".into()],
                    headers: Vec::new(),
                    sent_date: None,
                },
            ],
        )
        .await?;

    assert_eq!((import.old_state, import.new_state), (0, 1));
    assert_eq!(import.created.len(), 2);
    assert_eq!(import.created[0].1.thread_id, import.created[1].1.thread_id);

    // State mismatch is rejected cleanly.
    let mismatch = s
        .databases
        .import_emails(instance(1), &s.account, Some(0), &[])
        .await;
    assert!(mismatch.is_err_and(|err| err.is_state_mismatch()));
    Ok(())
}
