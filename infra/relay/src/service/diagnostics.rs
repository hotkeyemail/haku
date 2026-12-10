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
        stage = group.stage.map(stage_name),
        smtp_code = group.smtp_code,
        enhanced_status = status.as_deref(),
        reason = group.reason.map(reason_name),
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

fn stage_name(stage: ReplyStage) -> &'static str {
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
        DeliveryReason::StartTlsUnavailable => "start_tls_unavailable",
        DeliveryReason::CertificateNameMismatch => "certificate_name_mismatch",
        DeliveryReason::CertificateInvalid => "certificate_invalid",
        DeliveryReason::TlsFailed => "tls_failed",
        DeliveryReason::AuthenticationFailed => "authentication_failed",
        DeliveryReason::AuthenticationUnavailable => "authentication_unavailable",
        DeliveryReason::SizeLimit(_) => "size_limit",
        DeliveryReason::EightBitMimeUnavailable => "eight_bit_mime_unavailable",
        DeliveryReason::MessageLengthMismatch => "message_length_mismatch",
        DeliveryReason::MessageMissingFinalCrlf => "message_missing_final_crlf",
        DeliveryReason::MessageBareLineEnding => "message_bare_line_ending",
        DeliveryReason::HandoffDenied => "handoff_denied",
        DeliveryReason::Cancelled => "cancelled",
    }
}
