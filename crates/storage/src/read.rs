//! Reading a mail account's mailboxes, messages, threads and change log.
//!
//! Each read runs in one transaction, so the change counter it returns
//! describes exactly the rows it returns.

use std::{collections::HashMap, fmt, str::FromStr};

use haku_core::{
    email_address::EmailAddress,
    message::{MessageId, ThreadId},
};
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteRow};
use uuid::Uuid;

use crate::{InstanceDatabases, InstanceId, MessageObjectKey};

/// Length of a mail account ID: 16 random bytes in lowercase hex.
const MAIL_ACCOUNT_ID_LENGTH: usize = 32;

/// The stable ID of a mail account in its instance database.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct MailAccountId(String);

/// The text is not a mail account ID.
#[derive(Debug, thiserror::Error)]
#[error("invalid mail account ID")]
pub struct InvalidMailAccountId;

impl MailAccountId {
    /// The ID as stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for MailAccountId {
    type Err = InvalidMailAccountId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        if id.len() == MAIL_ACCOUNT_ID_LENGTH
            && id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            Ok(Self(id.to_owned()))
        } else {
            Err(InvalidMailAccountId)
        }
    }
}

impl fmt::Display for MailAccountId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What signing in as a mail account checks against.
#[derive(Clone, Debug)]
pub struct MailAccountCredential {
    /// The mail account's ID.
    pub id: MailAccountId,
    /// The PHC string of the mail account's password.
    pub password_hash: String,
}

/// The kinds of object the change log records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataType {
    /// A mailbox.
    Mailbox,
    /// A thread.
    Thread,
    /// A message, which JMAP calls an Email.
    Email,
    /// A client-visible outbound Submission.
    EmailSubmission,
}

impl DataType {
    /// The name stored in the change log, the JMAP type name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mailbox => "Mailbox",
            Self::Thread => "Thread",
            Self::Email => "Email",
            Self::EmailSubmission => "EmailSubmission",
        }
    }
}

/// A mailbox with its counts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxRow {
    /// The mailbox's ID.
    pub id: String,
    /// The mailbox's name.
    pub name: String,
    /// The parent mailbox's ID, if nested.
    pub parent_id: Option<String>,
    /// The special-use role (RFC 8457), lowercase, such as `inbox`.
    pub role: Option<String>,
    /// Client display sort order.
    pub sort_order: i64,
    /// Whether the client subscribed to the mailbox.
    pub is_subscribed: bool,
    /// Messages in the mailbox.
    pub total_emails: u64,
    /// Unread messages in the mailbox (lacking `$seen`).
    pub unread_emails: u64,
    /// Threads with a message in the mailbox.
    pub total_threads: u64,
    /// Threads with an unread message in the mailbox.
    pub unread_threads: u64,
}

/// A mail account's mailboxes at one change counter.
#[derive(Clone, Debug)]
pub struct MailboxSnapshot {
    /// The mail account's change counter when the rows were read.
    pub change_counter: u64,
    /// The mailboxes, by name.
    pub mailboxes: Vec<MailboxRow>,
}

/// A stored message's metadata.
#[derive(Clone, Debug)]
pub struct EmailRow {
    /// The message's ID.
    pub id: MessageId,
    /// The thread it belongs to.
    pub thread_id: ThreadId,
    /// The message object holding its bytes.
    pub message_object: MessageObjectKey,
    /// Size in octets.
    pub size: u64,
    /// When it was received, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The mailboxes holding it.
    pub mailbox_ids: Vec<String>,
    /// The keywords set on it.
    pub keywords: Vec<String>,
}

/// Messages of a mail account at one change counter.
#[derive(Clone, Debug)]
pub struct EmailSnapshot {
    /// The mail account's change counter when the rows were read.
    pub change_counter: u64,
    /// The messages found, in the order asked for; missing IDs are left out.
    pub emails: Vec<EmailRow>,
}

/// Threads of a mail account at one change counter.
#[derive(Clone, Debug)]
pub struct ThreadSnapshot {
    /// The mail account's change counter when the rows were read.
    pub change_counter: u64,
    /// Each thread found with its messages, oldest received first.
    pub threads: Vec<(ThreadId, Vec<MessageId>)>,
}

/// One change log entry for one object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoggedChangeRow {
    /// The change counter value that recorded it.
    pub change: u64,
    /// The object's ID.
    pub entity_id: String,
    /// The change that created the object, if the log has it.
    pub created_at: Option<u64>,
    /// Whether only the object's counts changed.
    pub counts_only: bool,
    /// Whether this entry destroyed the object.
    pub destroyed: bool,
}

