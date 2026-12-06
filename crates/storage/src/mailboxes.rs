//! Reading a mail account's credential, mailboxes and their messages.

use std::collections::HashMap;

use haku_core::message::Uid;

use crate::{InstanceDatabases, InstanceId, MailAccountId, MessageObjectKey};

/// A mailbox and its messages at one moment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxContents {
    /// The mailbox's stable ID.
    pub id: String,
    /// The IMAP UIDVALIDITY of the mailbox.
    pub uid_validity: u32,
    /// The UID the next message will get.
    pub uid_next: u32,
    /// The persisted change counter of the mail account at this snapshot.
    pub change_counter: u64,
    /// The messages in ascending UID order.
    pub messages: Vec<MailboxEntry>,
}

/// One message in a mailbox.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxEntry {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Size of the message object in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
    /// Whether the message carries `\Deleted` in this mailbox.
    pub deleted: bool,
    /// Keywords stored on this message (e.g. `$seen`, `$flagged`).
    pub keywords: Vec<String>,
    /// Encoded IMAP envelope, if available.
    pub envelope: Option<Vec<u8>>,
    /// Encoded IMAP body structure, if available.
    pub body_structure: Option<Vec<u8>>,
}

/// A mailbox could not be read.
#[derive(Debug, thiserror::Error)]
#[error("could not read the mailbox")]
pub struct ReadMailboxError(#[from] sqlx::Error);

impl InstanceDatabases {
    /// Returns the names of the mail account's mailboxes, INBOX first.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mailbox_names(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Result<Vec<String>, ReadMailboxError> {
        let mut connection = self.open(instance_id).await?;
        let names = sqlx::query_scalar::<_, String>(
            "SELECT name FROM mailboxes WHERE mail_account_id = ?
             ORDER BY role IS NOT 'inbox', name",
        )
        .bind(mail_account_id.as_str())
        .fetch_all(&mut connection)
        .await?;
        Ok(names)
    }

    /// Returns the mailbox with this name and its messages, read in one transaction.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mailbox_contents(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        name: &str,
    ) -> Result<Option<MailboxContents>, ReadMailboxError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = sqlx::Connection::begin(&mut connection).await?;
        let Some((id, uid_validity, uid_next, change_counter)) =
            sqlx::query_as::<_, (String, i64, i64, i64)>(
                "SELECT b.id, b.uid_validity, b.uid_next, a.change_counter
             FROM mailboxes b JOIN mail_accounts a ON a.id = b.mail_account_id
             WHERE b.mail_account_id = ? AND b.name = ?",
            )
            .bind(mail_account_id.as_str())
            .bind(name)
            .fetch_optional(&mut *transaction)
            .await?
        else {
            return Ok(None);
        };
        let rows = sqlx::query_as::<_, (String, i64, i64, i64, bool, Option<Vec<u8>>, Option<Vec<u8>>)>(
            "SELECT mm.message_id, mm.uid, m.size, m.received_at, mm.deleted != 0, m.imap_envelope, m.imap_body_structure
             FROM mailbox_messages mm JOIN messages m ON m.id = mm.message_id
             WHERE mm.mailbox_id = ? ORDER BY mm.uid",
        )
        .bind(&id)
        .fetch_all(&mut *transaction)
        .await?;
        let keyword_rows = sqlx::query_as::<_, (String, String)>(
            "SELECT mk.message_id, mk.keyword
             FROM message_keywords mk
             JOIN mailbox_messages mm ON mm.message_id = mk.message_id
             WHERE mm.mailbox_id = ?
             ORDER BY mk.keyword",
        )
        .bind(&id)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;
        let mut keywords_by_message: HashMap<String, Vec<String>> = HashMap::new();
        for (message_id, keyword) in keyword_rows {
            keywords_by_message
                .entry(message_id)
                .or_default()
                .push(keyword);
        }
        let messages = rows
            .into_iter()
            .map(
                |(message_id, uid, size, received_at, deleted, envelope, body_structure)| {
                    Ok(MailboxEntry {
                        uid: u32::try_from(uid)
                            .ok()
                            .and_then(Uid::new)
                            .ok_or_else(invalid)?,
                        size: u64::try_from(size).map_err(|_size_error| invalid())?,
                        received_at,
                        deleted,
                        envelope,
                        body_structure,
                        keywords: keywords_by_message.remove(&message_id).unwrap_or_default(),
                    })
                },
            )
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        Ok(Some(MailboxContents {
            id,
            uid_validity: u32::try_from(uid_validity).map_err(|_uid_error| invalid())?,
            uid_next: u32::try_from(uid_next).map_err(|_uid_error| invalid())?,
            change_counter: u64::try_from(change_counter).map_err(|_invalid| invalid())?,
            messages,
        }))
    }

    /// Returns the message object stored under this UID in one of the mail account's mailboxes.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mailbox_message(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        mailbox_id: &str,
        uid: Uid,
    ) -> Result<Option<MessageObjectKey>, ReadMailboxError> {
        let mut connection = self.open(instance_id).await?;
        let key = sqlx::query_scalar::<_, String>(
            "SELECT m.message_object
             FROM mailbox_messages mm
             JOIN mailboxes b ON b.id = mm.mailbox_id
             JOIN messages m ON m.id = mm.message_id
             WHERE b.mail_account_id = ? AND mm.mailbox_id = ? AND mm.uid = ?",
        )
        .bind(mail_account_id.as_str())
        .bind(mailbox_id)
        .bind(i64::from(uid.get()))
        .fetch_optional(&mut connection)
        .await?;
        key.map(|key| key.parse().map_err(|_key_error| invalid().into()))
            .transpose()
    }
}

fn invalid() -> sqlx::Error {
    sqlx::Error::Protocol("invalid value in the instance database".into())
}
