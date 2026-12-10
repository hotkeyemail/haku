//! Diagnostics shared by every kind of Job claim.

/// Reports a claim that stopped being Worker's, within the Job's span.
pub(crate) fn log_claim_lost(stage: &str, stopped_before_handoff: bool) {
    tracing::warn!(
        event = "job.claim_lost",
        stage,
        stopped_before_handoff,
        "lost the claim on a Job"
    );
}
