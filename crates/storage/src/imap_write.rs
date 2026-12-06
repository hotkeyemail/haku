//! Write and search operations supporting IMAP mail organisation.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use haku_core::{
    message::{MessageId, ThreadId, Uid},
    thread::base_subject,
};
use sqlx::{Connection, SqliteConnection, Transaction};

use crate::{
    DataType, InstanceDatabases, InstanceId, MailAccountId, MessageObjectKey, ReadMailboxError,
    delivery::{
        MAX_WRITE_ATTEMPTS, counter_u64, find_thread_for_message, increment_change_counter,
        increment_uid_next, insert_message_headers, insert_sent_date, next_uid_validity,
    },
};

/// Hierarchy delimiter in Haku mailbox names (RFC 3501 section 6.3.8).
const MAILBOX_DELIMITER: char = '/';

/// Maximum length of a mailbox name in octets, matching JMAP `maxSizeMailboxName`.
const MAX_MAILBOX_NAME_BYTES: usize = 255;

/// A mailbox write could not be completed.
#[derive(Debug, thiserror::Error)]
#[error("could not update mail data")]
pub struct WriteMailError(#[from] sqlx::Error);

/// One entry in a mail account's IMAP subscription list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubscribedMailbox {
    /// The subscribed mailbox name.
    pub name: String,
    /// Whether an active mailbox with this name currently exists.
    pub selectable: bool,
}

/// Outcome of a mailbox management command (`CREATE`, `DELETE`, `RENAME`, `SUBSCRIBE`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MailboxMutationOutcome {
    /// The operation completed.
    Ok,
    /// A mailbox with the target name already exists.
    AlreadyExists,
    /// The named mailbox does not exist.
    NotFound,
    /// The mailbox name is empty, too long, or structurally invalid.
    InvalidName,
    /// `INBOX` cannot be created.
    CannotCreateInbox,
    /// `INBOX` cannot be deleted.
    CannotDeleteInbox,
    /// A mailbox cannot be renamed to `INBOX`.
    CannotRenameToInbox,
}

/// How [`InstanceDatabases::store_flags`] updates a message's flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlagUpdateMode {
    /// Replace all flags (except `\Recent`) with the supplied set.
    Replace,
    /// Add the supplied flags to the existing set.
    Add,
    /// Remove the supplied flags from the existing set.
    Remove,
}

/// Resulting flags of one message after `STORE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredMessageFlags {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Whether `\Deleted` is set in this mailbox.
    pub deleted: bool,
    /// Persistent keywords on the message.
    pub keywords: Vec<String>,
}

/// Result of [`InstanceDatabases::store_flags`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoreFlagsResult {
    /// Whether the target mailbox exists for the mail account.
    pub found: bool,
    /// Whether any message flag changed.
    pub changed: bool,
    /// The mail account's change counter after the operation.
    pub change_counter: u64,
    /// Resulting flags for each matching message, in ascending UID order.
    pub messages: Vec<StoredMessageFlags>,
}

/// Outcome of `COPY` or `MOVE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransferOutcome {
    /// Messages were transferred (or the resolved set was empty).
    Completed {
        /// Destination mailbox's UIDVALIDITY.
        destination_uid_validity: u32,
        /// Source UIDs copied or moved, in ascending UID order.
        source_uids: Vec<Uid>,
        /// Assigned destination UIDs, paired 1-to-1 with `source_uids`.
        destination_uids: Vec<Uid>,
        /// The mail account's change counter after the operation.
        change_counter: u64,
        /// Whether any state was modified.
        changed: bool,
    },
    /// The source mailbox does not exist for this mail account.
    SourceNotFound,
    /// The destination mailbox does not exist for this mail account.
    DestinationNotFound,
}

/// Result of [`InstanceDatabases::expunge_mailbox`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExpungeResult {
    /// Whether the mailbox exists for this mail account.
    pub found: bool,
    /// The mail account's change counter after the operation.
    pub change_counter: u64,
    /// UIDs permanently removed from the mailbox, in ascending UID order.
    pub expunged_uids: Vec<Uid>,
}

/// A message uploaded via IMAP `APPEND`.
#[derive(Clone, Debug)]
pub struct AppendMessage {
    /// Newly allocated message ID.
    pub id: MessageId,
    /// Key of the stored message object.
    pub message_object: MessageObjectKey,
    /// Size in octets.
    pub size: u64,
    /// Internal date in seconds since the Unix epoch.
    pub received_at: i64,
    /// Decoded `Subject` header, if any.
    pub subject: Option<String>,
    /// `Message-ID` header without angle brackets, if any.
    pub header_message_id: Option<String>,
    /// Message-IDs from `In-Reply-To` and `References`, without angle brackets.
    pub references: Vec<String>,
    /// Decoded headers `(lowercase name, value)` indexed for search.
    pub headers: Vec<(String, String)>,
    /// Encoded IMAP envelope and body structure.
    pub imap_metadata: haku_core::message::ImapMetadata,
    /// Calendar date `YYYY-MM-DD` from the `Date` header, if valid.
    pub sent_date: Option<String>,
    /// Whether `\Deleted` is initially set in the target mailbox.
    pub deleted: bool,
    /// Initial persistent keywords on the message.
    pub keywords: Vec<String>,
}

/// Outcome of [`InstanceDatabases::append_message`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppendResult {
    /// The message was stored in the destination mailbox.
    Appended {
        /// Destination mailbox ID.
        uid_validity: u32,
        /// Assigned UID in the destination mailbox.
        uid: Uid,
        /// Mail account change counter after the append.
        change_counter: u64,
    },
    /// Destination mailbox does not exist for this mail account.
    MailboxNotFound,
}

/// Metadata and header search tree evaluated in SQLite over one mailbox.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MailboxSearch {
    /// Matches every message in the mailbox.
    All,
    /// Matches when every child matches (empty matches all).
    And(Vec<MailboxSearch>),
    /// Matches when either child matches.
    Or(Box<MailboxSearch>, Box<MailboxSearch>),
    /// Matches when the child does not match.
    Not(Box<MailboxSearch>),
    /// Matches messages whose UID lies in any inclusive `(start, end)` range.
    UidRanges(Vec<(u32, u32)>),
    /// Matches messages with or without `\Deleted` in this mailbox.
    Deleted(bool),
    /// Matches messages with or without the given keyword (case-insensitive).
    Keyword {
        /// Keyword name (e.g. `$seen`, `$flagged`, or custom atom).
        keyword: String,
        /// `true` to require the keyword, `false` to require its absence.
        present: bool,
    },
    /// Matches messages strictly larger than this octet count.
    Larger(u64),
    /// Matches messages strictly smaller than this octet count.
    Smaller(u64),
    /// Matches messages with `received_at < bound`.
    ReceivedBefore(i64),
    /// Matches messages with `start <= received_at < end`.
    ReceivedOn {
        /// Inclusive UTC midnight start.
        start: i64,
        /// Exclusive UTC midnight end.
        end: i64,
    },
    /// Matches messages with `received_at >= bound`.
    ReceivedSince(i64),
    /// Matches messages whose `Date` header calendar date `< date` (`YYYY-MM-DD`).
    SentBefore(String),
    /// Matches messages whose `Date` header calendar date `= date` (`YYYY-MM-DD`).
    SentOn(String),
    /// Matches messages whose `Date` header calendar date `>= date` (`YYYY-MM-DD`).
    SentSince(String),
    /// Matches messages having a header `name` whose decoded value contains `value`.
    Header {
        /// Header field name.
        name: String,
        /// Substring to match case-insensitively; empty matches presence of the header.
        value: String,
    },
}

/// Result of [`InstanceDatabases::search_mailbox`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchResult {
    /// Whether the target mailbox exists for this mail account.
    pub found: bool,
    /// Matching UIDs in ascending UID order.
    pub uids: Vec<Uid>,
}

/// Normalizes an IMAP mailbox name (`INBOX` prefix uppercase, single trailing `/` removed)
/// and checks structural validity.
#[must_use]
pub fn normalize_mailbox_name(raw: &str) -> Option<String> {
    let trimmed = raw.strip_suffix(MAILBOX_DELIMITER).unwrap_or(raw);
    if trimmed.is_empty()
        || trimmed.len() > MAX_MAILBOX_NAME_BYTES
        || trimmed.starts_with(MAILBOX_DELIMITER)
        || trimmed.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return None;
    }
    let mut segments = trimmed.split(MAILBOX_DELIMITER);
    let first = segments.next()?;
    if first.is_empty() || segments.clone().any(str::is_empty) {
        return None;
    }
    let mut normalized = if first.eq_ignore_ascii_case("INBOX") {
        String::from("INBOX")
    } else {
        first.to_owned()
    };
    for segment in segments {
        normalized.push(MAILBOX_DELIMITER);
        normalized.push_str(segment);
    }
    if normalized.len() > MAX_MAILBOX_NAME_BYTES {
        return None;
    }
    Some(normalized)
}

