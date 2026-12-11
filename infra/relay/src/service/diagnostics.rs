//! Group attempt events without logging mail or credentials.

use std::collections::HashMap;

use haku_delivery::{DeliveryReason, RecipientOutcome};
use haku_telemetry::redact::ReplyStage;

use super::request::Delivery;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Group {
    outcome: &'static str,
    stage: Option<ReplyStage>,
    smtp_code: Option<u16>,
    enhanced_status: Option<[u8; 3]>,
    reason: Option<DeliveryReason>,
}

pub(super) fn completed(delivery: &Delivery, host: Option<&str>, outcomes: &[RecipientOutcome]) {
    let mut groups = HashMap::new();
    for outcome in outcomes {
        *groups.entry(Group::from(outcome)).or_insert(0_usize) += 1;
    }
    for (group, count) in groups {
        record(delivery, host, group, count);
    }
}

pub(super) fn saturated(delivery: &Delivery) {
    let group = Group {
        outcome: "relay_saturated",
        stage: None,
        smtp_code: None,
        enhanced_status: None,
        reason: None,
    };
    let count = delivery.envelope.expose().recipients.len();
    record(delivery, None, group, count);
}

fn record(delivery: &Delivery, host: Option<&str>, group: Group, count: usize) {
    let status = group
        .enhanced_status
        .map(|[class, subject, detail]| format!("{class}.{subject}.{detail}"));
    let size_limit = group.reason.and_then(|reason| {
        if let DeliveryReason::SizeLimit(limit) = reason {
            Some(limit)
        } else {
            None
        }
    });
    tracing::info!(
        event = "relay.attempt",
        submission_id = %delivery.submission_id,
        job_id = %delivery.job_id,
        attempt_id = %delivery.attempt_id,
        destination_domain = %delivery.destination,
        mx_host = host,
        outcome = group.outcome,
        stage = group.stage.map(ReplyStage::as_str),
        smtp_code = group.smtp_code,
        enhanced_status = status.as_deref(),
        reason = group.reason.map(DeliveryReason::as_str),
        smtp_size_limit = size_limit,
        recipient_count = count,
        delivery_uncertain = group.outcome == "unconfirmed",
        "Relay delivery outcome"
    );
}

impl From<&RecipientOutcome> for Group {
    fn from(outcome: &RecipientOutcome) -> Self {
        let (name, failure) = match outcome {
            RecipientOutcome::Accepted => {
                return Self {
                    outcome: "accepted_by_remote",
                    stage: Some(ReplyStage::FinalReply),
                    smtp_code: Some(250),
                    enhanced_status: None,
                    reason: None,
                };
            }
            RecipientOutcome::Temporary(failure) => ("temporary_failed", failure),
            RecipientOutcome::Permanent(failure) => ("confirmed_failed", failure),
            RecipientOutcome::Unconfirmed(failure) => ("unconfirmed", failure),
        };
        Self {
            outcome: name,
            stage: Some(failure.stage),
            smtp_code: failure.smtp_code,
            enhanced_status: failure.enhanced_status,
            reason: Some(failure.reason),
        }
    }
}
