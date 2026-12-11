//! Prepares, queues and releases isolated Test Send Message Objects.

use std::{io::ErrorKind, sync::Arc};

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use haku_contract::{PrepareTestSendRequest, TestSendErrorResponse, TestSendId};
use haku_core::submission::SubmissionRejection;
use haku_protocol::submission::prepare_submission;
use sqlx::{Postgres, Transaction, types::Json as SqlJson};
use uuid::Uuid;

use crate::{Compute, dkim::signing::ConnectionKind, internal_error_caused_by};

/// An unclaimed test should finish with a diagnostic even if Worker was offline for a long time.
const QUEUE_LIFETIME_SECONDS: i32 = 15 * 60;
/// The same Domain lock key is used by all Compute processes that enqueue Test Sends.
const TEST_SEND_LOCK_NAMESPACE: i64 = 148;
/// A fixed 7-bit body, with a leading dot to exercise the same DATA escaping as regular mail.
const TEST_BODY: &str = "This is a Haku Test Send.\r\n.No reply is needed.";
/// Separates RFC 5322 header fields and the body.
const CRLF: &str = "\r\n";

/// Why a Test Send was not queued.
pub(crate) enum Refusal {
    /// The status alone describes the refusal.
    Status(StatusCode),
    /// The Test Send Message could not be prepared.
    Preparation(SubmissionRejection),
}

impl From<StatusCode> for Refusal {
    fn from(status: StatusCode) -> Self {
        Self::Status(status)
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        match self {
            Self::Status(status) => status.into_response(),
            Self::Preparation(reason) => (
                if reason == SubmissionRejection::TooLarge {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else if reason == SubmissionRejection::BareLineEnding {
                    StatusCode::UNPROCESSABLE_ENTITY
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                },
                Json(TestSendErrorResponse {
                    error: reason.as_str().to_owned(),
                }),
            )
                .into_response(),
        }
    }
}

pub(crate) async fn prepare(
    State(compute): State<Arc<Compute>>,
    request: Result<Json<PrepareTestSendRequest>, JsonRejection>,
) -> Result<Response, Refusal> {
    // JSON rejection details can echo the rejected input, so only the status is returned.
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    if !request.domain.eq_ignore_ascii_case(request.from.domain()) {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let test_id = request.test_id;
    match queue(&compute, request).await {
        Ok(None) => Ok((StatusCode::ACCEPTED, Json(TestSendId { test_id })).into_response()),
        Ok(Some(test_id)) => {
            Ok((StatusCode::CONFLICT, Json(TestSendId { test_id })).into_response())
        }
        Err(refusal) => Err(refusal),
    }
}

/// One registry transaction reserves the Domain and publishes the Job after the file is durable.
async fn queue(
    compute: &Compute,
    request: PrepareTestSendRequest,
) -> Result<Option<Uuid>, Refusal> {
    let domain = request.from.domain();
    let mut tx = compute
        .registry
        .begin()
        .await
        .map_err(|error| registry_error(&error))?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, $2))")
        .bind(domain)
        .bind(TEST_SEND_LOCK_NAMESPACE)
        .execute(&mut *tx)
        .await
        .map_err(|error| registry_error(&error))?;
    let owner: Uuid = sqlx::query_scalar::<_, Option<Uuid>>("SELECT lock_sending_domain($1)")
        .bind(domain)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| registry_error(&error))?
        .ok_or(StatusCode::NOT_FOUND)?;

    if owner != request.expected_instance_id {
        return Err(StatusCode::PRECONDITION_FAILED.into());
    }
    if let Some(existing_id) = existing_test(&mut tx, &request, owner).await? {
        return Ok((existing_id != request.test_id).then_some(existing_id));
    }

    store_job(compute, &mut tx, &request, owner).await?;
    tx.commit().await.map_err(|error| registry_error(&error))?;
    tracing::info!(
        event = "sending.test_queued",
        test_id = %request.test_id,
        instance_id = %owner,
        "queued Test Send"
    );
    Ok(None)
}

