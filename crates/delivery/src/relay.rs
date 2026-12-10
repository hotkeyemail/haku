//! Shared constants and response schema for the Worker-to-Relay HTTP contract.

use serde::{Deserialize, Serialize};

use crate::RecipientOutcome;

/// POST path for a single delivery batch.
pub const DELIVERY_PATH: &str = "/deliver";
/// HTTP status reserved exclusively for saturation before SMTP begins.
pub const SATURATION_STATUS: u16 = 429;
/// Maximum recipients in one Relay batch.
pub const MAX_RECIPIENTS: usize = 100;
/// Maximum combined size of the Relay envelope and correlation header lines.
pub const MAX_ENVELOPE_BYTES: usize = 32 * 1024;
/// Additional bytes allowed for headers added during Message preparation.
pub const PREPARED_MESSAGE_OVERHEAD: u64 = 8 * 1024;

/// Envelope sender address, or `<>` for the null reverse-path.
pub const ENVELOPE_SENDER_HEADER: &str = "x-haku-envelope-sender";
/// Destination domain shared by all recipients.
pub const DESTINATION_DOMAIN_HEADER: &str = "x-haku-destination-domain";
/// Comma-separated recipient addresses in delivery order.
pub const RECIPIENTS_HEADER: &str = "x-haku-recipients";
/// Whether the Message requires 8BITMIME, as `true` or `false`.
pub const EIGHT_BIT_BODY_HEADER: &str = "x-haku-8bit-body";
/// Opaque identifier of the originating Submission.
pub const SUBMISSION_ID_HEADER: &str = "x-haku-submission-id";
/// Opaque identifier of the Job.
pub const JOB_ID_HEADER: &str = "x-haku-job-id";
/// Opaque identifier of this delivery attempt.
pub const ATTEMPT_ID_HEADER: &str = "x-haku-attempt-id";

/// Result of a completed Relay attempt, sent as JSON with HTTP 200.
#[derive(Debug, Deserialize, Serialize)]
pub struct DeliveryResponse {
    /// The attempt identifier exactly as supplied in the request.
    pub attempt_id: String,
    /// One outcome per recipient, in request order.
    pub outcomes: Vec<RecipientOutcome>,
}
