//! Reading a mail account's credential, mailboxes and their messages.

use haku_core::{email_address::EmailAddress, message::Uid};

use crate::{InstanceDatabases, InstanceId, MessageObjectKey, ReadMailAccountError};

/// A mail account's stable ID within its instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailAccountId(String);

impl MailAccountId {
    /// Wraps an ID previously returned by [`InstanceDatabases::mail_account_credential`].
    #[must_use]
    pub fn new(id: String) -> Self {
        Self(id)
    }

    /// The ID as stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What signing in as a mail account is checked against.
#[derive(Clone, Debug)]
pub struct MailAccountCredential {
    /// The mail account the credential belongs to.
    pub mail_account_id: MailAccountId,
    /// The Argon2id hash of the mail account's password.
    pub password_hash: String,
}

/// A mailbox and its messages at one moment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxContents {
    /// The mailbox's stable ID.
    pub id: String,
    /// The IMAP UIDVALIDITY of the mailbox.
    pub uid_validity: u32,
    /// The UID the next message will get.
    pub uid_next: u32,
    /// The messages in ascending UID order.
    pub messages: Vec<MailboxEntry>,
}

/// One message in a mailbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MailboxEntry {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Size of the message object in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// A mailbox could not be read.
#[derive(Debug, thiserror::Error)]
#[error("could not read the mailbox")]
pub struct ReadMailboxError(#[from] sqlx::Error);

impl InstanceDatabases {
    /// Returns the credential of the mail account with this address.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mail_account_credential(
        &self,
        instance_id: InstanceId,
        address: &EmailAddress,
    ) -> Result<Option<MailAccountCredential>, ReadMailAccountError> {
        let mut connection = self.open(instance_id).await?;
        let credential = sqlx::query_as::<_, (String, String)>(
            "SELECT id, password_hash FROM mail_accounts WHERE address = ?",
        )
        .bind(address.as_str())
        .fetch_optional(&mut connection)
        .await?;
        Ok(credential.map(|(id, password_hash)| MailAccountCredential {
            mail_account_id: MailAccountId(id),
            password_hash,
        }))
    }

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
        let Some((id, uid_validity, uid_next)) = sqlx::query_as::<_, (String, i64, i64)>(
            "SELECT id, uid_validity, uid_next FROM mailboxes
             WHERE mail_account_id = ? AND name = ?",
        )
        .bind(mail_account_id.as_str())
        .bind(name)
        .fetch_optional(&mut *transaction)
        .await?
        else {
            return Ok(None);
        };
        let rows = sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT mm.uid, m.size, m.received_at
             FROM mailbox_messages mm JOIN messages m ON m.id = mm.message_id
             WHERE mm.mailbox_id = ? ORDER BY mm.uid",
        )
        .bind(&id)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;
        let messages = rows
            .into_iter()
            .map(|(uid, size, received_at)| {
                Ok(MailboxEntry {
                    uid: u32::try_from(uid)
                        .ok()
                        .and_then(Uid::new)
                        .ok_or_else(invalid)?,
                    size: u64::try_from(size).map_err(|_size_error| invalid())?,
                    received_at,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        Ok(Some(MailboxContents {
            id,
            uid_validity: u32::try_from(uid_validity).map_err(|_uid_error| invalid())?,
            uid_next: u32::try_from(uid_next).map_err(|_uid_error| invalid())?,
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