async fn store_job(
    compute: &Compute,
    tx: &mut Transaction<'_, Postgres>,
    request: &PrepareTestSendRequest,
    owner: Uuid,
) -> Result<(), Refusal> {
    let credential = compute
        .databases
        .mail_account_credential(owner.into(), &request.from)
        .await
        .map_err(|error| internal_error_caused_by("cannot read the sending Mail Account", error))?
        .ok_or(StatusCode::NOT_FOUND)?;
    let connection = reserve_result(tx, request, owner).await?;
    let timestamp: i64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::bigint")
        .fetch_one(&mut **tx)
        .await
        .map_err(|error| registry_error(&error))?;
    let source = message(request, timestamp);
    let prepared =
        prepare_submission(&request.from, source.as_bytes(), b"").map_err(Refusal::Preparation)?;
    let bytes = compute
        .prepare_outbound_message(
            owner.into(),
            request.from.domain(),
            source.len(),
            prepared,
            connection,
        )
        .await
        .map_err(Refusal::Preparation)?
        .bytes;
    let size = i64::try_from(bytes.len())
        .map_err(|error| internal_error_caused_by("cannot encode Test Send size", error))?;
    let key = compute
        .test_message_storage
        .put(owner.into(), &bytes)
        .await
        .map_err(|error| internal_error_caused_by("cannot store the Test Send Message", error))?;
    sqlx::query(
        "INSERT INTO jobs (job_id, instance_id, domain, mail_account_id, test_id, message_object,
                           message_size, envelope_sender, recipients, expires_at)
         VALUES ($1, $2, $3, $4, $1, $5, $6, $7, $8,
                 clock_timestamp() + make_interval(secs => $9::int))",
    )
    .bind(request.test_id)
    .bind(owner)
    .bind(request.from.domain())
    .bind(credential.id.as_str())
    .bind(key.as_str())
    .bind(size)
    .bind(request.from.as_str())
    .bind(SqlJson([request.to.as_str()]))
    .bind(QUEUE_LIFETIME_SECONDS)
    .execute(&mut **tx)
    .await
    .map_err(|error| registry_error(&error))?;
    Ok(())
}

async fn existing_test(
    tx: &mut Transaction<'_, Postgres>,
    request: &PrepareTestSendRequest,
    owner: Uuid,
) -> Result<Option<Uuid>, StatusCode> {
    let domain = request.from.domain();
    let existing = sqlx::query_as::<_, (Uuid, Uuid, String)>(
        "SELECT test_id, instance_id, domain FROM test_send_results
         WHERE test_id = $1 OR (domain = $2 AND state IN ('queued', 'running'))
         ORDER BY (test_id = $1) DESC LIMIT 1",
    )
    .bind(request.test_id)
    .bind(domain)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| registry_error(&error))?;
    let Some((id, existing_owner, existing_domain)) = existing else {
        return Ok(None);
    };
    if id == request.test_id && (existing_owner != owner || existing_domain != domain) {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(Some(id))
}

async fn reserve_result(
    tx: &mut Transaction<'_, Postgres>,
    request: &PrepareTestSendRequest,
    owner: Uuid,
) -> Result<ConnectionKind, StatusCode> {
    let inserted: Option<String> = sqlx::query_scalar(
        "INSERT INTO test_send_results (test_id, domain, instance_id, connection_name,
                    connection_kind, connection_settings, starting_activation_generation)
         SELECT $1, $2, $3, $4, (catalog.connections -> $4 ->> 'kind')::sending_connection_kind,
                catalog.connections -> $4, a.activation_generation
         FROM sending_catalog AS catalog
         LEFT JOIN sending_activations AS a ON a.domain = $2 AND a.instance_id = $3
         WHERE catalog.connections -> $4 ->> 'kind' IN ('external_smtp', 'haku_relay')
         RETURNING connection_kind::text",
    )
    .bind(request.test_id)
    .bind(request.from.domain())
    .bind(owner)
    .bind(&request.connection)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| registry_error(&error))?;
    match inserted.as_deref() {
        Some("external_smtp") => Ok(ConnectionKind::ExternalSmtp),
        Some("haku_relay") => Ok(ConnectionKind::HakuRelay),
        _ => Err(StatusCode::PRECONDITION_FAILED),
    }
}

fn message(request: &PrepareTestSendRequest, timestamp: i64) -> String {
    let date = mail_parser::DateTime::from_timestamp(timestamp).to_rfc822();
    let PrepareTestSendRequest {
        test_id, from, to, ..
    } = request;
    let domain = from.domain();
    format!(
        "From: <{from}>{CRLF}To: <{to}>{CRLF}Date: {date}{CRLF}\
         Message-ID: <{test_id}@{domain}>{CRLF}Subject: Haku Test Send{CRLF}\
         MIME-Version: 1.0{CRLF}Content-Type: text/plain; charset=us-ascii{CRLF}\
         Content-Transfer-Encoding: 7bit{CRLF}{CRLF}{TEST_BODY}"
    )
}

