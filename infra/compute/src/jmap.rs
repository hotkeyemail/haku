//! Edge's JMAP operations: the session, API requests and blob downloads.
//!
//! Edge passes each client request whole, with the client's `Authorization`
//! value in [`MAIL_AUTHORIZATION_HEADER`]. Compute signs the client in with
//! HTTP Basic and the mail account's credentials, then executes the request
//! against that mail account's instance only.

mod concurrency;
mod credential_cache;

pub(crate) use credential_cache::{CredentialCache, KEY_LENGTH as CREDENTIAL_CACHE_KEY_LENGTH};
mod events;
mod methods;

pub(crate) use concurrency::ConcurrencyLimits;
pub(crate) use events::event_source;

use std::sync::Arc;

use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine;
use haku_contract::{JMAP_BASIC_CHALLENGE, JMAP_ORIGIN_HEADER, MAIL_AUTHORIZATION_HEADER};
use haku_core::email_address::EmailAddress;
use haku_protocol::jmap::{
    Limits,
    email::{part_content, split_blob_id},
    request::{RequestError, parse_request},
    session::Session,
};
use haku_storage::{InstanceId, MailAccountCredential, MailAccountId, MessageObjectKey};
use http_body_util::LengthLimitError;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::{
    Compute, MAX_MAIL_PASSWORD_LENGTH, access::verify_password, internal_error,
    internal_error_caused_by,
};

/// The limits Compute enforces and the session advertises.
pub(crate) const LIMITS: Limits = Limits::DEFAULT;

/// The mail account a request signed in as.
#[derive(Clone, Debug)]
struct SignedIn {
    instance_id: InstanceId,
    mail_account_id: MailAccountId,
    address: EmailAddress,
}

pub(crate) async fn session(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    let origin = headers
        .get(JMAP_ORIGIN_HEADER)
        .and_then(|origin| origin.to_str().ok())
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
    let session = Session {
        origin,
        username: signed_in.address.as_str(),
        account_id: signed_in.mail_account_id.as_str(),
        limits: &LIMITS,
    };
    Ok(no_store(Json(session.to_json()).into_response()))
}

pub(crate) async fn api(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    api_for(&compute, &signed_in, &headers, body).await
}

async fn api_for(
    compute: &Compute,
    signed_in: &SignedIn,
    headers: &HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let _permit = compute
        .jmap_concurrency
        .acquire_request(signed_in.instance_id, &signed_in.mail_account_id)
        .ok_or_else(|| {
            limit_exceeded(
                StatusCode::TOO_MANY_REQUESTS,
                "maxConcurrentRequests",
                "the request exceeds the server's maxConcurrentRequests limit",
            )
        })?;
    // Requiring JSON makes a cross-origin request preflight, so a page on
    // another origin cannot use a browser's remembered Basic credentials.
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Ok(problem_response(
            StatusCode::BAD_REQUEST,
            RequestError::NotJson.problem(),
        ));
    }
    if declared_content_length(headers).is_some_and(|len| len > LIMITS.max_size_request) {
        return Ok(problem_response(
            StatusCode::BAD_REQUEST,
            RequestError::Limit("maxSizeRequest").problem(),
        ));
    }
    let limit = usize::try_from(LIMITS.max_size_request).unwrap_or(usize::MAX);
    let bytes = to_bytes(body, limit.saturating_add(1))
        .await
        .map_err(|body_error| body_read_error(&body_error))?;
    let request = match parse_request(&bytes, &LIMITS) {
        Ok(request) => request,
        Err(error) => return Ok(problem_response(StatusCode::BAD_REQUEST, error.problem())),
    };
    let mail = methods::Reader {
        compute: Some(compute),
        databases: &compute.databases,
        message_storage: &compute.message_storage,
        registry: Some(&compute.registry),
        instance_id: signed_in.instance_id,
        mail_account_id: &signed_in.mail_account_id,
        limits: &LIMITS,
    };
    let session_state = Session {
        origin: "",
        username: signed_in.address.as_str(),
        account_id: signed_in.mail_account_id.as_str(),
        limits: &LIMITS,
    }
    .state();
    let response = methods::execute(&mail, request, session_state).await;
    Ok(no_store(Json(response).into_response()))
}

