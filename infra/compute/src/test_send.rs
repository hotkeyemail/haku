//! Prepares, queues and releases isolated Test Send Message Objects.

use std::{io::ErrorKind, sync::Arc};

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use haku_contract::{PrepareTestSendRequest, TestSendId};
use haku_storage::DkimMode;
use sqlx::{Postgres, Transaction, types::Json as SqlJson};
use uuid::Uuid;

use crate::{Compute, internal_error_caused_by};

/// An unclaimed test should finish with a diagnostic even if Worker was offline for a long time.
const QUEUE_LIFETIME_SECONDS: i32 = 15 * 60;
/// The same Domain lock key is used by all Compute processes that enqueue Test Sends.
const TEST_SEND_LOCK_NAMESPACE: i64 = 148;
/// A fixed 7-bit body, with a leading dot to exercise the same DATA escaping as regular mail.
const TEST_BODY: &str = "This is a Haku Test Send.\r\n.No reply is needed.";
/// RFC 5321 §4.1.1.4 requires the final CRLF to be present in the prepared bytes.
const CRLF: &str = "\r\n";

pub(crate) async fn prepare(
    State(compute): State<Arc<Compute>>,
    request: Result<Json<PrepareTestSendRequest>, JsonRejection>,
) -> Result<Response, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    if !request.domain.eq_ignore_ascii_case(request.from.domain()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let test_id = request.test_id;
    match queue(&compute, request).await {
        Ok(None) => Ok((StatusCode::ACCEPTED, Json(TestSendId { test_id })).into_response()),
        Ok(Some(test_id)) => {
            Ok((StatusCode::CONFLICT, Json(TestSendId { test_id })).into_response())
        }
        Err(status) => Err(status),
    }
}

/// One registry transaction reserves the Domain and publishes the Job after the file is durable.
async fn queue(
    compute: &Compute,
    request: PrepareTestSendRequest,
) -> Result<Option<Uuid>, StatusCode> {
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
        return Err(StatusCode::PRECONDITION_FAILED);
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
) -> Result<(), StatusCode> {
    let credential = compute
        .databases
        .mail_account_credential(owner.into(), &request.from)
        .await
        .map_err(|error| internal_error_caused_by("cannot read the sending Mail Account", error))?
        .ok_or(StatusCode::NOT_FOUND)?;
    let dkim = compute
        .databases
        .dkim_domain(owner.into(), request.from.domain())
        .await
        .map_err(|error| internal_error_caused_by("cannot read the Domain's DKIM mode", error))?;
    if dkim.mode == DkimMode::HakuManaged {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    reserve_result(tx, request, owner).await?;
    let timestamp: i64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::bigint")
        .fetch_one(&mut **tx)
        .await
        .map_err(|error| registry_error(&error))?;
    let bytes = message(request, timestamp);
    let key = compute
        .test_message_storage
        .put(owner.into(), bytes.as_bytes())
        .await
        .map_err(|error| internal_error_caused_by("cannot store the Test Send Message", error))?;
    let size = i64::try_from(bytes.len())
        .map_err(|error| internal_error_caused_by("cannot encode Test Send size", error))?;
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
) -> Result<(), StatusCode> {
    let inserted = sqlx::query(
        "INSERT INTO test_send_results (test_id, domain, instance_id, connection_name,
                    connection_kind, connection_settings, starting_activation_generation)
         SELECT $1, $2, $3, $4, 'external_smtp', catalog.connections -> $4, a.activation_generation
         FROM sending_catalog AS catalog
         LEFT JOIN sending_activations AS a ON a.domain = $2 AND a.instance_id = $3
         WHERE catalog.connections -> $4 ->> 'kind' = 'external_smtp'",
    )
    .bind(request.test_id)
    .bind(request.from.domain())
    .bind(owner)
    .bind(&request.connection)
    .execute(&mut **tx)
    .await
    .map_err(|error| registry_error(&error))?;
    if inserted.rows_affected() != 1 {
        return Err(StatusCode::PRECONDITION_FAILED);
    }
    Ok(())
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
         Content-Transfer-Encoding: 7bit{CRLF}{CRLF}{TEST_BODY}{CRLF}"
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
