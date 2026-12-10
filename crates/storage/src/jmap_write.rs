//! JMAP write operations: Mailbox/set, Email/set, Email/import and blob upload tracking.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use haku_core::{
    message::{MessageId, ThreadId},
    thread::base_subject,
};
use sqlx::{Connection, Row, SqliteConnection};

use crate::{
    DataType, InstanceDatabases, InstanceId, MailAccountId, MessageObjectKey,
    delivery::{
        MAX_DELIVERY_ATTEMPTS, counter_u64, find_thread_by_keys, increment_change_counter,
        increment_uid_next_by, insert_mailbox_message, insert_message_headers, insert_sent_date,
        insert_thread_key_list, next_uid_validity,
    },
};

/// How long an unreferenced JMAP upload stays valid before Worker can remove it, in seconds.
pub const UPLOAD_RETENTION_SECONDS: i64 = 24 * 60 * 60;

/// A JMAP write operation could not be completed.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct JmapWriteError(#[from] WriteErrorKind);

#[derive(Debug, thiserror::Error)]
enum WriteErrorKind {
    #[error("the client's ifInState does not match the current change counter")]
    StateMismatch,
    #[error("could not write mail state")]
    Storage(#[from] sqlx::Error),
}

impl From<sqlx::Error> for JmapWriteError {
    fn from(error: sqlx::Error) -> Self {
        Self(WriteErrorKind::Storage(error))
    }
}

impl JmapWriteError {
    /// Returns whether the write was rejected because `ifInState` no longer matched.
    #[must_use]
    pub fn is_state_mismatch(&self) -> bool {
        matches!(self.0, WriteErrorKind::StateMismatch)
    }
}

/// What kind of change log row to write in the current atomic batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChangeKind {
    Created,
    Updated,
    Counts,
    Destroyed,
}

impl ChangeKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Counts => "counts",
            Self::Destroyed => "destroyed",
        }
    }

    fn data_type_rank(data_type: DataType) -> u8 {
        match data_type {
            DataType::Email => 0,
            DataType::Thread => 1,
            DataType::Mailbox => 2,
            DataType::EmailSubmission => 3,
        }
    }
}

/// Deduplicates change entries within one batch, preferring stronger kinds over `Counts`.
#[derive(Default)]
struct ChangeCollector {
    entries: BTreeMap<(u8, String), (DataType, String, ChangeKind)>,
}

impl ChangeCollector {
    fn push(&mut self, data_type: DataType, entity_id: String, kind: ChangeKind) {
        let key = (ChangeKind::data_type_rank(data_type), entity_id.clone());
        match self.entries.get_mut(&key) {
            Some((_, _, existing)) => {
                if *existing == ChangeKind::Counts || kind == ChangeKind::Destroyed {
                    *existing = kind;
                }
            }
            None => {
                self.entries.insert(key, (data_type, entity_id, kind));
            }
        }
    }

    async fn flush(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        mail_account_id: &str,
        change: i64,
    ) -> Result<(), sqlx::Error> {
        for (data_type, entity_id, kind) in self.entries.values() {
            sqlx::query(
                "INSERT INTO changes (mail_account_id, change, data_type, entity_id, kind)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(mail_account_id)
            .bind(change)
            .bind(data_type.as_str())
            .bind(entity_id)
            .bind(kind.as_str())
            .execute(&mut **transaction)
            .await?;
        }
        Ok(())
    }
}

/// One Mailbox to create in `Mailbox/set`.
#[derive(Clone, Debug)]
pub struct CreateMailboxInput {
    /// Client creation ID.
    pub creation_id: String,
    /// Server-assigned UUID for this Mailbox.
    pub assigned_id: String,
    /// Display name.
    pub name: String,
    /// Parent Mailbox ID (may start with `#` to reference an earlier creation in the same call).
    pub parent_id: Option<String>,
    /// Optional special-use role.
    pub role: Option<String>,
    /// Sort order.
    pub sort_order: i64,
    /// Subscription flag.
    pub is_subscribed: bool,
}

/// One Mailbox to update in `Mailbox/set`.
#[derive(Clone, Debug)]
pub struct UpdateMailboxInput {
    /// Target Mailbox ID.
    pub id: String,
    /// New name, if changed.
    pub name: Option<String>,
    /// New parent ID (`Some(None)` clears it), if changed.
    pub parent_id: Option<Option<String>>,
    /// New role (`Some(None)` clears it), if changed.
    pub role: Option<Option<String>>,
    /// New sort order, if changed.
    pub sort_order: Option<i64>,
    /// New subscription state, if changed.
    pub is_subscribed: Option<bool>,
}

/// A `Mailbox/set` batch to execute atomically.
#[derive(Clone, Debug)]
pub struct MailboxSetRequest {
    /// Required change counter before writing, if given.
    pub if_in_state: Option<u64>,
    /// Mailboxes to create.
    pub creates: Vec<CreateMailboxInput>,
    /// Mailboxes to update.
    pub updates: Vec<UpdateMailboxInput>,
    /// Mailbox IDs to destroy.
    pub destroys: Vec<String>,
    /// Whether destroying a non-empty Mailbox removes it from its Emails.
    pub on_destroy_remove_emails: bool,
}

/// Per-item failure reasons for `Mailbox/set`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MailboxSetFailure {
    /// The Mailbox ID was not found.
    NotFound,
    /// The operation is forbidden on this Mailbox (e.g. renaming or deleting INBOX).
    Forbidden(String),
    /// The Mailbox is also being destroyed in this call.
    WillDestroy,
    /// `parentId` does not exist or forms a cycle.
    InvalidParent(String),
    /// Another Mailbox with the same parent already has this name.
    DuplicateName,
    /// Another Mailbox already holds this role.
    DuplicateRole,
    /// `INBOX` cannot change its role.
    CannotModifyInboxRole,
    /// The Mailbox still has child Mailboxes.
    MailboxHasChild,
    /// The Mailbox still holds Emails and `onDestroyRemoveEmails` was false.
    MailboxHasEmail,
}

/// Outcome of `Mailbox/set`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxSetResult {
    /// Change counter before the call.
    pub old_state: u64,
    /// Change counter after the call.
    pub new_state: u64,
    /// Created Mailboxes as `(creation_id, server_id)`.
    pub created: Vec<(String, String)>,
    /// Failed creations as `(creation_id, reason)`.
    pub not_created: Vec<(String, MailboxSetFailure)>,
    /// Updated Mailbox IDs.
    pub updated: Vec<String>,
    /// Failed updates as `(id, reason)`.
    pub not_updated: Vec<(String, MailboxSetFailure)>,
    /// Destroyed Mailbox IDs.
    pub destroyed: Vec<String>,
    /// Failed destructions as `(id, reason)`.
    pub not_destroyed: Vec<(String, MailboxSetFailure)>,
}

/// One Email patch in `Email/set`.
#[derive(Clone, Debug, Default)]
pub struct EmailPatchInput {
    /// Full replacement of keywords, if provided.
    pub replace_keywords: Option<Vec<String>>,
    /// Individual keywords to add.
    pub set_keywords: Vec<String>,
    /// Individual keywords to remove.
    pub clear_keywords: Vec<String>,
    /// Full replacement of Mailbox IDs, if provided.
    pub replace_mailboxes: Option<Vec<String>>,
    /// Individual Mailbox IDs to add.
    pub add_mailboxes: Vec<String>,
    /// Individual Mailbox IDs to remove.
    pub remove_mailboxes: Vec<String>,
}

/// One Email update item in `Email/set`.
#[derive(Clone, Debug)]
pub struct UpdateEmailInput {
    /// Target Email ID.
    pub id: String,
    /// Parsed patch to apply.
    pub patch: EmailPatchInput,
}

/// An `Email/set` batch to execute atomically.
#[derive(Clone, Debug)]
pub struct EmailSetRequest {
    /// Required change counter before writing, if given.
    pub if_in_state: Option<u64>,
    /// Drafts to create. Their Message Objects are already durable.
    pub creates: Vec<ImportEmailInput>,
    /// Email updates.
    pub updates: Vec<UpdateEmailInput>,
    /// Email IDs to destroy.
    pub destroys: Vec<String>,
}

