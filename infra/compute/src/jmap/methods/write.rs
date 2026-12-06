//! JMAP write methods: `Mailbox/set`, `Email/set` and `Email/import`.

use std::collections::HashMap;

use haku_core::message::MessageId;
use haku_protocol::jmap::{
    email::{part_content, split_blob_id},
    query::utc_date,
    request::{Arguments, MethodError, MethodErrorKind},
    set::{
        EmailImportArguments, EmailPatch, ImportResponse, MailboxCreate, MailboxPatch,
        MailboxSetArguments, SetArguments, SetError, SetResponse, insert_set_error,
        parse_email_import, parse_email_patch, parse_mailbox_create, parse_mailbox_patch,
        resolve_creation_id,
    },
    state::State,
};
use haku_storage::{
    CreateMailboxInput, EmailImportFailure, EmailPatchInput, EmailSetFailure, EmailSetRequest,
    ImportEmailInput, JmapWriteError, MailboxSetFailure, MailboxSetRequest, MessageObjectKey,
    UpdateEmailInput, UpdateMailboxInput,
};
use serde_json::{Map, Value, json};

use super::{Reader, server_fail, server_fail_caused_by};

impl Reader<'_> {
    pub(super) async fn mailbox_set(
        &self,
        arguments: MailboxSetArguments,
        created_ids: &mut Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        let total = count_set_items(
            arguments.create.as_ref(),
            arguments.update.as_ref(),
            arguments.destroy.as_ref(),
        );
        self.check_set_size(total)?;
        let if_in_state = self
            .check_if_in_state(arguments.if_in_state.as_deref())
            .await?;

        let mut not_created = Map::new();
        let (create_inputs, create_meta) =
            prepare_mailbox_creates(arguments.create, created_ids, &mut not_created)?;

        let mut not_updated = Map::new();
        let update_inputs =
            prepare_mailbox_updates(arguments.update, created_ids, &mut not_updated);

        let destroys: Vec<String> = arguments
            .destroy
            .unwrap_or_default()
            .into_iter()
            .map(|id| resolve_creation_id(&id, created_ids))
            .collect();

        let result = self
            .databases
            .set_mailboxes(
                self.instance_id,
                self.mail_account_id,
                &MailboxSetRequest {
                    if_in_state,
                    creates: create_inputs,
                    updates: update_inputs,
                    destroys,
                    on_destroy_remove_emails: arguments.on_destroy_remove_emails,
                },
            )
            .await
            .map_err(|error| map_write_error(&error, "cannot update mailboxes"))?;

        let created = collect_created_mailboxes(result.created, &create_meta, created_ids);
        for (id, failure) in result.not_created {
            insert_set_error(
                &mut not_created,
                id,
                &mailbox_failure_to_set_error(&failure),
            );
        }
        let mut updated = Map::new();
        for id in result.updated {
            updated.insert(id, Value::Null);
        }
        for (id, failure) in result.not_updated {
            insert_set_error(
                &mut not_updated,
                id,
                &mailbox_failure_to_set_error(&failure),
            );
        }
        let mut not_destroyed = Map::new();
        for (id, failure) in result.not_destroyed {
            insert_set_error(
                &mut not_destroyed,
                id,
                &mailbox_failure_to_set_error(&failure),
            );
        }

        self.publish_change(result.old_state, result.new_state)
            .await;
        Ok(SetResponse {
            account_id: arguments.account_id,
            old_state: State::new(result.old_state),
            new_state: State::new(result.new_state),
            created,
            updated,
            destroyed: result.destroyed,
            not_created,
            not_updated,
            not_destroyed,
        }
        .into_arguments())
    }

    pub(super) async fn email_set(
        &self,
        arguments: SetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        let total = count_set_items(
            arguments.create.as_ref(),
            arguments.update.as_ref(),
            arguments.destroy.as_ref(),
        );
        self.check_set_size(total)?;
        let if_in_state = self
            .check_if_in_state(arguments.if_in_state.as_deref())
            .await?;

        let mut not_created = Map::new();
        if let Some(creates) = arguments.create {
            let error = SetError::forbidden("Email/set create is not supported; use Email/import");
            for (creation_id, _) in creates {
                insert_set_error(&mut not_created, creation_id, &error);
            }
        }

        let mut not_updated = Map::new();
        let mut update_inputs = Vec::new();
        if let Some(raw_updates) = arguments.update {
            for (raw_id, value) in raw_updates {
                let id = resolve_creation_id(&raw_id, created_ids);
                match parse_email_patch(&value) {
                    Ok(patch) => update_inputs.push(UpdateEmailInput {
                        id,
                        patch: to_storage_email_patch(patch, created_ids),
                    }),
                    Err(error) => insert_set_error(&mut not_updated, id, &error),
                }
            }
        }

        let destroys: Vec<String> = arguments
            .destroy
            .unwrap_or_default()
            .into_iter()
            .map(|id| resolve_creation_id(&id, created_ids))
            .collect();

        let result = self
            .databases
            .set_emails(
                self.instance_id,
                self.mail_account_id,
                &EmailSetRequest {
                    if_in_state,
                    updates: update_inputs,
                    destroys,
                },
            )
            .await
            .map_err(|error| map_write_error(&error, "cannot update messages"))?;

        let mut updated = Map::new();
        for id in result.updated {
            updated.insert(id, Value::Null);
        }
        for (id, failure) in result.not_updated {
            insert_set_error(&mut not_updated, id, &email_failure_to_set_error(&failure));
        }
        let mut not_destroyed = Map::new();
        for (id, failure) in result.not_destroyed {
            insert_set_error(
                &mut not_destroyed,
                id,
                &email_failure_to_set_error(&failure),
            );
        }

        self.publish_change(result.old_state, result.new_state)
            .await;
        Ok(SetResponse {
            account_id: arguments.account_id,
            old_state: State::new(result.old_state),
            new_state: State::new(result.new_state),
            created: Map::new(),
            updated,
            destroyed: result.destroyed,
            not_created,
            not_updated,
            not_destroyed,
        }
        .into_arguments())
    }

    pub(super) async fn email_import(
        &self,
        arguments: EmailImportArguments,
        created_ids: &mut Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_set_size(arguments.emails.len())?;
        let if_in_state = self
            .check_if_in_state(arguments.if_in_state.as_deref())
            .await?;
        let now = crate::delivery::received_at()
            .ok_or_else(|| server_fail("system clock is before the Unix epoch"))?;

        let mut not_created = Map::new();
        let mut inputs = Vec::new();
        let mut meta: HashMap<String, (String, u64, i64)> = HashMap::new();

        for (creation_id, raw_item) in arguments.emails {
            match self
                .prepare_import(&creation_id, &raw_item, created_ids, now)
                .await
            {
                Ok((input, blob_id)) => {
                    meta.insert(creation_id, (blob_id, input.size, input.received_at));
                    inputs.push(input);
                }
                Err(ImportPrepError::Item(error)) => {
                    insert_set_error(&mut not_created, creation_id, &error);
                }
                Err(ImportPrepError::Method(error)) => return Err(error),
            }
        }

        let result = self
            .databases
            .import_emails(self.instance_id, self.mail_account_id, if_in_state, &inputs)
            .await
            .map_err(|error| map_write_error(&error, "cannot import messages"))?;

        let mut created = Map::new();
        for (creation_id, imported) in result.created {
            let id_str = imported.id.to_string();
            created_ids.insert(creation_id.clone(), Value::String(id_str.clone()));
            if let Some((blob_id, size, received_at)) = meta.remove(&creation_id) {
                created.insert(
                    creation_id,
                    json!({
                        "id": id_str,
                        "blobId": blob_id,
                        "threadId": imported.thread_id.to_string(),
                        "size": size,
                        "receivedAt": utc_date(received_at),
                    }),
                );
            }
        }
        for (creation_id, failure) in result.not_created {
            let error = match failure {
                EmailImportFailure::UnknownMailbox(id) => SetError::invalid_properties(
                    ["mailboxIds"],
                    format!("mailbox {id} does not exist"),
                ),
            };
            insert_set_error(&mut not_created, creation_id, &error);
        }

        self.publish_change(result.old_state, result.new_state)
            .await;
        Ok(ImportResponse {
            account_id: arguments.account_id,
            old_state: State::new(result.old_state),
            new_state: State::new(result.new_state),
            created,
            not_created,
        }
        .into_arguments())
    }

    async fn prepare_import(
        &self,
        creation_id: &str,
        raw_item: &Value,
        created_ids: &Map<String, Value>,
        now: i64,
    ) -> Result<(ImportEmailInput, String), ImportPrepError> {
        let parsed = parse_email_import(raw_item).map_err(ImportPrepError::Item)?;
        let mailbox_ids: Vec<String> = parsed
            .mailbox_ids
            .iter()
            .map(|id| resolve_creation_id(id, created_ids))
            .collect();
        let (message_blob, part) = split_blob_id(&parsed.blob_id);
        let key: MessageObjectKey = message_blob.parse().map_err(|_invalid| {
            ImportPrepError::Item(SetError::invalid_properties(["blobId"], "blob not found"))
        })?;

        let has_blob = if part.is_some() {
            self.databases
                .mail_account_has_message_object(self.instance_id, self.mail_account_id, &key)
                .await
                .map_err(|cause| {
                    ImportPrepError::Method(server_fail_caused_by("cannot look up blob", cause))
                })?
        } else {
            self.databases
                .mail_account_has_blob(self.instance_id, self.mail_account_id, &key, now)
                .await
                .map_err(|cause| {
                    ImportPrepError::Method(server_fail_caused_by("cannot look up blob", cause))
                })?
        };
        if !has_blob {
            return Err(ImportPrepError::Item(SetError::invalid_properties(
                ["blobId"],
                "blob not found",
            )));
        }

        let stored_bytes = self
            .message_storage
            .get(self.instance_id, &key)
            .await
            .map_err(|cause| {
                ImportPrepError::Method(server_fail_caused_by("cannot read blob", cause))
            })?;
        let (raw_bytes, stored_key) = if let Some(part_id) = part {
            let extracted = part_content(&stored_bytes, part_id).ok_or_else(|| {
                ImportPrepError::Item(SetError::invalid_properties(
                    ["blobId"],
                    "blob part not found",
                ))
            })?;
            let new_key = self
                .message_storage
                .put(self.instance_id, &extracted)
                .await
                .map_err(|cause| {
                    ImportPrepError::Method(server_fail_caused_by(
                        "cannot store extracted message",
                        cause,
                    ))
                })?;
            (extracted, new_key)
        } else {
            (stored_bytes, key)
        };

        let parsed_email = mail_parser::MessageParser::new().parse(&raw_bytes);
        if parsed_email
            .as_ref()
            .is_none_or(|msg| msg.headers().is_empty())
        {
            return Err(ImportPrepError::Item(SetError::invalid_email(
                "blob is not a valid RFC 5322 message",
            )));
        }

        let metadata = crate::delivery::MessageMetadata::parse(&raw_bytes);
        let assigned_id = MessageId::from(crate::delivery::new_uuid().map_err(|cause| {
            ImportPrepError::Method(server_fail_caused_by("cannot assign message ID", cause))
        })?);
        let size = u64::try_from(raw_bytes.len()).unwrap_or(u64::MAX);
        let received_at = parsed.received_at.unwrap_or(now);
        let blob_id = stored_key.as_str().to_owned();
        let input = ImportEmailInput {
            creation_id: creation_id.to_owned(),
            assigned_id,
            blob_id: stored_key,
            mailbox_ids,
            keywords: parsed.keywords,
            size,
            received_at,
            subject: metadata.subject,
            header_message_id: metadata.message_id,
            references: metadata.references,
            headers: metadata.headers,
            sent_date: metadata.sent_date,
            imap_metadata: haku_protocol::imap::message_metadata(&raw_bytes),
        };
        Ok((input, blob_id))
    }

    fn check_set_size(&self, count: usize) -> Result<(), MethodError> {
        if count > self.limits.max_objects_in_set {
            return Err(MethodError::described(
                MethodErrorKind::RequestTooLarge,
                "more objects than maxObjectsInSet",
            ));
        }
        Ok(())
    }

    async fn check_if_in_state(
        &self,
        if_in_state: Option<&str>,
    ) -> Result<Option<u64>, MethodError> {
        let Some(text) = if_in_state else {
            return Ok(None);
        };
        let state: State = text
            .parse()
            .map_err(|_unknown| MethodError::new(MethodErrorKind::StateMismatch))?;
        let (current, _) = self
            .databases
            .change_summary(self.instance_id, self.mail_account_id, None)
            .await
            .map_err(|cause| server_fail_caused_by("cannot read current state", cause))?;
        if state.change_counter() != current {
            return Err(MethodError::new(MethodErrorKind::StateMismatch));
        }
        Ok(Some(state.change_counter()))
    }

    async fn publish_change(&self, old_state: u64, new_state: u64) {
        if old_state != new_state
            && let Some(registry) = self.registry
        {
            crate::changes::publish(registry, self.instance_id).await;
        }
    }
}

