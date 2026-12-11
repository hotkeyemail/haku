//! Native outbound mail delivery.

use std::{fmt, future::Future, pin::Pin};

use haku_core::email_address::EmailAddress;
use haku_telemetry::redact::ReplyStage;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncRead;
use tokio_util::sync::CancellationToken;

mod data;
pub mod direct_smtp;
pub mod external_smtp;
pub mod relay;
mod reply;
mod smtp;

pub use data::{DataError, write_data, write_data_exact};

/// A network implementation that hands off a batch of outbound mail.
pub trait DeliveryAdapter: Send + Sync {
    /// Delivers one batch and reports the result in request order.
    fn deliver<'a>(
        &'a self,
        batch: DeliveryBatch<'a>,
    ) -> Pin<Box<dyn Future<Output = BatchOutcome> + Send + 'a>>;
}

/// Authorizes handoff for the given recipient indices in the batch.
///
/// The callback returns true after the caller has durably recorded the possible
/// handoff while it still has authority. It is called at most once.
pub type HandoffPermission<'a> =
    Box<dyn FnOnce(Vec<usize>) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> + Send + 'a>;

/// One prepared Message and the envelope for this attempt.
pub struct DeliveryBatch<'a> {
    /// The envelope sender, or a null reverse-path.
    pub envelope_sender: Option<&'a EmailAddress>,
    /// Recipients in request order.
    pub recipients: &'a [EmailAddress],
    /// The unmodified prepared Message, starting at its first byte.
    pub message: &'a mut (dyn AsyncRead + Unpin + Send),
    /// The exact length of the prepared Message, including its final CRLF.
    pub message_length: u64,
    /// Whether the prepared body requires the 8BITMIME extension.
    pub has_8bit_body: bool,
    /// The caller's authorization for the subset that might receive the Message.
    pub handoff_permission: HandoffPermission<'a>,
    /// Stops the attempt before handoff. After handoff the reply can still be collected.
    pub cancellation: &'a CancellationToken,
}

impl fmt::Debug for DeliveryBatch<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeliveryBatch")
            .field("recipient_count", &self.recipients.len())
            .field("message_length", &self.message_length)
            .field("has_8bit_body", &self.has_8bit_body)
            .finish_non_exhaustive()
    }
}

/// The result of delivering a batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BatchOutcome {
    /// Exactly one outcome per input recipient, in request order.
    Recipients(Vec<RecipientOutcome>),
    /// The Relay was at capacity and guaranteed it started no SMTP attempt.
    RelaySaturated,
}

/// The result for one recipient in a delivery attempt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RecipientOutcome {
    /// The remote server confirmed acceptance of the Message.
    Accepted,
    /// The remote server did not confirm acceptance and the attempt can be retried.
    Temporary(DeliveryFailure),
    /// The attempt received a permanent rejection.
    Permanent(DeliveryFailure),
    /// The Message may have been accepted but no valid result was received.
    Unconfirmed(DeliveryFailure),
}

/// A bounded diagnostic for an unsuccessful attempt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DeliveryFailure {
    /// The SMTP stage where the failure occurred.
    pub stage: ReplyStage,
    /// A bounded reason for the failure.
    pub reason: DeliveryReason,
    /// The SMTP reply code, if the server provided one.
    pub smtp_code: Option<u16>,
    /// The enhanced status code components, if the server provided them.
    pub enhanced_status: Option<[u8; 3]>,
    /// The redacted, bounded reply summary. Always absent for AUTH.
    pub smtp_reply_summary: Option<String>,
}

/// A safe classification of an unsuccessful attempt.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryReason {
    /// The destination's DNS answers were temporarily unavailable.
    DnsUnavailable,
    /// The destination domain does not exist.
    NoSuchDomain,
    /// The destination advertised that it accepts no mail.
    NullMx,
    /// The destination did not resolve to a usable address.
    NoUsableAddress,
    /// The destination had no address in the configured address families.
    NoAddressForFamily,
    /// All resolved addresses were ineligible for public delivery.
    DestinationNotPublic,
    /// No eligible address yielded a usable SMTP session.
    AllCandidatesFailed,
    /// The server rejected the command or Message.
    Rejected,
    /// The server response was incomplete or invalid.
    InvalidReply,
    /// The exchange or the Message stream failed.
    Io,
    /// The step exceeded its deadline.
    Timeout,
    /// The required STARTTLS extension was absent.
    StartTlsUnavailable,
    /// The server certificate does not cover the configured TLS name.
    CertificateNameMismatch,
    /// The server did not present a trusted, valid certificate.
    CertificateInvalid,
    /// TLS negotiation failed for another reason.
    TlsFailed,
    /// Authentication failed.
    AuthenticationFailed,
    /// No supported authentication mechanism was advertised.
    AuthenticationUnavailable,
    /// The Message exceeds the server's advertised SIZE limit in bytes.
    SizeLimit(u64),
    /// The server did not advertise 8BITMIME for an 8-bit body.
    EightBitMimeUnavailable,
    /// The prepared Message was shorter or longer than declared.
    MessageLengthMismatch,
    /// The prepared Message did not end in CRLF.
    MessageMissingFinalCrlf,
    /// The prepared Message held a CR not followed by LF or an LF not preceded by CR.
    MessageBareLineEnding,
    /// The caller did not grant handoff permission.
    HandoffDenied,
    /// The caller cancelled before handoff.
    Cancelled,
}

impl DeliveryReason {
    /// Stable name used in delivery diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DnsUnavailable => "dns_unavailable",
            Self::NoSuchDomain => "no_such_domain",
            Self::NullMx => "null_mx",
            Self::NoUsableAddress => "no_usable_address",
            Self::NoAddressForFamily => "no_address_for_family",
            Self::DestinationNotPublic => "destination_not_public",
            Self::AllCandidatesFailed => "all_candidates_failed",
            Self::Rejected => "rejected",
            Self::InvalidReply => "invalid_reply",
            Self::Io => "io",
            Self::Timeout => "timeout",
            Self::StartTlsUnavailable => "starttls_unavailable",
            Self::CertificateNameMismatch => "certificate_name_mismatch",
            Self::CertificateInvalid => "certificate_invalid",
            Self::TlsFailed => "tls_failed",
            Self::AuthenticationFailed => "authentication_failed",
            Self::AuthenticationUnavailable => "authentication_unavailable",
            Self::SizeLimit(_) => "size_limit",
            Self::EightBitMimeUnavailable => "8bitmime_unavailable",
            Self::MessageLengthMismatch => "message_length_mismatch",
            Self::MessageMissingFinalCrlf => "message_missing_final_crlf",
            Self::MessageBareLineEnding => "message_bare_line_ending",
            Self::HandoffDenied => "handoff_denied",
            Self::Cancelled => "cancelled",
        }
    }
}

impl DeliveryFailure {
    pub(crate) fn new(stage: ReplyStage, reason: DeliveryReason) -> Self {
        Self {
            stage,
            reason,
            smtp_code: None,
            enhanced_status: None,
            smtp_reply_summary: None,
        }
    }
}