/// Per-item failure reasons for `Email/set`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EmailSetFailure {
    /// The Email ID was not found.
    NotFound,
    /// The Email is also being destroyed in this call.
    WillDestroy,
    /// The update would leave the Email in zero Mailboxes.
    EmptyMailboxes,
    /// One of the target Mailbox IDs does not exist in this mail account.
    UnknownMailbox(String),
}

/// Outcome of `Email/set`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailSetResult {
    /// Change counter before the call.
    pub old_state: u64,
    /// Change counter after the call.
    pub new_state: u64,
    /// Created drafts, keyed by creation ID.
    pub created: Vec<(String, ImportedEmail)>,
    /// Failed draft creations.
    pub not_created: Vec<(String, EmailImportFailure)>,
    /// Updated Email IDs.
    pub updated: Vec<String>,
    /// Failed updates as `(id, reason)`.
    pub not_updated: Vec<(String, EmailSetFailure)>,
    /// Destroyed Email IDs.
    pub destroyed: Vec<String>,
    /// Failed destructions as `(id, reason)`.
    pub not_destroyed: Vec<(String, EmailSetFailure)>,
}

/// One message to import in `Email/import`.
#[derive(Clone, Debug)]
pub struct ImportEmailInput {
    /// Client creation ID.
    pub creation_id: String,
    /// Server-assigned Message ID.
    pub assigned_id: MessageId,
    /// Stored message object key.
    pub blob_id: MessageObjectKey,
    /// Target Mailbox IDs (at least one).
    pub mailbox_ids: Vec<String>,
    /// Initial keywords.
    pub keywords: Vec<String>,
    /// Message size in octets.
    pub size: u64,
    /// Received timestamp in seconds since Unix epoch.
    pub received_at: i64,
    /// Decoded `Subject` header.
    pub subject: Option<String>,
    /// `Message-ID` header without angle brackets.
    pub header_message_id: Option<String>,
    /// Message-IDs from `In-Reply-To` and `References`.
    pub references: Vec<String>,
    /// Decoded headers `(lowercase name, value)` indexed for search.
    pub headers: Vec<(String, String)>,
    /// Encoded IMAP envelope and body structure.
    pub imap_metadata: haku_core::message::ImapMetadata,
    /// Calendar date `YYYY-MM-DD` from the `Date` header, if valid.
    pub sent_date: Option<String>,
}

/// Per-item failure reasons for `Email/import`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EmailImportFailure {
    /// A referenced Mailbox ID does not exist in this mail account.
    UnknownMailbox(String),
}

/// One imported Email returned by `import_emails`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImportedEmail {
    /// Server-assigned Message ID.
    pub id: MessageId,
    /// Assigned Thread ID.
    pub thread_id: ThreadId,
}

/// Outcome of `Email/import`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailImportResult {
    /// Change counter before the call.
    pub old_state: u64,
    /// Change counter after the call.
    pub new_state: u64,
    /// Successfully imported Emails as `(creation_id, info)`.
    pub created: Vec<(String, ImportedEmail)>,
    /// Failed imports as `(creation_id, reason)`.
    pub not_created: Vec<(String, EmailImportFailure)>,
}

impl InstanceDatabases {
    /// Records a JMAP blob upload for a mail account with a 24-hour expiry.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or written.
    pub async fn record_upload(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        blob_id: &MessageObjectKey,
        size: u64,
        media_type: &str,
        uploaded_at: i64,
    ) -> Result<(), JmapWriteError> {
        let size = i64::try_from(size).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        let expires_at = uploaded_at.saturating_add(UPLOAD_RETENTION_SECONDS);
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO uploads (mail_account_id, blob_id, size, media_type, uploaded_at, expires_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (mail_account_id, blob_id) DO UPDATE SET
                 size = excluded.size,
                 media_type = excluded.media_type,
                 uploaded_at = excluded.uploaded_at,
                 expires_at = excluded.expires_at",
        )
        .bind(mail_account_id.as_str())
        .bind(blob_id.as_str())
        .bind(size)
        .bind(media_type)
        .bind(uploaded_at)
        .bind(expires_at)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Returns whether the mail account owns this blob via a stored message or an unexpired upload.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub async fn mail_account_has_blob(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        blob_id: &MessageObjectKey,
        now: i64,
    ) -> Result<bool, JmapWriteError> {
        let mut connection = self.open(instance_id).await?;
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (
                 SELECT 1 FROM messages WHERE mail_account_id = ? AND message_object = ?
             ) OR EXISTS (
                 SELECT 1 FROM uploads WHERE mail_account_id = ? AND blob_id = ? AND expires_at > ?
             )",
        )
        .bind(mail_account_id.as_str())
        .bind(blob_id.as_str())
        .bind(mail_account_id.as_str())
        .bind(blob_id.as_str())
        .bind(now)
        .fetch_one(&mut connection)
        .await?;
        Ok(exists)
    }

    /// Executes a `Mailbox/set` batch atomically against the instance database.
    ///
    /// # Errors
    ///
    /// Returns `StateMismatch` if `if_in_state` does not match the current counter,
    /// or a storage error if the write fails or keeps conflicting.
    pub async fn set_mailboxes(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        request: &MailboxSetRequest,
    ) -> Result<MailboxSetResult, JmapWriteError> {
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_DELIVERY_ATTEMPTS {
            let snapshot = read_mailbox_snapshot(&mut connection, mail_account_id).await?;
            check_state(request.if_in_state, snapshot.change_counter)?;
            let plan = plan_mailbox_set(&snapshot, request);
            if !plan.has_mutations() {
                let state = counter_u64(snapshot.change_counter)?;
                return Ok(plan.into_result(state, state));
            }
            if let Some(result) =
                commit_mailbox_set(&mut connection, mail_account_id, &snapshot, &plan).await?
            {
                return Ok(result);
            }
        }
        Err(sqlx::Error::Protocol("Mailbox/set kept conflicting with other writes".into()).into())
    }

    /// Executes an `Email/set` batch atomically against the instance database.
    ///
    /// # Errors
    ///
    /// Returns `StateMismatch` if `if_in_state` does not match the current counter,
    /// or a storage error if the write fails or keeps conflicting.
    pub async fn set_emails(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        request: &EmailSetRequest,
    ) -> Result<EmailSetResult, JmapWriteError> {
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_DELIVERY_ATTEMPTS {
            let snapshot =
                read_email_set_snapshot(&mut connection, mail_account_id, request).await?;
            check_state(request.if_in_state, snapshot.change_counter)?;
            let plan = plan_email_set(&snapshot, request);
            let creates = plan_email_import(
                &mut connection,
                mail_account_id,
                &snapshot.mailbox_uid_next,
                &request.creates,
            )
            .await?;
            if !plan.has_mutations() && creates.created.is_empty() {
                let state = counter_u64(snapshot.change_counter)?;
                return Ok(plan.into_result(state, state, Vec::new(), creates.not_created));
            }
            if let Some(result) =
                commit_email_set(&mut connection, mail_account_id, &snapshot, plan, creates).await?
            {
                return Ok(result);
            }
        }
        Err(sqlx::Error::Protocol("Email/set kept conflicting with other writes".into()).into())
    }

    /// Executes an `Email/import` batch atomically against the instance database.
    ///
    /// # Errors
    ///
    /// Returns `StateMismatch` if `if_in_state` does not match the current counter,
    /// or a storage error if the write fails or keeps conflicting.
    pub async fn import_emails(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
        if_in_state: Option<u64>,
        items: &[ImportEmailInput],
    ) -> Result<EmailImportResult, JmapWriteError> {
        let mut connection = self.open(instance_id).await?;
        for _ in 0..MAX_DELIVERY_ATTEMPTS {
            let snapshot = read_import_snapshot(&mut connection, mail_account_id).await?;
            check_state(if_in_state, snapshot.change_counter)?;
            let plan = plan_email_import(
                &mut connection,
                mail_account_id,
                &snapshot.mailbox_uid_next,
                items,
            )
            .await?;
            if plan.created.is_empty() {
                let state = counter_u64(snapshot.change_counter)?;
                return Ok(EmailImportResult {
                    old_state: state,
                    new_state: state,
                    created: Vec::new(),
                    not_created: plan.not_created,
                });
            }
            if let Some(result) =
                commit_email_import(&mut connection, mail_account_id, &snapshot, &plan).await?
            {
                return Ok(result);
            }
        }
        Err(sqlx::Error::Protocol("Email/import kept conflicting with other writes".into()).into())
    }
}