/// A data type's change log after a change counter value.
#[derive(Clone, Debug)]
pub struct ChangeLog {
    /// The mail account's change counter when the log was read.
    pub change_counter: u64,
    /// Entries after the asked-for value, in change order.
    pub entries: Vec<LoggedChangeRow>,
}

/// A condition on messages, which SQL evaluates in the instance database.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EmailFilter {
    /// Every filter matches.
    And(Vec<EmailFilter>),
    /// At least one filter matches.
    Or(Vec<EmailFilter>),
    /// No filter matches.
    Not(Vec<EmailFilter>),
    /// The message is in this mailbox.
    InMailbox(String),
    /// The message is in some mailbox not listed.
    InMailboxOtherThan(Vec<String>),
    /// Received before this time, in seconds since the Unix epoch.
    Before(i64),
    /// Received at or after this time.
    After(i64),
    /// At least this many octets.
    MinSize(u64),
    /// Fewer than this many octets.
    MaxSize(u64),
    /// The message has this keyword.
    HasKeyword(String),
    /// The message does not have this keyword.
    NotKeyword(String),
    /// The subject contains this text, ignoring ASCII case.
    Subject(String),
}

/// A property messages can be sorted on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmailSortProperty {
    /// When the message was received.
    ReceivedAt,
    /// Size in octets.
    Size,
    /// The subject, ignoring ASCII case.
    Subject,
}

/// One sort criterion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EmailSort {
    /// The property compared.
    pub property: EmailSortProperty,
    /// Whether smaller values come first.
    pub is_ascending: bool,
}

/// A search over a mail account's messages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailQuery {
    /// The condition, or every message when absent.
    pub filter: Option<EmailFilter>,
    /// The sort, first criterion first; ties are broken by delivery order.
    pub sort: Vec<EmailSort>,
    /// Whether to keep only the first message of each thread.
    pub collapse_threads: bool,
}

/// The messages a query matched, in order, at one change counter.
#[derive(Clone, Debug)]
pub struct EmailQueryResult {
    /// The mail account's change counter when the rows were read.
    pub change_counter: u64,
    /// Each matching message and its thread.
    pub emails: Vec<(MessageId, ThreadId)>,
}