/// The media type the client wants the blob served as (RFC 8620 section 6.2).
#[derive(Debug, Deserialize)]
pub(crate) struct DownloadQuery {
    #[serde(rename = "type")]
    media_type: Option<String>,
}

pub(crate) async fn download(
    State(compute): State<Arc<Compute>>,
    Path((account_id, blob_id, name)): Path<(String, String, String)>,
    Query(query): Query<DownloadQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    let not_found = || StatusCode::NOT_FOUND.into_response();
    if account_id != signed_in.mail_account_id.as_str() {
        return Err(not_found());
    }
    let (message_blob, part) = split_blob_id(&blob_id);
    let key: MessageObjectKey = message_blob.parse().map_err(|_invalid_key| not_found())?;
    let owned = if part.is_some() {
        compute
            .databases
            .mail_account_has_message_object(
                signed_in.instance_id,
                &signed_in.mail_account_id,
                &key,
            )
            .await
            .map_err(|cause| {
                internal_error_caused_by("cannot look up a blob", cause).into_response()
            })?
    } else {
        let now = crate::delivery::received_at().ok_or_else(|| {
            internal_error("system clock is before the Unix epoch").into_response()
        })?;
        compute
            .databases
            .mail_account_has_blob(signed_in.instance_id, &signed_in.mail_account_id, &key, now)
            .await
            .map_err(|cause| {
                internal_error_caused_by("cannot look up a blob", cause).into_response()
            })?
    };
    if !owned {
        return Err(not_found());
    }
    let message = compute
        .message_storage
        .get(signed_in.instance_id, &key)
        .await
        .map_err(|cause| {
            internal_error_caused_by("cannot read a message object", cause).into_response()
        })?;
    let content = match part {
        Some(part) => part_content(&message, part).ok_or_else(not_found)?,
        None => message,
    };
    let media_type = query
        .media_type
        .as_deref()
        .and_then(|media_type| HeaderValue::from_str(media_type).ok())
        .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
    let mut response = content.into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(header::CONTENT_TYPE, media_type);
    if let Ok(disposition) = HeaderValue::from_str(&attachment_disposition(&name)) {
        response_headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    // A blob ID always names the same bytes (RFC 8620 section 6).
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, immutable, max-age=31536000"),
    );
    Ok(response)
}