fn check_state(if_in_state: Option<u64>, current: i64) -> Result<(), JmapWriteError> {
    if let Some(expected) = if_in_state {
        let current = counter_u64(current)?;
        if expected != current {
            return Err(WriteErrorKind::StateMismatch.into());
        }
    }
    Ok(())
}

async fn read_account_counter(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>("SELECT change_counter FROM mail_accounts WHERE id = ?")
        .bind(mail_account_id.as_str())
        .fetch_one(&mut *connection)
        .await
}

// ============================================================================
// Mailbox/set snapshot, planner and commit
// ============================================================================

#[derive(Clone)]
struct MailboxState {
    id: String,
    name: String,
    parent_id: Option<String>,
    role: Option<String>,
    is_subscribed: bool,
    has_emails: bool,
}

struct MailboxSnapshot {
    change_counter: i64,
    last_uid_validity: i64,
    mailboxes: HashMap<String, MailboxState>,
}

struct MailboxSetPlan {
    creates: Vec<CreateMailboxInput>,
    updates: Vec<UpdateMailboxInput>,
    destroys: Vec<String>,
    on_destroy_remove_emails: bool,
    created: Vec<(String, String)>,
    not_created: Vec<(String, MailboxSetFailure)>,
    updated: Vec<String>,
    not_updated: Vec<(String, MailboxSetFailure)>,
    destroyed: Vec<String>,
    not_destroyed: Vec<(String, MailboxSetFailure)>,
}

impl MailboxSetPlan {
    fn has_mutations(&self) -> bool {
        !self.creates.is_empty() || !self.updates.is_empty() || !self.destroys.is_empty()
    }

    fn into_result(self, old_state: u64, new_state: u64) -> MailboxSetResult {
        MailboxSetResult {
            old_state,
            new_state,
            created: self.created,
            not_created: self.not_created,
            updated: self.updated,
            not_updated: self.not_updated,
            destroyed: self.destroyed,
            not_destroyed: self.not_destroyed,
        }
    }
}

async fn read_mailbox_snapshot(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<MailboxSnapshot, sqlx::Error> {
    let (change_counter, last_uid_validity) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT change_counter, last_uid_validity FROM mail_accounts WHERE id = ?",
    )
    .bind(mail_account_id.as_str())
    .fetch_one(&mut *connection)
    .await?;
    let rows = sqlx::query_as::<_, (String, String, Option<String>, Option<String>, bool, bool)>(
        "SELECT b.id, b.name, b.parent_id, b.role, b.is_subscribed != 0,
                EXISTS (SELECT 1 FROM mailbox_messages mm WHERE mm.mailbox_id = b.id)
         FROM mailboxes b WHERE b.mail_account_id = ?",
    )
    .bind(mail_account_id.as_str())
    .fetch_all(&mut *connection)
    .await?;
    let mut mailboxes = HashMap::with_capacity(rows.len());
    for (id, name, parent_id, role, is_subscribed, has_emails) in rows {
        mailboxes.insert(
            id.clone(),
            MailboxState {
                id,
                name,
                parent_id,
                role,
                is_subscribed,
                has_emails,
            },
        );
    }
    Ok(MailboxSnapshot {
        change_counter,
        last_uid_validity,
        mailboxes,
    })
}

fn plan_mailbox_set(snapshot: &MailboxSnapshot, request: &MailboxSetRequest) -> MailboxSetPlan {
    let mut state_map = snapshot.mailboxes.clone();
    let mut created_ids: HashMap<String, String> = HashMap::new();
    let mut plan = MailboxSetPlan {
        creates: Vec::new(),
        updates: Vec::new(),
        destroys: Vec::new(),
        on_destroy_remove_emails: request.on_destroy_remove_emails,
        created: Vec::new(),
        not_created: Vec::new(),
        updated: Vec::new(),
        not_updated: Vec::new(),
        destroyed: Vec::new(),
        not_destroyed: Vec::new(),
    };

    plan_mailbox_creates(
        &mut state_map,
        &mut created_ids,
        &request.creates,
        &mut plan,
    );
    let destroy_set: HashSet<&str> = request.destroys.iter().map(String::as_str).collect();
    plan_mailbox_updates(
        &mut state_map,
        &created_ids,
        &destroy_set,
        &request.updates,
        &mut plan,
    );
    plan_mailbox_destroys(
        &mut state_map,
        &request.destroys,
        request.on_destroy_remove_emails,
        &mut plan,
    );
    plan
}

fn plan_mailbox_creates(
    state_map: &mut HashMap<String, MailboxState>,
    created_ids: &mut HashMap<String, String>,
    creates: &[CreateMailboxInput],
    plan: &mut MailboxSetPlan,
) {
    let creation_set: HashSet<&str> = creates.iter().map(|c| c.creation_id.as_str()).collect();
    let mut failed_creations: HashSet<String> = HashSet::new();
    let mut pending: Vec<CreateMailboxInput> = creates.to_vec();

    loop {
        let mut next_pending = Vec::new();
        let mut progressed = false;
        for mut item in pending {
            let parent = resolve_create_parent(
                item.parent_id.as_deref(),
                &creation_set,
                created_ids,
                &failed_creations,
                state_map,
            );
            match parent {
                CreateParent::Wait => {
                    next_pending.push(item);
                    continue;
                }
                CreateParent::Error(failure) => {
                    failed_creations.insert(item.creation_id.clone());
                    plan.not_created.push((item.creation_id, failure));
                    progressed = true;
                    continue;
                }
                CreateParent::Ready(resolved_parent) => {
                    item.parent_id = resolved_parent;
                }
            }
            if let Some(failure) = validate_new_mailbox(
                state_map,
                None,
                &item.name,
                item.parent_id.as_deref(),
                item.role.as_deref(),
            ) {
                failed_creations.insert(item.creation_id.clone());
                plan.not_created.push((item.creation_id, failure));
            } else {
                state_map.insert(
                    item.assigned_id.clone(),
                    MailboxState {
                        id: item.assigned_id.clone(),
                        name: item.name.clone(),
                        parent_id: item.parent_id.clone(),
                        role: item.role.clone(),
                        is_subscribed: item.is_subscribed,
                        has_emails: false,
                    },
                );
                created_ids.insert(item.creation_id.clone(), item.assigned_id.clone());
                plan.created
                    .push((item.creation_id.clone(), item.assigned_id.clone()));
                plan.creates.push(item);
            }
            progressed = true;
        }
        pending = next_pending;
        if !progressed || pending.is_empty() {
            break;
        }
    }

    for item in pending {
        plan.not_created.push((
            item.creation_id,
            MailboxSetFailure::InvalidParent("parentId forms a creation cycle".into()),
        ));
    }
}

enum CreateParent {
    Ready(Option<String>),
    Wait,
    Error(MailboxSetFailure),
}

fn resolve_create_parent(
    parent_id: Option<&str>,
    creation_set: &HashSet<&str>,
    created_ids: &HashMap<String, String>,
    failed_creations: &HashSet<String>,
    state_map: &HashMap<String, MailboxState>,
) -> CreateParent {
    let Some(parent) = parent_id else {
        return CreateParent::Ready(None);
    };
    if let Some(target_creation) = parent.strip_prefix('#') {
        if let Some(server_id) = created_ids.get(target_creation) {
            return CreateParent::Ready(Some(server_id.clone()));
        }
        if failed_creations.contains(target_creation) {
            return CreateParent::Error(MailboxSetFailure::InvalidParent(
                "parent Mailbox failed to create".into(),
            ));
        }
        if creation_set.contains(target_creation) {
            return CreateParent::Wait;
        }
        return CreateParent::Error(MailboxSetFailure::InvalidParent(
            "parentId not found".into(),
        ));
    }
    if state_map.contains_key(parent) {
        CreateParent::Ready(Some(parent.to_owned()))
    } else {
        CreateParent::Error(MailboxSetFailure::InvalidParent(
            "parentId not found".into(),
        ))
    }
}

