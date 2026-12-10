//! The internal Compute API, as Edge calls it.

mod submission;

pub(crate) use submission::SubmissionUpload;

use std::{io, net::IpAddr, num::NonZeroU32};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::stream;
use haku_contract::{
    APPEND_MESSAGE_PATH, APPEND_REQUEST_HEADER, AUTHENTICATE_MAIL_ACCOUNT_PATH,
    AppendMessageRequest, AppendOutcome, AuthenticateMailAccountRequest,
    AuthenticateMailAccountResponse, CHECK_RECIPIENT_PATH, CLIENT_IP_HEADER, COPY_MESSAGES_PATH,
    CREATE_MAILBOX_PATH, CheckRecipientRequest, CheckRecipientResponse, CreateMailboxRequest,
    DELETE_MAILBOX_PATH, DELIVER_MESSAGE_PATH, DeleteMailboxRequest, DeliveryRecipient,
    EXPUNGE_MAILBOX_PATH, ExpungeMailboxRequest, ExpungeMailboxResponse,
    FlagUpdateMode as ContractFlagMode, HELO_HEADER, JMAP_ORIGIN_HEADER, LIST_MAILBOXES_PATH,
    LIST_SUBSCRIBED_MAILBOXES_PATH, ListMailboxesRequest, ListMailboxesResponse,
    ListSubscribedMailboxesResponse, MAIL_AUTHORIZATION_HEADER, MAIL_FROM_HEADER,
    MOVE_MESSAGES_PATH, MailAccountAccess, MailboxMutationOutcome, MailboxMutationResponse,
    MailboxSearch, READ_MAILBOX_PATH, READ_MESSAGE_PATH, RECEIVED_BY_HEADER, RECEIVED_WITH_HEADER,
    RECIPIENTS_HEADER, RENAME_MAILBOX_PATH, REQUEST_ID_HEADER, ROUTING_CHANGE_WAIT,
    ROUTING_CHANGES_PATH, ReadMailboxRequest, ReadMailboxResponse, ReadMessageRequest,
    RecipientCheck, RenameMailboxRequest, SEARCH_MAILBOX_PATH, STORE_FLAGS_PATH,
    SUBSCRIBE_MAILBOX_PATH, SearchMailboxRequest, SearchMailboxResponse, StoreFlagsRequest,
    StoreFlagsResponse, SubscribeMailboxRequest, TransferMessagesRequest, TransferOutcome,
    format_recipients,
};
use haku_core::{email_address::EmailAddress, message::Uid};
use haku_protocol::{
    imap::{
        AppendRequest, AppendResult, Credentials, ExpungeRequest, ExpungeResult, FlagUpdateMode,
        MailboxMutationResult, MailboxRead, MailboxSnapshot, MessageSummary, SearchCriteria,
        SearchRequest, SearchResult, StoreRequest, StoreResult, StoredFlags, SubscribedMailbox,
        TransferRequest, TransferResult,
    },
    smtp::TransmissionProtocol,
};
use reqwest::{
    Body, Client, Method, Url,
    header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderValue},
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::mpsc;

use crate::routing::Route;

/// How long Edge waits for a recipient check before falling back to its routing cache.
const CHECK_RECIPIENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Message parts queued between the SMTP connection and the upload to Compute.
const UPLOAD_QUEUE_LENGTH: usize = 8;

/// Calls Compute with Edge's secret.
#[derive(Clone, Debug)]
pub(crate) struct Compute {
    client: Client,
    url: Url,
    secret: SecretString,
}

/// The SMTP details sent with a message, for trace headers and SPF, DKIM and DMARC checks.
#[derive(Debug)]
pub(crate) struct Envelope<'a> {
    pub(crate) client_ip: IpAddr,
    pub(crate) received_by: &'a str,
    pub(crate) protocol: TransmissionProtocol,
    pub(crate) helo: &'a str,
    pub(crate) mail_from: &'a str,
    pub(crate) recipients: &'a [DeliveryRecipient],
}

/// A message being streamed to Compute.
pub(crate) struct Upload {
    parts: mpsc::Sender<io::Result<Vec<u8>>>,
    response: tokio::task::JoinHandle<bool>,
}