enum ImportPrepError {
    Item(SetError),
    Method(MethodError),
}

fn prepare_mailbox_creates(
    raw_creates: Option<Map<String, Value>>,
    created_ids: &Map<String, Value>,
    not_created: &mut Map<String, Value>,
) -> Result<(Vec<CreateMailboxInput>, HashMap<String, MailboxCreate>), MethodError> {
    let mut inputs = Vec::new();
    let mut meta = HashMap::new();
    let Some(raw_creates) = raw_creates else {
        return Ok((inputs, meta));
    };
    for (creation_id, value) in raw_creates {
        match parse_mailbox_create(&value) {
            Ok(mut parsed) => {
                if let Some(Some(parent)) = &mut parsed.parent_id {
                    *parent = resolve_creation_id(parent, created_ids);
                }
                let assigned_id = crate::delivery::new_uuid()
                    .map_err(|cause| server_fail_caused_by("cannot assign a mailbox ID", cause))?
                    .to_string();
                inputs.push(CreateMailboxInput {
                    creation_id: creation_id.clone(),
                    assigned_id,
                    name: parsed.name.clone(),
                    parent_id: parsed.parent_id.clone().flatten(),
                    role: parsed.role.clone().flatten(),
                    sort_order: parsed.sort_order.unwrap_or(0),
                    is_subscribed: parsed.is_subscribed.unwrap_or(false),
                });
                meta.insert(creation_id, parsed);
            }
            Err(error) => insert_set_error(not_created, creation_id, &error),
        }
    }
    Ok((inputs, meta))
}