fn plan_mailbox_updates(
    state_map: &mut HashMap<String, MailboxState>,
    created_ids: &HashMap<String, String>,
    destroy_set: &HashSet<&str>,
    updates: &[UpdateMailboxInput],
    plan: &mut MailboxSetPlan,
) {
    for raw in updates {
        if destroy_set.contains(raw.id.as_str()) {
            plan.not_updated
                .push((raw.id.clone(), MailboxSetFailure::WillDestroy));
            continue;
        }
        let Some(current) = state_map.get(&raw.id).cloned() else {
            plan.not_updated
                .push((raw.id.clone(), MailboxSetFailure::NotFound));
            continue;
        };
        let mut update = raw.clone();
        if let Some(Some(parent)) = &update.parent_id
            && let Some(creation) = parent.strip_prefix('#')
        {
            if let Some(server_id) = created_ids.get(creation) {
                update.parent_id = Some(Some(server_id.clone()));
            } else {
                plan.not_updated.push((
                    update.id,
                    MailboxSetFailure::InvalidParent("parentId not found".into()),
                ));
                continue;
            }
        }
        if let Some(failure) = validate_mailbox_update(state_map, &current, &update) {
            plan.not_updated.push((update.id, failure));
            continue;
        }
        let next = MailboxState {
            id: current.id.clone(),
            name: update.name.clone().unwrap_or(current.name),
            parent_id: update.parent_id.clone().unwrap_or(current.parent_id),
            role: update.role.clone().unwrap_or(current.role),
            is_subscribed: update.is_subscribed.unwrap_or(current.is_subscribed),
            has_emails: current.has_emails,
        };
        state_map.insert(next.id.clone(), next);
        plan.updated.push(update.id.clone());
        plan.updates.push(update);
    }
}

fn validate_mailbox_update(
    state_map: &HashMap<String, MailboxState>,
    current: &MailboxState,
    update: &UpdateMailboxInput,
) -> Option<MailboxSetFailure> {
    let is_inbox = current.role.as_deref() == Some("inbox");
    if is_inbox {
        if update.name.as_deref().is_some_and(|n| n != current.name)
            || update
                .parent_id
                .as_ref()
                .is_some_and(|p| *p != current.parent_id)
        {
            return Some(MailboxSetFailure::Forbidden(
                "INBOX cannot be renamed or moved".into(),
            ));
        }
        if update.role.as_ref().is_some_and(|r| *r != current.role) {
            return Some(MailboxSetFailure::CannotModifyInboxRole);
        }
    }
    let next_parent = update.parent_id.as_ref().unwrap_or(&current.parent_id);
    if let Some(parent) = next_parent {
        if !state_map.contains_key(parent) {
            return Some(MailboxSetFailure::InvalidParent(
                "parentId not found".into(),
            ));
        }
        if creates_parent_cycle(state_map, &current.id, parent) {
            return Some(MailboxSetFailure::InvalidParent(
                "parentId creates a cycle".into(),
            ));
        }
    }
    let next_name = update.name.as_deref().unwrap_or(&current.name);
    let next_role = update
        .role
        .as_ref()
        .map_or(current.role.as_deref(), Option::as_deref);
    validate_new_mailbox(
        state_map,
        Some(&current.id),
        next_name,
        next_parent.as_deref(),
        next_role,
    )
}

fn creates_parent_cycle<'a>(
    state_map: &'a HashMap<String, MailboxState>,
    mailbox_id: &str,
    mut cursor: &'a str,
) -> bool {
    let mut visited = HashSet::new();
    loop {
        if cursor == mailbox_id {
            return true;
        }
        if !visited.insert(cursor) {
            return true;
        }
        let Some(Some(parent)) = state_map.get(cursor).map(|m| m.parent_id.as_deref()) else {
            return false;
        };
        cursor = parent;
    }
}

fn validate_new_mailbox(
    state_map: &HashMap<String, MailboxState>,
    self_id: Option<&str>,
    name: &str,
    parent_id: Option<&str>,
    role: Option<&str>,
) -> Option<MailboxSetFailure> {
    for other in state_map.values() {
        if self_id == Some(other.id.as_str()) {
            continue;
        }
        if let Some(role) = role
            && other.role.as_deref() == Some(role)
        {
            return Some(MailboxSetFailure::DuplicateRole);
        }
        if other.parent_id.as_deref() == parent_id && other.name == name {
            return Some(MailboxSetFailure::DuplicateName);
        }
    }
    None
}

fn plan_mailbox_destroys(
    state_map: &mut HashMap<String, MailboxState>,
    destroys: &[String],
    on_destroy_remove_emails: bool,
    plan: &mut MailboxSetPlan,
) {
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    for id in destroys {
        if !seen.insert(id.clone()) {
            plan.not_destroyed
                .push((id.clone(), MailboxSetFailure::NotFound));
            continue;
        }
        let Some(current) = state_map.get(id) else {
            plan.not_destroyed
                .push((id.clone(), MailboxSetFailure::NotFound));
            continue;
        };
        if current.role.as_deref() == Some("inbox") {
            plan.not_destroyed.push((
                id.clone(),
                MailboxSetFailure::Forbidden("INBOX cannot be destroyed".into()),
            ));
            continue;
        }
        if current.has_emails && !on_destroy_remove_emails {
            plan.not_destroyed
                .push((id.clone(), MailboxSetFailure::MailboxHasEmail));
            continue;
        }
        pending.push(id.clone());
    }

    loop {
        let mut next_pending = Vec::new();
        let mut progressed = false;
        for id in pending {
            let has_child = state_map
                .values()
                .any(|mailbox| mailbox.parent_id.as_deref() == Some(id.as_str()));
            if has_child {
                next_pending.push(id);
            } else {
                state_map.remove(&id);
                plan.destroyed.push(id.clone());
                plan.destroys.push(id);
                progressed = true;
            }
        }
        pending = next_pending;
        if !progressed || pending.is_empty() {
            break;
        }
    }

    for id in pending {
        plan.not_destroyed
            .push((id, MailboxSetFailure::MailboxHasChild));
    }
}

async fn commit_mailbox_set(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    snapshot: &MailboxSnapshot,
    plan: &MailboxSetPlan,
) -> Result<Option<MailboxSetResult>, sqlx::Error> {
    let change = snapshot.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let guard = increment_change_counter(
        &mut transaction,
        mail_account_id.as_str(),
        snapshot.change_counter,
    )
    .await?;
    if guard.rows_affected() != 1 {
        transaction.rollback().await?;
        return Ok(None);
    }

    let mut changes = ChangeCollector::default();
    let mut last_uid_validity = snapshot.last_uid_validity;
    let mut mailboxes = snapshot.mailboxes.clone();
    if !apply_mailbox_creates(
        &mut transaction,
        mail_account_id.as_str(),
        &plan.creates,
        &mut last_uid_validity,
        &mut mailboxes,
        &mut changes,
    )
    .await?
    {
        transaction.rollback().await?;
        return Ok(None);
    }
    apply_mailbox_updates(
        &mut transaction,
        mail_account_id.as_str(),
        &plan.updates,
        &mut mailboxes,
        &mut changes,
    )
    .await?;
    apply_mailbox_destroys(
        &mut transaction,
        mail_account_id.as_str(),
        &plan.destroys,
        plan.on_destroy_remove_emails,
        &mailboxes,
        &mut changes,
    )
    .await?;
    changes
        .flush(&mut transaction, mail_account_id.as_str(), change)
        .await?;
    transaction.commit().await?;

    let old_state = counter_u64(snapshot.change_counter)?;
    let new_state = counter_u64(change)?;
    Ok(Some(MailboxSetResult {
        old_state,
        new_state,
        created: plan.created.clone(),
        not_created: plan.not_created.clone(),
        updated: plan.updated.clone(),
        not_updated: plan.not_updated.clone(),
        destroyed: plan.destroyed.clone(),
        not_destroyed: plan.not_destroyed.clone(),
    }))
}