impl InstanceDatabases {
    /// Returns the mail account's subscribed mailbox names, INBOX first.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn subscribed_mailboxes(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Result<Vec<SubscribedMailbox>, ReadMailboxError> {
        let mut connection = self.open(instance_id).await?;
        let rows = sqlx::query_as::<_, (String, bool)>(
            "SELECT name, selectable FROM (
                 SELECT b.name AS name, 1 AS selectable
                 FROM mailboxes b
                 WHERE b.mail_account_id = ? AND b.parent_id IS NULL AND b.is_subscribed = 1
                 UNION
                 SELECT s.name AS name, 0 AS selectable
                 FROM subscriptions s
                 WHERE s.mail_account_id = ?
                   AND NOT EXISTS (
                       SELECT 1 FROM mailboxes b
                       WHERE b.mail_account_id = s.mail_account_id
                         AND b.parent_id IS NULL
                         AND b.name = s.name
                   )
             )
             ORDER BY name != 'INBOX', name",
        )
        .bind(mail_account_id.as_str())
        .bind(mail_account_id.as_str())
        .fetch_all(&mut connection)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(name, selectable)| SubscribedMailbox { name, selectable })
            .collect())
    }

    /// Creates a mailbox and any missing superior hierarchical mailboxes.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn create_mailbox(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        name: &str,
    ) -> Result<MailboxMutationOutcome, WriteMailError> {
        let Some(name) = normalize_mailbox_name(name) else {
            return Ok(MailboxMutationOutcome::InvalidName);
        };
        if name == "INBOX" {
            return Ok(MailboxMutationOutcome::CannotCreateInbox);
        }
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(MailboxMutationOutcome::NotFound);
            };
            let existing = existing_mailbox_names(&mut connection, mail_account_id).await?;
            if existing.contains(&name) {
                return Ok(MailboxMutationOutcome::AlreadyExists);
            }
            let missing: Vec<String> = mailbox_ancestors(&name)
                .into_iter()
                .filter(|ancestor| !existing.contains(ancestor))
                .collect();
            if try_create_mailboxes(&mut connection, mail_account_id, &account, &missing).await? {
                return Ok(MailboxMutationOutcome::Ok);
            }
        }
        Err(conflict_error())
    }

    /// Deletes a non-INBOX mailbox without deleting its inferior hierarchical mailboxes.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn delete_mailbox(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        name: &str,
    ) -> Result<MailboxMutationOutcome, WriteMailError> {
        let Some(name) = normalize_mailbox_name(name) else {
            return Ok(MailboxMutationOutcome::NotFound);
        };
        if name == "INBOX" {
            return Ok(MailboxMutationOutcome::CannotDeleteInbox);
        }
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(MailboxMutationOutcome::NotFound);
            };
            let Some(mailbox) =
                read_mailbox_by_name(&mut connection, mail_account_id, &name).await?
            else {
                return Ok(MailboxMutationOutcome::NotFound);
            };
            if mailbox.role.as_deref() == Some("inbox") {
                return Ok(MailboxMutationOutcome::CannotDeleteInbox);
            }
            if try_delete_mailbox(&mut connection, mail_account_id, &account, &mailbox).await? {
                return Ok(MailboxMutationOutcome::Ok);
            }
        }
        Err(conflict_error())
    }

    /// Renames a mailbox (and its inferiors), handling `INBOX` per RFC 3501 section 6.3.5.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn rename_mailbox(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        from: &str,
        to: &str,
    ) -> Result<MailboxMutationOutcome, WriteMailError> {
        let Some(from) = normalize_mailbox_name(from) else {
            return Ok(MailboxMutationOutcome::NotFound);
        };
        let Some(to) = normalize_mailbox_name(to) else {
            return Ok(MailboxMutationOutcome::InvalidName);
        };
        if to == "INBOX" {
            return Ok(MailboxMutationOutcome::CannotRenameToInbox);
        }
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(MailboxMutationOutcome::NotFound);
            };
            let Some(source) =
                read_mailbox_by_name(&mut connection, mail_account_id, &from).await?
            else {
                return Ok(MailboxMutationOutcome::NotFound);
            };
            let existing = existing_mailbox_names(&mut connection, mail_account_id).await?;
            if existing.contains(&to) {
                return Ok(MailboxMutationOutcome::AlreadyExists);
            }
            if from != "INBOX" && is_child_of(&to, &from) {
                return Ok(MailboxMutationOutcome::InvalidName);
            }
            let outcome = try_rename_mailbox(
                &mut connection,
                mail_account_id,
                &account,
                &source,
                &to,
                &existing,
            )
            .await?;
            if let Some(outcome) = outcome {
                return Ok(outcome);
            }
        }
        Err(conflict_error())
    }

    /// Subscribes or unsubscribes a mailbox name; returns `(outcome, changed)`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn set_subscription(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        name: &str,
        subscribed: bool,
    ) -> Result<(MailboxMutationOutcome, bool), WriteMailError> {
        let Some(name) = normalize_mailbox_name(name) else {
            return Ok((MailboxMutationOutcome::InvalidName, false));
        };
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok((MailboxMutationOutcome::NotFound, false));
            };
            if let Some(changed) = try_set_subscription(
                &mut connection,
                mail_account_id,
                &account,
                &name,
                subscribed,
            )
            .await?
            {
                return Ok((MailboxMutationOutcome::Ok, changed));
            }
        }
        Err(conflict_error())
    }

    /// Updates flags on the given UIDs in a mailbox and returns the resulting flags.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument names one axis of an IMAP STORE operation"
    )]
    pub async fn store_flags(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        mailbox_id: &str,
        uids: &[Uid],
        mode: FlagUpdateMode,
        deleted: bool,
        keywords: &[String],
    ) -> Result<StoreFlagsResult, WriteMailError> {
        let target_keywords = canonicalize_keywords(keywords);
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(StoreFlagsResult {
                    found: false,
                    changed: false,
                    change_counter: 0,
                    messages: Vec::new(),
                });
            };
            let Some(_mailbox) =
                read_mailbox_by_id(&mut connection, mail_account_id, mailbox_id).await?
            else {
                return Ok(StoreFlagsResult {
                    found: false,
                    changed: false,
                    change_counter: account.change_counter_u64()?,
                    messages: Vec::new(),
                });
            };
            if let Some(result) = try_store_flags(
                &mut connection,
                mail_account_id,
                &account,
                mailbox_id,
                uids,
                mode,
                deleted,
                &target_keywords,
            )
            .await?
            {
                return Ok(result);
            }
        }
        Err(conflict_error())
    }

    /// Copies the listed UIDs from `source_mailbox_id` to `destination_name`.
    ///
    /// `fallback_message_ids` provides fresh IDs when the destination already holds
    /// the same message (such as copying into the same mailbox); its length must be
    /// at least `uids.len()`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn copy_messages(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        source_mailbox_id: &str,
        destination_name: &str,
        uids: &[Uid],
        fallback_message_ids: &[MessageId],
    ) -> Result<TransferOutcome, WriteMailError> {
        self.transfer_messages(
            instance_id,
            mail_account_id,
            source_mailbox_id,
            destination_name,
            uids,
            fallback_message_ids,
            false,
        )
        .await
    }

    /// Moves the listed UIDs from `source_mailbox_id` to `destination_name`.
    ///
    /// `fallback_message_ids` provides fresh IDs when a different destination mailbox
    /// already holds the same message; its length must be at least `uids.len()`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn move_messages(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        source_mailbox_id: &str,
        destination_name: &str,
        uids: &[Uid],
        fallback_message_ids: &[MessageId],
    ) -> Result<TransferOutcome, WriteMailError> {
        self.transfer_messages(
            instance_id,
            mail_account_id,
            source_mailbox_id,
            destination_name,
            uids,
            fallback_message_ids,
            true,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "shared COPY and MOVE helper parameterized over remove_source"
    )]
    async fn transfer_messages(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        source_mailbox_id: &str,
        destination_name: &str,
        uids: &[Uid],
        fallback_message_ids: &[MessageId],
        remove_source: bool,
    ) -> Result<TransferOutcome, WriteMailError> {
        let Some(destination_name) = normalize_mailbox_name(destination_name) else {
            return Ok(TransferOutcome::DestinationNotFound);
        };
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(TransferOutcome::SourceNotFound);
            };
            let Some(source) =
                read_mailbox_by_id(&mut connection, mail_account_id, source_mailbox_id).await?
            else {
                return Ok(TransferOutcome::SourceNotFound);
            };
            let Some(destination) =
                read_mailbox_by_name(&mut connection, mail_account_id, &destination_name).await?
            else {
                return Ok(TransferOutcome::DestinationNotFound);
            };
            if let Some(outcome) = try_transfer_messages(
                &mut connection,
                mail_account_id,
                &account,
                &source,
                &destination,
                uids,
                fallback_message_ids,
                remove_source,
            )
            .await?
            {
                return Ok(outcome);
            }
        }
        Err(conflict_error())
    }

    /// Permanently removes `\Deleted` messages from a mailbox (optionally restricted to `uids`).
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn expunge_mailbox(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        mailbox_id: &str,
        uids: Option<&[Uid]>,
    ) -> Result<ExpungeResult, WriteMailError> {
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(ExpungeResult {
                    found: false,
                    change_counter: 0,
                    expunged_uids: Vec::new(),
                });
            };
            let Some(_mailbox) =
                read_mailbox_by_id(&mut connection, mail_account_id, mailbox_id).await?
            else {
                return Ok(ExpungeResult {
                    found: false,
                    change_counter: account.change_counter_u64()?,
                    expunged_uids: Vec::new(),
                });
            };
            if let Some(result) =
                try_expunge_mailbox(&mut connection, mail_account_id, &account, mailbox_id, uids)
                    .await?
            {
                return Ok(result);
            }
        }
        Err(conflict_error())
    }

    /// Appends a message to the named mailbox, assigning its next UID and updating the change log.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or written, or if writes keep conflicting.
    pub async fn append_message(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        mailbox_name: &str,
        message: &AppendMessage,
    ) -> Result<AppendResult, WriteMailError> {
        let Some(mailbox_name) = normalize_mailbox_name(mailbox_name) else {
            return Ok(AppendResult::MailboxNotFound);
        };
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            let Some(account) = read_account_state(&mut connection, mail_account_id).await? else {
                return Ok(AppendResult::MailboxNotFound);
            };
            let Some(mailbox) =
                read_mailbox_by_name(&mut connection, mail_account_id, &mailbox_name).await?
            else {
                return Ok(AppendResult::MailboxNotFound);
            };
            let thread_id = find_thread_for_message(
                &mut connection,
                mail_account_id.as_str(),
                message.subject.as_deref(),
                message.header_message_id.as_deref(),
                &message.references,
            )
            .await?
            .unwrap_or_else(|| ThreadId::from(message.id));
            if let Some(result) = try_append_message(
                &mut connection,
                mail_account_id,
                &account,
                &mailbox,
                thread_id,
                message,
            )
            .await?
            {
                return Ok(result);
            }
        }
        Err(conflict_error())
    }

    /// Searches a mailbox using plain SQL over message metadata and indexed headers.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn search_mailbox(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        mailbox_id: &str,
        criteria: &MailboxSearch,
    ) -> Result<SearchResult, ReadMailboxError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let Some(_mailbox) =
            read_mailbox_by_id(&mut transaction, mail_account_id, mailbox_id).await?
        else {
            return Ok(SearchResult {
                found: false,
                uids: Vec::new(),
            });
        };
        let mut sql = String::from(
            "SELECT mm.uid FROM mailbox_messages mm
             JOIN messages m ON m.id = mm.message_id
             WHERE mm.mailbox_id = ? AND m.mail_account_id = ? AND ",
        );
        let mut binds = vec![
            SqlBind::Text(mailbox_id.to_owned()),
            SqlBind::Text(mail_account_id.as_str().to_owned()),
        ];
        push_search(criteria, &mut sql, &mut binds);
        sql.push_str(" ORDER BY mm.uid");
        let mut query = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql));
        for bind in binds {
            query = match bind {
                SqlBind::Text(text) => query.bind(text),
                SqlBind::Integer(number) => query.bind(number),
            };
        }
        let rows = query.fetch_all(&mut *transaction).await?;
        transaction.commit().await?;
        let uids = rows
            .into_iter()
            .map(decode_uid)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(SearchResult { found: true, uids })
    }
}

