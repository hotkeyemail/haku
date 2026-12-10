//! Reports Sending Activation verdicts that Worker makes against its loaded connections.

use haku_jobs::activation::{ActivationRegistryError, ActivationVerifier, Verdict, Verification};

/// Verifies activations and logs each new verdict, so a restart with a changed secret is visible.
pub(crate) async fn refresh(
    verifier: &mut ActivationVerifier,
) -> Result<(), ActivationRegistryError> {
    for verdict in verifier.refresh().await? {
        log_verdict(&verdict);
    }
    Ok(())
}

pub(crate) fn log_verdict(verdict: &Verdict) {
    if verdict.verification == Verification::Ready {
        log_verified(verdict);
    } else {
        log_not_ready(verdict);
    }
}

fn log_verified(verdict: &Verdict) {
    tracing::info!(
        event = "sending.activation_verified",
        instance_id = %verdict.instance_id,
        domain = %verdict.domain,
        activation_generation = verdict.activation_generation,
        connection = %verdict.connection,
        verification = verdict.verification.as_str(),
        "verified a Sending Activation"
    );
}

fn log_not_ready(verdict: &Verdict) {
    tracing::warn!(
        event = "sending.activation_not_ready",
        instance_id = %verdict.instance_id,
        domain = %verdict.domain,
        activation_generation = verdict.activation_generation,
        connection = %verdict.connection,
        verification = verdict.verification.as_str(),
        "a Sending Activation no longer matches the loaded configuration"
    );
}
