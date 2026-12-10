//! Edge's IMAP organisation operations: mailbox management, flags, copy/move, expunge, append and search.

use std::sync::Arc;

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use haku_contract::{
    APPEND_MESSAGE_PATH, APPEND_REQUEST_HEADER, AppendMessageRequest, AppendOutcome,
    COPY_MESSAGES_PATH, CREATE_MAILBOX_PATH, CreateMailboxRequest, DELETE_MAILBOX_PATH,
    DeleteMailboxRequest, EXPUNGE_MAILBOX_PATH, ExpungeMailboxRequest, ExpungeMailboxResponse,
    FlagUpdateMode, LIST_SUBSCRIBED_MAILBOXES_PATH, ListMailboxesRequest,
    ListSubscribedMailboxesResponse, MOVE_MESSAGES_PATH, MailboxMutationOutcome,
    MailboxMutationResponse, MailboxSearch, RENAME_MAILBOX_PATH, RenameMailboxRequest,
    SEARCH_MAILBOX_PATH, STORE_FLAGS_PATH, SUBSCRIBE_MAILBOX_PATH, SearchMailboxRequest,
    SearchMailboxResponse, StoreFlagsRequest, StoreFlagsResponse, StoredMessageFlags,
    SubscribeMailboxRequest, SubscribedMailbox, TransferMessagesRequest, TransferOutcome,
};
use haku_storage::{self as storage, AppendMessage, InstanceDatabases, MailAccountId};

use crate::{
    Compute,
    access::{ACCESS_BODY_LIMIT, parse_access},
    changes,
    delivery::{MessageMetadata, new_message_id, received_at},
    internal_error, internal_error_caused_by,
};

/// Allows large UID lists and nested search criteria encoded as JSON.
const IMAP_WRITE_BODY_LIMIT: usize = 1024 * 1024;

pub(crate) fn routes() -> Router<Arc<Compute>> {
    Router::new()
        .route(
            LIST_SUBSCRIBED_MAILBOXES_PATH,
            post(list_subscribed_mailboxes).layer(DefaultBodyLimit::max(ACCESS_BODY_LIMIT)),
        )
        .route(
            CREATE_MAILBOX_PATH,
            post(create_mailbox).layer(DefaultBodyLimit::max(ACCESS_BODY_LIMIT)),
        )
        .route(
            DELETE_MAILBOX_PATH,
            post(delete_mailbox).layer(DefaultBodyLimit::max(ACCESS_BODY_LIMIT)),
        )
        .route(
            RENAME_MAILBOX_PATH,
            post(rename_mailbox).layer(DefaultBodyLimit::max(ACCESS_BODY_LIMIT)),
        )
        .route(
            SUBSCRIBE_MAILBOX_PATH,
            post(subscribe_mailbox).layer(DefaultBodyLimit::max(ACCESS_BODY_LIMIT)),
        )
        .route(
            STORE_FLAGS_PATH,
            post(store_flags).layer(DefaultBodyLimit::max(IMAP_WRITE_BODY_LIMIT)),
        )
        .route(
            COPY_MESSAGES_PATH,
            post(copy_messages).layer(DefaultBodyLimit::max(IMAP_WRITE_BODY_LIMIT)),
        )
        .route(
            MOVE_MESSAGES_PATH,
            post(move_messages).layer(DefaultBodyLimit::max(IMAP_WRITE_BODY_LIMIT)),
        )
        .route(
            EXPUNGE_MAILBOX_PATH,
            post(expunge_mailbox).layer(DefaultBodyLimit::max(IMAP_WRITE_BODY_LIMIT)),
        )
        .route(
            APPEND_MESSAGE_PATH,
            post(append_message).layer(DefaultBodyLimit::disable()),
        )
        .route(
            SEARCH_MAILBOX_PATH,
            post(search_mailbox).layer(DefaultBodyLimit::max(IMAP_WRITE_BODY_LIMIT)),
        )
}

type JsonRequest<T> = Result<Json<T>, axum::extract::rejection::JsonRejection>;

pub(crate) async fn list_subscribed_mailboxes(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<ListMailboxesRequest>,
) -> Result<Json<ListSubscribedMailboxesResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let mailboxes = compute
        .databases
        .subscribed_mailboxes(instance_id, &mail_account_id)
        .await
        .map_err(|cause| internal_error_caused_by("cannot list subscribed mailboxes", cause))?;
    Ok(Json(ListSubscribedMailboxesResponse {
        mailboxes: mailboxes
            .into_iter()
            .map(|entry| SubscribedMailbox {
                name: entry.name,
                selectable: entry.selectable,
            })
            .collect(),
    }))
}