struct AccountState {
    change_counter: i64,
    last_uid_validity: i64,
}

impl AccountState {
    fn change_counter_u64(&self) -> Result<u64, sqlx::Error> {
        counter_u64(self.change_counter)
    }
}

struct MailboxRowInfo {
    id: String,
    name: String,
    role: Option<String>,
    uid_validity: i64,
    uid_next: i64,
    is_subscribed: bool,
}

async fn read_account_state(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<Option<AccountState>, sqlx::Error> {
    let row = sqlx::query_as::<_, (i64, i64)>(
        "SELECT change_counter, last_uid_validity FROM mail_accounts WHERE id = ?",
    )
    .bind(mail_account_id.as_str())
    .fetch_optional(connection)
    .await?;
    Ok(row.map(|(change_counter, last_uid_validity)| AccountState {
        change_counter,
        last_uid_validity,
    }))
}

async fn read_mailbox_by_name(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    name: &str,
) -> Result<Option<MailboxRowInfo>, sqlx::Error> {
    read_mailbox(
        connection,
        "SELECT id, name, role, uid_validity, uid_next, is_subscribed != 0 FROM mailboxes
         WHERE mail_account_id = ? AND name = ?",
        mail_account_id,
        name,
    )
    .await
}

async fn read_mailbox_by_id(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    mailbox_id: &str,
) -> Result<Option<MailboxRowInfo>, sqlx::Error> {
    read_mailbox(
        connection,
        "SELECT id, name, role, uid_validity, uid_next, is_subscribed != 0 FROM mailboxes
         WHERE mail_account_id = ? AND id = ?",
        mail_account_id,
        mailbox_id,
    )
    .await
}

async fn read_mailbox(
    connection: &mut SqliteConnection,
    sql: &'static str,
    mail_account_id: &MailAccountId,
    key: &str,
) -> Result<Option<MailboxRowInfo>, sqlx::Error> {
    let row = sqlx::query_as::<_, (String, String, Option<String>, i64, i64, bool)>(sql)
        .bind(mail_account_id.as_str())
        .bind(key)
        .fetch_optional(connection)
        .await?;
    Ok(row.map(
        |(id, name, role, uid_validity, uid_next, is_subscribed)| MailboxRowInfo {
            id,
            name,
            role,
            uid_validity,
            uid_next,
            is_subscribed,
        },
    ))
}

async fn existing_mailbox_names(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<HashSet<String>, sqlx::Error> {
    let names =
        sqlx::query_scalar::<_, String>("SELECT name FROM mailboxes WHERE mail_account_id = ?")
            .bind(mail_account_id.as_str())
            .fetch_all(connection)
            .await?;
    Ok(names.into_iter().collect())
}

fn mailbox_ancestors(name: &str) -> Vec<String> {
    let mut ancestors = Vec::new();
    for (index, ch) in name.char_indices() {
        if ch == MAILBOX_DELIMITER {
            ancestors.push(name[..index].to_owned());
        }
    }
    ancestors.push(name.to_owned());
    ancestors
}

fn is_child_of(candidate: &str, parent: &str) -> bool {
    candidate
        .strip_prefix(parent)
        .is_some_and(|rest| rest.starts_with(MAILBOX_DELIMITER))
}

async fn try_create_mailboxes(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    names: &[String],
) -> Result<bool, sqlx::Error> {
    let new_change = account.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(false);
    }
    let mut last_uid_validity = account.last_uid_validity;
    for name in names {
        let Some(mailbox_id) = insert_mailbox(
            &mut transaction,
            mail_account_id,
            name,
            &mut last_uid_validity,
        )
        .await?
        else {
            transaction.rollback().await?;
            return Ok(false);
        };
        record_change(
            &mut transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            &mailbox_id,
            "created",
        )
        .await?;
    }
    transaction.commit().await?;
    Ok(true)
}

async fn insert_mailbox(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    name: &str,
    last_uid_validity: &mut i64,
) -> Result<Option<String>, sqlx::Error> {
    let uid_validity =
        next_uid_validity(transaction, mail_account_id.as_str(), last_uid_validity).await?;
    let Some(uid_validity) = uid_validity else {
        return Ok(None);
    };
    let subscribed = is_name_subscribed(transaction, mail_account_id, name).await?;
    let mailbox_id = sqlx::query_scalar::<_, String>(
        "INSERT INTO mailboxes (mail_account_id, name, role, is_subscribed, uid_validity, uid_next)
         VALUES (?, ?, NULL, ?, ?, 1)
         RETURNING id",
    )
    .bind(mail_account_id.as_str())
    .bind(name)
    .bind(i64::from(subscribed))
    .bind(uid_validity)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(Some(mailbox_id))
}

async fn is_name_subscribed(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    name: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
             SELECT 1 FROM subscriptions WHERE mail_account_id = ? AND name = ?
         )",
    )
    .bind(mail_account_id.as_str())
    .bind(name)
    .fetch_one(&mut **transaction)
    .await
}

