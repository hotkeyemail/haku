//! Storing a received message's metadata in a mail account's INBOX.

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, ThreadId, Uid},
    thread::base_subject,
};
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

use crate::{DataType, DeliveryFingerprint, InstanceDatabases, InstanceId, MessageObjectKey};

/// How many times a write rereads and retries after another write moved the change counter.
///
/// Each conflict means another write to the same mail account committed, so
/// this bounds the writes one operation can lose to during a burst.
pub(crate) const MAX_WRITE_ATTEMPTS: usize = 64;
pub(crate) const MAX_DELIVERY_ATTEMPTS: usize = MAX_WRITE_ATTEMPTS;

/// How long a sender's retry is recognised as the same delivery, in seconds.
///
/// Senders give up after 4 to 5 days (RFC 5321 section 4.5.4.1), so a
/// message with the same fingerprint later than this is a new message.
const RETRY_WINDOW: i64 = 5 * 24 * 60 * 60;

/// A received message to store for one mail account.
#[derive(Clone, Debug)]
pub struct NewMessage {
    /// The ID the stored message keeps; unique within the instance.
    pub id: MessageId,
    /// The message object already stored in the instance's message storage.
    pub message_object: MessageObjectKey,
    /// Recognises the same message when the sender retries a partial delivery.
    pub fingerprint: DeliveryFingerprint,
    /// Size of the message object in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The decoded `Subject` header.
    pub subject: Option<String>,
    /// The `Message-ID` header, without angle brackets.
    pub header_message_id: Option<String>,
    /// The Message-IDs from `In-Reply-To` and `References`, without angle brackets.
    pub references: Vec<String>,
    /// Decoded headers `(lowercase name, value)` indexed for search.
    pub headers: Vec<(String, String)>,
    /// Encoded IMAP envelope and body structure.
    pub imap_metadata: haku_core::message::ImapMetadata,
    /// Calendar date `YYYY-MM-DD` from the `Date` header, if valid.
    pub sent_date: Option<String>,
}

/// Where a delivered message was stored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StoredMessage {
    /// The stored message's ID.
    pub id: MessageId,
    /// The thread the message joined or started.
    pub thread_id: ThreadId,
    /// The message's UID in the INBOX.
    pub uid: Uid,
    /// The mail account's change counter after the delivery.
    pub change: u64,
}

impl StoredMessage {
    fn from_snapshot(
        snapshot: &Snapshot,
        change: i64,
        message_id: MessageId,
    ) -> Result<Self, sqlx::Error> {
        let uid = u32::try_from(snapshot.uid_next)
            .ok()
            .and_then(Uid::new)
            .ok_or_else(|| sqlx::Error::Protocol("UID outside the IMAP range".into()))?;
        let change = u64::try_from(change).expect("change counter fits in u64");
        Ok(Self {
            id: message_id,
            thread_id: snapshot.thread_id,
            uid,
            change,
        })
    }
}

/// A message could not be stored in the instance database.
#[derive(Debug, thiserror::Error)]
#[error("could not store the message")]
pub struct DeliverMessageError(#[from] sqlx::Error);

/// What a delivery reads before writing, guarded by the change counter.
pub(crate) struct Snapshot {
    mail_account_id: String,
    change_counter: i64,
    inbox_id: String,
    uid_next: i64,
    thread_id: ThreadId,
}

impl InstanceDatabases {
    /// Stores the message in the mail account's INBOX, in its thread, with the next UID.
    ///
    /// The UID, the message rows and the change log entry are written in one
    /// atomic batch guarded by the change counter, and the batch is retried
    /// with fresh reads if another write committed first. A message with the
    /// same fingerprint received within the retry window is a sender's retry:
    /// the earlier copy is returned and nothing is written. Returns `None` when
    /// the instance has no mail account with this address.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if
    /// the delivery kept conflicting with other writes.
    pub async fn deliver_message(
        &self,
        instance_id: InstanceId,
        recipient: &EmailAddress,
        message: &NewMessage,
    ) -> Result<Option<StoredMessage>, DeliverMessageError> {
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(snapshot) =
                read_snapshot(&mut connection, recipient.as_str(), message).await?
            else {
                return Ok(None);
            };
            // The batch's guard on the change counter keeps this check valid until it commits.
            if let Some(stored) =
                find_earlier_attempt(&mut connection, &snapshot.mail_account_id, message).await?
            {
                return Ok(Some(stored));
            }
            if let Some(stored) = write_batch(&mut connection, &snapshot, message).await? {
                return Ok(Some(stored));
            }
        }
        Err(sqlx::Error::Protocol("delivery kept conflicting with other writes".into()).into())
    }
}