impl Compute {
    pub(crate) fn new(url: Url, secret: SecretString) -> Self {
        Self {
            client: Client::new(),
            url,
            secret,
        }
    }

    /// Waits for the latest routing revision, including time for the HTTP exchange.
    pub(crate) async fn routing_revision(
        &self,
        since: Option<uuid::Uuid>,
    ) -> Result<uuid::Uuid, reqwest::Error> {
        let mut endpoint = self.endpoint(ROUTING_CHANGES_PATH);
        if let Some(since) = since {
            endpoint
                .query_pairs_mut()
                .append_pair("since", &since.to_string());
        }
        self.client
            .get(endpoint)
            .timeout(ROUTING_CHANGE_WAIT + CHECK_RECIPIENT_TIMEOUT)
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, new_request_id())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }

    /// Asks Compute where mail for the address goes; `None` when Compute cannot answer.
    pub(crate) async fn check_recipient(&self, address: &EmailAddress) -> Option<Route> {
        let response = self
            .client
            .post(self.endpoint(CHECK_RECIPIENT_PATH))
            .timeout(CHECK_RECIPIENT_TIMEOUT)
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, new_request_id())
            .json(&CheckRecipientRequest {
                address: address.clone(),
            })
            .send()
            .await
            .and_then(reqwest::Response::error_for_status);
        let check = match response {
            Ok(response) => response.json::<CheckRecipientResponse>().await,
            Err(error) => Err(error),
        };
        match check {
            Ok(response) => route(&response),
            Err(error) => {
                tracing::warn!(event = "recipient_check.failed", error = %error.without_url(), "recipient check failed");
                None
            }
        }
    }

    /// Starts streaming a message with its SMTP details to Compute.
    pub(crate) fn upload(&self, envelope: &Envelope<'_>) -> Upload {
        let (parts, receiver) = mpsc::channel(UPLOAD_QUEUE_LENGTH);
        let body = Body::wrap_stream(stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|part| (part, receiver))
        }));
        let request = self
            .client
            .post(self.endpoint(DELIVER_MESSAGE_PATH))
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, new_request_id())
            .header(RECIPIENTS_HEADER, format_recipients(envelope.recipients))
            .header(CLIENT_IP_HEADER, envelope.client_ip.to_string())
            .header(RECEIVED_BY_HEADER, envelope.received_by)
            .header(RECEIVED_WITH_HEADER, envelope.protocol.as_str())
            .header(HELO_HEADER, envelope.helo)
            .header(MAIL_FROM_HEADER, envelope.mail_from)
            .body(body);
        let response = tokio::spawn(async move {
            match request
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
            {
                Ok(_) => true,
                Err(error) => {
                    tracing::warn!(event = "message.delivery_failed", error = %error.without_url(), "message delivery failed");
                    false
                }
            }
        });
        Upload { parts, response }
    }

    /// Checks Mail Account credentials; `Err` means Compute could not answer.
    pub(crate) async fn authenticate(
        &self,
        credentials: Credentials,
    ) -> Result<Option<MailAccountAccess>, ()> {
        let request = AuthenticateMailAccountRequest {
            username: credentials.username,
            password: credentials.password,
        };
        self.call::<_, AuthenticateMailAccountResponse>(AUTHENTICATE_MAIL_ACCOUNT_PATH, &request)
            .await
            .map(|response| response.mail_account)
    }

    /// Lists the mail account's mailbox names; `None` when Compute could not answer.
    pub(crate) async fn list_mailboxes(&self, access: &MailAccountAccess) -> Option<Vec<String>> {
        let request = ListMailboxesRequest {
            mail_account: access.clone(),
        };
        self.call::<_, ListMailboxesResponse>(LIST_MAILBOXES_PATH, &request)
            .await
            .ok()
            .map(|response| response.names)
    }

    /// Lists the mail account's subscribed mailboxes; `None` when Compute could not answer.
    pub(crate) async fn list_subscribed_mailboxes(
        &self,
        access: &MailAccountAccess,
    ) -> Option<Vec<SubscribedMailbox>> {
        let request = ListMailboxesRequest {
            mail_account: access.clone(),
        };
        let response = self
            .call::<_, ListSubscribedMailboxesResponse>(LIST_SUBSCRIBED_MAILBOXES_PATH, &request)
            .await
            .ok()?;
        Some(
            response
                .mailboxes
                .into_iter()
                .map(|entry| SubscribedMailbox {
                    name: entry.name,
                    selectable: entry.selectable,
                })
                .collect(),
        )
    }

    /// Creates a mailbox for the mail account.
    pub(crate) async fn create_mailbox(
        &self,
        access: &MailAccountAccess,
        name: String,
    ) -> MailboxMutationResult {
        let request = CreateMailboxRequest {
            mail_account: access.clone(),
            name,
        };
        self.mutate_mailbox(CREATE_MAILBOX_PATH, &request).await
    }

    /// Deletes a mailbox of the mail account.
    pub(crate) async fn delete_mailbox(
        &self,
        access: &MailAccountAccess,
        name: String,
    ) -> MailboxMutationResult {
        let request = DeleteMailboxRequest {
            mail_account: access.clone(),
            name,
        };
        self.mutate_mailbox(DELETE_MAILBOX_PATH, &request).await
    }

    /// Renames a mailbox of the mail account.
    pub(crate) async fn rename_mailbox(
        &self,
        access: &MailAccountAccess,
        from: String,
        to: String,
    ) -> MailboxMutationResult {
        let request = RenameMailboxRequest {
            mail_account: access.clone(),
            from,
            to,
        };
        self.mutate_mailbox(RENAME_MAILBOX_PATH, &request).await
    }

    /// Subscribes or unsubscribes a mailbox name.
    pub(crate) async fn subscribe_mailbox(
        &self,
        access: &MailAccountAccess,
        name: String,
        subscribed: bool,
    ) -> MailboxMutationResult {
        let request = SubscribeMailboxRequest {
            mail_account: access.clone(),
            name,
            subscribed,
        };
        self.mutate_mailbox(SUBSCRIBE_MAILBOX_PATH, &request).await
    }

    async fn mutate_mailbox<Q: Serialize>(&self, path: &str, request: &Q) -> MailboxMutationResult {
        let Ok(response) = self.call::<_, MailboxMutationResponse>(path, request).await else {
            return MailboxMutationResult::Unavailable;
        };
        map_mutation_outcome(response.outcome)
    }

    /// Reads a mailbox of the mail account by name.
    pub(crate) async fn read_mailbox(
        &self,
        access: &MailAccountAccess,
        name: String,
        after_change: Option<u64>,
    ) -> MailboxRead {
        let request = ReadMailboxRequest {
            mail_account: access.clone(),
            name,
            after_change,
        };
        let Ok(response) = self
            .call::<_, ReadMailboxResponse>(READ_MAILBOX_PATH, &request)
            .await
        else {
            return MailboxRead::Unavailable;
        };
        let Some(mailbox) = response.mailbox else {
            return MailboxRead::NotFound;
        };
        let messages: Vec<MessageSummary> = mailbox
            .messages
            .iter()
            .map(|message| MessageSummary {
                uid: message.uid,
                size: message.size,
                received_at: message.received_at,
                deleted: message.deleted,
                keywords: message.keywords.clone(),
                envelope: message.envelope.clone(),
                body_structure: message.body_structure.clone(),
            })
            .collect();
        if let (Some(uid_validity), Some(uid_next)) = (
            NonZeroU32::new(mailbox.uid_validity),
            NonZeroU32::new(mailbox.uid_next),
        ) {
            MailboxRead::Found(MailboxSnapshot {
                id: mailbox.id,
                uid_validity,
                uid_next,
                change_counter: mailbox.change_counter,
                messages,
            })
        } else {
            tracing::warn!(
                event = "compute.invalid_mailbox",
                "Compute returned an invalid mailbox"
            );
            MailboxRead::Unavailable
        }
    }

    /// Reads a stored message; `None` when it is gone or Compute could not answer.
    pub(crate) async fn read_message(
        &self,
        access: &MailAccountAccess,
        mailbox_id: &str,
        uid: Uid,
    ) -> Option<Vec<u8>> {
        let request = ReadMessageRequest {
            mail_account: access.clone(),
            mailbox_id: mailbox_id.to_owned(),
            uid,
        };
        let response = self.post(READ_MESSAGE_PATH, &request).await.ok()?;
        match response.bytes().await {
            Ok(bytes) => Some(bytes.into()),
            Err(error) => {
                tracing::warn!(event = "message.read_failed", error = %error.without_url(), "message read failed");
                None
            }
        }
    }

    /// Updates flags on a set of UIDs in a mailbox.
    pub(crate) async fn store_flags(
        &self,
        access: &MailAccountAccess,
        request: &StoreRequest,
    ) -> StoreResult {
        let body = StoreFlagsRequest {
            mail_account: access.clone(),
            mailbox_id: request.mailbox_id.clone(),
            uids: request.uids.clone(),
            mode: match request.mode {
                FlagUpdateMode::Replace => ContractFlagMode::Replace,
                FlagUpdateMode::Add => ContractFlagMode::Add,
                FlagUpdateMode::Remove => ContractFlagMode::Remove,
            },
            deleted: request.deleted,
            keywords: request.keywords.clone(),
        };
        let Ok(response) = self
            .call::<_, StoreFlagsResponse>(STORE_FLAGS_PATH, &body)
            .await
        else {
            return StoreResult::Unavailable;
        };
        if !response.found {
            return StoreResult::NotFound;
        }
        let messages = response
            .messages
            .into_iter()
            .map(|entry| StoredFlags {
                uid: entry.uid,
                deleted: entry.deleted,
                keywords: entry.keywords,
            })
            .collect();
        StoreResult::Completed {
            change_counter: response.change_counter,
            messages,
        }
    }

    /// Copies messages from a selected mailbox to another mailbox.
    pub(crate) async fn copy_messages(
        &self,
        access: &MailAccountAccess,
        request: &TransferRequest,
    ) -> TransferResult {
        self.transfer_messages(COPY_MESSAGES_PATH, access, request)
            .await
    }

    /// Moves messages from a selected mailbox to another mailbox.
    pub(crate) async fn move_messages(
        &self,
        access: &MailAccountAccess,
        request: &TransferRequest,
    ) -> TransferResult {
        self.transfer_messages(MOVE_MESSAGES_PATH, access, request)
            .await
    }

    async fn transfer_messages(
        &self,
        path: &str,
        access: &MailAccountAccess,
        request: &TransferRequest,
    ) -> TransferResult {
        let body = TransferMessagesRequest {
            mail_account: access.clone(),
            source_mailbox_id: request.source_mailbox_id.clone(),
            destination_name: request.destination_name.clone(),
            uids: request.uids.clone(),
        };
        let Ok(outcome) = self.call::<_, TransferOutcome>(path, &body).await else {
            return TransferResult::Unavailable;
        };
        map_transfer_outcome(outcome)
    }

    /// Expunges `\Deleted` messages from a mailbox.
    pub(crate) async fn expunge_mailbox(
        &self,
        access: &MailAccountAccess,
        request: &ExpungeRequest,
    ) -> ExpungeResult {
        let body = ExpungeMailboxRequest {
            mail_account: access.clone(),
            mailbox_id: request.mailbox_id.clone(),
            uids: request.uids.clone(),
        };
        let Ok(response) = self
            .call::<_, ExpungeMailboxResponse>(EXPUNGE_MAILBOX_PATH, &body)
            .await
        else {
            return ExpungeResult::Unavailable;
        };
        if !response.found {
            return ExpungeResult::NotFound;
        }
        ExpungeResult::Completed {
            change_counter: response.change_counter,
            expunged_uids: response.expunged_uids,
        }
    }

    /// Appends a message to a mailbox.
    pub(crate) async fn append_message(
        &self,
        access: &MailAccountAccess,
        request: AppendRequest,
    ) -> AppendResult {
        let metadata = AppendMessageRequest {
            mail_account: access.clone(),
            mailbox_name: request.mailbox_name,
            received_at: request.received_at,
            deleted: request.deleted,
            keywords: request.keywords,
        };
        let Ok(header_json) = serde_json::to_vec(&metadata) else {
            tracing::warn!(
                event = "append.encode_failed",
                "cannot encode append metadata"
            );
            return AppendResult::Unavailable;
        };
        match self.post_append(&header_json, request.message).await {
            Some(outcome) => map_append_outcome(outcome),
            None => AppendResult::Unavailable,
        }
    }

    async fn post_append(&self, header_json: &[u8], message: Vec<u8>) -> Option<AppendOutcome> {
        let response = self
            .client
            .post(self.endpoint(APPEND_MESSAGE_PATH))
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, new_request_id())
            .header(APPEND_REQUEST_HEADER, STANDARD.encode(header_json))
            .body(message)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| {
                tracing::warn!(
                    event = "compute.call_failed",
                    error = %error.without_url(),
                    path = APPEND_MESSAGE_PATH,
                    "Compute call failed"
                );
            })
            .ok()?;
        response
            .json::<AppendOutcome>()
            .await
            .map_err(|error| {
                tracing::warn!(
                    event = "compute.invalid_answer",
                    error = %error.without_url(),
                    path = APPEND_MESSAGE_PATH,
                    "Compute answer is invalid"
                );
            })
            .ok()
    }

    /// Searches a mailbox using metadata and headers.
    pub(crate) async fn search_mailbox(
        &self,
        access: &MailAccountAccess,
        request: &SearchRequest,
    ) -> SearchResult {
        let body = SearchMailboxRequest {
            mail_account: access.clone(),
            mailbox_id: request.mailbox_id.clone(),
            criteria: map_search(&request.criteria),
        };
        let Ok(response) = self
            .call::<_, SearchMailboxResponse>(SEARCH_MAILBOX_PATH, &body)
            .await
        else {
            return SearchResult::Unavailable;
        };
        if !response.found {
            return SearchResult::NotFound;
        }
        SearchResult::Found(response.uids)
    }

    async fn call<Q: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        request: &Q,
    ) -> Result<R, ()> {
        let response = self.post(path, request).await?;
        response.json::<R>().await.map_err(|error| {
            tracing::warn!(event = "compute.invalid_answer", error = %error.without_url(), path, "Compute answer is invalid");
        })
    }

    async fn post<Q: Serialize>(&self, path: &str, request: &Q) -> Result<reqwest::Response, ()> {
        self.client
            .post(self.endpoint(path))
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, new_request_id())
            .json(request)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| {
                tracing::warn!(event = "compute.call_failed", error = %error.without_url(), path, "Compute call failed");
            })
    }

    /// Passes a client's JMAP request to Compute at `path`, which may carry a query.
    ///
    /// The client's `Authorization` travels in [`MAIL_AUTHORIZATION_HEADER`],
    /// and `origin`, when given, in [`JMAP_ORIGIN_HEADER`].
    pub(crate) async fn jmap(
        &self,
        method: Method,
        path: &str,
        client_headers: &HeaderMap,
        origin: Option<&HeaderValue>,
        body: impl Into<Body>,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(path, query)| (path, Some(query)));
        let mut url = self.endpoint(path);
        url.set_query(query);
        let mut request = self
            .client
            .request(method, url)
            .header(AUTHORIZATION, self.authorization())
            .header(REQUEST_ID_HEADER, new_request_id())
            .body(body);
        if let Some(authorization) = client_headers.get(AUTHORIZATION) {
            request = request.header(MAIL_AUTHORIZATION_HEADER, authorization);
        }
        if let Some(content_type) = client_headers.get(CONTENT_TYPE) {
            request = request.header(CONTENT_TYPE, content_type);
        }
        if let Some(content_length) = client_headers.get(CONTENT_LENGTH) {
            request = request.header(CONTENT_LENGTH, content_length);
        }
        if let Some(id) = client_headers.get("last-event-id") {
            request = request.header("last-event-id", id);
        }
        if let Some(origin) = origin {
            request = request.header(JMAP_ORIGIN_HEADER, origin);
        }
        request.send().await
    }

    fn endpoint(&self, path: &str) -> Url {
        let mut url = self.url.clone();
        url.set_path(path);
        url
    }

    fn authorization(&self) -> String {
        format!("Bearer {}", self.secret.expose_secret())
    }
}

