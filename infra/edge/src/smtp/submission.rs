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
    smtp::{AuthPayload, EnvelopeRefusal, SubmissionAuthentication, TransmissionProtocol},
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
        let plain = decode_plain(payload);
        let username = plain
            .as_ref()
            .map(|plain| plain.credentials.username.as_str());
        let Some(attempt) = self.limits.begin(client, username) else {
            return SubmissionAuthentication::RateLimited;
        };
        let Some(plain) = plain else {
            attempt.rejected();
            return SubmissionAuthentication::Invalid;
        };

        let access = match plain.credentials.username.parse::<EmailAddress>() {
            Ok(address) if plain.authorizes(&address) => self
                .compute
                .authenticate(plain.credentials)
                .await
                .map(|access| access.map(|access| (access, address))),
            Ok(_) | Err(_) => Ok(None),
        };
        match access {
            Ok(Some((access, address))) => {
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
        protocol: TransmissionProtocol,
    ) {
        let result = self
            .access
            .as_ref()
            .ok_or(SubmissionRejection::Unavailable)
            .and_then(|access| {
                self.compute.submit_message(
                    &SmtpSubmission {
                        submission_id: Uuid::new_v4().into(),
                        mail_account: access.clone(),
                        sender,
                        recipients,
                        client_ip,
                        helo,
                        received_by: received_by.to_owned(),
                    },
                    protocol,
                )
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

    /// Logs an envelope refused before `DATA`, which therefore has no Submission ID.
    pub(super) fn log_refusal(&self, refusal: EnvelopeRefusal) {
        if let Some(access) = &self.access {
            tracing::info!(
                event = "submission.rejected",
                instance_id = %access.instance_id,
                mail_account_id = %access.mail_account_id,
                reason = refusal.as_str(),
                "refused Submission envelope"
            );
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

struct PlainCredentials {
    authorization: String,
    credentials: Credentials,
}

impl PlainCredentials {
    fn authorizes(&self, address: &EmailAddress) -> bool {
        self.authorization.is_empty() || self.authorization.parse().ok().as_ref() == Some(address)
    }
}

fn decode_plain(payload: AuthPayload) -> Option<PlainCredentials> {
    let decoded = STANDARD.decode(payload.into_response()).ok()?;
    let mut fields = std::str::from_utf8(&decoded).ok()?.splitn(3, '\0');
    let authorization = fields.next()?;
    let username = fields.next()?;
    let password = fields.next()?;
    // RFC 4616 §2 requires a nonempty authcid and password, with NUL only as a separator.
    if username.is_empty() || password.is_empty() || password.contains('\0') {
        return None;
    }
    Some(PlainCredentials {
        authorization: authorization.to_owned(),
        credentials: Credentials {
            username: username.to_owned(),
            password: SecretString::from(password),
        },
    })
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use anyhow::Result;
    use haku_protocol::smtp::{Event, Session, SessionConfig};

    use super::*;

    async fn auth_reply(
        connection: &mut Connection<'_>,
        peer: u8,
        encoded: &str,
    ) -> Result<String> {
        let mut session = Session::submission(
            SessionConfig {
                hostname: "mx.example.test".to_owned(),
                max_message_size: 1024,
            },
            true,
        );
        session.receive(format!("EHLO client.example.test\r\nAUTH PLAIN {encoded}\r\n").as_bytes());
        assert!(matches!(session.next_event(), Some(Event::Reply(_))));
        let Some(Event::Authenticate(payload)) = session.next_event() else {
            anyhow::bail!("expected an authentication event");
        };
        let result = connection
            .authenticate(Ipv4Addr::new(192, 0, 2, peer).into(), payload)
            .await;
        session.submission_authenticated(result);
        let Some(Event::Reply(reply)) = session.next_event() else {
            anyhow::bail!("expected an authentication reply");
        };
        Ok(String::from_utf8(reply)?)
    }

    async fn assert_sign_in_is_throttled(authorization: &str, username: &str) -> Result<()> {
        let compute = Compute::new("http://127.0.0.1:1".parse()?, SecretString::from("fixture"));
        let limits = SignInLimits::default();
        let mut connection = Connection {
            compute: &compute,
            limits: &limits,
            access: None,
            upload: None,
            refusal: None,
        };
        let encoded = STANDARD.encode(format!("{authorization}\0{username}\0pass"));
        for peer in 1..=5 {
            assert_eq!(
                auth_reply(&mut connection, peer, &encoded).await?,
                "535 5.7.8 Authentication credentials invalid\r\n"
            );
        }
        assert_eq!(
            auth_reply(&mut connection, 6, &encoded).await?,
            "454 4.7.0 Too many sign-in attempts\r\n"
        );
        // A different authcid can still attempt to sign in.
        let other_username = if authorization.is_empty() {
            "another-non-address"
        } else {
            "another@example.test"
        };
        let different = STANDARD.encode(format!("{authorization}\0{other_username}\0pass"));
        assert!(
            auth_reply(&mut connection, 6, &different)
                .await?
                .starts_with("535 ")
        );
        Ok(())
    }

    #[tokio::test]
    async fn mismatched_authzid_is_a_failed_sign_in_for_the_authcid() -> Result<()> {
        assert_sign_in_is_throttled("other@example.test", "mail@example.test").await
    }

    #[tokio::test]
    async fn non_address_authcid_is_a_failed_sign_in_and_counts_across_peers() -> Result<()> {
        assert_sign_in_is_throttled("", "not-an-address").await
    }

    #[tokio::test]
    async fn malformed_sasl_plain_keeps_a_syntax_error() -> Result<()> {
        let compute = Compute::new("http://127.0.0.1:1".parse()?, SecretString::from("fixture"));
        let limits = SignInLimits::default();
        let mut connection = Connection {
            compute: &compute,
            limits: &limits,
            access: None,
            upload: None,
            refusal: None,
        };
        for encoded in [
            "%%%".to_owned(),
            STANDARD.encode(b"mail@example.test\0pass"),
            STANDARD.encode(b"\0\0pass"),
            STANDARD.encode(b"\0mail@example.test\0"),
        ] {
            assert_eq!(
                auth_reply(&mut connection, 1, &encoded).await?,
                "501 5.5.2 Invalid AUTH response\r\n"
            );
        }
        Ok(())
    }
}