pub(crate) async fn release(
    State(compute): State<Arc<Compute>>,
    Json(TestSendId { test_id }): Json<TestSendId>,
) -> Result<StatusCode, StatusCode> {
    let object = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT instance_id, message_object FROM jobs
         WHERE test_id = $1 AND completed_at IS NOT NULL AND message_object IS NOT NULL",
    )
    .bind(test_id)
    .fetch_optional(&compute.registry)
    .await
    .map_err(|error| registry_error(&error))?;
    if let Some((instance, key)) = object {
        let path = compute.test_message_storage.object_path(
            instance.into(),
            &key.parse()
                .map_err(|error| internal_error_caused_by("invalid Test Send object key", error))?,
        );
        remove_object(&path)
            .await
            .map_err(|error| internal_error_caused_by("cannot release Test Send object", error))?;
        sqlx::query(
            "UPDATE jobs SET message_object = NULL, message_size = NULL
             WHERE test_id = $1 AND instance_id = $2 AND completed_at IS NOT NULL",
        )
        .bind(test_id)
        .bind(instance)
        .execute(&compute.registry)
        .await
        .map_err(|error| registry_error(&error))?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_object(path: &std::path::Path) -> std::io::Result<()> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let directory = path
        .parent()
        .expect("a Message Object has an Instance directory");
    match tokio::fs::File::open(directory).await {
        Ok(directory) => directory.sync_all().await,
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn registry_error(error: &sqlx::Error) -> StatusCode {
    // PostgreSQL diagnostics can contain the inserted row, including envelope addresses.
    tracing::error!(
        event = "sending.test_registry_failed",
        sqlstate = error
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .as_deref(),
        "Test Send registry operation failed"
    );
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod tests {
    use axum::{
        Json,
        body::{Body, to_bytes},
        extract::{FromRequest, Request, State},
        http::{StatusCode, header::CONTENT_TYPE},
        response::{IntoResponse, Response},
    };
    use haku_contract::PrepareTestSendRequest;
    use haku_storage::{DkimMode, InstanceId, NewSelector};
    use sqlx::postgres::PgPoolOptions;
    use uuid::Uuid;

    use super::prepare;

    async fn answer(response: Response) -> anyhow::Result<(StatusCode, Vec<u8>)> {
        let status = response.status();
        let body = to_bytes(response.into_body(), 4096).await?;
        Ok((status, body.to_vec()))
    }

    #[tokio::test]
    async fn haku_managed_dkim_without_a_kek_is_temporarily_refused() -> anyhow::Result<()> {
        let Ok(url) = std::env::var("HAKU_TEST_REGISTRY_URL") else {
            return Ok(());
        };
        let (_directory, compute) = crate::delivery::tests::test_compute(1024).await?;
        let mut compute = std::sync::Arc::into_inner(compute).expect("the only handle");
        // The temporary catalog is visible only to this endpoint's registry connection.
        compute.registry = PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await?;
        sqlx::raw_sql(
            r#"CREATE TEMP TABLE sending_catalog (LIKE public.sending_catalog INCLUDING ALL);
               INSERT INTO sending_catalog (connections, assignments, refreshed_at, worker_id)
               VALUES ('{"provider":{"kind":"external_smtp"}}', '{}', now(), gen_random_uuid());"#,
        )
        .execute(&compute.registry)
        .await?;
        let owner = Uuid::new_v4();
        let instance = InstanceId::from(owner);
        let domain = format!("dkim-{}.example.test", owner.simple());
        let from: haku_core::email_address::EmailAddress = format!("sender@{domain}").parse()?;
        compute
            .databases
            .create_mail_account(instance, &from, "hash")
            .await?;
        let selector = NewSelector {
            name: "mail".to_owned(),
            public_key_spki_der: vec![1; 32],
            private_key_nonce: vec![2; 12],
            private_key_ciphertext: vec![3; 64],
            kek_id: "kek".to_owned(),
        };
        compute
            .databases
            .dkim_stage(instance, &domain, &selector, 1)
            .await?;
        compute
            .databases
            .dkim_activate(instance, &domain, "mail", "kek", 2, 0)
            .await?;
        compute
            .databases
            .dkim_set_mode(instance, &domain, DkimMode::HakuManaged, "kek", 3, 0)
            .await?;
        sqlx::query("INSERT INTO instances (id) VALUES ($1)")
            .bind(owner)
            .execute(&compute.registry)
            .await?;
        sqlx::query("INSERT INTO domains (name, instance_id) VALUES ($1, $2)")
            .bind(&domain)
            .bind(owner)
            .execute(&compute.registry)
            .await?;
        let registry = compute.registry.clone();

        let request = PrepareTestSendRequest {
            test_id: Uuid::new_v4(),
            expected_instance_id: owner,
            domain: domain.clone(),
            from,
            to: "recipient@example.net".parse()?,
            connection: "provider".to_owned(),
        };
        let response = prepare(State(std::sync::Arc::new(compute)), Ok(Json(request)))
            .await
            .into_response();
        let (status, body) = answer(response).await?;

        sqlx::query("DELETE FROM domains WHERE name = $1")
            .bind(&domain)
            .execute(&registry)
            .await?;
        sqlx::query("DELETE FROM instances WHERE id = $1")
            .bind(owner)
            .execute(&registry)
            .await?;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body)?,
            serde_json::json!({"error": "dkim_kek_missing"})
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_rejected_request_body_carries_no_refusal_code() -> anyhow::Result<()> {
        let (_directory, compute) = crate::delivery::tests::test_compute(1024).await?;
        let request = Request::builder()
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let rejection = Json::<PrepareTestSendRequest>::from_request(request, &()).await;
        let rejection = rejection.expect_err("an empty object is not a request");

        let response = prepare(State(compute), Err(rejection))
            .await
            .into_response();

        assert_eq!(
            answer(response).await?,
            (StatusCode::UNPROCESSABLE_ENTITY, Vec::new())
        );
        Ok(())
    }
}