pub(crate) async fn read_snapshot(
    connection: &mut SqliteConnection,
    recipient: &str,
    message: &NewMessage,
) -> Result<Option<Snapshot>, sqlx::Error> {
    let Some((mail_account_id, change_counter, inbox_id, uid_next)) =
        sqlx::query_as::<_, (String, i64, String, i64)>(
            "SELECT a.id, a.change_counter, m.id, m.uid_next
             FROM mail_accounts a JOIN mailboxes m
               ON m.mail_account_id = a.id AND m.role = 'inbox'
             WHERE a.address = ?",
        )
        .bind(recipient)
        .fetch_optional(&mut *connection)
        .await?
    else {
        return Ok(None);
    };
    let thread_id = find_thread(connection, &mail_account_id, message)
        .await?
        .unwrap_or_else(|| ThreadId::from(message.id));
    Ok(Some(Snapshot {
        mail_account_id,
        change_counter,
        inbox_id,
        uid_next,
        thread_id,
    }))
}

/// Finds the copy an earlier attempt at delivering this message stored.
async fn find_earlier_attempt(
    connection: &mut SqliteConnection,
    mail_account_id: &str,
    message: &NewMessage,
) -> Result<Option<StoredMessage>, sqlx::Error> {
    let Some((id, thread_id, uid, change)) = sqlx::query_as::<_, (String, String, i64, i64)>(
        "SELECT m.id, m.thread_id, b.uid, b.change
         FROM messages m
         JOIN mailbox_messages b ON b.message_id = m.id
         JOIN mailboxes x ON x.id = b.mailbox_id AND x.role = 'inbox'
         WHERE m.mail_account_id = ? AND m.delivery_fingerprint = ? AND m.received_at >= ?
         ORDER BY m.rowid LIMIT 1",
    )
    .bind(mail_account_id)
    .bind(message.fingerprint.as_str())
    .bind(message.received_at.saturating_sub(RETRY_WINDOW))
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let decode = |error| sqlx::Error::Decode(Box::new(error));
    let id = MessageId::from(Uuid::parse_str(&id).map_err(decode)?);
    let thread_id = ThreadId::from(Uuid::parse_str(&thread_id).map_err(decode)?);
    let uid = u32::try_from(uid)
        .ok()
        .and_then(Uid::new)
        .ok_or_else(|| sqlx::Error::Protocol("UID outside the IMAP range".into()))?;
    let change = u64::try_from(change).map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
    Ok(Some(StoredMessage {
        id,
        thread_id,
        uid,
        change,
    }))
}

pub(crate) async fn find_thread_for_message(
    connection: &mut SqliteConnection,
    mail_account_id: &str,
    subject: Option<&str>,
    header_message_id: Option<&str>,
    references: &[String],
) -> Result<Option<ThreadId>, sqlx::Error> {
    let keys: Vec<&str> = header_message_id
        .into_iter()
        .chain(references.iter().map(String::as_str))
        .collect();
    find_thread_by_keys(connection, mail_account_id, subject, &keys).await
}

pub(crate) async fn find_thread_by_keys(
    connection: &mut SqliteConnection,
    mail_account_id: &str,
    subject: Option<&str>,
    keys: &[&str],
) -> Result<Option<ThreadId>, sqlx::Error> {
    let subject = base_subject(subject.unwrap_or_default());
    for key in keys {
        let thread = sqlx::query_scalar::<_, String>(
            "SELECT m.thread_id FROM message_thread_keys k
             JOIN messages m ON m.id = k.message_id
             WHERE k.mail_account_id = ? AND k.header_message_id = ? AND m.base_subject = ?
             ORDER BY m.rowid LIMIT 1",
        )
        .bind(mail_account_id)
        .bind(*key)
        .bind(&subject)
        .fetch_optional(&mut *connection)
        .await?;
        if let Some(thread) = thread {
            let thread =
                Uuid::parse_str(&thread).map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
            return Ok(Some(ThreadId::from(thread)));
        }
    }
    Ok(None)
}

