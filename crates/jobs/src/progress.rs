//! Where each recipient of a Submission stands, as the closed set of delivery outcomes.

use haku_delivery::{DeliveryFailure, DeliveryReason};
use haku_telemetry::redact::ReplyStage;
use serde::{Deserialize, Serialize};

/// The closed set of outcomes Haku records for one recipient.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The last attempt failed without crossing the handoff boundary, and will be retried.
    TemporaryFailed,
    /// The batch waits for its Sending Activation to be ready.
    DeferredNotReady,
    /// The Relay was at capacity and started no attempt.
    RelaySaturated,
    /// An attempt may have delivered the Message, and Haku is retrying.
    HandoffUnconfirmedRetrying,
    /// The remote server confirmed acceptance.
    AcceptedByRemote,
    /// Delivery failed for good, and no attempt may have delivered the Message.
    ConfirmedFailed,
    /// The retry window ended, and no attempt may have delivered the Message.
    RetryExhausted,
    /// Haku stopped trying, and an attempt may have delivered the Message.
    Unconfirmed,
}

impl Outcome {
    /// The name stored in the Platform Registry and written to diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TemporaryFailed => "temporary_failed",
            Self::DeferredNotReady => "deferred_not_ready",
            Self::RelaySaturated => "relay_saturated",
            Self::HandoffUnconfirmedRetrying => "handoff_unconfirmed_retrying",
            Self::AcceptedByRemote => "accepted_by_remote",
            Self::ConfirmedFailed => "confirmed_failed",
            Self::RetryExhausted => "retry_exhausted",
            Self::Unconfirmed => "unconfirmed",
        }
    }

    /// Whether Haku has stopped trying this recipient.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::AcceptedByRemote
                | Self::ConfirmedFailed
                | Self::RetryExhausted
                | Self::Unconfirmed
        )
    }

    /// Whether the recipient may have the Message although Haku cannot confirm it.
    #[must_use]
    pub const fn delivery_uncertain(self) -> bool {
        matches!(self, Self::HandoffUnconfirmedRetrying | Self::Unconfirmed)
    }
}

/// Why Haku stopped trying a recipient it could not confirm delivery for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalReason {
    /// The remote server rejected the recipient or cannot carry the Message.
    PermanentFailure,
    /// The retry window ended.
    RetryWindowExpired,
}

impl TerminalReason {
    /// The name stored in the Platform Registry and written to diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PermanentFailure => "permanent_failure",
            Self::RetryWindowExpired => "retry_window_expired",
        }
    }
}

/// What the last attempt reported, already redacted and bounded.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Diagnostic {
    /// Stage where the attempt failed.
    pub stage: Option<String>,
    /// Machine-readable reason, with no provider or envelope text.
    pub reason: Option<String>,
    /// SMTP reply code.
    pub smtp_code: Option<u16>,
    /// Enhanced status code.
    pub enhanced_status: Option<String>,
    /// Redacted summary of the reply.
    pub smtp_reply_summary: Option<String>,
}

impl Diagnostic {
    /// A failure Worker found itself, at the given stage.
    pub(crate) fn at(stage: ReplyStage, reason: &str) -> Self {
        Self {
            stage: Some(stage_name(stage).to_owned()),
            reason: Some(reason.to_owned()),
            ..Self::default()
        }
    }
}

impl From<DeliveryFailure> for Diagnostic {
    fn from(failure: DeliveryFailure) -> Self {
        let summary = if let DeliveryReason::SizeLimit(limit) = failure.reason {
            Some(format!("Server SIZE limit is {limit} octets"))
        } else {
            failure.smtp_reply_summary
        };
        Self {
            stage: Some(stage_name(failure.stage).to_owned()),
            reason: Some(reason_name(failure.reason).to_owned()),
            smtp_code: failure.smtp_code,
            enhanced_status: failure
                .enhanced_status
                .map(|[a, b, c]| format!("{a}.{b}.{c}")),
            smtp_reply_summary: summary,
        }
    }
}

/// One recipient's place in delivery, stored in the Job in envelope order.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RecipientProgress {
    /// Where the recipient stands.
    pub outcome: Outcome,
    /// Whether an attempt may have delivered the Message without confirming it.
    pub delivery_uncertain: bool,
    /// Why Haku stopped trying, unless the remote server accepted the Message.
    pub terminal_reason: Option<TerminalReason>,
    /// What the last attempt or deferral reported.
    #[serde(flatten)]
    pub diagnostic: Diagnostic,
}

/// What happened to one recipient since its progress was last saved.
pub(crate) enum Observation {
    Accepted,
    TemporaryFailure(Diagnostic),
    PermanentFailure(Diagnostic),
    LostReply(Diagnostic),
    NotReady(Diagnostic),
    RelaySaturated,
}