fn prepare_mailbox_updates(
    raw_updates: Option<Map<String, Value>>,
    created_ids: &Map<String, Value>,
    not_updated: &mut Map<String, Value>,
) -> Vec<UpdateMailboxInput> {
    let mut inputs = Vec::new();
    let Some(raw_updates) = raw_updates else {
        return inputs;
    };
    for (raw_id, value) in raw_updates {
        let id = resolve_creation_id(&raw_id, created_ids);
        match parse_mailbox_patch(&value) {
            Ok(patch) => inputs.push(to_storage_mailbox_update(id, patch, created_ids)),
            Err(error) => insert_set_error(not_updated, id, &error),
        }
    }
    inputs
}

fn collect_created_mailboxes(
    created: Vec<(String, String)>,
    create_meta: &HashMap<String, MailboxCreate>,
    created_ids: &mut Map<String, Value>,
) -> Map<String, Value> {
    let mut map = Map::new();
    for (creation_id, assigned_id) in created {
        created_ids.insert(creation_id.clone(), Value::String(assigned_id.clone()));
        if let Some(meta) = create_meta.get(&creation_id) {
            map.insert(creation_id, created_mailbox_object(&assigned_id, meta));
        }
    }
    map
}

fn count_set_items(
    create: Option<&Map<String, Value>>,
    update: Option<&Map<String, Value>>,
    destroy: Option<&Vec<String>>,
) -> usize {
    create.map_or(0, Map::len) + update.map_or(0, Map::len) + destroy.map_or(0, Vec::len)
}