async fn find_thread(
    connection: &mut SqliteConnection,
    mail_account_id: &str,
    message: &NewMessage,
) -> Result<Option<ThreadId>, sqlx::Error> {
    find_thread_for_message(
        connection,
        mail_account_id,
        message.subject.as_deref(),
        message.header_message_id.as_deref(),
        &message.references,
    )
    .await
}

fn thread_keys(message: &NewMessage) -> impl Iterator<Item = &str> {
    message
        .header_message_id
        .iter()
        .chain(&message.references)
        .map(String::as_str)
}

/// Writes the delivery, or returns `None` if the change counter moved since the snapshot.
async fn write_batch(
    connection: &mut SqliteConnection,
    snapshot: &Snapshot,
    message: &NewMessage,
) -> Result<Option<StoredMessage>, sqlx::Error> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let stored = insert_into_inbox(&mut transaction, snapshot, message).await?;
    if stored.is_some() {
        transaction.commit().await?;
    } else {
        transaction.rollback().await?;
    }
    Ok(stored)
}

/// Adds the message to the snapshot's INBOX within the caller's write transaction. Returns `None`,
/// leaving the caller to roll back, if the change counter moved since the snapshot.
pub(crate) async fn insert_into_inbox(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    snapshot: &Snapshot,
    message: &NewMessage,
) -> Result<Option<StoredMessage>, sqlx::Error> {
    let change = snapshot.change_counter + 1;
    let stored = StoredMessage::from_snapshot(snapshot, change, message.id)?;
    let message_id = message.id.to_string();

    let guard = increment_change_counter(
        transaction,
        &snapshot.mail_account_id,
        snapshot.change_counter,
    )
    .await?;
    let uid_updated =
        increment_uid_next(transaction, &snapshot.inbox_id, snapshot.uid_next).await?;

    if guard.rows_affected() != 1 || uid_updated.rows_affected() != 1 {
        return Ok(None);
    }

    insert_message(transaction, snapshot, message, &message_id).await?;
    insert_thread_key_list(
        transaction,
        &snapshot.mail_account_id,
        &message_id,
        &thread_keys(message).collect::<Vec<_>>(),
    )
    .await?;
    insert_message_headers(transaction, &message_id, &message.headers).await?;
    insert_sent_date(transaction, &message_id, message.sent_date.as_deref()).await?;
    insert_mailbox_message(
        transaction,
        &snapshot.inbox_id,
        &message_id,
        snapshot.uid_next,
        change,
    )
    .await?;
    insert_change_log(
        transaction,
        &snapshot.mail_account_id,
        change,
        message.id,
        snapshot,
    )
    .await?;
    Ok(Some(stored))
}