async fn apply_mailbox_creates(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    creates: &[CreateMailboxInput],
    last_uid_validity: &mut i64,
    mailboxes: &mut HashMap<String, MailboxState>,
    changes: &mut ChangeCollector,
) -> Result<bool, sqlx::Error> {
    for create in creates {
        let Some(uid_validity) =
            next_uid_validity(transaction, mail_account_id, last_uid_validity).await?
        else {
            return Ok(false);
        };
        sqlx::query(
            "INSERT INTO mailboxes
                 (id, mail_account_id, name, parent_id, role, sort_order, is_subscribed, uid_validity)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&create.assigned_id)
        .bind(mail_account_id)
        .bind(&create.name)
        .bind(create.parent_id.as_deref())
        .bind(create.role.as_deref())
        .bind(create.sort_order)
        .bind(i64::from(create.is_subscribed))
        .bind(uid_validity)
        .execute(&mut **transaction)
        .await?;
        if create.parent_id.is_none() {
            sync_subscription_row(
                transaction,
                mail_account_id,
                &create.name,
                create.is_subscribed,
            )
            .await?;
        }
        mailboxes.insert(
            create.assigned_id.clone(),
            MailboxState {
                id: create.assigned_id.clone(),
                name: create.name.clone(),
                parent_id: create.parent_id.clone(),
                role: create.role.clone(),
                is_subscribed: create.is_subscribed,
                has_emails: false,
            },
        );
        changes.push(
            DataType::Mailbox,
            create.assigned_id.clone(),
            ChangeKind::Created,
        );
    }
    Ok(true)
}

async fn apply_mailbox_updates(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    updates: &[UpdateMailboxInput],
    mailboxes: &mut HashMap<String, MailboxState>,
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    for update in updates {
        apply_one_mailbox_update(transaction, mail_account_id, update, mailboxes, changes).await?;
    }
    Ok(())
}

async fn apply_one_mailbox_update(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    update: &UpdateMailboxInput,
    mailboxes: &mut HashMap<String, MailboxState>,
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    if let Some(name) = &update.name {
        sqlx::query("UPDATE mailboxes SET name = ? WHERE id = ? AND mail_account_id = ?")
            .bind(name)
            .bind(&update.id)
            .bind(mail_account_id)
            .execute(&mut **transaction)
            .await?;
    }
    if let Some(parent_id) = &update.parent_id {
        sqlx::query("UPDATE mailboxes SET parent_id = ? WHERE id = ? AND mail_account_id = ?")
            .bind(parent_id.as_deref())
            .bind(&update.id)
            .bind(mail_account_id)
            .execute(&mut **transaction)
            .await?;
    }
    if let Some(role) = &update.role {
        sqlx::query("UPDATE mailboxes SET role = ? WHERE id = ? AND mail_account_id = ?")
            .bind(role.as_deref())
            .bind(&update.id)
            .bind(mail_account_id)
            .execute(&mut **transaction)
            .await?;
    }
    if let Some(sort_order) = update.sort_order {
        sqlx::query("UPDATE mailboxes SET sort_order = ? WHERE id = ? AND mail_account_id = ?")
            .bind(sort_order)
            .bind(&update.id)
            .bind(mail_account_id)
            .execute(&mut **transaction)
            .await?;
    }
    if let Some(is_subscribed) = update.is_subscribed {
        sqlx::query("UPDATE mailboxes SET is_subscribed = ? WHERE id = ? AND mail_account_id = ?")
            .bind(i64::from(is_subscribed))
            .bind(&update.id)
            .bind(mail_account_id)
            .execute(&mut **transaction)
            .await?;
    }
    sync_updated_mailbox_subscription(transaction, mail_account_id, update, mailboxes).await?;
    changes.push(DataType::Mailbox, update.id.clone(), ChangeKind::Updated);
    Ok(())
}

async fn sync_updated_mailbox_subscription(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    update: &UpdateMailboxInput,
    mailboxes: &mut HashMap<String, MailboxState>,
) -> Result<(), sqlx::Error> {
    let Some(prev) = mailboxes.get(&update.id).cloned() else {
        return Ok(());
    };
    let next_name = update.name.clone().unwrap_or_else(|| prev.name.clone());
    let next_parent = update
        .parent_id
        .clone()
        .unwrap_or_else(|| prev.parent_id.clone());
    let next_subscribed = update.is_subscribed.unwrap_or(prev.is_subscribed);
    if prev.parent_id.is_none()
        && prev.is_subscribed
        && (next_parent.is_some() || !next_subscribed || next_name != prev.name)
    {
        sync_subscription_row(transaction, mail_account_id, &prev.name, false).await?;
    }
    if next_parent.is_none() && next_subscribed {
        sync_subscription_row(transaction, mail_account_id, &next_name, true).await?;
    }
    mailboxes.insert(
        update.id.clone(),
        MailboxState {
            id: prev.id,
            name: next_name,
            parent_id: next_parent,
            role: update.role.clone().unwrap_or(prev.role),
            is_subscribed: next_subscribed,
            has_emails: prev.has_emails,
        },
    );
    Ok(())
}

async fn apply_mailbox_destroys(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    destroys: &[String],
    on_destroy_remove_emails: bool,
    mailboxes: &HashMap<String, MailboxState>,
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    if destroys.is_empty() {
        return Ok(());
    }
    let mut affected_emails: Vec<(String, String)> = Vec::new();
    if on_destroy_remove_emails {
        for mailbox_id in destroys {
            let rows = sqlx::query_as::<_, (String, String)>(
                "SELECT mm.message_id, m.thread_id
                 FROM mailbox_messages mm
                 JOIN messages m ON m.id = mm.message_id
                 WHERE mm.mailbox_id = ? AND m.mail_account_id = ?",
            )
            .bind(mailbox_id)
            .bind(mail_account_id)
            .fetch_all(&mut **transaction)
            .await?;
            affected_emails.extend(rows);
            sqlx::query("DELETE FROM mailbox_messages WHERE mailbox_id = ?")
                .bind(mailbox_id)
                .execute(&mut **transaction)
                .await?;
        }
    }
    for mailbox_id in destroys {
        sqlx::query("DELETE FROM mailboxes WHERE id = ? AND mail_account_id = ?")
            .bind(mailbox_id)
            .bind(mail_account_id)
            .execute(&mut **transaction)
            .await?;
        if let Some(state) = mailboxes.get(mailbox_id)
            && state.parent_id.is_none()
        {
            sync_subscription_row(transaction, mail_account_id, &state.name, false).await?;
        }
        changes.push(DataType::Mailbox, mailbox_id.clone(), ChangeKind::Destroyed);
    }

    let mut seen_emails = HashSet::new();
    let mut affected_threads = BTreeSet::new();
    for (message_id, thread_id) in affected_emails {
        if !seen_emails.insert(message_id.clone()) {
            continue;
        }
        let still_in_mailbox = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM mailbox_messages WHERE message_id = ?)",
        )
        .bind(&message_id)
        .fetch_one(&mut **transaction)
        .await?;
        if still_in_mailbox {
            changes.push(DataType::Email, message_id, ChangeKind::Updated);
        } else {
            delete_message_rows(transaction, mail_account_id, &message_id).await?;
            changes.push(DataType::Email, message_id, ChangeKind::Destroyed);
            affected_threads.insert(thread_id);
        }
    }
    record_thread_changes_after_destroy(transaction, mail_account_id, &affected_threads, changes)
        .await
}

// ============================================================================
// Email/set snapshot, planner and commit
// ============================================================================

struct EmailState {
    thread_id: String,
    mailboxes: BTreeSet<String>,
    keywords: Vec<String>,
}

struct EmailSetSnapshot {
    change_counter: i64,
    mailbox_uid_next: HashMap<String, i64>,
    emails: HashMap<String, EmailState>,
}

