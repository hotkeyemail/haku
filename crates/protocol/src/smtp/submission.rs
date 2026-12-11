//! Submission-only commands and replies.

use std::fmt;

use haku_core::{
    email_address::EmailAddress,
    submission::{SubmissionOutcome, SubmissionRejection},
};

use super::{Mode, Session, SessionConfig, State};

/// An SMTP AUTH PLAIN response that redacts itself in diagnostics.
#[derive(Clone, Eq, PartialEq)]
pub struct AuthPayload(String);

impl AuthPayload {
    /// Exposes the encoded response to the host's authentication handler.
    #[must_use]
    pub fn into_response(self) -> String {
        self.0
    }
}

impl fmt::Debug for AuthPayload {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AuthPayload([redacted])")
    }
}

/// Why an SMTP client's Submission envelope was refused before the message data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvelopeRefusal {
    /// A common Submission rule refused the sender, a recipient or the declared size.
    Rejected(SubmissionRejection),
    /// `MAIL` or `RCPT` asked for an extension Haku does not offer (RFC 5321 section 4.1.1.11).
    UnsupportedParameter,
}

impl EnvelopeRefusal {
    /// Returns the stable reason code for diagnostic logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rejected(reason) => reason.as_str(),
            Self::UnsupportedParameter => "unsupported_parameter",
        }
    }
}

/// The result of checking an SMTP client's credentials.
#[derive(Clone, Eq, PartialEq)]
pub enum SubmissionAuthentication {
    /// The credentials belong to this Mail Account address.
    Accepted(EmailAddress),
    /// The credentials could not be verified.
    Rejected,
    /// The SASL response is malformed.
    Invalid,
    /// Too many failed sign-ins.
    RateLimited,
    /// The credential check could not be completed.
    Unavailable,
}

impl fmt::Debug for SubmissionAuthentication {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Accepted(_) => "Accepted([redacted])",
            Self::Rejected => "Rejected",
            Self::Invalid => "Invalid",
            Self::RateLimited => "RateLimited",
            Self::Unavailable => "Unavailable",
        })
    }
}

impl Session {
    /// Creates a Submission session on a plain or already TLS-protected transport.
    #[must_use]
    pub fn submission(config: SessionConfig, implicit_tls: bool) -> Self {
        Self {
            mode: Mode::Submission { mail_account: None },
            secured: implicit_tls,
            ..Self::new(config)
        }
    }

    /// Answers the pending authentication event.
    pub fn submission_authenticated(&mut self, result: SubmissionAuthentication) {
        let Mode::Submission { mail_account } = &mut self.mode else {
            return;
        };
        if !matches!(self.state, State::AwaitingAuthentication) {
            return;
        }
        self.state = State::Command;
        let reply = match result {
            SubmissionAuthentication::Accepted(address) => {
                *mail_account = Some(address);
                "235 2.7.0 Authentication successful"
            }
            SubmissionAuthentication::Rejected => "535 5.7.8 Authentication credentials invalid",
            SubmissionAuthentication::Invalid => "501 5.5.2 Invalid AUTH response",
            SubmissionAuthentication::RateLimited => "454 4.7.0 Too many sign-in attempts",
            SubmissionAuthentication::Unavailable => "454 4.7.0 Authentication unavailable",
        };
        self.reply(reply);
    }

    /// Answers the pending Submission. An indeterminate commit closes the connection.
    pub fn submission_finished(&mut self, outcome: SubmissionOutcome) {
        if !self.is_submission() || !matches!(self.state, State::AwaitingStorage) {
            return;
        }
        self.state = State::Command;
        self.transaction = None;
        match outcome {
            SubmissionOutcome::Accepted(id) => self.reply(&format!("250 2.0.0 OK queued as {id}")),
            SubmissionOutcome::Rejected(reason) => self.reply(rejection_reply(reason)),
            SubmissionOutcome::Unknown => self.close(),
        }
    }

    /// Replies to an envelope command that a Submission rule refused.
    pub(super) fn refuse(&mut self, reason: SubmissionRejection) {
        self.refuse_envelope(rejection_reply(reason), EnvelopeRefusal::Rejected(reason));
    }

