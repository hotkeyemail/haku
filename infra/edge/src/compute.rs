//! The internal Compute API, as Edge calls it.

use std::io;

use futures_util::stream;
use haku_contract::{
    CHECK_RECIPIENT_PATH, CheckRecipientRequest, CheckRecipientResponse, DELIVER_MESSAGE_PATH,
    JMAP_ORIGIN_HEADER, MAIL_AUTHORIZATION_HEADER, RECIPIENTS_HEADER, RecipientCheck,
};
use haku_core::email_address::EmailAddress;
use haku_protocol::smtp::RecipientStatus;
use reqwest::{
    Body, Client, Method, Url,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue},
};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::mpsc;

/// Message parts queued between the SMTP connection and the upload to Compute.
const UPLOAD_QUEUE_LENGTH: usize = 8;

/// Calls Compute with Edge's secret.
#[derive(Clone, Debug)]
pub(crate) struct Compute {
    client: Client,
    url: Url,
    secret: SecretString,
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

    /// Asks Compute whether to accept mail for the address; failures are reported as unavailable.
    pub(crate) async fn check_recipient(&self, address: &EmailAddress) -> RecipientStatus {
        let response = self
            .client
            .post(self.endpoint(CHECK_RECIPIENT_PATH))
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
            Ok(CheckRecipientResponse { recipient }) => match recipient {
                RecipientCheck::Accepted => RecipientStatus::Accepted,
                RecipientCheck::UnknownMailAccount => RecipientStatus::UnknownMailAccount,
                RecipientCheck::NotRouted => RecipientStatus::RelayDenied,
            },
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "recipient check failed");
                RecipientStatus::Unavailable
            }
        }
    }

    /// Starts streaming a message for these recipients to Compute.
    pub(crate) fn upload(&self, recipients: &[EmailAddress]) -> Upload {
        let (parts, receiver) = mpsc::channel(UPLOAD_QUEUE_LENGTH);
        let body = Body::wrap_stream(stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|part| (part, receiver))
        }));
        let request = self
            .client
            .post(self.endpoint(DELIVER_MESSAGE_PATH))
            .header(AUTHORIZATION, self.authorization())
            .header(
                RECIPIENTS_HEADER,
                recipients
                    .iter()
                    .map(EmailAddress::as_str)
                    .collect::<Vec<_>>()
                    .join(","),
            )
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
        body: axum::body::Bytes,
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