struct PlannedEmailUpdate {
    id: String,
    added_mailboxes: Vec<String>,
    removed_mailboxes: Vec<String>,
    added_keywords: Vec<String>,
    removed_keywords: Vec<String>,
}

struct EmailSetPlan {
    updates: Vec<PlannedEmailUpdate>,
    destroys: Vec<String>,
    updated: Vec<String>,
    not_updated: Vec<(String, EmailSetFailure)>,
    destroyed: Vec<String>,
    not_destroyed: Vec<(String, EmailSetFailure)>,
    mailbox_counts: BTreeSet<String>,
    uid_bumps: HashMap<String, usize>,
}

impl EmailSetPlan {
    fn has_mutations(&self) -> bool {
        !self.destroys.is_empty()
            || self.updates.iter().any(|update| {
                !update.added_mailboxes.is_empty()
                    || !update.removed_mailboxes.is_empty()
                    || !update.added_keywords.is_empty()
                    || !update.removed_keywords.is_empty()
            })
    }

    fn into_result(
        self,
        old_state: u64,
        new_state: u64,
        created: Vec<(String, ImportedEmail)>,
        not_created: Vec<(String, EmailImportFailure)>,
    ) -> EmailSetResult {
        EmailSetResult {
            old_state,
            new_state,
            created,
            not_created,
            updated: self.updated,
            not_updated: self.not_updated,
            destroyed: self.destroyed,
            not_destroyed: self.not_destroyed,
        }
    }
}

async fn read_email_set_snapshot(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    request: &EmailSetRequest,
) -> Result<EmailSetSnapshot, sqlx::Error> {
    let change_counter = read_account_counter(connection, mail_account_id).await?;
    let mailbox_uid_next = read_mailbox_uid_next(connection, mail_account_id).await?;

    let mut target_ids: BTreeSet<&str> = BTreeSet::new();
    for update in &request.updates {
        target_ids.insert(&update.id);
    }
    for id in &request.destroys {
        target_ids.insert(id);
    }

    let mut emails = HashMap::new();
    if !target_ids.is_empty() {
        let ids: Vec<&str> = target_ids.into_iter().collect();
        let list = placeholders(ids.len());
        emails = read_email_threads(connection, mail_account_id, &ids, &list).await?;
        read_email_mailboxes(connection, mail_account_id, &ids, &list, &mut emails).await?;
        read_email_keywords(connection, mail_account_id, &ids, &list, &mut emails).await?;
    }

    Ok(EmailSetSnapshot {
        change_counter,
        mailbox_uid_next,
        emails,
    })
}

async fn read_email_threads(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    ids: &[&str],
    list: &str,
) -> Result<HashMap<String, EmailState>, sqlx::Error> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT id, thread_id FROM messages WHERE mail_account_id = ? AND id IN ({list})"
    )))
    .bind(mail_account_id.as_str());
    for id in ids {
        query = query.bind(*id);
    }
    let mut emails = HashMap::new();
    for row in query.fetch_all(&mut *connection).await? {
        let id: String = row.try_get(0)?;
        let thread_id: String = row.try_get(1)?;
        emails.insert(
            id,
            EmailState {
                thread_id,
                mailboxes: BTreeSet::new(),
                keywords: Vec::new(),
            },
        );
    }
    Ok(emails)
}

async fn read_email_mailboxes(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    ids: &[&str],
    list: &str,
    emails: &mut HashMap<String, EmailState>,
) -> Result<(), sqlx::Error> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT mm.message_id, mm.mailbox_id FROM mailbox_messages mm
         JOIN mailboxes b ON b.id = mm.mailbox_id
         WHERE b.mail_account_id = ? AND mm.message_id IN ({list})"
    )))
    .bind(mail_account_id.as_str());
    for id in ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(&mut *connection).await? {
        let msg_id: String = row.try_get(0)?;
        let mb_id: String = row.try_get(1)?;
        if let Some(email) = emails.get_mut(&msg_id) {
            email.mailboxes.insert(mb_id);
        }
    }
    Ok(())
}

async fn read_email_keywords(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    ids: &[&str],
    list: &str,
    emails: &mut HashMap<String, EmailState>,
) -> Result<(), sqlx::Error> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT mk.message_id, mk.keyword FROM message_keywords mk
         JOIN messages m ON m.id = mk.message_id
         WHERE m.mail_account_id = ? AND mk.message_id IN ({list})"
    )))
    .bind(mail_account_id.as_str());
    for id in ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(&mut *connection).await? {
        let msg_id: String = row.try_get(0)?;
        let kw: String = row.try_get(1)?;
        if let Some(email) = emails.get_mut(&msg_id) {
            email.keywords.push(kw);
        }
    }
    Ok(())
}

fn plan_email_set(snapshot: &EmailSetSnapshot, request: &EmailSetRequest) -> EmailSetPlan {
    let destroy_set: HashSet<&str> = request.destroys.iter().map(String::as_str).collect();
    let mut plan = EmailSetPlan {
        updates: Vec::new(),
        destroys: Vec::new(),
        updated: Vec::new(),
        not_updated: Vec::new(),
        destroyed: Vec::new(),
        not_destroyed: Vec::new(),
        mailbox_counts: BTreeSet::new(),
        uid_bumps: HashMap::new(),
    };

    for update in &request.updates {
        if destroy_set.contains(update.id.as_str()) {
            plan.not_updated
                .push((update.id.clone(), EmailSetFailure::WillDestroy));
            continue;
        }
        let Some(current) = snapshot.emails.get(&update.id) else {
            plan.not_updated
                .push((update.id.clone(), EmailSetFailure::NotFound));
            continue;
        };
        match plan_one_email_update(current, &update.patch, &snapshot.mailbox_uid_next) {
            Ok(planned) => {
                for mb in &planned.added_mailboxes {
                    *plan.uid_bumps.entry(mb.clone()).or_insert(0) += 1;
                    plan.mailbox_counts.insert(mb.clone());
                }
                for mb in &planned.removed_mailboxes {
                    plan.mailbox_counts.insert(mb.clone());
                }
                let seen_changed = keyword_toggled(&planned, "$seen");
                if seen_changed {
                    for mb in &current.mailboxes {
                        if !planned.removed_mailboxes.contains(mb) {
                            plan.mailbox_counts.insert(mb.clone());
                        }
                    }
                }
                plan.updated.push(update.id.clone());
                plan.updates.push(PlannedEmailUpdate {
                    id: update.id.clone(),
                    ..planned
                });
            }
            Err(failure) => plan.not_updated.push((update.id.clone(), failure)),
        }
    }

    let mut seen_destroys = HashSet::new();
    for id in &request.destroys {
        if !seen_destroys.insert(id.clone()) {
            plan.not_destroyed
                .push((id.clone(), EmailSetFailure::NotFound));
            continue;
        }
        let Some(current) = snapshot.emails.get(id) else {
            plan.not_destroyed
                .push((id.clone(), EmailSetFailure::NotFound));
            continue;
        };
        for mb in &current.mailboxes {
            plan.mailbox_counts.insert(mb.clone());
        }
        plan.destroyed.push(id.clone());
        plan.destroys.push(id.clone());
    }

    plan
}

fn plan_one_email_update(
    current: &EmailState,
    patch: &EmailPatchInput,
    mailboxes: &HashMap<String, i64>,
) -> Result<PlannedEmailUpdate, EmailSetFailure> {
    let next_mailboxes = compute_next_mailboxes(&current.mailboxes, patch, mailboxes)?;
    let added_mailboxes: Vec<String> = next_mailboxes
        .iter()
        .filter(|mb| !current.mailboxes.contains(*mb))
        .cloned()
        .collect();
    let removed_mailboxes: Vec<String> = current
        .mailboxes
        .iter()
        .filter(|mb| !next_mailboxes.contains(*mb))
        .cloned()
        .collect();

    let next_keywords = compute_next_keywords(&current.keywords, patch);
    let added_keywords: Vec<String> = next_keywords
        .iter()
        .filter(|kw| {
            !current
                .keywords
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(kw))
        })
        .cloned()
        .collect();
    let removed_keywords: Vec<String> = current
        .keywords
        .iter()
        .filter(|kw| {
            !next_keywords
                .iter()
                .any(|target| target.eq_ignore_ascii_case(kw))
        })
        .cloned()
        .collect();

    Ok(PlannedEmailUpdate {
        id: String::new(),
        added_mailboxes,
        removed_mailboxes,
        added_keywords,
        removed_keywords,
    })
}