pub(crate) async fn upload(
    State(compute): State<Arc<Compute>>,
    Path(account_id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    upload_for(&compute, &signed_in, &account_id, &headers, body).await
}

async fn upload_for(
    compute: &Compute,
    signed_in: &SignedIn,
    account_id: &str,
    headers: &HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    if account_id != signed_in.mail_account_id.as_str() {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let _permit = compute
        .jmap_concurrency
        .acquire_upload(signed_in.instance_id, &signed_in.mail_account_id)
        .ok_or_else(|| {
            limit_exceeded(
                StatusCode::TOO_MANY_REQUESTS,
                "maxConcurrentUpload",
                "the upload exceeds the server's maxConcurrentUpload limit",
            )
        })?;
    if declared_content_length(headers).is_some_and(|len| len > LIMITS.max_size_upload) {
        return Err(upload_too_large());
    }
    let limit = usize::try_from(LIMITS.max_size_upload).unwrap_or(usize::MAX);
    let bytes = to_bytes(body, limit.saturating_add(1))
        .await
        .map_err(|_body_error| StatusCode::BAD_REQUEST.into_response())?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > LIMITS.max_size_upload {
        return Err(upload_too_large());
    }
    let media_type = upload_media_type(headers);
    let key = compute
        .message_storage
        .put(signed_in.instance_id, &bytes)
        .await
        .map_err(|cause| {
            internal_error_caused_by("cannot store uploaded blob", cause).into_response()
        })?;
    let uploaded_at = crate::delivery::received_at()
        .ok_or_else(|| internal_error("system clock is before the Unix epoch").into_response())?;
    compute
        .databases
        .record_upload(
            signed_in.instance_id,
            &signed_in.mail_account_id,
            &key,
            size,
            media_type,
            uploaded_at,
        )
        .await
        .map_err(|cause| {
            internal_error_caused_by("cannot record uploaded blob", cause).into_response()
        })?;
    let response = (
        StatusCode::CREATED,
        Json(serde_json::json!({
            "accountId": signed_in.mail_account_id.as_str(),
            "blobId": key.as_str(),
            "type": media_type,
            "size": size,
        })),
    )
        .into_response();
    Ok(no_store(response))
}

fn declared_content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn upload_media_type(headers: &HeaderMap) -> &str {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream")
}

fn problem_response(status: StatusCode, problem: serde_json::Value) -> Response {
    let mut response = (status, Json(problem)).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    response
}

/// Maps a failed request body read to its response.
///
/// A body longer than the limit gets the same `maxSizeRequest` problem as a declared
/// oversize one. Any other read failure is logged server-side and answered without detail.
fn body_read_error(body_error: &axum::Error) -> Response {
    let exceeds_limit = std::error::Error::source(body_error)
        .is_some_and(<dyn std::error::Error>::is::<LengthLimitError>);
    if exceeds_limit {
        return limit_exceeded(
            StatusCode::BAD_REQUEST,
            "maxSizeRequest",
            "the request exceeds the server's maxSizeRequest limit",
        );
    }
    tracing::warn!(event = "jmap.body_unreadable", error = %body_error, "JMAP request body could not be read");
    StatusCode::BAD_REQUEST.into_response()
}

fn limit_exceeded(status: StatusCode, limit: &'static str, detail: &'static str) -> Response {
    problem_response(
        status,
        serde_json::json!({
            "type": "urn:ietf:params:jmap:error:limit",
            "status": status.as_u16(),
            "detail": detail,
            "limit": limit,
        }),
    )
}

fn upload_too_large() -> Response {
    limit_exceeded(
        StatusCode::PAYLOAD_TOO_LARGE,
        "maxSizeUpload",
        "the upload exceeds the server's maxSizeUpload limit",
    )
}

/// A `Content-Disposition` naming the file, with RFC 8187 encoding for any non-ASCII name.
fn attachment_disposition(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_graphic() && character != '"' && character != '\\'
                || character == ' '
            {
                character
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn unauthorized() -> Response {
    let mut response = StatusCode::UNAUTHORIZED.into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(JMAP_BASIC_CHALLENGE),
    );
    response
}

/// Signs the client in with the Basic credentials Edge passed along.
async fn sign_in(compute: &Compute, headers: &HeaderMap) -> Result<SignedIn, Response> {
    let (address, password) = basic_credentials(headers).ok_or_else(unauthorized)?;
    if !(1..=MAX_MAIL_PASSWORD_LENGTH).contains(&password.expose_secret().len()) {
        return Err(unauthorized());
    }
    let instance_id = compute
        .route(address.domain())
        .await
        .map_err(IntoResponse::into_response)?;
    let credential = match instance_id {
        Some(instance_id) => compute
            .databases
            .mail_account_credential(instance_id, &address)
            .await
            .map_err(|cause| {
                internal_error_caused_by("cannot look up a mail account", cause).into_response()
            })?
            .map(|credential| (instance_id, credential)),
        None => None,
    };
    let verified = verify_jmap_password(compute, credential.as_ref(), password).await?;
    match credential {
        Some((instance_id, credential)) if verified => Ok(SignedIn {
            instance_id,
            mail_account_id: credential.id,
            address,
        }),
        Some(_) | None => {
            tracing::info!(
                event = "jmap.sign_in_failed",
                domain = address.domain(),
                "JMAP sign-in failed"
            );
            Err(unauthorized())
        }
    }
}

async fn verify_jmap_password(
    compute: &Compute,
    credential: Option<&(InstanceId, MailAccountCredential)>,
    password: SecretString,
) -> Result<bool, Response> {
    let hash = credential.map_or_else(
        || compute.stand_in_password_hash.clone(),
        |(_, credential)| credential.password_hash.clone(),
    );
    // Re-read the credential on every request: deletion, replacement, and password
    // changes must take effect even while a successful verification is cached.
    let fingerprint = credential.map(|(instance_id, credential)| {
        let mail_account_key = format!("{instance_id}:{}", credential.id.as_str());
        compute
            .credential_cache
            .fingerprint(&mail_account_key, &hash, password.expose_secret())
    });
    if fingerprint
        .as_ref()
        .is_some_and(|fingerprint| compute.credential_cache.contains(fingerprint))
    {
        return Ok(true);
    }
    let verified = tokio::task::spawn_blocking(move || verify_password(&password, &hash))
        .await
        .map_err(|cause| {
            internal_error_caused_by("mail credential check failed", cause).into_response()
        })?;
    if verified && let Some(fingerprint) = fingerprint {
        compute.credential_cache.insert(fingerprint);
    }
    Ok(verified)
}

/// Reads `Basic` credentials (RFC 7617): a mail account address and its password.
fn basic_credentials(headers: &HeaderMap) -> Option<(EmailAddress, SecretString)> {
    let value = headers.get(MAIL_AUTHORIZATION_HEADER)?.to_str().ok()?;
    let (scheme, encoded) = value.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (username, password) = decoded.split_once(':')?;
    let address = username.parse().ok()?;
    Some((address, SecretString::from(password.to_owned())))
}

#[cfg(test)]
mod tests {
    use std::{io, sync::Arc};

    use anyhow::Context;
    use axum::{
        body::{Body, Bytes, to_bytes},
        http::{HeaderMap, HeaderValue, StatusCode, header},
        response::Response,
    };
    use haku_contract::MAIL_AUTHORIZATION_HEADER;
    use haku_core::email_address::EmailAddress;
    use haku_storage::{InstanceDatabases, InstanceId, MessageStorage};
    use secrecy::ExposeSecret;
    use serde_json::Value;
    use sqlx::postgres::PgPoolOptions;
    use tokio::sync::{broadcast, mpsc, oneshot};

    use super::{
        ConcurrencyLimits, LIMITS, SignedIn, api_for, attachment_disposition, basic_credentials,
        upload_for,
    };
    use crate::Compute;

    type BodySender = mpsc::Sender<io::Result<Bytes>>;

    struct TestHarness {
        _dir: tempfile::TempDir,
        compute: Arc<Compute>,
        mail_account_one: SignedIn,
        mail_account_two: SignedIn,
        other_instance: SignedIn,
    }

    impl TestHarness {
        async fn new() -> anyhow::Result<Self> {
            let dir = tempfile::tempdir()?;
            let databases = InstanceDatabases::new(dir.path().join("instances"));
            tokio::fs::create_dir_all(dir.path().join("instances")).await?;
            let message_storage = MessageStorage::new(dir.path().join("messages"));
            let inst1 = InstanceId::from(uuid::Uuid::from_u128(101));
            let inst2 = InstanceId::from(uuid::Uuid::from_u128(202));
            let mail_account_one =
                create_mail_account(&databases, inst1, "one@example.test").await?;
            let mail_account_two =
                create_mail_account(&databases, inst1, "two@example.test").await?;
            let other_instance = create_mail_account(&databases, inst2, "one@other.test").await?;
            let registry =
                PgPoolOptions::new().connect_lazy("postgres://postgres@127.0.0.1:1/haku")?;
            let (mail_changes, _) = broadcast::channel(8);
            let compute = Arc::new(Compute {
                sending_limits: haku_storage::SendingLimits::default(),
                submission_retention: crate::config::DEFAULT_SUBMISSION_RETENTION,
                outbox: crate::outbox::OutboxPublisher::default(),
                credential_cache: crate::jmap::CredentialCache::new(
                    &[0; crate::jmap::CREDENTIAL_CACHE_KEY_LENGTH],
                ),
                routing_revision: tokio::sync::watch::channel(uuid::Uuid::nil()).0,
                registry,
                mail_changes,
                databases,
                message_storage,
                test_message_storage: MessageStorage::new(dir.path().join("test-sends")),
                max_message_size: 1024 * 1024,
                stand_in_password_hash: "stand-in".to_owned(),
                authenticator: haku_auth::Authenticator::from_system()?,
                dkim: crate::dkim::unconfigured(),
                jmap_concurrency: ConcurrencyLimits::new(&LIMITS),
            });
            Ok(Self {
                _dir: dir,
                compute,
                mail_account_one,
                mail_account_two,
                other_instance,
            })
        }
    }

    async fn create_mail_account(
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        raw_address: &str,
    ) -> anyhow::Result<SignedIn> {
        let address: EmailAddress = raw_address.parse()?;
        databases
            .create_mail_account(instance_id, &address, "hash")
            .await?;
        let credential = databases
            .mail_account_credential(instance_id, &address)
            .await?
            .context("created mail account exists")?;
        Ok(SignedIn {
            instance_id,
            mail_account_id: credential.id,
            address,
        })
    }

    fn headers(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(MAIL_AUTHORIZATION_HEADER, HeaderValue::from_static(value));
        headers
    }

    fn json_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers
    }

    fn waiting_body() -> (oneshot::Receiver<()>, BodySender, Body) {
        let (started_tx, started_rx) = oneshot::channel();
        let (sender, receiver) = mpsc::channel(4);
        let stream = futures_util::stream::unfold(
            (Some(started_tx), receiver),
            |(mut started_tx, mut receiver)| async move {
                if let Some(tx) = started_tx.take() {
                    let _sent = tx.send(());
                }
                let item = receiver.recv().await?;
                Some((item, (None, receiver)))
            },
        );
        (started_rx, sender, Body::from_stream(stream))
    }

    fn spawn_api(
        compute: &Arc<Compute>,
        signed_in: &SignedIn,
        body: Body,
    ) -> tokio::task::JoinHandle<Result<Response, Response>> {
        let compute = Arc::clone(compute);
        let signed_in = signed_in.clone();
        tokio::spawn(async move { api_for(&compute, &signed_in, &json_headers(), body).await })
    }

    fn spawn_upload(
        compute: &Arc<Compute>,
        signed_in: &SignedIn,
        body: Body,
    ) -> tokio::task::JoinHandle<Result<Response, Response>> {
        let compute = Arc::clone(compute);
        let signed_in = signed_in.clone();
        let account_id = signed_in.mail_account_id.as_str().to_owned();
        tokio::spawn(async move {
            upload_for(&compute, &signed_in, &account_id, &HeaderMap::new(), body).await
        })
    }

    fn unwrap_response(result: Result<Response, Response>) -> Response {
        match result {
            Ok(response) | Err(response) => response,
        }
    }

    async fn read_json_response(
        result: Result<Response, Response>,
    ) -> anyhow::Result<(StatusCode, Option<String>, Value)> {
        let response = unwrap_response(result);
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let json = serde_json::from_slice(&body)?;
        Ok((status, content_type, json))
    }

    async fn finish_api_echo(
        sender: BodySender,
        handle: tokio::task::JoinHandle<Result<Response, Response>>,
    ) -> anyhow::Result<()> {
        let payload = br#"{"using":["urn:ietf:params:jmap:core"],"methodCalls":[["Core/echo",{"ok":true},"c1"]]}"#;
        sender
            .send(Ok(Bytes::from_static(payload)))
            .await
            .map_err(|_closed| anyhow::anyhow!("body receiver closed"))?;
        drop(sender);
        let (status, _, body) = read_json_response(handle.await?).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["methodResponses"][0][0], "Core/echo");
        Ok(())
    }

    async fn finish_upload_ok(
        sender: BodySender,
        handle: tokio::task::JoinHandle<Result<Response, Response>>,
    ) -> anyhow::Result<()> {
        sender
            .send(Ok(Bytes::from_static(b"hello blob")))
            .await
            .map_err(|_closed| anyhow::anyhow!("body receiver closed"))?;
        drop(sender);
        let (status, _, body) = read_json_response(handle.await?).await?;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body["size"], 10);
        Ok(())
    }

    fn assert_concurrency_limit(
        status: StatusCode,
        content_type: Option<&str>,
        body: &Value,
        expected_limit: &str,
    ) {
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(content_type, Some("application/problem+json"));
        assert_eq!(body["type"], "urn:ietf:params:jmap:error:limit");
        assert_eq!(body["status"], 429);
        assert_eq!(body["limit"], expected_limit);
    }

    #[test]
    fn basic_credentials_split_at_the_first_colon() {
        // "someone@example.test:pa:ss"
        let credentials = basic_credentials(&headers("Basic c29tZW9uZUBleGFtcGxlLnRlc3Q6cGE6c3M="));
        let (address, password) = credentials.expect("the credentials are well formed");
        assert_eq!(address.as_str(), "someone@example.test");
        assert_eq!(password.expose_secret(), "pa:ss");
        assert!(basic_credentials(&headers("Bearer abc")).is_none());
        assert!(basic_credentials(&headers("Basic !!!")).is_none());
        assert!(basic_credentials(&HeaderMap::new()).is_none());
    }

    #[test]
    fn disposition_cannot_break_out_of_the_header() {
        let disposition = attachment_disposition("a\"b\r\nc é.txt");
        assert!(disposition.starts_with("attachment; filename=\"a_b__c _.txt\""));
        assert!(disposition.ends_with("filename*=UTF-8''a%22b%0D%0Ac%20%C3%A9.txt"));
    }

    #[test]
    fn upload_media_type_falls_back_to_octet_stream() {
        assert_eq!(
            super::upload_media_type(&HeaderMap::new()),
            "application/octet-stream"
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static("message/rfc822"),
        );
        assert_eq!(super::upload_media_type(&headers), "message/rfc822");
    }

    #[tokio::test]
    async fn api_requests_enforce_max_concurrent_requests_and_recover() -> anyhow::Result<()> {
        let harness = TestHarness::new().await?;
        let max_requests = usize::try_from(LIMITS.max_concurrent_requests)?;
        let mut in_flight = Vec::with_capacity(max_requests);
        for _ in 0..max_requests {
            let (started, sender, body) = waiting_body();
            let handle = spawn_api(&harness.compute, &harness.mail_account_one, body);
            started.await?;
            in_flight.push((sender, handle));
        }

        let overflow = api_for(
            &harness.compute,
            &harness.mail_account_one,
            &json_headers(),
            Body::from("{}"),
        )
        .await;
        let (status, content_type, body) = read_json_response(overflow).await?;
        assert_concurrency_limit(
            status,
            content_type.as_deref(),
            &body,
            "maxConcurrentRequests",
        );

        let upload_res = upload_for(
            &harness.compute,
            &harness.mail_account_one,
            harness.mail_account_one.mail_account_id.as_str(),
            &HeaderMap::new(),
            Body::from("upload ok"),
        )
        .await;
        assert_eq!(unwrap_response(upload_res).status(), StatusCode::CREATED);
        for other in [&harness.mail_account_two, &harness.other_instance] {
            let res = api_for(
                &harness.compute,
                other,
                &json_headers(),
                Body::from(r#"{"using":["urn:ietf:params:jmap:core"],"methodCalls":[]}"#),
            )
            .await;
            assert_eq!(unwrap_response(res).status(), StatusCode::OK);
        }

        let (sender, handle) = in_flight.remove(0);
        finish_api_echo(sender, handle).await?;
        let (started, sender, body) = waiting_body();
        let handle = spawn_api(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        let (sender, handle) = in_flight.remove(0);
        sender
            .send(Ok(Bytes::from_static(b"{")))
            .await
            .map_err(|_closed| anyhow::anyhow!("body receiver closed"))?;
        drop(sender);
        let (status, _, err_body) = read_json_response(handle.await?).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(err_body["type"], "urn:ietf:params:jmap:error:notJSON");
        let (started, sender, body) = waiting_body();
        let handle = spawn_api(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        let (sender, handle) = in_flight.remove(0);
        sender
            .send(Err(io::Error::other("stream aborted")))
            .await
            .map_err(|_closed| anyhow::anyhow!("body receiver closed"))?;
        drop(sender);
        assert_eq!(
            unwrap_response(handle.await?).status(),
            StatusCode::BAD_REQUEST
        );
        let (started, sender, body) = waiting_body();
        let handle = spawn_api(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        let (sender, handle) = in_flight.remove(0);
        handle.abort();
        let join_err = handle
            .await
            .err()
            .context("aborted task should return JoinError")?;
        assert!(join_err.is_cancelled());
        drop(sender);
        let (started, sender, body) = waiting_body();
        let handle = spawn_api(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        for (sender, handle) in in_flight {
            finish_api_echo(sender, handle).await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn streamed_request_body_over_the_limit_reports_max_size_request() -> anyhow::Result<()> {
        let harness = TestHarness::new().await?;
        let oversized = vec![b' '; usize::try_from(LIMITS.max_size_request)? + 1];
        let result = api_for(
            &harness.compute,
            &harness.mail_account_one,
            &json_headers(),
            Body::from(oversized),
        )
        .await;
        let (status, content_type, body) = read_json_response(result).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(content_type.as_deref(), Some("application/problem+json"));
        assert_eq!(body["type"], "urn:ietf:params:jmap:error:limit");
        assert_eq!(body["limit"], "maxSizeRequest");
        Ok(())
    }

    #[tokio::test]
    async fn uploads_enforce_max_concurrent_upload_and_recover() -> anyhow::Result<()> {
        let harness = TestHarness::new().await?;
        let max_uploads = usize::try_from(LIMITS.max_concurrent_upload)?;
        let mut in_flight = Vec::with_capacity(max_uploads);
        for _ in 0..max_uploads {
            let (started, sender, body) = waiting_body();
            let handle = spawn_upload(&harness.compute, &harness.mail_account_one, body);
            started.await?;
            in_flight.push((sender, handle));
        }

        let overflow = upload_for(
            &harness.compute,
            &harness.mail_account_one,
            harness.mail_account_one.mail_account_id.as_str(),
            &HeaderMap::new(),
            Body::from("excess"),
        )
        .await;
        let (status, content_type, body) = read_json_response(overflow).await?;
        assert_concurrency_limit(
            status,
            content_type.as_deref(),
            &body,
            "maxConcurrentUpload",
        );

        let api_res = api_for(
            &harness.compute,
            &harness.mail_account_one,
            &json_headers(),
            Body::from(r#"{"using":["urn:ietf:params:jmap:core"],"methodCalls":[]}"#),
        )
        .await;
        assert_eq!(unwrap_response(api_res).status(), StatusCode::OK);
        for other in [&harness.mail_account_two, &harness.other_instance] {
            let res = upload_for(
                &harness.compute,
                other,
                other.mail_account_id.as_str(),
                &HeaderMap::new(),
                Body::from("isolated upload"),
            )
            .await;
            assert_eq!(unwrap_response(res).status(), StatusCode::CREATED);
        }

        let (sender, handle) = in_flight.remove(0);
        finish_upload_ok(sender, handle).await?;
        let (started, sender, body) = waiting_body();
        let handle = spawn_upload(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        let (sender, handle) = in_flight.remove(0);
        sender
            .send(Err(io::Error::other("upload aborted")))
            .await
            .map_err(|_closed| anyhow::anyhow!("body receiver closed"))?;
        drop(sender);
        assert_eq!(
            unwrap_response(handle.await?).status(),
            StatusCode::BAD_REQUEST
        );

        let mut oversized_headers = HeaderMap::new();
        oversized_headers.insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&(LIMITS.max_size_upload + 1).to_string())?,
        );
        let oversized = upload_for(
            &harness.compute,
            &harness.mail_account_one,
            harness.mail_account_one.mail_account_id.as_str(),
            &oversized_headers,
            Body::empty(),
        )
        .await;
        let (status, _, err_body) = read_json_response(oversized).await?;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(err_body["limit"], "maxSizeUpload");

        let (started, sender, body) = waiting_body();
        let handle = spawn_upload(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        let (sender, handle) = in_flight.remove(0);
        handle.abort();
        let join_err = handle
            .await
            .err()
            .context("aborted task should return JoinError")?;
        assert!(join_err.is_cancelled());
        drop(sender);
        let (started, sender, body) = waiting_body();
        let handle = spawn_upload(&harness.compute, &harness.mail_account_one, body);
        started.await?;
        in_flight.push((sender, handle));

        for (sender, handle) in in_flight {
            finish_upload_ok(sender, handle).await?;
        }
        Ok(())
    }
}
