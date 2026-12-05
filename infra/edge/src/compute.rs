//! The internal Compute API, as Edge calls it.

use std::{io, net::IpAddr};

use futures_util::stream;
use haku_contract::{
    CHECK_RECIPIENT_PATH, CLIENT_IP_HEADER, CheckRecipientRequest, CheckRecipientResponse,
    DELIVER_MESSAGE_PATH, HELO_HEADER, MAIL_FROM_HEADER, RECEIVED_BY_HEADER, RECIPIENTS_HEADER,
    RecipientCheck,
};
use haku_core::email_address::EmailAddress;
use haku_protocol::smtp::RecipientStatus;
use reqwest::{Body, Client, Url, header::AUTHORIZATION};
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

/// The SMTP details sent with a message, which Compute checks SPF, DKIM and DMARC against.
#[derive(Debug)]
pub(crate) struct Envelope<'a> {
    pub(crate) client_ip: IpAddr,
    pub(crate) received_by: &'a str,
    pub(crate) helo: &'a str,
    pub(crate) mail_from: &'a str,
    pub(crate) recipients: &'a [EmailAddress],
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
            .header(
                RECIPIENTS_HEADER,
                envelope
                    .recipients
                    .iter()
                    .map(EmailAddress::as_str)
                    .collect::<Vec<_>>()
                    .join(","),
            )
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