async fn try_delete_mailbox(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    mailbox: &MailboxRowInfo,
) -> Result<bool, sqlx::Error> {
    let new_change = account.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(false);
    }
    let removed = sqlx::query_as::<_, (String, String)>(
        "SELECT mm.message_id, m.thread_id
         FROM mailbox_messages mm
         JOIN messages m ON m.id = mm.message_id
         WHERE mm.mailbox_id = ?",
    )
    .bind(&mailbox.id)
    .fetch_all(&mut *transaction)
    .await?;
    sqlx::query("DELETE FROM mailbox_messages WHERE mailbox_id = ?")
        .bind(&mailbox.id)
        .execute(&mut *transaction)
        .await?;
    let deleted = sqlx::query("DELETE FROM mailboxes WHERE id = ? AND mail_account_id = ?")
        .bind(&mailbox.id)
        .bind(mail_account_id.as_str())
        .execute(&mut *transaction)
        .await?;
    if deleted.rows_affected() != 1 {
        transaction.rollback().await?;
        return Ok(false);
    }
    // RFC 3501 DELETE preserves subscribed names as non-selectable, while
    // ensuring unsubscribed deleted mailboxes leave no stale subscription row.
    set_subscription_row(
        &mut transaction,
        mail_account_id,
        &mailbox.name,
        mailbox.is_subscribed,
    )
    .await?;
    record_change(
        &mut transaction,
        mail_account_id,
        new_change,
        DataType::Mailbox,
        &mailbox.id,
        "destroyed",
    )
    .await?;
    cleanup_removed_messages(&mut transaction, mail_account_id, new_change, &removed).await?;
    transaction.commit().await?;
    Ok(true)
}

async fn try_rename_mailbox(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    source: &MailboxRowInfo,
    to: &str,
    existing: &HashSet<String>,
) -> Result<Option<MailboxMutationOutcome>, sqlx::Error> {
    let new_change = account.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(None);
    }
    let mut last_uid_validity = account.last_uid_validity;
    let ancestors: Vec<String> = mailbox_ancestors(to)
        .into_iter()
        .filter(|ancestor| !existing.contains(ancestor))
        .collect();
    let outcome = if source.name == "INBOX" {
        rename_inbox(
            &mut transaction,
            mail_account_id,
            new_change,
            source,
            &ancestors,
            &mut last_uid_validity,
        )
        .await?
        .then_some(MailboxMutationOutcome::Ok)
    } else {
        rename_regular_mailbox(
            &mut transaction,
            mail_account_id,
            new_change,
            source,
            to,
            existing,
            &ancestors,
            &mut last_uid_validity,
        )
        .await?
    };
    let Some(outcome) = outcome else {
        transaction.rollback().await?;
        return Ok(None);
    };
    if outcome == MailboxMutationOutcome::Ok {
        transaction.commit().await?;
    } else {
        transaction.rollback().await?;
    }
    Ok(Some(outcome))
}

#[expect(
    clippy::too_many_arguments,
    reason = "renames one non-INBOX mailbox and its inferiors in one transaction"
)]
async fn rename_regular_mailbox(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    source: &MailboxRowInfo,
    to: &str,
    existing: &HashSet<String>,
    ancestors: &[String],
    last_uid_validity: &mut i64,
) -> Result<Option<MailboxMutationOutcome>, sqlx::Error> {
    let children = read_child_mailboxes(transaction, mail_account_id, &source.name).await?;
    let prefix_len = source.name.len();
    let renames: Vec<(String, String, String, bool)> = children
        .into_iter()
        .map(|(id, name, is_subscribed)| {
            let new_name = format!("{to}{}", &name[prefix_len..]);
            (id, name, new_name, is_subscribed)
        })
        .collect();
    if renames
        .iter()
        .any(|(_, _, target, _)| existing.contains(target))
    {
        return Ok(Some(MailboxMutationOutcome::AlreadyExists));
    }
    // Superior hierarchical mailboxes are created excluding `to` itself, which receives `source`.
    for parent in ancestors.iter().filter(|ancestor| ancestor.as_str() != to) {
        let Some(parent_id) =
            insert_mailbox(transaction, mail_account_id, parent, last_uid_validity).await?
        else {
            return Ok(None);
        };
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            &parent_id,
            "created",
        )
        .await?;
    }
    rename_one_mailbox(
        transaction,
        mail_account_id,
        new_change,
        &source.id,
        &source.name,
        to,
        source.is_subscribed,
    )
    .await?;
    for (child_id, old_name, new_name, was_subscribed) in &renames {
        rename_one_mailbox(
            transaction,
            mail_account_id,
            new_change,
            child_id,
            old_name,
            new_name,
            *was_subscribed,
        )
        .await?;
    }
    Ok(Some(MailboxMutationOutcome::Ok))
}

async fn rename_one_mailbox(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    mailbox_id: &str,
    old_name: &str,
    new_name: &str,
    was_subscribed: bool,
) -> Result<(), sqlx::Error> {
    let target_subscribed = is_name_subscribed(transaction, mail_account_id, new_name).await?;
    let is_subscribed = was_subscribed || target_subscribed;
    sqlx::query("UPDATE mailboxes SET name = ?, is_subscribed = ? WHERE id = ?")
        .bind(new_name)
        .bind(i64::from(is_subscribed))
        .bind(mailbox_id)
        .execute(&mut **transaction)
        .await?;
    if was_subscribed {
        set_subscription_row(transaction, mail_account_id, old_name, false).await?;
        set_subscription_row(transaction, mail_account_id, new_name, true).await?;
    }
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Mailbox,
        mailbox_id,
        "updated",
    )
    .await
}

async fn rename_inbox(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    inbox: &MailboxRowInfo,
    missing_targets: &[String],
    last_uid_validity: &mut i64,
) -> Result<bool, sqlx::Error> {
    let mut destination_id = None;
    for target in missing_targets {
        let Some(id) =
            insert_mailbox(transaction, mail_account_id, target, last_uid_validity).await?
        else {
            return Ok(false);
        };
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            &id,
            "created",
        )
        .await?;
        destination_id = Some(id);
    }
    let destination_id = destination_id.expect("target mailbox itself was absent and inserted");
    let rows = sqlx::query_as::<_, (String, bool)>(
        "SELECT message_id, deleted != 0 FROM mailbox_messages
         WHERE mailbox_id = ? ORDER BY uid",
    )
    .bind(&inbox.id)
    .fetch_all(&mut **transaction)
    .await?;
    sqlx::query("DELETE FROM mailbox_messages WHERE mailbox_id = ?")
        .bind(&inbox.id)
        .execute(&mut **transaction)
        .await?;
    for (index, (message_id, deleted)) in rows.iter().enumerate() {
        let uid = i64::try_from(index + 1).expect("UID count fits in i64");
        sqlx::query(
            "INSERT INTO mailbox_messages (mailbox_id, message_id, uid, change, deleted)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&destination_id)
        .bind(message_id)
        .bind(uid)
        .bind(new_change)
        .bind(i64::from(*deleted))
        .execute(&mut **transaction)
        .await?;
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Email,
            message_id,
            "updated",
        )
        .await?;
    }
    let next_uid = i64::try_from(rows.len() + 1).expect("UID count fits in i64");
    sqlx::query("UPDATE mailboxes SET uid_next = ? WHERE id = ?")
        .bind(next_uid)
        .bind(&destination_id)
        .execute(&mut **transaction)
        .await?;
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Mailbox,
        &inbox.id,
        "counts",
    )
    .await?;
    Ok(true)
}

