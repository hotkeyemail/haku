//! The internal Compute API, as Edge calls it.

use std::{io, net::IpAddr, num::NonZeroU32};

use futures_util::stream;
use haku_contract::{
    AUTHENTICATE_MAIL_ACCOUNT_PATH, AuthenticateMailAccountRequest,
    AuthenticateMailAccountResponse, CHECK_RECIPIENT_PATH, CLIENT_IP_HEADER, CheckRecipientRequest,
    CheckRecipientResponse, DELIVER_MESSAGE_PATH, DeliveryRecipient, HELO_HEADER,
    JMAP_ORIGIN_HEADER, LIST_MAILBOXES_PATH, ListMailboxesRequest, ListMailboxesResponse,
    MAIL_AUTHORIZATION_HEADER, MAIL_FROM_HEADER, MailAccountAccess, READ_MAILBOX_PATH,
    READ_MESSAGE_PATH, RECEIVED_BY_HEADER, RECIPIENTS_HEADER, ReadMailboxRequest,
    ReadMailboxResponse, ReadMessageRequest, RecipientCheck, format_recipients,
};
use haku_core::{email_address::EmailAddress, message::Uid};
use haku_protocol::imap::{Credentials, MailboxRead, MailboxSnapshot, MessageSummary};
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

/// The SMTP details sent with a message, which Compute checks SPF, DKIM and DMARC against.
#[derive(Debug)]
pub(crate) struct Envelope<'a> {
    pub(crate) client_ip: IpAddr,
    pub(crate) received_by: &'a str,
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

    /// Asks Compute where mail for the address goes; `None` when Compute cannot answer.
    pub(crate) async fn check_recipient(&self, address: &EmailAddress) -> Option<Route> {
        let response = self
            .client
            .post(self.endpoint(CHECK_RECIPIENT_PATH))
            .timeout(CHECK_RECIPIENT_TIMEOUT)
            .header(AUTHORIZATION, self.authorization())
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
                tracing::warn!(error = %error.without_url(), "recipient check failed");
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
            .header(RECIPIENTS_HEADER, format_recipients(envelope.recipients))
            .header(CLIENT_IP_HEADER, envelope.client_ip.to_string())
            .header(RECEIVED_BY_HEADER, envelope.received_by)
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
                    tracing::warn!(error = %error.without_url(), "message delivery failed");
                    false
                }
            }
        });
        Upload { parts, response }
    }

    /// Checks IMAP credentials; `Err` means Compute could not answer.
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
        let messages: Option<Vec<MessageSummary>> = mailbox
            .messages
            .iter()
            .map(|message| {
                Some(MessageSummary {
                    uid: Uid::new(message.uid)?,
                    size: message.size,
                    received_at: message.received_at,
                })
            })
            .collect();
        if let (Some(uid_validity), Some(uid_next), Some(messages)) = (
            NonZeroU32::new(mailbox.uid_validity),
            NonZeroU32::new(mailbox.uid_next),
            messages,
        ) {
            MailboxRead::Found(MailboxSnapshot {
                id: mailbox.id,
                uid_validity,
                uid_next,
                change_counter: mailbox.change_counter,
                messages,
            })
        } else {
            tracing::warn!("Compute returned an invalid mailbox");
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
            uid: uid.get(),
        };
        let response = self.post(READ_MESSAGE_PATH, &request).await.ok()?;
        match response.bytes().await {
            Ok(bytes) => Some(bytes.into()),
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "message read failed");
                None
            }
        }
    }

    async fn call<Q: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        request: &Q,
    ) -> Result<R, ()> {
        let response = self.post(path, request).await?;
        response.json::<R>().await.map_err(|error| {
            tracing::warn!(error = %error.without_url(), path, "Compute answer is invalid");
        })
    }

    async fn post<Q: Serialize>(&self, path: &str, request: &Q) -> Result<reqwest::Response, ()> {
        self.client
            .post(self.endpoint(path))
            .header(AUTHORIZATION, self.authorization())
            .json(request)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| {
                tracing::warn!(error = %error.without_url(), path, "Compute call failed");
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
            tracing::debug!("message upload already ended");
        }
    }

    /// Ends the message and returns whether Compute stored it durably.
    pub(crate) async fn finish(self) -> bool {
        drop(self.parts);
        self.response.await.unwrap_or_else(|error| {
            tracing::error!(%error, "message upload task failed");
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
            tracing::debug!("message upload already ended");
        }
        // Cancelling the request ends the body Compute is reading with an error.
        self.response.abort();
    }
}

/// Reads Compute's answer; an accepted address must name its instance.
fn route(response: &CheckRecipientResponse) -> Option<Route> {
    match (response.recipient, response.instance_id) {
        (RecipientCheck::Accepted, Some(instance_id)) => Some(Route::Accepted(instance_id)),
        (RecipientCheck::Accepted, None) => {
            tracing::warn!("recipient check accepted an address without an instance");
            None
        }
        (RecipientCheck::UnknownMailAccount, _) => Some(Route::UnknownMailAccount),
        (RecipientCheck::NotRouted, _) => Some(Route::NotRouted),
    }
}
