//! Where each recipient of a Submission stands, as the closed set of delivery outcomes.

use haku_core::delivery::{Outcome, RecipientDelivery, TerminalReason};
use haku_delivery::{DeliveryFailure, DeliveryReason};
use haku_telemetry::redact::ReplyStage;
use serde::{Deserialize, Serialize};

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
            stage: Some(stage.as_str().to_owned()),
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
            stage: Some(failure.stage.as_str().to_owned()),
            reason: Some(failure.reason.as_str().to_owned()),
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

impl From<&RecipientProgress> for RecipientDelivery {
    fn from(progress: &RecipientProgress) -> Self {
        let Diagnostic {
            stage,
            reason,
            smtp_code,
            enhanced_status,
            smtp_reply_summary,
        } = progress.diagnostic.clone();
        Self {
            outcome: progress.outcome,
            terminal_reason: progress.terminal_reason,
            stage,
            reason,
            smtp_code,
            enhanced_status,
            smtp_reply_summary,
        }
    }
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