fn compute_next_mailboxes(
    current: &BTreeSet<String>,
    patch: &EmailPatchInput,
    known_mailboxes: &HashMap<String, i64>,
) -> Result<BTreeSet<String>, EmailSetFailure> {
    let mut next = match &patch.replace_mailboxes {
        Some(list) => list.iter().cloned().collect(),
        None => current.clone(),
    };
    for mb in &patch.remove_mailboxes {
        next.remove(mb);
    }
    for mb in &patch.add_mailboxes {
        next.insert(mb.clone());
    }
    if next.is_empty() {
        return Err(EmailSetFailure::EmptyMailboxes);
    }
    for mb in &next {
        if !known_mailboxes.contains_key(mb) {
            return Err(EmailSetFailure::UnknownMailbox(mb.clone()));
        }
    }
    Ok(next)
}

fn compute_next_keywords(current: &[String], patch: &EmailPatchInput) -> Vec<String> {
    let mut next: Vec<String> = match &patch.replace_keywords {
        Some(list) => list.clone(),
        None => current.to_vec(),
    };
    next.retain(|kw| {
        !patch
            .clear_keywords
            .iter()
            .any(|clear| clear.eq_ignore_ascii_case(kw))
    });
    for kw in &patch.set_keywords {
        if !next
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(kw))
        {
            next.push(kw.clone());
        }
    }
    next
}

fn keyword_toggled(update: &PlannedEmailUpdate, target: &str) -> bool {
    update
        .added_keywords
        .iter()
        .chain(&update.removed_keywords)
        .any(|kw| kw.eq_ignore_ascii_case(target))
}

async fn commit_email_set(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    snapshot: &EmailSetSnapshot,
    plan: EmailSetPlan,
    drafts: EmailImportPlan<'_>,
) -> Result<Option<EmailSetResult>, sqlx::Error> {
    let change = snapshot.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let guard = increment_change_counter(
        &mut transaction,
        mail_account_id.as_str(),
        snapshot.change_counter,
    )
    .await?;
    if guard.rows_affected() != 1 {
        transaction.rollback().await?;
        return Ok(None);
    }
    let mut uid_bumps = plan.uid_bumps.clone();
    for (mailbox, count) in &drafts.uid_bumps {
        *uid_bumps.entry(mailbox.clone()).or_default() += count;
    }
    if !bump_mailbox_uids(&mut transaction, &snapshot.mailbox_uid_next, &uid_bumps).await? {
        transaction.rollback().await?;
        return Ok(None);
    }

    let mut next_uid = snapshot.mailbox_uid_next.clone();
    let mut changes = ChangeCollector::default();
    for update in &plan.updates {
        apply_one_email_update(
            &mut transaction,
            update,
            &mut next_uid,
            change,
            &mut changes,
        )
        .await?;
    }

    let created = apply_email_imports(
        &mut transaction,
        mail_account_id,
        &drafts,
        &mut next_uid,
        change,
        &mut changes,
    )
    .await?;
    apply_email_destroys(
        &mut transaction,
        mail_account_id,
        snapshot,
        &plan.destroys,
        &mut changes,
    )
    .await?;

    for mailbox_id in &plan.mailbox_counts {
        changes.push(DataType::Mailbox, mailbox_id.clone(), ChangeKind::Counts);
    }
    changes
        .flush(&mut transaction, mail_account_id.as_str(), change)
        .await?;
    transaction.commit().await?;

    let old_state = counter_u64(snapshot.change_counter)?;
    let new_state = counter_u64(change)?;
    Ok(Some(plan.into_result(
        old_state,
        new_state,
        created,
        drafts.not_created,
    )))
}

async fn apply_email_destroys(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    snapshot: &EmailSetSnapshot,
    destroys: &[String],
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    let mut affected_threads = BTreeSet::new();
    for email_id in destroys {
        if let Some(state) = snapshot.emails.get(email_id) {
            affected_threads.insert(state.thread_id.clone());
        }
        delete_message_rows(transaction, mail_account_id.as_str(), email_id).await?;
        changes.push(DataType::Email, email_id.clone(), ChangeKind::Destroyed);
    }
    record_thread_changes_after_destroy(
        transaction,
        mail_account_id.as_str(),
        &affected_threads,
        changes,
    )
    .await?;

    Ok(())
}

async fn apply_one_email_update(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    update: &PlannedEmailUpdate,
    next_uid: &mut HashMap<String, i64>,
    change: i64,
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    let mutated = !update.added_mailboxes.is_empty()
        || !update.removed_mailboxes.is_empty()
        || !update.added_keywords.is_empty()
        || !update.removed_keywords.is_empty();
    for mb in &update.removed_mailboxes {
        sqlx::query("DELETE FROM mailbox_messages WHERE mailbox_id = ? AND message_id = ?")
            .bind(mb)
            .bind(&update.id)
            .execute(&mut **transaction)
            .await?;
    }
    for mb in &update.added_mailboxes {
        let uid = next_uid
            .get_mut(mb)
            .expect("mailbox uid_next exists after snapshot check");
        insert_mailbox_message(transaction, mb, &update.id, *uid, change).await?;
        *uid += 1;
    }
    for kw in &update.removed_keywords {
        sqlx::query("DELETE FROM message_keywords WHERE message_id = ? AND keyword = ?")
            .bind(&update.id)
            .bind(kw)
            .execute(&mut **transaction)
            .await?;
    }
    for kw in &update.added_keywords {
        sqlx::query(
            "INSERT INTO message_keywords (message_id, keyword) VALUES (?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(&update.id)
        .bind(kw)
        .execute(&mut **transaction)
        .await?;
    }
    if mutated {
        changes.push(DataType::Email, update.id.clone(), ChangeKind::Updated);
    }
    Ok(())
}

// ============================================================================
// Email/import snapshot, planner and commit
// ============================================================================

struct ImportSnapshot {
    change_counter: i64,
    mailbox_uid_next: HashMap<String, i64>,
}

struct PlannedImport<'a> {
    item: &'a ImportEmailInput,
    thread_id: ThreadId,
    thread_created: bool,
}

struct EmailImportPlan<'a> {
    created: Vec<PlannedImport<'a>>,
    not_created: Vec<(String, EmailImportFailure)>,
    uid_bumps: HashMap<String, usize>,
}

async fn read_import_snapshot(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<ImportSnapshot, sqlx::Error> {
    let change_counter = read_account_counter(connection, mail_account_id).await?;
    let mailbox_uid_next = read_mailbox_uid_next(connection, mail_account_id).await?;
    Ok(ImportSnapshot {
        change_counter,
        mailbox_uid_next,
    })
}

async fn plan_email_import<'a>(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    mailbox_uid_next: &HashMap<String, i64>,
    items: &'a [ImportEmailInput],
) -> Result<EmailImportPlan<'a>, sqlx::Error> {
    let mut plan = EmailImportPlan {
        created: Vec::new(),
        not_created: Vec::new(),
        uid_bumps: HashMap::new(),
    };
    // Tracks threads created earlier inside this same import call.
    let mut batch_keys: Vec<(String, String, ThreadId)> = Vec::new();
    let mut batch_threads: HashSet<ThreadId> = HashSet::new();

    for item in items {
        if let Some(missing) = item
            .mailbox_ids
            .iter()
            .find(|mb| !mailbox_uid_next.contains_key(*mb))
        {
            plan.not_created.push((
                item.creation_id.clone(),
                EmailImportFailure::UnknownMailbox(missing.clone()),
            ));
            continue;
        }
        let keys: Vec<&str> = item
            .header_message_id
            .iter()
            .chain(&item.references)
            .map(String::as_str)
            .collect();
        let subject_key = base_subject(item.subject.as_deref().unwrap_or_default());
        let existing_in_batch = keys.iter().find_map(|key| {
            batch_keys
                .iter()
                .find(|(k, s, _)| k == key && s == &subject_key)
                .map(|(_, _, thread_id)| *thread_id)
        });
        let existing_in_db = if existing_in_batch.is_some() {
            None
        } else {
            find_thread_by_keys(
                connection,
                mail_account_id.as_str(),
                item.subject.as_deref(),
                &keys,
            )
            .await?
        };
        let (thread_id, thread_created) =
            if let Some(thread_id) = existing_in_batch.or(existing_in_db) {
                (thread_id, false)
            } else {
                let thread_id = ThreadId::from(item.assigned_id);
                batch_threads.insert(thread_id);
                (thread_id, true)
            };
        for key in keys {
            batch_keys.push((key.to_owned(), subject_key.clone(), thread_id));
        }
        let unique_mailboxes: BTreeSet<&str> =
            item.mailbox_ids.iter().map(String::as_str).collect();
        for mb in unique_mailboxes {
            *plan.uid_bumps.entry(mb.to_owned()).or_insert(0) += 1;
        }
        plan.created.push(PlannedImport {
            item,
            thread_id,
            thread_created: thread_created && batch_threads.contains(&thread_id),
        });
    }

    Ok(plan)
}