impl RecipientProgress {
    /// Moves a recipient on. Only a confirmed acceptance clears an earlier uncertain handoff.
    pub(crate) fn after(previous: Option<&Self>, observation: Observation) -> Self {
        let uncertain = previous.is_some_and(|progress| progress.delivery_uncertain);
        let retrying = |outcome| {
            if uncertain {
                Outcome::HandoffUnconfirmedRetrying
            } else {
                outcome
            }
        };
        let (outcome, diagnostic) = match observation {
            Observation::Accepted => (Outcome::AcceptedByRemote, Diagnostic::default()),
            Observation::TemporaryFailure(diagnostic) => {
                (retrying(Outcome::TemporaryFailed), diagnostic)
            }
            Observation::PermanentFailure(diagnostic) if uncertain => {
                (Outcome::Unconfirmed, diagnostic)
            }
            Observation::PermanentFailure(diagnostic) => (Outcome::ConfirmedFailed, diagnostic),
            Observation::LostReply(diagnostic) => (Outcome::HandoffUnconfirmedRetrying, diagnostic),
            Observation::NotReady(diagnostic) => (retrying(Outcome::DeferredNotReady), diagnostic),
            Observation::RelaySaturated => {
                (retrying(Outcome::RelaySaturated), Diagnostic::default())
            }
        };
        let rejected = matches!(outcome, Outcome::ConfirmedFailed | Outcome::Unconfirmed);
        Self::new(
            outcome,
            rejected.then_some(TerminalReason::PermanentFailure),
            diagnostic,
        )
    }

    /// Ends a recipient that has no final outcome when the retry window closes.
    pub(crate) fn expired(previous: Option<&Self>) -> Self {
        let outcome = if previous.is_some_and(|progress| progress.delivery_uncertain) {
            Outcome::Unconfirmed
        } else {
            Outcome::RetryExhausted
        };
        let diagnostic =
            previous.map_or_else(Diagnostic::default, |progress| progress.diagnostic.clone());
        Self::new(
            outcome,
            Some(TerminalReason::RetryWindowExpired),
            diagnostic,
        )
    }

    fn new(
        outcome: Outcome,
        terminal_reason: Option<TerminalReason>,
        diagnostic: Diagnostic,
    ) -> Self {
        Self {
            outcome,
            delivery_uncertain: outcome.delivery_uncertain(),
            terminal_reason,
            diagnostic,
        }
    }
}

pub(crate) fn stage_name(stage: ReplyStage) -> &'static str {
    match stage {
        ReplyStage::Connect => "connect",
        ReplyStage::Tls => "tls",
        ReplyStage::Auth => "auth",
        ReplyStage::Mail => "mail",
        ReplyStage::Rcpt => "rcpt",
        ReplyStage::Data => "data",
        ReplyStage::FinalReply => "final_reply",
    }
}

fn reason_name(reason: DeliveryReason) -> &'static str {
    match reason {
        DeliveryReason::DnsUnavailable => "dns_unavailable",
        DeliveryReason::NoSuchDomain => "no_such_domain",
        DeliveryReason::NullMx => "null_mx",
        DeliveryReason::NoUsableAddress => "no_usable_address",
        DeliveryReason::NoAddressForFamily => "no_address_for_family",
        DeliveryReason::DestinationNotPublic => "destination_not_public",
        DeliveryReason::AllCandidatesFailed => "all_candidates_failed",
        DeliveryReason::Rejected => "rejected",
        DeliveryReason::InvalidReply => "invalid_reply",
        DeliveryReason::Io => "io",
        DeliveryReason::Timeout => "timeout",
        DeliveryReason::StartTlsUnavailable => "starttls_unavailable",
        DeliveryReason::CertificateNameMismatch => "certificate_name_mismatch",
        DeliveryReason::CertificateInvalid => "certificate_invalid",
        DeliveryReason::TlsFailed => "tls_failed",
        DeliveryReason::AuthenticationFailed => "authentication_failed",
        DeliveryReason::AuthenticationUnavailable => "authentication_unavailable",
        DeliveryReason::SizeLimit(_) => "size_limit",
        DeliveryReason::EightBitMimeUnavailable => "8bitmime_unavailable",
        DeliveryReason::MessageLengthMismatch => "message_length_mismatch",
        DeliveryReason::MessageMissingFinalCrlf => "message_missing_final_crlf",
        DeliveryReason::MessageBareLineEnding => "message_bare_line_ending",
        DeliveryReason::HandoffDenied => "handoff_denied",
        DeliveryReason::Cancelled => "cancelled",
    }
}
