//! The closed set of delivery outcomes, and what Worker reports to Compute for a recipient.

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

    /// Whether the sender gets a failure notice: Haku stopped without confirming acceptance.
    #[must_use]
    pub const fn needs_failure_notice(self) -> bool {
        matches!(
            self,
            Self::ConfirmedFailed | Self::RetryExhausted | Self::Unconfirmed
        )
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

/// Where one envelope recipient of a Submission stands, with its last redacted diagnostic.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RecipientDelivery {
    /// Where the recipient stands.
    pub outcome: Outcome,
    /// Why Haku stopped trying, unless the remote server accepted the Message.
    pub terminal_reason: Option<TerminalReason>,
    /// Stage where the last attempt failed.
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