async fn commit_email_import(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
    snapshot: &ImportSnapshot,
    plan: &EmailImportPlan<'_>,
) -> Result<Option<EmailImportResult>, sqlx::Error> {
    let change = snapshot.change_counter + 1;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let guard = increment_change_counter(
        &mut transaction,
        mail_account_id.as_str(),
        snapshot.change_counter,
    )
    .await?;
    if guard.rows_affected() != 1 {
        transaction.rollback().await?;
        return Ok(None);
    }
    if !bump_mailbox_uids(
        &mut transaction,
        &snapshot.mailbox_uid_next,
        &plan.uid_bumps,
    )
    .await?
    {
        transaction.rollback().await?;
        return Ok(None);
    }

    let mut next_uid = snapshot.mailbox_uid_next.clone();
    let mut changes = ChangeCollector::default();
    let created = apply_email_imports(
        &mut transaction,
        mail_account_id,
        plan,
        &mut next_uid,
        change,
        &mut changes,
    )
    .await?;

    changes
        .flush(&mut transaction, mail_account_id.as_str(), change)
        .await?;
    transaction.commit().await?;

    Ok(Some(EmailImportResult {
        old_state: counter_u64(snapshot.change_counter)?,
        new_state: counter_u64(change)?,
        created,
        not_created: plan.not_created.clone(),
    }))
}

async fn apply_email_imports(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &MailAccountId,
    plan: &EmailImportPlan<'_>,
    next_uid: &mut HashMap<String, i64>,
    change: i64,
    changes: &mut ChangeCollector,
) -> Result<Vec<(String, ImportedEmail)>, sqlx::Error> {
    let mut created = Vec::with_capacity(plan.created.len());

    for entry in &plan.created {
        insert_imported_email(
            transaction,
            mail_account_id.as_str(),
            entry,
            next_uid,
            change,
            changes,
        )
        .await?;
        created.push((
            entry.item.creation_id.clone(),
            ImportedEmail {
                id: entry.item.assigned_id,
                thread_id: entry.thread_id,
            },
        ));
    }

    Ok(created)
}

async fn insert_imported_email(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    entry: &PlannedImport<'_>,
    next_uid: &mut HashMap<String, i64>,
    change: i64,
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    let item = entry.item;
    let message_id = item.assigned_id.to_string();
    let size = i64::try_from(item.size).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query(
        "INSERT INTO messages (id, mail_account_id, thread_id, message_object, size,
                               received_at, subject, base_subject, header_message_id,
                               delivery_fingerprint, imap_envelope, imap_body_structure)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?)",
    )
    .bind(&message_id)
    .bind(mail_account_id)
    .bind(entry.thread_id.to_string())
    .bind(item.blob_id.as_str())
    .bind(size)
    .bind(item.received_at)
    .bind(item.subject.as_deref())
    .bind(base_subject(item.subject.as_deref().unwrap_or_default()))
    .bind(item.header_message_id.as_deref())
    .bind(&item.imap_metadata.envelope)
    .bind(&item.imap_metadata.body_structure)
    .execute(&mut **transaction)
    .await?;

    let keys: Vec<&str> = item
        .header_message_id
        .iter()
        .chain(&item.references)
        .map(String::as_str)
        .collect();
    insert_thread_key_list(transaction, mail_account_id, &message_id, &keys).await?;
    insert_message_headers(transaction, &message_id, &item.headers).await?;
    insert_sent_date(transaction, &message_id, item.sent_date.as_deref()).await?;

    let unique_mailboxes: BTreeSet<&str> = item.mailbox_ids.iter().map(String::as_str).collect();
    for mb in unique_mailboxes {
        let uid = next_uid
            .get_mut(mb)
            .expect("mailbox uid_next exists after snapshot check");
        insert_mailbox_message(transaction, mb, &message_id, *uid, change).await?;
        *uid += 1;
        changes.push(DataType::Mailbox, mb.to_owned(), ChangeKind::Counts);
    }
    for kw in &item.keywords {
        sqlx::query(
            "INSERT INTO message_keywords (message_id, keyword) VALUES (?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(&message_id)
        .bind(kw)
        .execute(&mut **transaction)
        .await?;
    }

    changes.push(DataType::Email, message_id, ChangeKind::Created);
    let thread_kind = if entry.thread_created {
        ChangeKind::Created
    } else {
        ChangeKind::Updated
    };
    changes.push(DataType::Thread, entry.thread_id.to_string(), thread_kind);
    Ok(())
}

// ============================================================================
// Shared transaction helpers
// ============================================================================

async fn read_mailbox_uid_next(
    connection: &mut SqliteConnection,
    mail_account_id: &MailAccountId,
) -> Result<HashMap<String, i64>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, i64)>(
        "SELECT id, uid_next FROM mailboxes WHERE mail_account_id = ?",
    )
    .bind(mail_account_id.as_str())
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows.into_iter().collect())
}

async fn bump_mailbox_uids(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    expected_uid_next: &HashMap<String, i64>,
    bumps: &HashMap<String, usize>,
) -> Result<bool, sqlx::Error> {
    for (mailbox_id, count) in bumps {
        let Some(&expected) = expected_uid_next.get(mailbox_id) else {
            return Ok(false);
        };
        let count = i64::try_from(*count).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        let result = increment_uid_next_by(transaction, mailbox_id, expected, count).await?;
        if result.rows_affected() != 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn sync_subscription_row(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    name: &str,
    subscribed: bool,
) -> Result<(), sqlx::Error> {
    if subscribed {
        sqlx::query(
            "INSERT INTO subscriptions (mail_account_id, name) VALUES (?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(mail_account_id)
        .bind(name)
        .execute(&mut **transaction)
        .await?;
    } else {
        sqlx::query("DELETE FROM subscriptions WHERE mail_account_id = ? AND name = ?")
            .bind(mail_account_id)
            .bind(name)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(())
}

async fn delete_message_rows(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    message_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM mailbox_messages WHERE message_id = ?")
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM message_keywords WHERE message_id = ?")
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM message_headers WHERE message_id = ?")
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM message_sent_dates WHERE message_id = ?")
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM message_thread_keys WHERE message_id = ?")
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM messages WHERE id = ? AND mail_account_id = ?")
        .bind(message_id)
        .bind(mail_account_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

async fn record_thread_changes_after_destroy(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mail_account_id: &str,
    affected_threads: &BTreeSet<String>,
    changes: &mut ChangeCollector,
) -> Result<(), sqlx::Error> {
    for thread_id in affected_threads {
        let has_remaining = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE mail_account_id = ? AND thread_id = ?)",
        )
        .bind(mail_account_id)
        .bind(thread_id)
        .fetch_one(&mut **transaction)
        .await?;
        let kind = if has_remaining {
            ChangeKind::Updated
        } else {
            ChangeKind::Destroyed
        };
        changes.push(DataType::Thread, thread_id.clone(), kind);
    }
    Ok(())
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(", ")
}
