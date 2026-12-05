//! The internal Compute API, as Edge calls it.

use std::io;

use futures_util::stream;
use haku_contract::{
    CHECK_RECIPIENT_PATH, CheckRecipientRequest, CheckRecipientResponse, DELIVER_MESSAGE_PATH,
    DeliveryRecipient, RECIPIENTS_HEADER, RecipientCheck, format_recipients,
};
use haku_core::email_address::EmailAddress;
use reqwest::{Body, Client, Url, header::AUTHORIZATION};
use secrecy::{ExposeSecret, SecretString};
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

    /// Starts streaming a message for these recipients to Compute.
    pub(crate) fn upload(&self, recipients: &[DeliveryRecipient]) -> Upload {
        let (parts, receiver) = mpsc::channel(UPLOAD_QUEUE_LENGTH);
        let body = Body::wrap_stream(stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|part| (part, receiver))
        }));
        let request = self
            .client
            .post(self.endpoint(DELIVER_MESSAGE_PATH))
            .header(AUTHORIZATION, self.authorization())
            .header(RECIPIENTS_HEADER, format_recipients(recipients))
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