async fn read_child_mailboxes(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    parent_name: &str,
) -> Result<Vec<(String, String, bool)>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT id, name, is_subscribed != 0 FROM mailboxes WHERE mail_account_id = ? ORDER BY name",
    )
    .bind(mail_account_id.as_str())
    .fetch_all(&mut **transaction)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(_, name, _)| is_child_of(name, parent_name))
        .collect())
}

async fn set_subscription_row(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    name: &str,
    subscribed: bool,
) -> Result<(), sqlx::Error> {
    if subscribed {
        sqlx::query(
            "INSERT INTO subscriptions (mail_account_id, name) VALUES (?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(mail_account_id.as_str())
        .bind(name)
        .execute(&mut **transaction)
        .await?;
    } else {
        sqlx::query("DELETE FROM subscriptions WHERE mail_account_id = ? AND name = ?")
            .bind(mail_account_id.as_str())
            .bind(name)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(())
}

async fn try_set_subscription(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    name: &str,
    subscribed: bool,
) -> Result<Option<bool>, sqlx::Error> {
    let new_change = account.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let mailbox = sqlx::query_as::<_, (String, bool)>(
        "SELECT id, is_subscribed != 0 FROM mailboxes
         WHERE mail_account_id = ? AND parent_id IS NULL AND name = ?",
    )
    .bind(mail_account_id.as_str())
    .bind(name)
    .fetch_optional(&mut *transaction)
    .await?;
    let sub_exists = is_name_subscribed(&mut transaction, mail_account_id, name).await?;
    let currently_subscribed = mailbox.as_ref().map_or(sub_exists, |(_, is_sub)| *is_sub);
    if currently_subscribed == subscribed && sub_exists == subscribed {
        transaction.commit().await?;
        return Ok(Some(false));
    }
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(None);
    }
    set_subscription_row(&mut transaction, mail_account_id, name, subscribed).await?;
    if let Some((mailbox_id, _)) = &mailbox {
        sqlx::query("UPDATE mailboxes SET is_subscribed = ? WHERE id = ?")
            .bind(i64::from(subscribed))
            .bind(mailbox_id)
            .execute(&mut *transaction)
            .await?;
        record_change(
            &mut transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            mailbox_id,
            "updated",
        )
        .await?;
    }
    transaction.commit().await?;
    Ok(Some(currently_subscribed != subscribed))
}

#[expect(
    clippy::too_many_arguments,
    reason = "single transaction attempt for STORE flags"
)]
async fn try_store_flags(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    mailbox_id: &str,
    uids: &[Uid],
    mode: FlagUpdateMode,
    deleted: bool,
    target_keywords: &[String],
) -> Result<Option<StoreFlagsResult>, sqlx::Error> {
    let entries = load_flag_entries(connection, mailbox_id, uids).await?;
    let updates: Vec<FlagDelta> = entries
        .iter()
        .map(|entry| compute_flag_delta(entry, mode, deleted, target_keywords))
        .collect();
    if updates.iter().all(|delta| !delta.any_changed()) {
        return Ok(Some(StoreFlagsResult {
            found: true,
            changed: false,
            change_counter: account.change_counter_u64()?,
            messages: updates.into_iter().map(|delta| delta.stored).collect(),
        }));
    }
    let new_change = account.change_counter + 1;
    let new_change_u64 = counter_u64(new_change)?;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(None);
    }
    apply_flag_deltas(
        &mut transaction,
        mail_account_id,
        mailbox_id,
        new_change,
        &updates,
    )
    .await?;
    transaction.commit().await?;
    Ok(Some(StoreFlagsResult {
        found: true,
        changed: true,
        change_counter: new_change_u64,
        messages: updates.into_iter().map(|delta| delta.stored).collect(),
    }))
}

struct LoadedFlagEntry {
    message_id: String,
    uid: Uid,
    deleted: bool,
    keywords: Vec<String>,
}

struct FlagDelta {
    message_id: String,
    deleted_changed: bool,
    keywords_changed: bool,
    seen_changed: bool,
    stored: StoredMessageFlags,
}

impl FlagDelta {
    fn any_changed(&self) -> bool {
        self.deleted_changed || self.keywords_changed
    }
}

async fn load_flag_entries(
    connection: &mut SqliteConnection,
    mailbox_id: &str,
    uids: &[Uid],
) -> Result<Vec<LoadedFlagEntry>, sqlx::Error> {
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let sorted: BTreeSet<u32> = uids.iter().map(|uid| uid.get()).collect();
    let list = placeholders(sorted.len());
    let mut query = sqlx::query_as::<_, (String, i64, bool)>(sqlx::AssertSqlSafe(format!(
        "SELECT message_id, uid, deleted != 0 FROM mailbox_messages
         WHERE mailbox_id = ? AND uid IN ({list}) ORDER BY uid"
    )))
    .bind(mailbox_id);
    for uid in &sorted {
        query = query.bind(i64::from(*uid));
    }
    let rows = query.fetch_all(&mut *connection).await?;
    let mut kw_query = sqlx::query_as::<_, (String, String)>(sqlx::AssertSqlSafe(format!(
        "SELECT mk.message_id, mk.keyword
         FROM message_keywords mk
         JOIN mailbox_messages mm ON mm.message_id = mk.message_id
         WHERE mm.mailbox_id = ? AND mm.uid IN ({list})
         ORDER BY mk.keyword"
    )))
    .bind(mailbox_id);
    for uid in &sorted {
        kw_query = kw_query.bind(i64::from(*uid));
    }
    let kw_rows = kw_query.fetch_all(&mut *connection).await?;
    let mut keywords_by_msg: HashMap<String, Vec<String>> = HashMap::new();
    for (message_id, keyword) in kw_rows {
        keywords_by_msg.entry(message_id).or_default().push(keyword);
    }
    rows.into_iter()
        .map(|(message_id, uid, deleted)| {
            let keywords = keywords_by_msg.remove(&message_id).unwrap_or_default();
            Ok(LoadedFlagEntry {
                message_id,
                uid: decode_uid(uid)?,
                deleted,
                keywords,
            })
        })
        .collect()
}

fn compute_flag_delta(
    entry: &LoadedFlagEntry,
    mode: FlagUpdateMode,
    deleted: bool,
    target_keywords: &[String],
) -> FlagDelta {
    let new_deleted = match mode {
        FlagUpdateMode::Replace => deleted,
        FlagUpdateMode::Add => entry.deleted || deleted,
        FlagUpdateMode::Remove => entry.deleted && !deleted,
    };
    let new_keywords = match mode {
        FlagUpdateMode::Replace => target_keywords.to_vec(),
        FlagUpdateMode::Add => {
            let mut combined = entry.keywords.clone();
            for keyword in target_keywords {
                if !contains_keyword(&combined, keyword) {
                    combined.push(keyword.clone());
                }
            }
            combined.sort();
            combined
        }
        FlagUpdateMode::Remove => entry
            .keywords
            .iter()
            .filter(|existing| !contains_keyword(target_keywords, existing))
            .cloned()
            .collect(),
    };
    let old_seen = contains_keyword(&entry.keywords, "$seen");
    let new_seen = contains_keyword(&new_keywords, "$seen");
    FlagDelta {
        message_id: entry.message_id.clone(),
        deleted_changed: new_deleted != entry.deleted,
        keywords_changed: !same_keyword_set(&entry.keywords, &new_keywords),
        seen_changed: old_seen != new_seen,
        stored: StoredMessageFlags {
            uid: entry.uid,
            deleted: new_deleted,
            keywords: new_keywords,
        },
    }
}