pub(crate) async fn create_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<CreateMailboxRequest>,
) -> Result<Json<MailboxMutationResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let outcome = compute
        .databases
        .create_mailbox(instance_id, &mail_account_id, &request.name)
        .await
        .map_err(|cause| internal_error_caused_by("cannot create mailbox", cause))?;
    if outcome == storage::MailboxMutationOutcome::Ok {
        changes::publish(&compute.registry, instance_id).await;
    }
    Ok(Json(MailboxMutationResponse {
        outcome: map_mutation_outcome(outcome),
    }))
}

pub(crate) async fn delete_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<DeleteMailboxRequest>,
) -> Result<Json<MailboxMutationResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let outcome = compute
        .databases
        .delete_mailbox(instance_id, &mail_account_id, &request.name)
        .await
        .map_err(|cause| internal_error_caused_by("cannot delete mailbox", cause))?;
    if outcome == storage::MailboxMutationOutcome::Ok {
        changes::publish(&compute.registry, instance_id).await;
    }
    Ok(Json(MailboxMutationResponse {
        outcome: map_mutation_outcome(outcome),
    }))
}

pub(crate) async fn rename_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<RenameMailboxRequest>,
) -> Result<Json<MailboxMutationResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let outcome = compute
        .databases
        .rename_mailbox(instance_id, &mail_account_id, &request.from, &request.to)
        .await
        .map_err(|cause| internal_error_caused_by("cannot rename mailbox", cause))?;
    if outcome == storage::MailboxMutationOutcome::Ok {
        changes::publish(&compute.registry, instance_id).await;
    }
    Ok(Json(MailboxMutationResponse {
        outcome: map_mutation_outcome(outcome),
    }))
}

pub(crate) async fn subscribe_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<SubscribeMailboxRequest>,
) -> Result<Json<MailboxMutationResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let (outcome, changed) = compute
        .databases
        .set_subscription(
            instance_id,
            &mail_account_id,
            &request.name,
            request.subscribed,
        )
        .await
        .map_err(|cause| internal_error_caused_by("cannot update subscription", cause))?;
    if changed {
        changes::publish(&compute.registry, instance_id).await;
    }
    Ok(Json(MailboxMutationResponse {
        outcome: map_mutation_outcome(outcome),
    }))
}

pub(crate) async fn store_flags(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<StoreFlagsRequest>,
) -> Result<Json<StoreFlagsResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let mode = match request.mode {
        FlagUpdateMode::Replace => storage::FlagUpdateMode::Replace,
        FlagUpdateMode::Add => storage::FlagUpdateMode::Add,
        FlagUpdateMode::Remove => storage::FlagUpdateMode::Remove,
    };
    let result = compute
        .databases
        .store_flags(
            instance_id,
            &mail_account_id,
            &request.mailbox_id,
            &request.uids,
            mode,
            request.deleted,
            &request.keywords,
        )
        .await
        .map_err(|cause| internal_error_caused_by("cannot update message flags", cause))?;
    if result.changed {
        changes::publish(&compute.registry, instance_id).await;
    }
    Ok(Json(StoreFlagsResponse {
        found: result.found,
        change_counter: result.change_counter,
        messages: result
            .messages
            .into_iter()
            .map(|entry| StoredMessageFlags {
                uid: entry.uid,
                deleted: entry.deleted,
                keywords: entry.keywords,
            })
            .collect(),
    }))
}

pub(crate) async fn copy_messages(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<TransferMessagesRequest>,
) -> Result<Json<TransferOutcome>, StatusCode> {
    transfer_messages(&compute, request, false).await
}

pub(crate) async fn move_messages(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<TransferMessagesRequest>,
) -> Result<Json<TransferOutcome>, StatusCode> {
    transfer_messages(&compute, request, true).await
}