pub(crate) fn counter_u64(value: i64) -> Result<u64, sqlx::Error> {
    u64::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

pub(crate) async fn next_uid_validity(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    last_uid_validity: &mut i64,
) -> Result<Option<i64>, sqlx::Error> {
    let now = sqlx::query_scalar::<_, i64>("SELECT unixepoch()")
        .fetch_one(&mut **transaction)
        .await?;
    let next = now.max(*last_uid_validity + 1).max(1);
    let updated = sqlx::query(
        "UPDATE mail_accounts SET last_uid_validity = ?
         WHERE id = ? AND last_uid_validity = ?",
    )
    .bind(next)
    .bind(mail_account_id)
    .bind(*last_uid_validity)
    .execute(&mut **transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Ok(None);
    }
    *last_uid_validity = next;
    Ok(Some(next))
}

pub(crate) async fn increment_change_counter(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    expected_counter: i64,
) -> Result<sqlx::sqlite::SqliteQueryResult, sqlx::Error> {
    sqlx::query(
        "UPDATE mail_accounts SET change_counter = change_counter + 1
         WHERE id = ? AND change_counter = ?",
    )
    .bind(mail_account_id)
    .bind(expected_counter)
    .execute(&mut **transaction)
    .await
}

pub(crate) async fn increment_uid_next(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mailbox_id: &str,
    expected_uid: i64,
) -> Result<sqlx::sqlite::SqliteQueryResult, sqlx::Error> {
    increment_uid_next_by(transaction, mailbox_id, expected_uid, 1).await
}

pub(crate) async fn increment_uid_next_by(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mailbox_id: &str,
    expected_uid: i64,
    count: i64,
) -> Result<sqlx::sqlite::SqliteQueryResult, sqlx::Error> {
    sqlx::query("UPDATE mailboxes SET uid_next = uid_next + ? WHERE id = ? AND uid_next = ?")
        .bind(count)
        .bind(mailbox_id)
        .bind(expected_uid)
        .execute(&mut **transaction)
        .await
}

async fn insert_message(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    snapshot: &Snapshot,
    message: &NewMessage,
    message_id: &str,
) -> Result<(), sqlx::Error> {
    let size = i64::try_from(message.size).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query(
        "INSERT INTO messages (id, mail_account_id, thread_id, message_object, size,
                               received_at, subject, base_subject, header_message_id,
                               delivery_fingerprint, imap_envelope, imap_body_structure)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(message_id)
    .bind(&snapshot.mail_account_id)
    .bind(snapshot.thread_id.to_string())
    .bind(message.message_object.as_str())
    .bind(size)
    .bind(message.received_at)
    .bind(message.subject.as_deref())
    .bind(base_subject(message.subject.as_deref().unwrap_or_default()))
    .bind(message.header_message_id.as_deref())
    .bind(message.fingerprint.as_str())
    .bind(&message.imap_metadata.envelope)
    .bind(&message.imap_metadata.body_structure)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(crate) async fn insert_thread_key_list(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    message_id: &str,
    keys: &[&str],
) -> Result<(), sqlx::Error> {
    for key in keys {
        sqlx::query(
            "INSERT INTO message_thread_keys (mail_account_id, header_message_id, message_id)
             VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(mail_account_id)
        .bind(*key)
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

pub(crate) async fn insert_message_headers(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    message_id: &str,
    headers: &[(String, String)],
) -> Result<(), sqlx::Error> {
    for (position, (name, value)) in headers.iter().enumerate() {
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        sqlx::query(
            "INSERT INTO message_headers (message_id, position, name, value)
             VALUES (?, ?, ?, ?)",
        )
        .bind(message_id)
        .bind(position)
        .bind(name)
        .bind(value)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

pub(crate) async fn insert_sent_date(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    message_id: &str,
    sent_date: Option<&str>,
) -> Result<(), sqlx::Error> {
    if let Some(sent_date) = sent_date {
        sqlx::query("INSERT INTO message_sent_dates (message_id, sent_date) VALUES (?, ?)")
            .bind(message_id)
            .bind(sent_date)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(())
}

pub(crate) async fn insert_mailbox_message(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    inbox_id: &str,
    message_id: &str,
    uid_next: i64,
    change: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO mailbox_messages (mailbox_id, message_id, uid, change) VALUES (?, ?, ?, ?)",
    )
    .bind(inbox_id)
    .bind(message_id)
    .bind(uid_next)
    .bind(change)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_change_log(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    change: i64,
    message_id: MessageId,
    snapshot: &Snapshot,
) -> Result<(), sqlx::Error> {
    let thread_kind = if snapshot.thread_id == ThreadId::from(message_id) {
        "created"
    } else {
        "updated"
    };
    for (data_type, entity_id, kind) in [
        (DataType::Email, message_id.to_string(), "created"),
        (
            DataType::Thread,
            snapshot.thread_id.to_string(),
            thread_kind,
        ),
        (DataType::Mailbox, snapshot.inbox_id.clone(), "counts"),
    ] {
        sqlx::query(
            "INSERT INTO changes (mail_account_id, change, data_type, entity_id, kind)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(mail_account_id)
        .bind(change)
        .bind(data_type.as_str())
        .bind(entity_id)
        .bind(kind)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}