impl Upload {
    /// Sends the next part of the message.
    pub(crate) async fn send(&self, part: Vec<u8>) {
        // A closed queue means the request already failed; `finish` reports it.
        if self.parts.send(Ok(part)).await.is_err() {
            tracing::debug!(
                event = "upload.already_ended",
                "message upload already ended"
            );
        }
    }

    /// Ends the message and returns whether Compute stored it durably.
    pub(crate) async fn finish(self) -> bool {
        drop(self.parts);
        self.response.await.unwrap_or_else(|error| {
            tracing::error!(event = "upload.task_failed", %error, "message upload task failed");
            false
        })
    }

    /// Fails the upload so Compute discards what it received.
    pub(crate) async fn abort(self) {
        if self
            .parts
            .send(Err(io::Error::other("message aborted")))
            .await
            .is_err()
        {
            tracing::debug!(
                event = "upload.already_ended",
                "message upload already ended"
            );
        }
        // Cancelling the request ends the body Compute is reading with an error.
        self.response.abort();
    }
}

/// A fresh ID for one request to Compute, so Compute's logs for it can be found.
fn new_request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Reads Compute's answer; an accepted address must name its instance.
fn route(response: &CheckRecipientResponse) -> Option<Route> {
    match (response.recipient, response.instance_id) {
        (RecipientCheck::Accepted, Some(instance_id)) => Some(Route::Accepted(instance_id)),
        (RecipientCheck::Accepted, None) => {
            tracing::warn!(
                event = "recipient_check.missing_instance",
                "recipient check accepted an address without an instance"
            );
            None
        }
        (RecipientCheck::UnknownMailAccount, _) => Some(Route::UnknownMailAccount),
        (RecipientCheck::NotRouted, _) => Some(Route::NotRouted),
    }
}