async fn transfer_messages(
    compute: &Compute,
    request: JsonRequest<TransferMessagesRequest>,
    is_move: bool,
) -> Result<Json<TransferOutcome>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let fallback_ids: Vec<_> = (0..request.uids.len())
        .map(|_| new_message_id())
        .collect::<Result<_, _>>()?;
    let outcome = if is_move {
        compute
            .databases
            .move_messages(
                instance_id,
                &mail_account_id,
                &request.source_mailbox_id,
                &request.destination_name,
                &request.uids,
                &fallback_ids,
            )
            .await
    } else {
        compute
            .databases
            .copy_messages(
                instance_id,
                &mail_account_id,
                &request.source_mailbox_id,
                &request.destination_name,
                &request.uids,
                &fallback_ids,
            )
            .await
    }
    .map_err(|cause| internal_error_caused_by("cannot transfer messages", cause))?;
    let response = match outcome {
        storage::TransferOutcome::Completed {
            destination_uid_validity,
            source_uids,
            destination_uids,
            change_counter,
            changed,
        } => {
            if changed {
                changes::publish(&compute.registry, instance_id).await;
            }
            TransferOutcome::Completed {
                destination_uid_validity,
                source_uids,
                destination_uids,
                change_counter,
            }
        }
        storage::TransferOutcome::SourceNotFound => TransferOutcome::SourceNotFound,
        storage::TransferOutcome::DestinationNotFound => TransferOutcome::DestinationNotFound,
    };
    Ok(Json(response))
}

pub(crate) async fn expunge_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<ExpungeMailboxRequest>,
) -> Result<Json<ExpungeMailboxResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let result = compute
        .databases
        .expunge_mailbox(
            instance_id,
            &mail_account_id,
            &request.mailbox_id,
            request.uids.as_deref(),
        )
        .await
        .map_err(|cause| internal_error_caused_by("cannot expunge mailbox", cause))?;
    if !result.expunged_uids.is_empty() {
        changes::publish(&compute.registry, instance_id).await;
    }
    Ok(Json(ExpungeMailboxResponse {
        found: result.found,
        change_counter: result.change_counter,
        expunged_uids: result.expunged_uids,
    }))
}

pub(crate) async fn append_message(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<AppendOutcome>, StatusCode> {
    let request = parse_append_header(&headers)?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let limit = usize::try_from(compute.max_message_size).unwrap_or(usize::MAX);
    let Ok(bytes) = to_bytes(body, limit).await else {
        return Ok(Json(AppendOutcome::MessageTooLarge));
    };
    if !mailbox_exists(
        &compute.databases,
        instance_id,
        &mail_account_id,
        &request.mailbox_name,
    )
    .await?
    {
        return Ok(Json(AppendOutcome::MailboxNotFound));
    }
    let received_at = match request.received_at {
        Some(ts) => ts,
        None => {
            received_at().ok_or_else(|| internal_error("system clock is before the Unix epoch"))?
        }
    };
    let metadata = MessageMetadata::parse(&bytes);
    let imap_metadata = haku_protocol::imap::message_metadata(&bytes);
    let message_object = compute
        .message_storage
        .put(instance_id, &bytes)
        .await
        .map_err(|cause| internal_error_caused_by("cannot store appended message object", cause))?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let outcome = compute
        .databases
        .append_message(
            instance_id,
            &mail_account_id,
            &request.mailbox_name,
            &AppendMessage {
                id: new_message_id()?,
                message_object,
                size,
                received_at,
                subject: metadata.subject,
                header_message_id: metadata.message_id,
                references: metadata.references,
                headers: metadata.headers,
                sent_date: metadata.sent_date,
                imap_metadata: imap_metadata.clone(),
                deleted: request.deleted,
                keywords: request.keywords.clone(),
            },
        )
        .await
        .map_err(|cause| internal_error_caused_by("cannot append message metadata", cause))?;
    match outcome {
        storage::AppendResult::Appended {
            uid_validity,
            uid,
            change_counter,
        } => {
            changes::publish(&compute.registry, instance_id).await;
            Ok(Json(AppendOutcome::Appended {
                uid_validity,
                uid,
                change_counter,
                size,
                received_at,
                deleted: request.deleted,
                keywords: request.keywords,
                imap_metadata,
            }))
        }
        storage::AppendResult::MailboxNotFound => Ok(Json(AppendOutcome::MailboxNotFound)),
    }
}

pub(crate) async fn search_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<SearchMailboxRequest>,
) -> Result<Json<SearchMailboxResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let criteria = map_search(request.criteria);
    let result = compute
        .databases
        .search_mailbox(
            instance_id,
            &mail_account_id,
            &request.mailbox_id,
            &criteria,
        )
        .await
        .map_err(|cause| internal_error_caused_by("cannot search mailbox", cause))?;
    Ok(Json(SearchMailboxResponse {
        found: result.found,
        uids: result.uids,
    }))
}

