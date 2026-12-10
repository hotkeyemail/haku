//! Shared rules and outcomes for accepting outbound mail.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::email_address::{EmailAddress, InvalidEmailAddress};

/// Maximum growth for trace and DKIM headers and final CRLF during preparation,
/// also allowed by the Relay above the configured submission size limit.
pub const PREPARED_MESSAGE_OVERHEAD: u64 = 8 * 1024;

/// Maximum distinct envelope recipients per Submission (RFC 5321 §4.5.3.1.8).
pub const MAX_SUBMISSION_RECIPIENTS: usize = 100;

/// Stable identity of an accepted Submission across SMTP, JMAP and delivery.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SubmissionId(Uuid);

impl From<Uuid> for SubmissionId {
    fn from(id: Uuid) -> Self {
        Self(id)
    }
}

impl From<SubmissionId> for Uuid {
    fn from(id: SubmissionId) -> Self {
        id.0
    }
}

impl FromStr for SubmissionId {
    type Err = uuid::Error;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        id.parse().map(Self)
    }
}

impl fmt::Display for SubmissionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Why a Submission could not be accepted.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionRejection {
    /// An envelope address uses unsupported syntax.
    InvalidAddress,
    /// The envelope sender does not match the Mail Account.
    ForbiddenMailFrom,
    /// The Message lacks a single matching From address.
    ForbiddenFrom,
    /// No recipients were accepted.
    NoRecipients,
    /// The distinct recipient limit was exceeded.
    TooManyRecipients,
    /// The Message exceeded the size limit.
    TooLarge,
    /// The Message contains a CR not followed by LF or an LF not preceded by CR.
    BareLineEnding,
    /// A Mail Account or Instance reached its rolling sending limit.
    RateLimit,
    /// The Domain has no Sending Activation.
    NoActivation,
    /// The current activation generation has no verification yet.
    NotVerified,
    /// The active Sending Connection is missing.
    MissingConnection,
    /// The active Sending Connection's settings changed.
    SettingsMismatch,
    /// The active Sending Connection's secret changed.
    SecretMismatch,
    /// No verified active DKIM selector is available for a Domain that requires signing.
    DkimNoActiveSelector,
    /// Compute has no key-encryption key for DKIM signing.
    DkimKekMissing,
    /// The active selector was sealed with a different key-encryption key.
    DkimKekMismatch,
    /// The active DKIM selector could not produce a signature.
    DkimUnavailable,
    /// A dependency failed before acceptance.
    Unavailable,
}

impl SubmissionRejection {
    /// Returns the stable reason code for diagnostic logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidAddress => "invalid_address",
            Self::ForbiddenMailFrom => "forbidden_mail_from",
            Self::ForbiddenFrom => "forbidden_from",
            Self::NoRecipients => "no_recipients",
            Self::TooManyRecipients => "too_many_recipients",
            Self::TooLarge => "too_large",
            Self::BareLineEnding => "bare_line_ending",
            Self::RateLimit => "rate_limit",
            Self::NoActivation => "no_activation",
            Self::NotVerified => "not_verified",
            Self::MissingConnection => "missing_connection",
            Self::SettingsMismatch => "settings_mismatch",
            Self::SecretMismatch => "secret_mismatch",
            Self::DkimNoActiveSelector => "dkim_no_active_selector",
            Self::DkimKekMissing => "dkim_kek_missing",
            Self::DkimKekMismatch => "dkim_kek_mismatch",
            Self::DkimUnavailable => "dkim_unavailable",
            Self::Unavailable => "unavailable",
        }
    }
}

/// The durable outcome of a Submission request.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionOutcome {
    /// The Instance Database committed the Submission.
    Accepted(SubmissionId),
    /// The Instance Database did not accept the Submission.
    Rejected(SubmissionRejection),
    /// Acceptance could not be determined.
    Unknown,
}

/// Checks an envelope sender against the authenticated Mail Account.
///
/// # Errors
///
/// Returns a syntax error or a sender mismatch. The null reverse-path cannot submit mail.
pub fn validate_sender(
    sender: &str,
    mail_account: &EmailAddress,
) -> Result<(), SubmissionRejection> {
    if sender.is_empty() {
        return Err(SubmissionRejection::ForbiddenMailFrom);
    }
    let sender = sender
        .parse::<EmailAddress>()
        .map_err(|InvalidEmailAddress| SubmissionRejection::InvalidAddress)?;
    if sender != *mail_account {
        return Err(SubmissionRejection::ForbiddenMailFrom);
    }
    Ok(())
}

/// Adds a recipient unless the same canonical address is already present.
///
/// # Errors
///
/// Refuses invalid addresses and new recipients beyond the limit.
pub fn add_recipient(
    recipients: &mut Vec<EmailAddress>,
    address: &str,
) -> Result<(), SubmissionRejection> {
    let address = address
        .parse::<EmailAddress>()
        .map_err(|InvalidEmailAddress| SubmissionRejection::InvalidAddress)?;
    if !recipients.contains(&address) {
        if recipients.len() >= MAX_SUBMISSION_RECIPIENTS {
            return Err(SubmissionRejection::TooManyRecipients);
        }
        recipients.push(address);
    }
    Ok(())
}