async fn apply_flag_deltas(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    mailbox_id: &str,
    new_change: i64,
    deltas: &[FlagDelta],
) -> Result<(), sqlx::Error> {
    let mut count_mailboxes = BTreeSet::new();
    for delta in deltas {
        if delta.deleted_changed {
            sqlx::query(
                "UPDATE mailbox_messages SET deleted = ?, change = ?
                 WHERE mailbox_id = ? AND uid = ?",
            )
            .bind(i64::from(delta.stored.deleted))
            .bind(new_change)
            .bind(mailbox_id)
            .bind(i64::from(delta.stored.uid.get()))
            .execute(&mut **transaction)
            .await?;
            count_mailboxes.insert(mailbox_id.to_owned());
        }
        if delta.keywords_changed {
            sqlx::query("DELETE FROM message_keywords WHERE message_id = ?")
                .bind(&delta.message_id)
                .execute(&mut **transaction)
                .await?;
            insert_keywords(transaction, &delta.message_id, &delta.stored.keywords).await?;
            record_change(
                transaction,
                mail_account_id,
                new_change,
                DataType::Email,
                &delta.message_id,
                "updated",
            )
            .await?;
            if delta.seen_changed {
                let mailboxes = sqlx::query_scalar::<_, String>(
                    "SELECT mailbox_id FROM mailbox_messages WHERE message_id = ?",
                )
                .bind(&delta.message_id)
                .fetch_all(&mut **transaction)
                .await?;
                count_mailboxes.extend(mailboxes);
            }
        }
    }
    for mb_id in count_mailboxes {
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            &mb_id,
            "counts",
        )
        .await?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "single transaction attempt for COPY or MOVE"
)]
async fn try_transfer_messages(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    source: &MailboxRowInfo,
    destination: &MailboxRowInfo,
    uids: &[Uid],
    fallback_message_ids: &[MessageId],
    remove_source: bool,
) -> Result<Option<TransferOutcome>, sqlx::Error> {
    let entries = load_transfer_entries(connection, &source.id, uids).await?;
    let dest_uid_validity =
        u32::try_from(destination.uid_validity).map_err(|_err| invalid_value())?;
    if entries.is_empty() {
        return Ok(Some(TransferOutcome::Completed {
            destination_uid_validity: dest_uid_validity,
            source_uids: Vec::new(),
            destination_uids: Vec::new(),
            change_counter: account.change_counter_u64()?,
            changed: false,
        }));
    }
    let existing_in_dest = if source.id == destination.id {
        HashSet::new()
    } else {
        load_mailbox_message_ids(connection, &destination.id).await?
    };
    let count = i64::try_from(entries.len()).expect("entry count fits in i64");
    let new_change = account.change_counter + 1;
    let new_change_u64 = counter_u64(new_change)?;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(None);
    }
    let uid_guard =
        sqlx::query("UPDATE mailboxes SET uid_next = uid_next + ? WHERE id = ? AND uid_next = ?")
            .bind(count)
            .bind(&destination.id)
            .bind(destination.uid_next)
            .execute(&mut *transaction)
            .await?;
    if uid_guard.rows_affected() != 1 {
        transaction.rollback().await?;
        return Ok(None);
    }
    let (source_uids, destination_uids) = apply_transfer(
        &mut transaction,
        mail_account_id,
        new_change,
        source,
        destination,
        &entries,
        &existing_in_dest,
        fallback_message_ids,
        remove_source,
    )
    .await?;
    transaction.commit().await?;
    Ok(Some(TransferOutcome::Completed {
        destination_uid_validity: dest_uid_validity,
        source_uids,
        destination_uids,
        change_counter: new_change_u64,
        changed: true,
    }))
}

struct TransferEntry {
    uid: Uid,
    message_id: String,
    deleted: bool,
}

async fn load_transfer_entries(
    connection: &mut SqliteConnection,
    mailbox_id: &str,
    uids: &[Uid],
) -> Result<Vec<TransferEntry>, sqlx::Error> {
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let sorted: BTreeSet<u32> = uids.iter().map(|uid| uid.get()).collect();
    let list = placeholders(sorted.len());
    let mut query = sqlx::query_as::<_, (i64, String, bool)>(sqlx::AssertSqlSafe(format!(
        "SELECT uid, message_id, deleted != 0 FROM mailbox_messages
         WHERE mailbox_id = ? AND uid IN ({list}) ORDER BY uid"
    )))
    .bind(mailbox_id);
    for uid in &sorted {
        query = query.bind(i64::from(*uid));
    }
    query
        .fetch_all(connection)
        .await?
        .into_iter()
        .map(|(uid, message_id, deleted)| {
            Ok(TransferEntry {
                uid: decode_uid(uid)?,
                message_id,
                deleted,
            })
        })
        .collect()
}

async fn load_mailbox_message_ids(
    connection: &mut SqliteConnection,
    mailbox_id: &str,
) -> Result<HashSet<String>, sqlx::Error> {
    let ids = sqlx::query_scalar::<_, String>(
        "SELECT message_id FROM mailbox_messages WHERE mailbox_id = ?",
    )
    .bind(mailbox_id)
    .fetch_all(connection)
    .await?;
    Ok(ids.into_iter().collect())
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies all row inserts and change log records in one atomic transfer"
)]
async fn apply_transfer(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    source: &MailboxRowInfo,
    destination: &MailboxRowInfo,
    entries: &[TransferEntry],
    existing_in_dest: &HashSet<String>,
    fallback_message_ids: &[MessageId],
    remove_source: bool,
) -> Result<(Vec<Uid>, Vec<Uid>), sqlx::Error> {
    let mut source_uids = Vec::with_capacity(entries.len());
    let mut destination_uids = Vec::with_capacity(entries.len());
    let mut fallback_iter = fallback_message_ids.iter();
    for (offset, entry) in entries.iter().enumerate() {
        let new_uid_i64 = destination.uid_next + i64::try_from(offset).expect("offset fits");
        let new_uid = decode_uid(new_uid_i64)?;
        let target_message_id = transfer_single_entry(
            transaction,
            mail_account_id,
            new_change,
            source,
            destination,
            entry,
            new_uid_i64,
            existing_in_dest,
            &mut fallback_iter,
            remove_source,
        )
        .await?;
        sqlx::query(
            "INSERT INTO mailbox_messages (mailbox_id, message_id, uid, change, deleted)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&destination.id)
        .bind(&target_message_id)
        .bind(new_uid_i64)
        .bind(new_change)
        .bind(i64::from(entry.deleted))
        .execute(&mut **transaction)
        .await?;
        source_uids.push(entry.uid);
        destination_uids.push(new_uid);
    }
    record_transfer_mailbox_changes(
        transaction,
        mail_account_id,
        new_change,
        &source.id,
        &destination.id,
        remove_source,
    )
    .await?;
    Ok((source_uids, destination_uids))
}

#[expect(
    clippy::too_many_arguments,
    reason = "transfers one entry and records its Email/Thread change log entries"
)]
async fn transfer_single_entry(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    source: &MailboxRowInfo,
    destination: &MailboxRowInfo,
    entry: &TransferEntry,
    _new_uid_i64: i64,
    existing_in_dest: &HashSet<String>,
    fallback_iter: &mut std::slice::Iter<'_, MessageId>,
    remove_source: bool,
) -> Result<String, sqlx::Error> {
    if remove_source {
        sqlx::query("DELETE FROM mailbox_messages WHERE mailbox_id = ? AND uid = ?")
            .bind(&source.id)
            .bind(i64::from(entry.uid.get()))
            .execute(&mut **transaction)
            .await?;
    }
    let needs_duplicate = (source.id == destination.id && !remove_source)
        || existing_in_dest.contains(&entry.message_id);
    if !needs_duplicate {
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Email,
            &entry.message_id,
            "updated",
        )
        .await?;
        return Ok(entry.message_id.clone());
    }
    let duplicate_id = fallback_iter
        .next()
        .ok_or_else(|| sqlx::Error::Protocol("missing fallback message ID".into()))?;
    let new_id_str = duplicate_id.to_string();
    let thread_id =
        duplicate_message(transaction, mail_account_id, &entry.message_id, &new_id_str).await?;
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Email,
        &new_id_str,
        "created",
    )
    .await?;
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Thread,
        &thread_id,
        "updated",
    )
    .await?;
    if remove_source {
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Email,
            &entry.message_id,
            "updated",
        )
        .await?;
    }
    Ok(new_id_str)
}

async fn record_transfer_mailbox_changes(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    source_id: &str,
    destination_id: &str,
    remove_source: bool,
) -> Result<(), sqlx::Error> {
    if remove_source {
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            source_id,
            "counts",
        )
        .await?;
    }
    if !remove_source || destination_id != source_id {
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Mailbox,
            destination_id,
            "counts",
        )
        .await?;
    }
    Ok(())
}