async fn mailbox_exists(
    databases: &InstanceDatabases,
    instance_id: storage::InstanceId,
    mail_account_id: &MailAccountId,
    raw_name: &str,
) -> Result<bool, StatusCode> {
    let Some(name) = storage::normalize_mailbox_name(raw_name) else {
        return Ok(false);
    };
    let names = databases
        .mailbox_names(instance_id, mail_account_id)
        .await
        .map_err(|cause| internal_error_caused_by("cannot read mailboxes", cause))?;
    Ok(names.iter().any(|existing| existing == &name))
}

fn parse_append_header(headers: &HeaderMap) -> Result<AppendMessageRequest, StatusCode> {
    let encoded = headers
        .get(APPEND_REQUEST_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let json = BASE64
        .decode(encoded)
        .map_err(|_decode_error| StatusCode::BAD_REQUEST)?;
    serde_json::from_slice(&json).map_err(|_json_error| StatusCode::BAD_REQUEST)
}

fn map_mutation_outcome(outcome: storage::MailboxMutationOutcome) -> MailboxMutationOutcome {
    match outcome {
        storage::MailboxMutationOutcome::Ok => MailboxMutationOutcome::Ok,
        storage::MailboxMutationOutcome::AlreadyExists => MailboxMutationOutcome::AlreadyExists,
        storage::MailboxMutationOutcome::NotFound => MailboxMutationOutcome::NotFound,
        storage::MailboxMutationOutcome::InvalidName => MailboxMutationOutcome::InvalidName,
        storage::MailboxMutationOutcome::CannotCreateInbox => {
            MailboxMutationOutcome::CannotCreateInbox
        }
        storage::MailboxMutationOutcome::CannotDeleteInbox => {
            MailboxMutationOutcome::CannotDeleteInbox
        }
        storage::MailboxMutationOutcome::CannotRenameToInbox => {
            MailboxMutationOutcome::CannotRenameToInbox
        }
    }
}

fn map_search(criteria: MailboxSearch) -> storage::MailboxSearch {
    match criteria {
        MailboxSearch::All => storage::MailboxSearch::All,
        MailboxSearch::And(children) => {
            storage::MailboxSearch::And(children.into_iter().map(map_search).collect())
        }
        MailboxSearch::Or(left, right) => {
            storage::MailboxSearch::Or(Box::new(map_search(*left)), Box::new(map_search(*right)))
        }
        MailboxSearch::Not(inner) => storage::MailboxSearch::Not(Box::new(map_search(*inner))),
        MailboxSearch::UidRanges(ranges) => storage::MailboxSearch::UidRanges(ranges),
        MailboxSearch::Deleted(present) => storage::MailboxSearch::Deleted(present),
        MailboxSearch::Keyword { keyword, present } => {
            storage::MailboxSearch::Keyword { keyword, present }
        }
        MailboxSearch::Larger(size) => storage::MailboxSearch::Larger(size),
        MailboxSearch::Smaller(size) => storage::MailboxSearch::Smaller(size),
        MailboxSearch::ReceivedBefore(bound) => storage::MailboxSearch::ReceivedBefore(bound),
        MailboxSearch::ReceivedOn { start, end } => {
            storage::MailboxSearch::ReceivedOn { start, end }
        }
        MailboxSearch::ReceivedSince(bound) => storage::MailboxSearch::ReceivedSince(bound),
        MailboxSearch::SentBefore(date) => storage::MailboxSearch::SentBefore(date),
        MailboxSearch::SentOn(date) => storage::MailboxSearch::SentOn(date),
        MailboxSearch::SentSince(date) => storage::MailboxSearch::SentSince(date),
        MailboxSearch::Header { name, value } => storage::MailboxSearch::Header { name, value },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        Json,
        body::Body,
        extract::State,
        http::{HeaderMap, HeaderValue},
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
    use haku_contract::{
        APPEND_REQUEST_HEADER, AppendMessageRequest, AppendOutcome, CreateMailboxRequest,
        ExpungeMailboxRequest, FlagUpdateMode, MailAccountAccess, MailboxMutationOutcome,
        MailboxSearch, SearchMailboxRequest, StoreFlagsRequest, TransferMessagesRequest,
        TransferOutcome,
    };
    use haku_core::{email_address::EmailAddress, message::Uid};
    use haku_storage::{DataType, InstanceDatabases, InstanceId, MailAccountId, MessageStorage};
    use sqlx::postgres::PgPoolOptions;
    use tokio::sync::broadcast;

    use super::{
        append_message, copy_messages, create_mailbox, expunge_mailbox, move_messages,
        search_mailbox, store_flags,
    };
    use crate::Compute;

    async fn test_compute() -> anyhow::Result<(tempfile::TempDir, Arc<Compute>, MailAccountAccess)>
    {
        let dir = tempfile::tempdir()?;
        let databases = InstanceDatabases::new(dir.path().join("instances"));
        tokio::fs::create_dir_all(dir.path().join("instances")).await?;
        let message_storage = MessageStorage::new(dir.path().join("messages"));
        let instance_id = InstanceId::from(uuid::Uuid::from_u128(42));
        let address: EmailAddress = "imap@example.test".parse()?;
        databases
            .create_mail_account(instance_id, &address, "hash")
            .await?;
        let mail_account_id = databases
            .mail_account_credential(instance_id, &address)
            .await?
            .ok_or_else(|| anyhow::anyhow!("account exists"))?
            .id;
        let registry = PgPoolOptions::new().connect_lazy("postgres://postgres@127.0.0.1:1/haku")?;
        let (mail_changes, _) = broadcast::channel(8);
        let compute = Arc::new(Compute {
            sending_limits: haku_storage::SendingLimits::default(),
            submission_retention: crate::config::DEFAULT_SUBMISSION_RETENTION,
            outbox: crate::outbox::OutboxPublisher::default(),
            credential_cache: crate::jmap::CredentialCache::new(
                &[0; crate::jmap::CREDENTIAL_CACHE_KEY_LENGTH],
            ),
            routing_revision: tokio::sync::watch::channel(uuid::Uuid::nil()).0,
            registry,
            mail_changes,
            databases,
            message_storage,
            test_message_storage: MessageStorage::new(dir.path().join("test-sends")),
            max_message_size: 1024 * 1024,
            stand_in_password_hash: "stand-in".to_owned(),
            authenticator: haku_auth::Authenticator::from_system()?,
            dkim: crate::dkim::unconfigured(),
            jmap_concurrency: crate::jmap::ConcurrencyLimits::new(&crate::jmap::LIMITS),
        });
        let access = MailAccountAccess {
            instance_id: instance_id.to_string(),
            mail_account_id: mail_account_id.as_str().to_owned(),
        };
        Ok((dir, compute, access))
    }

    fn test_uid(value: u32) -> Uid {
        Uid::new(value).expect("test UIDs are nonzero")
    }

    async fn append_sample(
        compute: &Arc<Compute>,
        access: &MailAccountAccess,
    ) -> anyhow::Result<Uid> {
        let raw = b"From: =?utf-8?q?Ana_Garc=C3=ADa?= <ana@outside.test>\r\n\
            Subject: =?utf-8?q?Caf=C3=A9_Budget?=\r\n\
            Date: Fri, 4 Dec 2026 10:00:00 +0000\r\n\r\nHello\r\n";
        let meta = AppendMessageRequest {
            mail_account: access.clone(),
            mailbox_name: "INBOX".to_owned(),
            received_at: Some(1_796_378_400),
            deleted: false,
            keywords: vec![],
        };
        let mut headers = HeaderMap::new();
        headers.insert(
            APPEND_REQUEST_HEADER,
            HeaderValue::from_str(&BASE64.encode(serde_json::to_vec(&meta)?))?,
        );
        let Json(appended) = append_message(
            State(Arc::clone(compute)),
            headers,
            Body::from(raw.as_slice()),
        )
        .await
        .map_err(|status| anyhow::anyhow!("append failed: {status}"))?;
        let AppendOutcome::Appended {
            uid, imap_metadata, ..
        } = appended
        else {
            anyhow::bail!("expected appended: {appended:?}");
        };
        let expected = haku_protocol::imap::message_metadata(raw);
        assert_eq!(imap_metadata, expected);
        let instance_id = InstanceId::from(access.instance_id.parse::<uuid::Uuid>()?);
        let account_id: MailAccountId = access.mail_account_id.parse()?;
        let inbox = compute
            .databases
            .mailbox_contents(instance_id, &account_id, "INBOX")
            .await?
            .ok_or_else(|| anyhow::anyhow!("INBOX exists"))?;
        assert_eq!(
            inbox.messages[0].envelope.as_ref(),
            Some(&expected.envelope)
        );
        assert_eq!(
            inbox.messages[0].body_structure.as_ref(),
            Some(&expected.body_structure)
        );
        Ok(uid)
    }

    #[tokio::test]
    async fn append_search_store_copy_move_expunge_propagate_to_changes() -> anyhow::Result<()> {
        let (_dir, compute, access) = test_compute().await?;

        let Json(created) = create_mailbox(
            State(Arc::clone(&compute)),
            Ok(Json(CreateMailboxRequest {
                mail_account: access.clone(),
                name: "Archive".to_owned(),
            })),
        )
        .await
        .map_err(|status| anyhow::anyhow!("create failed: {status}"))?;
        assert_eq!(created.outcome, MailboxMutationOutcome::Ok);

        let uid = append_sample(&compute, &access).await?;
        assert_eq!(uid, test_uid(1));

        let instance_id = InstanceId::from(access.instance_id.parse::<uuid::Uuid>()?);
        let account_id: MailAccountId = access.mail_account_id.parse()?;
        let inbox = compute
            .databases
            .mailbox_contents(instance_id, &account_id, "INBOX")
            .await?
            .ok_or_else(|| anyhow::anyhow!("INBOX exists"))?;

        let Json(searched) = search_mailbox(
            State(Arc::clone(&compute)),
            Ok(Json(SearchMailboxRequest {
                mail_account: access.clone(),
                mailbox_id: inbox.id.clone(),
                criteria: MailboxSearch::And(vec![
                    MailboxSearch::Header {
                        name: "From".to_owned(),
                        value: "garcía".to_owned(),
                    },
                    MailboxSearch::SentOn("2026-12-04".to_owned()),
                ]),
            })),
        )
        .await
        .map_err(|status| anyhow::anyhow!("search failed: {status}"))?;
        assert_eq!(searched.uids, [test_uid(1)]);

        let Json(stored) = store_flags(
            State(Arc::clone(&compute)),
            Ok(Json(StoreFlagsRequest {
                mail_account: access.clone(),
                mailbox_id: inbox.id.clone(),
                uids: vec![test_uid(1)],
                mode: FlagUpdateMode::Add,
                deleted: true,
                keywords: vec!["$seen".to_owned()],
            })),
        )
        .await
        .map_err(|status| anyhow::anyhow!("store failed: {status}"))?;
        assert!(stored.found);
        assert!(stored.messages[0].deleted);

        let Json(copied) = copy_messages(
            State(Arc::clone(&compute)),
            Ok(Json(TransferMessagesRequest {
                mail_account: access.clone(),
                source_mailbox_id: inbox.id.clone(),
                destination_name: "Archive".to_owned(),
                uids: vec![test_uid(1)],
            })),
        )
        .await
        .map_err(|status| anyhow::anyhow!("copy failed: {status}"))?;
        assert!(matches!(copied, TransferOutcome::Completed { .. }));

        let Json(expunged) = expunge_mailbox(
            State(Arc::clone(&compute)),
            Ok(Json(ExpungeMailboxRequest {
                mail_account: access.clone(),
                mailbox_id: inbox.id.clone(),
                uids: None,
            })),
        )
        .await
        .map_err(|status| anyhow::anyhow!("expunge failed: {status}"))?;
        assert_eq!(expunged.expunged_uids, [test_uid(1)]);

        let archive = compute
            .databases
            .mailbox_contents(instance_id, &account_id, "Archive")
            .await?
            .ok_or_else(|| anyhow::anyhow!("Archive exists"))?;
        let Json(moved) = move_messages(
            State(Arc::clone(&compute)),
            Ok(Json(TransferMessagesRequest {
                mail_account: access,
                source_mailbox_id: archive.id,
                destination_name: "INBOX".to_owned(),
                uids: vec![test_uid(1)],
            })),
        )
        .await
        .map_err(|status| anyhow::anyhow!("move failed: {status}"))?;
        assert!(matches!(moved, TransferOutcome::Completed { .. }));

        let (counter, types) = compute
            .databases
            .change_summary(instance_id, &account_id, Some(0))
            .await?;
        assert_eq!(counter, 6);
        assert!(types.contains(&DataType::Mailbox.as_str().to_owned()));
        assert!(types.contains(&DataType::Email.as_str().to_owned()));
        Ok(())
    }
}
