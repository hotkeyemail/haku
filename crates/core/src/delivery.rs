//! The closed set of delivery outcomes, and what Worker reports to Compute for a recipient.

use serde::{Deserialize, Serialize};

/// JMAP's `delivered` value for one recipient (RFC 8621 section 7). Milestone 3 has no path
/// that confirms receipt by the recipient's mail store, so it has no `yes`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivered {
    /// Haku can still retry.
    Queued,
    /// Delivery failed.
    No,
    /// The Message left Haku, or may have, and its arrival cannot be confirmed.
    Unknown,
}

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

    /// What a JMAP client is told about the recipient.
    #[must_use]
    pub const fn delivered(self) -> Delivered {
        match self {
            Self::TemporaryFailed
            | Self::DeferredNotReady
            | Self::RelaySaturated
            | Self::HandoffUnconfirmedRetrying => Delivered::Queued,
            Self::ConfirmedFailed | Self::RetryExhausted => Delivered::No,
            Self::AcceptedByRemote | Self::Unconfirmed => Delivered::Unknown,
        }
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

impl RecipientDelivery {
    /// What a JMAP client is told about a recipient, who is queued until Worker first reports.
    /// Only a difference here is a change the client can see.
    #[must_use]
    pub fn client_status(delivery: Option<&Self>) -> (Delivered, String) {
        delivery.map_or_else(
            || (Delivered::Queued, String::new()),
            |delivery| (delivery.outcome.delivered(), delivery.smtp_reply()),
        )
    }

    /// The last reply a server sent for the recipient, as one line of its code, enhanced status
    /// and redacted summary. Empty when no server replied.
    #[must_use]
    pub fn smtp_reply(&self) -> String {
        let Some(code) = self.smtp_code else {
            return String::new();
        };
        let mut reply = code.to_string();
        for part in [&self.enhanced_status, &self.smtp_reply_summary]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
        {
            reply.push(' ');
            reply.push_str(part);
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(
        smtp_code: Option<u16>,
        enhanced_status: Option<&str>,
        summary: Option<&str>,
    ) -> RecipientDelivery {
        RecipientDelivery {
            outcome: Outcome::ConfirmedFailed,
            terminal_reason: None,
            stage: None,
            reason: None,
            smtp_code,
            enhanced_status: enhanced_status.map(str::to_owned),
            smtp_reply_summary: summary.map(str::to_owned),
        }
    }

    #[test]
    fn delivered_never_claims_more_than_the_outcome_shows() {
        for (outcome, delivered) in [
            (Outcome::TemporaryFailed, Delivered::Queued),
            (Outcome::DeferredNotReady, Delivered::Queued),
            (Outcome::RelaySaturated, Delivered::Queued),
            // A lost reply is not a failure while Haku still retries.
            (Outcome::HandoffUnconfirmedRetrying, Delivered::Queued),
            (Outcome::AcceptedByRemote, Delivered::Unknown),
            (Outcome::Unconfirmed, Delivered::Unknown),
            (Outcome::ConfirmedFailed, Delivered::No),
            (Outcome::RetryExhausted, Delivered::No),
        ] {
            assert_eq!(outcome.delivered(), delivered, "{outcome:?}");
        }
    }

    #[test]
    fn the_smtp_reply_is_present_only_when_a_server_sent_one() {
        assert_eq!(
            reply(Some(550), Some("5.1.1"), Some("No such user")).smtp_reply(),
            "550 5.1.1 No such user"
        );
        assert_eq!(
            reply(Some(451), None, Some("Later")).smtp_reply(),
            "451 Later"
        );
        assert_eq!(reply(Some(535), None, None).smtp_reply(), "535");
        assert_eq!(
            reply(Some(550), Some(""), Some("No such user")).smtp_reply(),
            "550 No such user"
        );
        assert_eq!(
            reply(Some(535), Some("5.7.8"), Some("")).smtp_reply(),
            "535 5.7.8"
        );
        // Haku's own diagnostics are not SMTP replies.
        assert_eq!(
            reply(None, None, Some("Server SIZE limit is 1 octets")).smtp_reply(),
            ""
        );
    }
}