/// Mail could not be read from the instance database.
#[derive(Debug, thiserror::Error)]
#[error("could not read mail")]
pub struct ReadMailError(#[from] sqlx::Error);

/// A value bound to a generated query.
enum Bind {
    Text(String),
    Integer(i64),
}

impl InstanceDatabases {
    /// Returns the ID and password hash of the mail account with this address.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mail_account_credential(
        &self,
        instance_id: InstanceId,
        address: &EmailAddress,
    ) -> Result<Option<MailAccountCredential>, ReadMailError> {
        let mut connection = self.open(instance_id).await?;
        let row = sqlx::query_as::<_, (String, String)>(
            "SELECT id, password_hash FROM mail_accounts WHERE address = ?",
        )
        .bind(address.as_str())
        .fetch_optional(&mut connection)
        .await?;
        row.map(|(id, password_hash)| {
            Ok(MailAccountCredential {
                id: id.parse().map_err(decode_error)?,
                password_hash,
            })
        })
        .transpose()
    }

    /// Returns the mail account's mailboxes with their counts.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mailboxes(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Result<MailboxSnapshot, ReadMailError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let change_counter = change_counter(&mut transaction, mail_account_id).await?;
        let rows = sqlx::query_as::<
            _,
            (
                String,
                String,
                Option<String>,
                Option<String>,
                i64,
                bool,
                i64,
                i64,
                i64,
                i64,
            ),
        >(
            "SELECT b.id, b.name, b.parent_id, b.role, b.sort_order, b.is_subscribed,
                    count(mm.message_id),
                    count(CASE WHEN mm.message_id IS NOT NULL AND NOT EXISTS (
                        SELECT 1 FROM message_keywords mk
                        WHERE mk.message_id = mm.message_id AND mk.keyword = '$seen'
                    ) THEN 1 END),
                    count(DISTINCT m.thread_id),
                    count(DISTINCT CASE WHEN mm.message_id IS NOT NULL AND NOT EXISTS (
                        SELECT 1 FROM message_keywords mk
                        WHERE mk.message_id = mm.message_id AND mk.keyword = '$seen'
                    ) THEN m.thread_id END)
             FROM mailboxes b
             LEFT JOIN mailbox_messages mm ON mm.mailbox_id = b.id
             LEFT JOIN messages m ON m.id = mm.message_id
             WHERE b.mail_account_id = ?
             GROUP BY b.id ORDER BY b.sort_order, b.name",
        )
        .bind(mail_account_id.as_str())
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;
        let mailboxes = rows
            .into_iter()
            .map(
                |(
                    id,
                    name,
                    parent_id,
                    role,
                    sort_order,
                    is_subscribed,
                    total_emails,
                    unread_emails,
                    total_threads,
                    unread_threads,
                )| {
                    Ok(MailboxRow {
                        id,
                        name,
                        parent_id,
                        role,
                        sort_order,
                        is_subscribed,
                        total_emails: count(total_emails)?,
                        unread_emails: count(unread_emails)?,
                        total_threads: count(total_threads)?,
                        unread_threads: count(unread_threads)?,
                    })
                },
            )
            .collect::<Result<_, sqlx::Error>>()?;
        Ok(MailboxSnapshot {
            change_counter,
            mailboxes,
        })
    }

    /// Returns the messages with these IDs that the mail account has.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn emails(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        ids: &[MessageId],
    ) -> Result<EmailSnapshot, ReadMailError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let change_counter = change_counter(&mut transaction, mail_account_id).await?;
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        let list = placeholders(ids.len());
        let mut query = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT id, thread_id, message_object, size, received_at FROM messages
             WHERE mail_account_id = ? AND id IN ({list})"
        )))
        .bind(mail_account_id.as_str());
        for id in &ids {
            query = query.bind(id);
        }
        let rows = query.fetch_all(&mut *transaction).await?;
        let mut mailboxes = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT mm.message_id, mm.mailbox_id FROM mailbox_messages mm
             JOIN mailboxes b ON b.id = mm.mailbox_id
             WHERE b.mail_account_id = ? AND mm.message_id IN ({list})
             ORDER BY mm.mailbox_id"
        )))
        .bind(mail_account_id.as_str());
        for id in &ids {
            mailboxes = mailboxes.bind(id);
        }
        let mut mailbox_ids: HashMap<String, Vec<String>> = HashMap::new();
        for row in mailboxes.fetch_all(&mut *transaction).await? {
            mailbox_ids
                .entry(row.try_get(0)?)
                .or_default()
                .push(row.try_get(1)?);
        }
        let mut keywords_query = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT mk.message_id, mk.keyword FROM message_keywords mk
             JOIN messages m ON m.id = mk.message_id
             WHERE m.mail_account_id = ? AND mk.message_id IN ({list})
             ORDER BY mk.keyword"
        )))
        .bind(mail_account_id.as_str());
        for id in &ids {
            keywords_query = keywords_query.bind(id);
        }
        let mut keywords: HashMap<String, Vec<String>> = HashMap::new();
        for row in keywords_query.fetch_all(&mut *transaction).await? {
            keywords
                .entry(row.try_get(0)?)
                .or_default()
                .push(row.try_get(1)?);
        }
        transaction.commit().await?;
        let mut found: HashMap<String, EmailRow> = HashMap::new();
        for row in rows {
            let id: String = row.try_get(0)?;
            let email = email_row(
                &row,
                mailbox_ids.remove(&id).unwrap_or_default(),
                keywords.remove(&id).unwrap_or_default(),
            )?;
            found.insert(id, email);
        }
        let emails = ids.iter().filter_map(|id| found.remove(id)).collect();
        Ok(EmailSnapshot {
            change_counter,
            emails,
        })
    }

    /// Returns the threads with these IDs and their messages, oldest received first.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn threads(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        ids: &[ThreadId],
    ) -> Result<ThreadSnapshot, ReadMailError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let change_counter = change_counter(&mut transaction, mail_account_id).await?;
        let mut threads = Vec::new();
        for thread_id in ids {
            let messages = sqlx::query_scalar::<_, String>(
                "SELECT id FROM messages WHERE mail_account_id = ? AND thread_id = ?
                 ORDER BY received_at, rowid",
            )
            .bind(mail_account_id.as_str())
            .bind(thread_id.to_string())
            .fetch_all(&mut *transaction)
            .await?;
            if messages.is_empty() {
                continue;
            }
            let messages = messages
                .iter()
                .map(|id| uuid(id).map(MessageId::from))
                .collect::<Result<_, _>>()?;
            threads.push((*thread_id, messages));
        }
        transaction.commit().await?;
        Ok(ThreadSnapshot {
            change_counter,
            threads,
        })
    }

    /// Returns a data type's change log entries after the change counter value `since`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn changes(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        data_type: DataType,
        since: u64,
    ) -> Result<ChangeLog, ReadMailError> {
        let since = i64::try_from(since).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let change_counter = change_counter(&mut transaction, mail_account_id).await?;
        let rows = sqlx::query_as::<_, (i64, String, Option<i64>, bool, bool)>(
            "SELECT c.change, c.entity_id,
                    (SELECT min(f.change) FROM changes f
                     WHERE f.mail_account_id = c.mail_account_id AND f.data_type = c.data_type
                       AND f.entity_id = c.entity_id AND f.kind = 'created'),
                    c.kind = 'counts',
                    c.kind = 'destroyed'
             FROM changes c
             WHERE c.mail_account_id = ? AND c.data_type = ? AND c.change > ?
             ORDER BY c.change, c.entity_id",
        )
        .bind(mail_account_id.as_str())
        .bind(data_type.as_str())
        .bind(since)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;
        let entries = rows
            .into_iter()
            .map(|(change, entity_id, created_at, counts_only, destroyed)| {
                Ok(LoggedChangeRow {
                    change: count(change)?,
                    entity_id,
                    created_at: created_at.map(count).transpose()?,
                    counts_only,
                    destroyed,
                })
            })
            .collect::<Result<_, sqlx::Error>>()?;
        Ok(ChangeLog {
            change_counter,
            entries,
        })
    }

    /// Reads the current counter and the types changed after the given state.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn change_summary(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        since: Option<u64>,
    ) -> Result<(u64, Vec<String>), ReadMailError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let current = change_counter(&mut transaction, mail_account_id).await?;
        let types = if let Some(since) = since.filter(|since| *since < current) {
            let since =
                i64::try_from(since).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
            sqlx::query_scalar(
                "SELECT DISTINCT data_type FROM changes WHERE mail_account_id = ? AND change > ?",
            )
            .bind(mail_account_id.as_str())
            .bind(since)
            .fetch_all(&mut *transaction)
            .await?
        } else {
            Vec::new()
        };
        transaction.commit().await?;
        Ok((current, types))
    }

    /// Returns the mail account's messages that match the query, in its order.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn query_emails(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        email_query: &EmailQuery,
    ) -> Result<EmailQueryResult, ReadMailError> {
        let mut sql =
            String::from("SELECT m.id, m.thread_id FROM messages m WHERE m.mail_account_id = ?");
        let mut binds = vec![Bind::Text(mail_account_id.as_str().to_owned())];
        if let Some(filter) = &email_query.filter {
            sql.push_str(" AND ");
            push_filter(filter, &mut sql, &mut binds);
        }
        sql.push_str(" ORDER BY ");
        for sort in &email_query.sort {
            sql.push_str(match sort.property {
                EmailSortProperty::ReceivedAt => "m.received_at",
                EmailSortProperty::Size => "m.size",
                EmailSortProperty::Subject => "coalesce(m.subject, '') COLLATE NOCASE",
            });
            sql.push_str(if sort.is_ascending {
                " ASC, "
            } else {
                " DESC, "
            });
        }
        sql.push_str("m.rowid");
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin().await?;
        let change_counter = change_counter(&mut transaction, mail_account_id).await?;
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for bind in binds {
            query = match bind {
                Bind::Text(text) => query.bind(text),
                Bind::Integer(number) => query.bind(number),
            };
        }
        let rows = query.fetch_all(&mut *transaction).await?;
        transaction.commit().await?;
        let mut emails = Vec::with_capacity(rows.len());
        let mut seen_threads = std::collections::HashSet::new();
        for row in rows {
            let id = MessageId::from(uuid(&row.try_get::<String, _>(0)?)?);
            let thread_id = ThreadId::from(uuid(&row.try_get::<String, _>(1)?)?);
            if email_query.collapse_threads && !seen_threads.insert(thread_id) {
                continue;
            }
            emails.push((id, thread_id));
        }
        Ok(EmailQueryResult {
            change_counter,
            emails,
        })
    }

    /// Returns whether one of the mail account's messages is stored in this message object.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mail_account_has_message_object(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        key: &MessageObjectKey,
    ) -> Result<bool, ReadMailError> {
        let mut connection = self.open(instance_id).await?;
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE mail_account_id = ? AND message_object = ?)",
        )
        .bind(mail_account_id.as_str())
        .bind(key.as_str())
        .fetch_one(&mut connection)
        .await?;
        Ok(exists)
    }
}