fn map_write_error(error: &JmapWriteError, fallback: &'static str) -> MethodError {
    if error.is_state_mismatch() {
        MethodError::new(MethodErrorKind::StateMismatch)
    } else {
        server_fail_caused_by(fallback, error)
    }
}

fn to_storage_mailbox_update(
    id: String,
    patch: MailboxPatch,
    created_ids: &Map<String, Value>,
) -> UpdateMailboxInput {
    let parent_id = patch
        .parent_id
        .map(|maybe| maybe.map(|parent| resolve_creation_id(&parent, created_ids)));
    UpdateMailboxInput {
        id,
        name: patch.name,
        parent_id,
        role: patch.role,
        sort_order: patch.sort_order,
        is_subscribed: patch.is_subscribed,
    }
}

fn to_storage_email_patch(patch: EmailPatch, created_ids: &Map<String, Value>) -> EmailPatchInput {
    let resolve_list = |ids: Vec<String>| -> Vec<String> {
        ids.into_iter()
            .map(|id| resolve_creation_id(&id, created_ids))
            .collect()
    };
    EmailPatchInput {
        replace_keywords: patch.replace_keywords,
        set_keywords: patch.set_keywords,
        clear_keywords: patch.clear_keywords,
        replace_mailboxes: patch.replace_mailboxes.map(resolve_list),
        add_mailboxes: resolve_list(patch.add_mailboxes),
        remove_mailboxes: resolve_list(patch.remove_mailboxes),
    }
}

