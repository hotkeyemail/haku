//! Registry dependencies for Submission acceptance.

use haku_core::submission::SubmissionRejection;
use haku_jobs::activation::{Readiness, readiness};
use haku_storage::InstanceId;
use sqlx::PgPool;
use uuid::Uuid;

use super::dependency_failed;
use crate::dkim::signing::ConnectionKind;

/// Consumes the verifier's published readiness and resolves the active connection kind.
pub(super) async fn connection_kind(
    registry: &PgPool,
    instance: InstanceId,
    domain: &str,
) -> Result<ConnectionKind, SubmissionRejection> {
    let owner = Uuid::from(instance);
    match readiness(registry, domain, owner)
        .await
        .map_err(|_cause| dependency_failed("read_sending_activation"))?
    {
        Readiness::Ready => {}
        Readiness::NoActivation => return Err(SubmissionRejection::NoActivation),
        Readiness::NotVerified => return Err(SubmissionRejection::NotVerified),
        Readiness::MissingConnection => return Err(SubmissionRejection::MissingConnection),
        Readiness::SettingsMismatch => return Err(SubmissionRejection::SettingsMismatch),
        Readiness::SecretMismatch => return Err(SubmissionRejection::SecretMismatch),
    }
    let kind: String = sqlx::query_scalar(
        "SELECT a.connection_kind::text
         FROM domain_routes r
         JOIN sending_activations a ON a.domain = r.domain AND a.instance_id = r.instance_id
         WHERE r.domain = $1 AND r.instance_id = $2",
    )
    .bind(domain)
    .bind(owner)
    .fetch_optional(registry)
    .await
    .map_err(|_cause| dependency_failed("read_connection_kind"))?
    .ok_or(SubmissionRejection::NoActivation)?;
    match kind.as_str() {
        "external_smtp" => Ok(ConnectionKind::ExternalSmtp),
        "haku_relay" => Ok(ConnectionKind::HakuRelay),
        _ => Err(dependency_failed("decode_connection_kind")),
    }
}

/// Opens an Outbox flag or reuses its currently open version.
pub(super) async fn flag(
    registry: &PgPool,
    instance: InstanceId,
    domain: &str,
    closed_through: i64,
) -> Result<i64, SubmissionRejection> {
    // Allocate under the row lock so the publisher's conditional clear cannot clear a reopened flag,
    // even if it closed the old version in SQLite and has yet to clear it in PostgreSQL.
    sqlx::query_scalar(
        "INSERT INTO instance_outbox_flags AS flags (instance_id, flagged_at)
         SELECT instance_id, clock_timestamp() FROM domain_routes
         WHERE domain = $1 AND instance_id = $2
         ON CONFLICT (instance_id) DO UPDATE SET
             version = CASE WHEN flags.flagged_at IS NULL OR flags.version <= $3
                            THEN nextval('outbox_flag_version') ELSE flags.version END,
             flagged_at = CASE WHEN flags.flagged_at IS NULL OR flags.version <= $3
                               THEN clock_timestamp() ELSE flags.flagged_at END
         RETURNING version",
    )
    .bind(domain)
    .bind(Uuid::from(instance))
    .bind(closed_through)
    .fetch_optional(registry)
    .await
    .map_err(|_cause| dependency_failed("open_outbox_flag"))?
    .ok_or(SubmissionRejection::NoActivation)
}
