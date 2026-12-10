//! SMTP Submission authentication and uploads to Compute.

use std::net::IpAddr;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use haku_contract::{MailAccountAccess, SmtpSubmission};
use haku_core::{
    email_address::EmailAddress,
    submission::{SubmissionOutcome, SubmissionRejection},
};
use haku_protocol::{
    imap::Credentials,
    smtp::{AuthPayload, SubmissionAuthentication},
};
use secrecy::SecretString;
use uuid::Uuid;

use crate::{
    compute::{Compute, SubmissionUpload},
    sign_in::SignInLimits,
};

pub(super) struct Connection<'a> {
    pub(super) compute: &'a Compute,
    pub(super) limits: &'a SignInLimits,
    pub(super) access: Option<MailAccountAccess>,
    pub(super) upload: Option<SubmissionUpload>,
    pub(super) refusal: Option<SubmissionRejection>,
}

impl Connection<'_> {
    pub(super) async fn authenticate(
        &mut self,
        client: IpAddr,
        payload: AuthPayload,
    ) -> SubmissionAuthentication {
        let credentials = decode_plain(payload);
        let username = credentials
            .as_ref()
            .map(|(credentials, _address)| credentials.username.as_str());
        let Some(attempt) = self.limits.begin(client, username) else {
            return SubmissionAuthentication::RateLimited;
        };
        let Some((credentials, address)) = credentials else {
            attempt.rejected();
            return SubmissionAuthentication::Invalid;
        };
        match self.compute.authenticate(credentials).await {
            Ok(Some(access)) => {
                self.access = Some(access);
                SubmissionAuthentication::Accepted(address)
            }
            Ok(None) => {
                attempt.rejected();
                SubmissionAuthentication::Rejected
            }
            Err(()) => SubmissionAuthentication::Unavailable,
        }
    }

    pub(super) fn start_message(
        &mut self,
        client_ip: IpAddr,
        received_by: &str,
        helo: String,
        sender: String,
        recipients: Vec<EmailAddress>,
    ) {
        let result = self
            .access
            .as_ref()
            .ok_or(SubmissionRejection::Unavailable)
            .and_then(|access| {
                self.compute.submit_message(&SmtpSubmission {
                    submission_id: Uuid::new_v4().into(),
                    mail_account: access.clone(),
                    sender,
                    recipients,
                    client_ip,
                    helo,
                    received_by: received_by.to_owned(),
                })
            });
        match result {
            Ok(upload) => self.upload = Some(upload),
            Err(reason) => self.refusal = Some(reason),
        }
    }

    pub(super) async fn send_part(&mut self, bytes: Vec<u8>) {
        if let Some(upload) = &self.upload
            && let Err(reason) = upload.send(bytes).await
        {
            self.upload = None;
            self.refusal = Some(reason);
        }
    }

    pub(super) async fn finish_message(&mut self) -> SubmissionOutcome {
        if let Some(upload) = self.upload.take() {
            upload.finish().await
        } else {
            SubmissionOutcome::Rejected(
                self.refusal
                    .take()
                    .unwrap_or(SubmissionRejection::Unavailable),
            )
        }
    }

    pub(super) fn reject_oversized(&mut self) {
        self.refusal = None;
        if let Some(upload) = self.upload.take()
            && let Some(access) = &self.access
        {
            upload.reject_oversized(access);
        }
    }
}

fn decode_plain(payload: AuthPayload) -> Option<(Credentials, EmailAddress)> {
    let decoded = STANDARD.decode(payload.into_response()).ok()?;
    let fields = std::str::from_utf8(&decoded)
        .ok()?
        .split('\0')
        .collect::<Vec<_>>();
    let [authorization, username, password] = fields.as_slice() else {
        return None;
    };
    let address = username.parse::<EmailAddress>().ok()?;
    if !authorization.is_empty() && authorization.parse::<EmailAddress>().ok()? != address {
        return None;
    }
    let credentials = Credentials {
        username: (*username).to_owned(),
        password: SecretString::from(*password),
    };
    Some((credentials, address))
}