fn created_mailbox_object(assigned_id: &str, meta: &MailboxCreate) -> Value {
    let is_inbox = meta.role.as_ref().and_then(Option::as_deref) == Some("inbox");
    let mut object = Map::new();
    object.insert("id".into(), Value::String(assigned_id.to_owned()));
    if meta.parent_id.is_none() {
        object.insert("parentId".into(), Value::Null);
    }
    if meta.role.is_none() {
        object.insert("role".into(), Value::Null);
    }
    if meta.sort_order.is_none() {
        object.insert("sortOrder".into(), json!(0));
    }
    if meta.is_subscribed.is_none() {
        object.insert("isSubscribed".into(), json!(false));
    }
    object.insert("totalEmails".into(), json!(0));
    object.insert("unreadEmails".into(), json!(0));
    object.insert("totalThreads".into(), json!(0));
    object.insert("unreadThreads".into(), json!(0));
    object.insert(
        "myRights".into(),
        json!({
            "mayReadItems": true,
            "mayAddItems": true,
            "mayRemoveItems": true,
            "maySetSeen": true,
            "maySetKeywords": true,
            "mayCreateChild": true,
            "mayRename": !is_inbox,
            "mayDelete": !is_inbox,
            "maySubmit": true,
        }),
    );
    Value::Object(object)
}

fn mailbox_failure_to_set_error(failure: &MailboxSetFailure) -> SetError {
    match failure {
        MailboxSetFailure::NotFound => SetError::not_found("mailbox not found"),
        MailboxSetFailure::Forbidden(reason) => SetError::forbidden(reason),
        MailboxSetFailure::WillDestroy => SetError::will_destroy("mailbox is also being destroyed"),
        MailboxSetFailure::InvalidParent(reason) => {
            SetError::invalid_properties(["parentId"], reason)
        }
        MailboxSetFailure::DuplicateName => {
            SetError::already_exists("another mailbox with that parent has that name")
        }
        MailboxSetFailure::DuplicateRole => {
            SetError::invalid_properties(["role"], "another mailbox already has that role")
        }
        MailboxSetFailure::CannotModifyInboxRole => {
            SetError::invalid_properties(["role"], "cannot modify INBOX role")
        }
        MailboxSetFailure::MailboxHasChild => {
            SetError::mailbox_has_child("mailbox has child mailboxes")
        }
        MailboxSetFailure::MailboxHasEmail => {
            SetError::mailbox_has_email("mailbox still contains emails")
        }
    }
}

fn email_failure_to_set_error(failure: &EmailSetFailure) -> SetError {
    match failure {
        EmailSetFailure::NotFound => SetError::not_found("email not found"),
        EmailSetFailure::WillDestroy => SetError::will_destroy("email is also being destroyed"),
        EmailSetFailure::EmptyMailboxes => SetError::invalid_properties(
            ["mailboxIds"],
            "email must belong to at least one mailbox",
        ),
        EmailSetFailure::UnknownMailbox(id) => {
            SetError::invalid_properties(["mailboxIds"], format!("mailbox {id} does not exist"))
        }
    }
}