async fn duplicate_message(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    source_id: &str,
    new_id: &str,
) -> Result<String, sqlx::Error> {
    let thread_id = sqlx::query_scalar::<_, String>(
        "SELECT thread_id FROM messages WHERE id = ? AND mail_account_id = ?",
    )
    .bind(source_id)
    .bind(mail_account_id.as_str())
    .fetch_one(&mut **transaction)
    .await?;
    sqlx::query(
        "INSERT INTO messages (id, mail_account_id, thread_id, message_object, size,
                               received_at, subject, base_subject, header_message_id,
                               delivery_fingerprint, imap_envelope, imap_body_structure)
         SELECT ?, mail_account_id, thread_id, message_object, size,
                received_at, subject, base_subject, header_message_id, NULL,
                imap_envelope, imap_body_structure
         FROM messages WHERE id = ?",
    )
    .bind(new_id)
    .bind(source_id)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "INSERT INTO message_keywords (message_id, keyword)
         SELECT ?, keyword FROM message_keywords WHERE message_id = ?",
    )
    .bind(new_id)
    .bind(source_id)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "INSERT INTO message_headers (message_id, position, name, value)
         SELECT ?, position, name, value FROM message_headers WHERE message_id = ?",
    )
    .bind(new_id)
    .bind(source_id)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "INSERT INTO message_sent_dates (message_id, sent_date)
         SELECT ?, sent_date FROM message_sent_dates WHERE message_id = ?",
    )
    .bind(new_id)
    .bind(source_id)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "INSERT INTO message_thread_keys (mail_account_id, header_message_id, message_id)
         SELECT mail_account_id, header_message_id, ?
         FROM message_thread_keys WHERE message_id = ?",
    )
    .bind(new_id)
    .bind(source_id)
    .execute(&mut **transaction)
    .await?;
    Ok(thread_id)
}

async fn try_expunge_mailbox(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    mailbox_id: &str,
    uids: Option<&[Uid]>,
) -> Result<Option<ExpungeResult>, sqlx::Error> {
    let targets = load_expunge_targets(connection, mailbox_id, uids).await?;
    if targets.is_empty() {
        return Ok(Some(ExpungeResult {
            found: true,
            change_counter: account.change_counter_u64()?,
            expunged_uids: Vec::new(),
        }));
    }
    let new_change = account.change_counter + 1;
    let new_change_u64 = counter_u64(new_change)?;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await? {
        transaction.rollback().await?;
        return Ok(None);
    }
    let mut expunged_uids = Vec::with_capacity(targets.len());
    let mut removed_messages = Vec::with_capacity(targets.len());
    for (uid, message_id, thread_id) in targets {
        sqlx::query("DELETE FROM mailbox_messages WHERE mailbox_id = ? AND uid = ?")
            .bind(mailbox_id)
            .bind(i64::from(uid.get()))
            .execute(&mut *transaction)
            .await?;
        expunged_uids.push(uid);
        removed_messages.push((message_id, thread_id));
    }
    cleanup_removed_messages(
        &mut transaction,
        mail_account_id,
        new_change,
        &removed_messages,
    )
    .await?;
    record_change(
        &mut transaction,
        mail_account_id,
        new_change,
        DataType::Mailbox,
        mailbox_id,
        "counts",
    )
    .await?;
    transaction.commit().await?;
    Ok(Some(ExpungeResult {
        found: true,
        change_counter: new_change_u64,
        expunged_uids,
    }))
}

async fn load_expunge_targets(
    connection: &mut SqliteConnection,
    mailbox_id: &str,
    uids: Option<&[Uid]>,
) -> Result<Vec<(Uid, String, String)>, sqlx::Error> {
    let rows = match uids {
        None => {
            sqlx::query_as::<_, (i64, String, String)>(
                "SELECT mm.uid, mm.message_id, m.thread_id
                 FROM mailbox_messages mm
                 JOIN messages m ON m.id = mm.message_id
                 WHERE mm.mailbox_id = ? AND mm.deleted = 1
                 ORDER BY mm.uid",
            )
            .bind(mailbox_id)
            .fetch_all(connection)
            .await?
        }
        Some([]) => return Ok(Vec::new()),
        Some(uids) => {
            let sorted: BTreeSet<u32> = uids.iter().map(|uid| uid.get()).collect();
            let list = placeholders(sorted.len());
            let mut query =
                sqlx::query_as::<_, (i64, String, String)>(sqlx::AssertSqlSafe(format!(
                    "SELECT mm.uid, mm.message_id, m.thread_id
                 FROM mailbox_messages mm
                 JOIN messages m ON m.id = mm.message_id
                 WHERE mm.mailbox_id = ? AND mm.deleted = 1 AND mm.uid IN ({list})
                 ORDER BY mm.uid"
                )))
                .bind(mailbox_id);
            for uid in &sorted {
                query = query.bind(i64::from(*uid));
            }
            query.fetch_all(connection).await?
        }
    };
    rows.into_iter()
        .map(|(uid, message_id, thread_id)| Ok((decode_uid(uid)?, message_id, thread_id)))
        .collect()
}

async fn cleanup_removed_messages(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    removed: &[(String, String)],
) -> Result<(), sqlx::Error> {
    let mut affected_threads = BTreeSet::new();
    for (message_id, thread_id) in removed {
        let still_in_mailbox = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM mailbox_messages WHERE message_id = ?)",
        )
        .bind(message_id)
        .fetch_one(&mut **transaction)
        .await?;
        if still_in_mailbox {
            record_change(
                transaction,
                mail_account_id,
                new_change,
                DataType::Email,
                message_id,
                "updated",
            )
            .await?;
            continue;
        }
        delete_message_rows(transaction, message_id).await?;
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Email,
            message_id,
            "destroyed",
        )
        .await?;
        affected_threads.insert(thread_id.clone());
    }
    for thread_id in affected_threads {
        let thread_remains = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE mail_account_id = ? AND thread_id = ?)",
        )
        .bind(mail_account_id.as_str())
        .bind(&thread_id)
        .fetch_one(&mut **transaction)
        .await?;
        let kind = if thread_remains {
            "updated"
        } else {
            "destroyed"
        };
        record_change(
            transaction,
            mail_account_id,
            new_change,
            DataType::Thread,
            &thread_id,
            kind,
        )
        .await?;
    }
    Ok(())
}