async fn change_counter(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<u64, sqlx::Error> {
    let counter =
        sqlx::query_scalar::<_, i64>("SELECT change_counter FROM mail_accounts WHERE id = ?")
            .bind(mail_account_id.as_str())
            .fetch_optional(connection)
            .await?
            .unwrap_or_default();
    count(counter)
}

fn email_row(
    row: &SqliteRow,
    mailbox_ids: Vec<String>,
    keywords: Vec<String>,
) -> Result<EmailRow, sqlx::Error> {
    Ok(EmailRow {
        id: MessageId::from(uuid(&row.try_get::<String, _>(0)?)?),
        thread_id: ThreadId::from(uuid(&row.try_get::<String, _>(1)?)?),
        message_object: row.try_get::<String, _>(2)?.parse().map_err(decode_error)?,
        size: count(row.try_get(3)?)?,
        received_at: row.try_get(4)?,
        mailbox_ids,
        keywords,
    })
}

/// Appends the filter as an SQL condition on `m`, the messages table.
fn push_filter(filter: &EmailFilter, sql: &mut String, binds: &mut Vec<Bind>) {
    match filter {
        EmailFilter::And(filters) => push_operator(filters, " AND ", "1", sql, binds),
        EmailFilter::Or(filters) => push_operator(filters, " OR ", "0", sql, binds),
        EmailFilter::Not(filters) => {
            sql.push_str("NOT ");
            push_operator(filters, " OR ", "0", sql, binds);
        }
        EmailFilter::InMailbox(mailbox_id) => {
            sql.push_str("m.id IN (SELECT message_id FROM mailbox_messages WHERE mailbox_id = ?)");
            binds.push(Bind::Text(mailbox_id.clone()));
        }
        EmailFilter::InMailboxOtherThan(mailbox_ids) => {
            sql.push_str(
                "EXISTS (SELECT 1 FROM mailbox_messages x WHERE x.message_id = m.id
                 AND x.mailbox_id NOT IN (",
            );
            sql.push_str(&placeholders(mailbox_ids.len()));
            sql.push_str("))");
            binds.extend(mailbox_ids.iter().cloned().map(Bind::Text));
        }
        EmailFilter::Before(time) => push_comparison("m.received_at < ?", *time, sql, binds),
        EmailFilter::After(time) => push_comparison("m.received_at >= ?", *time, sql, binds),
        EmailFilter::MinSize(size) => push_comparison("m.size >= ?", integer(*size), sql, binds),
        EmailFilter::MaxSize(size) => push_comparison("m.size < ?", integer(*size), sql, binds),
        EmailFilter::HasKeyword(keyword) | EmailFilter::NotKeyword(keyword) => {
            if matches!(filter, EmailFilter::NotKeyword(_)) {
                sql.push_str("NOT ");
            }
            sql.push_str("EXISTS (SELECT 1 FROM message_keywords mk WHERE mk.message_id = m.id AND mk.keyword = ? COLLATE NOCASE)");
            binds.push(Bind::Text(keyword.clone()));
        }
        EmailFilter::Subject(text) => {
            sql.push_str("instr(lower(coalesce(m.subject, '')), lower(?)) > 0");
            binds.push(Bind::Text(text.clone()));
        }
    }
}

fn push_operator(
    filters: &[EmailFilter],
    separator: &str,
    empty: &str,
    sql: &mut String,
    binds: &mut Vec<Bind>,
) {
    sql.push('(');
    if filters.is_empty() {
        sql.push_str(empty);
    }
    for (index, filter) in filters.iter().enumerate() {
        if index > 0 {
            sql.push_str(separator);
        }
        push_filter(filter, sql, binds);
    }
    sql.push(')');
}

fn push_comparison(condition: &str, value: i64, sql: &mut String, binds: &mut Vec<Bind>) {
    sql.push_str(condition);
    binds.push(Bind::Integer(value));
}

/// A size beyond SQLite's integers matches like the largest integer.
fn integer(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(", ")
}

fn count(value: i64) -> Result<u64, sqlx::Error> {
    u64::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn uuid(text: &str) -> Result<Uuid, sqlx::Error> {
    Uuid::parse_str(text).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn decode_error(error: impl std::error::Error + Send + Sync + 'static) -> sqlx::Error {
    sqlx::Error::Decode(Box::new(error))
}