    /// Replies with a refusal and, once a Mail Account is signed in, reports it to the host.
    pub(super) fn refuse_envelope(&mut self, reply: &str, refusal: EnvelopeRefusal) {
        self.reply(reply);
        if matches!(
            self.mode,
            Mode::Submission {
                mail_account: Some(_)
            }
        ) {
            self.events
                .push_back(super::Event::SubmissionRefused(refusal));
        }
    }

    pub(super) const fn is_submission(&self) -> bool {
        matches!(self.mode, Mode::Submission { .. })
    }

    pub(super) fn auth(&mut self, mechanism: u64, response: &str) {
        if !self.is_submission() {
            self.reply("502 5.5.1 Command not implemented");
        } else if !self.secured {
            self.reply("530 5.7.0 Must issue STARTTLS first");
        } else if !self.greeted || !self.extended {
            self.reply("503 5.5.1 Send EHLO first");
        } else if matches!(
            self.mode,
            Mode::Submission {
                mail_account: Some(_)
            }
        ) || self.transaction.is_some()
        {
            self.reply("503 5.5.1 AUTH not permitted now");
        } else if mechanism != smtp_proto::AUTH_PLAIN {
            self.reply("504 5.5.4 Unsupported authentication mechanism");
        } else if response.is_empty() {
            self.reply("334 ");
            self.state = State::AuthChallenge;
        } else {
            self.auth_response(response.to_owned());
        }
    }

    pub(super) fn auth_response(&mut self, response: String) {
        if response == "*" {
            self.state = State::Command;
            self.reply("501 5.7.0 Authentication cancelled");
        } else {
            self.state = State::AwaitingAuthentication;
            self.events
                .push_back(super::Event::Authenticate(AuthPayload(response)));
        }
    }
}

pub(super) const fn rejection_reply(reason: SubmissionRejection) -> &'static str {
    match reason {
        SubmissionRejection::InvalidAddress => "501 5.1.3 Invalid address",
        SubmissionRejection::ForbiddenMailFrom => {
            "550 5.7.1 Envelope sender must match the Mail Account"
        }
        SubmissionRejection::ForbiddenFrom => "550 5.7.1 Message From must match the Mail Account",
        SubmissionRejection::NoRecipients => "503 5.5.1 No accepted recipients",
        SubmissionRejection::TooManyRecipients => "452 4.5.3 Too many recipients",
        SubmissionRejection::TooLarge => "552 5.3.4 Message exceeds the size limit",
        SubmissionRejection::BareLineEnding => "550 5.6.0 Message contains a bare CR or LF",
        SubmissionRejection::RateLimit => "451 4.7.0 Rolling sending limit reached",
        SubmissionRejection::NoActivation => "451 4.7.0 Domain sending unavailable (no_activation)",
        SubmissionRejection::NotVerified => "451 4.7.0 Domain sending unavailable (not_verified)",
        SubmissionRejection::MissingConnection => {
            "451 4.7.0 Domain sending unavailable (missing_connection)"
        }
        SubmissionRejection::SettingsMismatch => {
            "451 4.7.0 Domain sending unavailable (settings_mismatch)"
        }
        SubmissionRejection::SecretMismatch => {
            "451 4.7.0 Domain sending unavailable (secret_mismatch)"
        }
        SubmissionRejection::DkimNoActiveSelector => {
            "451 4.7.0 Domain sending unavailable (dkim_no_active_selector)"
        }
        SubmissionRejection::DkimKekMissing => {
            "451 4.7.0 Domain sending unavailable (dkim_kek_missing)"
        }
        SubmissionRejection::DkimKekMismatch => {
            "451 4.7.0 Domain sending unavailable (dkim_kek_mismatch)"
        }
        SubmissionRejection::DkimUnavailable => {
            "451 4.7.0 Domain sending unavailable (dkim_unavailable)"
        }
        SubmissionRejection::Unavailable => "451 4.3.0 Submission unavailable, try again later",
    }
}