fn map_mutation_outcome(outcome: MailboxMutationOutcome) -> MailboxMutationResult {
    match outcome {
        MailboxMutationOutcome::Ok => MailboxMutationResult::Ok,
        MailboxMutationOutcome::AlreadyExists => MailboxMutationResult::AlreadyExists,
        MailboxMutationOutcome::NotFound => MailboxMutationResult::NotFound,
        MailboxMutationOutcome::InvalidName => MailboxMutationResult::InvalidName,
        MailboxMutationOutcome::CannotCreateInbox => MailboxMutationResult::CannotCreateInbox,
        MailboxMutationOutcome::CannotDeleteInbox => MailboxMutationResult::CannotDeleteInbox,
        MailboxMutationOutcome::CannotRenameToInbox => MailboxMutationResult::CannotRenameToInbox,
    }
}

fn map_transfer_outcome(outcome: TransferOutcome) -> TransferResult {
    match outcome {
        TransferOutcome::Completed {
            destination_uid_validity,
            source_uids,
            destination_uids,
            change_counter,
        } => {
            if let Some(destination_uid_validity) = NonZeroU32::new(destination_uid_validity) {
                TransferResult::Completed {
                    destination_uid_validity,
                    source_uids,
                    destination_uids,
                    change_counter,
                }
            } else {
                tracing::warn!(
                    event = "compute.invalid_uidvalidity",
                    "Compute returned an invalid destination UIDVALIDITY"
                );
                TransferResult::Unavailable
            }
        }
        TransferOutcome::SourceNotFound => TransferResult::SourceNotFound,
        TransferOutcome::DestinationNotFound => TransferResult::DestinationNotFound,
    }
}

