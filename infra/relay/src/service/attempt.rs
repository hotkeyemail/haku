//! Try the checked candidates and stream the prepared Message into one SMTP exchange.

use std::{future::ready, io};

use axum::body::Body;
use futures_util::TryStreamExt;
use haku_delivery::{
    DeliveryBatch, DeliveryFailure, DeliveryReason, RecipientOutcome, direct_smtp::CandidateOutcome,
};
use haku_telemetry::redact::ReplyStage;
use tokio::io::AsyncRead;
use tokio_util::{io::StreamReader, sync::CancellationToken};

use super::{Relay, diagnostics, request::Delivery};
use crate::destination::{Candidate, Failure, dns::Resolver, random::Source};

impl<R: Resolver, S: Source> Relay<R, S> {
    pub(super) async fn attempt(&self, delivery: &Delivery, body: Body) -> Vec<RecipientOutcome> {
        let count = delivery.envelope.expose().recipients.len();
        let candidates = match self.policy.candidates(&delivery.destination).await {
            Err(failure) => {
                let outcomes = vec![destination_outcome(failure); count];
                diagnostics::completed(delivery, None, &outcomes);
                return outcomes;
            }
            Ok(candidates) => candidates,
        };
        let mut message = StreamReader::new(body.into_data_stream().map_err(io::Error::other));
        let (host, outcomes) = self
            .try_candidates(&candidates, delivery, &mut message)
            .await;
        diagnostics::completed(delivery, host, &outcomes);
        outcomes
    }

    async fn try_candidates<'a>(
        &self,
        candidates: &'a [Candidate],
        delivery: &Delivery,
        message: &mut (dyn AsyncRead + Unpin + Send),
    ) -> (Option<&'a str>, Vec<RecipientOutcome>) {
        let mut failures = CandidateFailures::default();
        let cancellation = CancellationToken::new();
        let envelope = delivery.envelope.expose();
        for candidate in candidates {
            let batch = DeliveryBatch {
                envelope_sender: envelope.sender.as_ref(),
                recipients: &envelope.recipients,
                message,
                message_length: delivery.length,
                has_8bit_body: delivery.has_8bit_body,
                // The exact-length DATA writer has read HTTP end-of-body when it asks.
                handoff_permission: Box::new(|_accepted| Box::pin(ready(true))),
                cancellation: &cancellation,
            };
            let host = candidate.server_name();
            match self.smtp.deliver(candidate.address(), host, batch).await {
                CandidateOutcome::Recipients(outcomes) => return (Some(host), outcomes),
                CandidateOutcome::Incompatible(failure) => {
                    failures.incompatible = Some((host, RecipientOutcome::Permanent(failure)));
                }
                CandidateOutcome::Unavailable(outcome) => failures.unavailable(host, outcome),
            }
        }
        let (host, outcome) = failures.finish();
        (host, vec![outcome; envelope.recipients.len()])
    }
}

#[derive(Default)]
struct CandidateFailures<'a> {
    incompatible: Option<(&'a str, RecipientOutcome)>,
    unavailable: Option<(&'a str, RecipientOutcome)>,
}

impl<'a> CandidateFailures<'a> {
    fn unavailable(&mut self, host: &'a str, outcome: RecipientOutcome) {
        let outcome = match outcome {
            RecipientOutcome::Temporary(mut failure) if failure.stage == ReplyStage::Tls => {
                if !matches!(failure.enhanced_status, Some([4, _, _])) {
                    failure.enhanced_status = Some([4, 7, 0]);
                }
                RecipientOutcome::Temporary(failure)
            }
            RecipientOutcome::Accepted
            | RecipientOutcome::Temporary(_)
            | RecipientOutcome::Permanent(_)
            | RecipientOutcome::Unconfirmed(_) => {
                if self.unavailable.is_some() {
                    return;
                }
                destination_outcome(Failure::AllCandidatesFailed)
            }
        };
        self.unavailable = Some((host, outcome));
    }

    fn finish(self) -> (Option<&'a str>, RecipientOutcome) {
        if let Some((host, outcome)) = self.unavailable.or(self.incompatible) {
            (Some(host), outcome)
        } else {
            (None, destination_outcome(Failure::AllCandidatesFailed))
        }
    }
}

fn destination_outcome(failure: Failure) -> RecipientOutcome {
    let (reason, enhanced_status) = match failure {
        Failure::DnsUnavailable => (DeliveryReason::DnsUnavailable, [4, 4, 3]),
        Failure::NoSuchDomain => (DeliveryReason::NoSuchDomain, [5, 1, 2]),
        Failure::NullMx => (DeliveryReason::NullMx, [5, 1, 10]),
        Failure::NoUsableAddress => (DeliveryReason::NoUsableAddress, [5, 1, 2]),
        Failure::NoAddressForFamily => (DeliveryReason::NoAddressForFamily, [5, 1, 2]),
        Failure::DestinationNotPublic => (DeliveryReason::DestinationNotPublic, [5, 1, 2]),
        Failure::AllCandidatesFailed => (DeliveryReason::AllCandidatesFailed, [4, 4, 1]),
    };
    let diagnostic = DeliveryFailure {
        stage: ReplyStage::Connect,
        reason,
        smtp_code: None,
        enhanced_status: Some(enhanced_status),
        smtp_reply_summary: None,
    };
    if failure.is_permanent() {
        RecipientOutcome::Permanent(diagnostic)
    } else {
        RecipientOutcome::Temporary(diagnostic)
    }
}