async fn delete_message_rows(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    message_id: &str,
) -> Result<(), sqlx::Error> {
    for sql in [
        "DELETE FROM message_keywords WHERE message_id = ?",
        "DELETE FROM message_headers WHERE message_id = ?",
        "DELETE FROM message_sent_dates WHERE message_id = ?",
        "DELETE FROM message_thread_keys WHERE message_id = ?",
        "DELETE FROM messages WHERE id = ?",
    ] {
        sqlx::query(sql)
            .bind(message_id)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(())
}

async fn try_append_message(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    account: &AccountState,
    mailbox: &MailboxRowInfo,
    thread_id: ThreadId,
    message: &AppendMessage,
) -> Result<Option<AppendResult>, sqlx::Error> {
    let new_change = account.change_counter + 1;
    let new_change_u64 = counter_u64(new_change)?;
    let uid_validity = u32::try_from(mailbox.uid_validity).map_err(|_err| invalid_value())?;
    let uid = decode_uid(mailbox.uid_next)?;
    let message_id = message.id.to_string();
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let uid_guard = increment_uid_next(&mut transaction, &mailbox.id, mailbox.uid_next).await?;
    if !guard_change_counter(&mut transaction, mail_account_id, account.change_counter).await?
        || uid_guard.rows_affected() != 1
    {
        transaction.rollback().await?;
        return Ok(None);
    }
    insert_appended_message_rows(
        &mut transaction,
        mail_account_id,
        &mailbox.id,
        mailbox.uid_next,
        new_change,
        thread_id,
        &message_id,
        message,
    )
    .await?;
    record_append_changes(
        &mut transaction,
        mail_account_id,
        new_change,
        &mailbox.id,
        thread_id,
        message.id,
        &message_id,
    )
    .await?;
    transaction.commit().await?;
    Ok(Some(AppendResult::Appended {
        uid_validity,
        uid,
        change_counter: new_change_u64,
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "inserts message, thread keys, headers, keywords and mailbox entry in one transaction"
)]
async fn insert_appended_message_rows(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    mailbox_id: &str,
    uid_next: i64,
    new_change: i64,
    thread_id: ThreadId,
    message_id: &str,
    message: &AppendMessage,
) -> Result<(), sqlx::Error> {
    let size = i64::try_from(message.size).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query(
        "INSERT INTO messages (id, mail_account_id, thread_id, message_object, size,
                               received_at, subject, base_subject, header_message_id,
                               delivery_fingerprint, imap_envelope, imap_body_structure)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?)",
    )
    .bind(message_id)
    .bind(mail_account_id.as_str())
    .bind(thread_id.to_string())
    .bind(message.message_object.as_str())
    .bind(size)
    .bind(message.received_at)
    .bind(message.subject.as_deref())
    .bind(base_subject(message.subject.as_deref().unwrap_or_default()))
    .bind(message.header_message_id.as_deref())
    .bind(&message.imap_metadata.envelope)
    .bind(&message.imap_metadata.body_structure)
    .execute(&mut **transaction)
    .await?;
    for key in message.header_message_id.iter().chain(&message.references) {
        sqlx::query(
            "INSERT INTO message_thread_keys (mail_account_id, header_message_id, message_id)
             VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(mail_account_id.as_str())
        .bind(key)
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    }
    insert_message_headers(transaction, message_id, &message.headers).await?;
    insert_sent_date(transaction, message_id, message.sent_date.as_deref()).await?;
    let keywords = canonicalize_keywords(&message.keywords);
    insert_keywords(transaction, message_id, &keywords).await?;
    sqlx::query(
        "INSERT INTO mailbox_messages (mailbox_id, message_id, uid, change, deleted)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(mailbox_id)
    .bind(message_id)
    .bind(uid_next)
    .bind(new_change)
    .bind(i64::from(message.deleted))
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn record_append_changes(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    new_change: i64,
    mailbox_id: &str,
    thread_id: ThreadId,
    raw_message_id: MessageId,
    message_id: &str,
) -> Result<(), sqlx::Error> {
    let thread_kind = if thread_id == ThreadId::from(raw_message_id) {
        "created"
    } else {
        "updated"
    };
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Email,
        message_id,
        "created",
    )
    .await?;
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Thread,
        &thread_id.to_string(),
        thread_kind,
    )
    .await?;
    record_change(
        transaction,
        mail_account_id,
        new_change,
        DataType::Mailbox,
        mailbox_id,
        "counts",
    )
    .await
}

async fn guard_change_counter(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    expected_counter: i64,
) -> Result<bool, sqlx::Error> {
    let result =
        increment_change_counter(transaction, mail_account_id.as_str(), expected_counter).await?;
    Ok(result.rows_affected() == 1)
}

async fn record_change(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    change: i64,
    data_type: DataType,
    entity_id: &str,
    kind: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO changes (mail_account_id, change, data_type, entity_id, kind)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (mail_account_id, change, data_type, entity_id)
         DO UPDATE SET kind = excluded.kind",
    )
    .bind(mail_account_id.as_str())
    .bind(change)
    .bind(data_type.as_str())
    .bind(entity_id)
    .bind(kind)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_keywords(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    message_id: &str,
    keywords: &[String],
) -> Result<(), sqlx::Error> {
    for keyword in keywords {
        sqlx::query(
            "INSERT INTO message_keywords (message_id, keyword) VALUES (?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(message_id)
        .bind(keyword)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

fn canonicalize_keywords(keywords: &[String]) -> Vec<String> {
    let mut canonical: BTreeMap<String, String> = BTreeMap::new();
    for raw in keywords {
        if raw.is_empty() {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        let value = match lower.as_str() {
            "$seen" | "$answered" | "$flagged" | "$draft" => lower.clone(),
            _ => raw.clone(),
        };
        canonical.entry(lower).or_insert(value);
    }
    canonical.into_values().collect()
}

fn contains_keyword(list: &[String], candidate: &str) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(candidate))
}

fn same_keyword_set(left: &[String], right: &[String]) -> bool {
    left.len() == right.len() && left.iter().all(|item| contains_keyword(right, item))
}

enum SqlBind {
    Text(String),
    Integer(i64),
}

fn push_search(criteria: &MailboxSearch, sql: &mut String, binds: &mut Vec<SqlBind>) {
    match criteria {
        MailboxSearch::All => sql.push('1'),
        MailboxSearch::And(children) => push_and(children, sql, binds),
        MailboxSearch::Or(left, right) => {
            sql.push('(');
            push_search(left, sql, binds);
            sql.push_str(" OR ");
            push_search(right, sql, binds);
            sql.push(')');
        }
        MailboxSearch::Not(inner) => {
            sql.push_str("NOT (");
            push_search(inner, sql, binds);
            sql.push(')');
        }
        MailboxSearch::UidRanges(ranges) => push_uid_ranges(ranges, sql, binds),
        MailboxSearch::Deleted(present) => {
            sql.push_str(if *present {
                "mm.deleted = 1"
            } else {
                "mm.deleted = 0"
            });
        }
        MailboxSearch::Keyword { keyword, present } => {
            push_keyword_search(keyword, *present, sql, binds);
        }
        MailboxSearch::Larger(size) => push_int_cond("m.size > ?", integer(*size), sql, binds),
        MailboxSearch::Smaller(size) => push_int_cond("m.size < ?", integer(*size), sql, binds),
        MailboxSearch::ReceivedBefore(bound) => {
            push_int_cond("m.received_at < ?", *bound, sql, binds);
        }
        MailboxSearch::ReceivedOn { start, end } => {
            sql.push_str("(m.received_at >= ? AND m.received_at < ?)");
            binds.push(SqlBind::Integer(*start));
            binds.push(SqlBind::Integer(*end));
        }
        MailboxSearch::ReceivedSince(bound) => {
            push_int_cond("m.received_at >= ?", *bound, sql, binds);
        }
        MailboxSearch::SentBefore(date) => push_sent_date("<", date, sql, binds),
        MailboxSearch::SentOn(date) => push_sent_date("=", date, sql, binds),
        MailboxSearch::SentSince(date) => push_sent_date(">=", date, sql, binds),
        MailboxSearch::Header { name, value } => push_header_search(name, value, sql, binds),
    }
}

fn push_and(children: &[MailboxSearch], sql: &mut String, binds: &mut Vec<SqlBind>) {
    if children.is_empty() {
        sql.push('1');
        return;
    }
    sql.push('(');
    for (index, child) in children.iter().enumerate() {
        if index > 0 {
            sql.push_str(" AND ");
        }
        push_search(child, sql, binds);
    }
    sql.push(')');
}

fn push_uid_ranges(ranges: &[(u32, u32)], sql: &mut String, binds: &mut Vec<SqlBind>) {
    if ranges.is_empty() {
        sql.push('0');
        return;
    }
    sql.push('(');
    for (index, &(start, end)) in ranges.iter().enumerate() {
        if index > 0 {
            sql.push_str(" OR ");
        }
        sql.push_str("mm.uid BETWEEN ? AND ?");
        binds.push(SqlBind::Integer(i64::from(start)));
        binds.push(SqlBind::Integer(i64::from(end)));
    }
    sql.push(')');
}

fn push_keyword_search(keyword: &str, present: bool, sql: &mut String, binds: &mut Vec<SqlBind>) {
    if !present {
        sql.push_str("NOT ");
    }
    sql.push_str(
        "EXISTS (SELECT 1 FROM message_keywords mk WHERE mk.message_id = m.id AND mk.keyword = ?)",
    );
    binds.push(SqlBind::Text(keyword.to_owned()));
}

fn push_int_cond(condition: &str, value: i64, sql: &mut String, binds: &mut Vec<SqlBind>) {
    sql.push_str(condition);
    binds.push(SqlBind::Integer(value));
}

fn push_sent_date(op: &str, date: &str, sql: &mut String, binds: &mut Vec<SqlBind>) {
    sql.push_str(
        "EXISTS (SELECT 1 FROM message_sent_dates d WHERE d.message_id = m.id AND d.sent_date ",
    );
    sql.push_str(op);
    sql.push_str(" ?)");
    binds.push(SqlBind::Text(date.to_owned()));
}

fn push_header_search(name: &str, value: &str, sql: &mut String, binds: &mut Vec<SqlBind>) {
    if value.is_empty() {
        sql.push_str(
            "EXISTS (SELECT 1 FROM message_headers h WHERE h.message_id = m.id AND h.name = ?)",
        );
        binds.push(SqlBind::Text(name.to_ascii_lowercase()));
    } else {
        sql.push_str(
            "EXISTS (SELECT 1 FROM message_headers h
             WHERE h.message_id = m.id AND h.name = ? AND instr(lower(h.value), lower(?)) > 0)",
        );
        binds.push(SqlBind::Text(name.to_ascii_lowercase()));
        binds.push(SqlBind::Text(value.to_owned()));
    }
}

fn integer(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(", ")
}

fn decode_uid(uid: i64) -> Result<Uid, sqlx::Error> {
    u32::try_from(uid)
        .ok()
        .and_then(Uid::new)
        .ok_or_else(invalid_value)
}

fn invalid_value() -> sqlx::Error {
    sqlx::Error::Protocol("invalid value in the instance database".into())
}

fn conflict_error() -> WriteMailError {
    sqlx::Error::Protocol("write kept conflicting with other writes".into()).into()
}