fn map_append_outcome(outcome: AppendOutcome) -> AppendResult {
    match outcome {
        AppendOutcome::Appended {
            uid_validity,
            uid,
            change_counter,
            size,
            received_at,
            deleted,
            keywords,
            imap_metadata,
        } => {
            if let Some(uid_validity) = NonZeroU32::new(uid_validity) {
                AppendResult::Appended {
                    uid_validity,
                    uid,
                    change_counter,
                    size,
                    received_at,
                    deleted,
                    keywords,
                    imap_metadata,
                }
            } else {
                tracing::warn!(
                    event = "compute.invalid_uidvalidity",
                    "Compute returned an invalid append UIDVALIDITY"
                );
                AppendResult::Unavailable
            }
        }
        AppendOutcome::MailboxNotFound => AppendResult::MailboxNotFound,
        AppendOutcome::MessageTooLarge => AppendResult::MessageTooLarge,
    }
}

fn map_search(criteria: &SearchCriteria) -> MailboxSearch {
    match criteria {
        SearchCriteria::All => MailboxSearch::All,
        SearchCriteria::And(children) => {
            MailboxSearch::And(children.iter().map(map_search).collect())
        }
        SearchCriteria::Or(left, right) => {
            MailboxSearch::Or(Box::new(map_search(left)), Box::new(map_search(right)))
        }
        SearchCriteria::Not(inner) => MailboxSearch::Not(Box::new(map_search(inner))),
        SearchCriteria::UidRanges(ranges) => MailboxSearch::UidRanges(ranges.clone()),
        SearchCriteria::Deleted(deleted) => MailboxSearch::Deleted(*deleted),
        SearchCriteria::Keyword { keyword, present } => MailboxSearch::Keyword {
            keyword: keyword.clone(),
            present: *present,
        },
        SearchCriteria::Larger(octets) => MailboxSearch::Larger(*octets),
        SearchCriteria::Smaller(octets) => MailboxSearch::Smaller(*octets),
        SearchCriteria::ReceivedBefore(bound) => MailboxSearch::ReceivedBefore(*bound),
        SearchCriteria::ReceivedOn { start, end } => MailboxSearch::ReceivedOn {
            start: *start,
            end: *end,
        },
        SearchCriteria::ReceivedSince(bound) => MailboxSearch::ReceivedSince(*bound),
        SearchCriteria::SentBefore(date) => MailboxSearch::SentBefore(date.clone()),
        SearchCriteria::SentOn(date) => MailboxSearch::SentOn(date.clone()),
        SearchCriteria::SentSince(date) => MailboxSearch::SentSince(date.clone()),
        SearchCriteria::Header { name, value } => MailboxSearch::Header {
            name: name.clone(),
            value: value.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use haku_contract::REQUEST_ID_HEADER;
    use secrecy::SecretString;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::Compute;

    /// Two calls to a stand-in Compute, which answers each with an error and returns what it received.
    async fn requests_received_by_compute() -> anyhow::Result<Vec<String>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?).parse()?;
        let compute = Compute::new(url, SecretString::from("0".repeat(64)));
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await?;
                let mut buffer = vec![0; 8192];
                let read = stream.read(&mut buffer).await?;
                requests.push(String::from_utf8_lossy(&buffer[..read]).to_ascii_lowercase());
                stream
                    .write_all(
                        b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    )
                    .await?;
            }
            Ok::<_, std::io::Error>(requests)
        });
        // The stand-in answers 500, so both calls fail after the request has been sent.
        assert!(compute.routing_revision(None).await.is_err());
        assert!(compute.routing_revision(None).await.is_err());
        Ok(server.await??)
    }

    /// The value of a header in a raw request, which the test has lowercased.
    fn header_value<'request>(request: &'request str, name: &str) -> Option<&'request str> {
        request
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}: ")))
            .map(str::trim)
    }

    #[tokio::test]
    async fn every_call_to_compute_carries_its_own_request_id() -> anyhow::Result<()> {
        let requests = requests_received_by_compute().await?;
        let ids: Vec<&str> = requests
            .iter()
            .filter_map(|request| header_value(request, REQUEST_ID_HEADER))
            .collect();
        assert_eq!(ids.len(), 2, "{requests:?}");
        assert!(
            ids.iter().all(|id| id.parse::<uuid::Uuid>().is_ok()),
            "{ids:?}"
        );
        assert_ne!(ids[0], ids[1]);
        assert!(
            requests
                .iter()
                .all(|request| header_value(request, "authorization").is_some())
        );
        Ok(())
    }
}
