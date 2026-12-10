//! Compute service for mail operations.

mod access;
mod changes;
mod config;
mod delivery;
mod dkim;
mod expiry;
mod imap;
mod jmap;
mod outbox;
mod routing;
mod status;
mod submission;
mod test_send;

use std::{fmt::Display, sync::Arc};

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHasher};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use haku_contract::{
    AUTHENTICATE_MAIL_ACCOUNT_PATH, CHECK_RECIPIENT_PATH, CREATE_MAIL_ACCOUNT_PATH,
    CreateMailAccountRequest, CreateMailAccountResponse, DELIVER_MESSAGE_PATH, DKIM_PATH,
    JMAP_API_PATH, JMAP_DOWNLOAD_PATH, JMAP_EVENT_SOURCE_PATH, JMAP_SESSION_PATH, JMAP_UPLOAD_PATH,
    LIST_MAILBOXES_PATH, READ_MAILBOX_PATH, READ_MESSAGE_PATH, REMOVE_MAIL_ACCOUNT_PATH,
    REQUEST_ID_HEADER, ROUTING_CHANGES_PATH, RemoveMailAccountRequest,
};
use haku_storage::{InstanceDatabases, InstanceId, MessageStorage};
use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgPoolOptions;
use subtle::ConstantTimeEq;
use tracing::Instrument;

use config::Config;

/// How long a lookup waits for a registry connection, so an outage fails fast and Edge falls back
/// to its routing cache.
const REGISTRY_ACQUIRE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Each calling service's token is 32 random bytes encoded in hex.
const SERVICE_SECRET_LENGTH: usize = 64;
/// Allows a full address and a password encoded with JSON escapes.
const CREATE_MAIL_ACCOUNT_BODY_LIMIT: usize = 16 * 1024;
/// Limit the amount of data fed to the password hasher.
const MAX_MAIL_PASSWORD_LENGTH: usize = 1024;
/// RFC 9106 recommends a fresh 128-bit random salt per credential.
const MAIL_PASSWORD_SALT_LENGTH: usize = 16;

struct Compute {
    registry: sqlx::PgPool,
    routing_revision: tokio::sync::watch::Sender<uuid::Uuid>,
    mail_changes: tokio::sync::broadcast::Sender<InstanceId>,
    databases: InstanceDatabases,
    message_storage: MessageStorage,
    test_message_storage: MessageStorage,
    max_message_size: u64,
    sending_limits: haku_storage::SendingLimits,
    /// Seconds a Submission's record is kept after Compute applies its terminal status.
    submission_retention: i64,
    outbox: outbox::OutboxPublisher,
    /// Checked when a sign-in names no mail account, so that takes as long as a wrong password.
    stand_in_password_hash: String,
    authenticator: haku_auth::Authenticator,
    dkim: dkim::DkimService<haku_auth::dkim::HickoryTxtResolver>,
    jmap_concurrency: jmap::ConcurrencyLimits,
    credential_cache: jmap::CredentialCache,
}

#[tokio::main]
async fn main() -> Result<()> {
    let config = Config::read()?;
    config.logging.install()?;
    let message_directory = config.instance_directory.join("messages");
    let test_message_directory = message_directory.join(haku_contract::TEST_SEND_DIRECTORY);
    tokio::fs::create_dir_all(&test_message_directory)
        .await
        .context("cannot create Message Storage under HAKU_INSTANCE_DIRECTORY")?;
    // Driver errors can include deployment credentials or connection details.
    let registry = PgPoolOptions::new()
        .acquire_timeout(REGISTRY_ACQUIRE_TIMEOUT)
        .connect_with(config.registry)
        .await
        .map_err(|_connection_error| anyhow::anyhow!("cannot connect using HAKU_REGISTRY_URL"))?;
    let stand_in_password_hash = stand_in_password_hash().await?;
    let mut routing_revision = [0; 16];
    getrandom::fill(&mut routing_revision).context("cannot generate a routing revision")?;
    let mut credential_cache_key = [0; jmap::CREDENTIAL_CACHE_KEY_LENGTH];
    getrandom::fill(&mut credential_cache_key)
        .context("cannot generate a JMAP credential cache key")?;
    let dkim_resolver = match config.dns_server {
        Some(address) => haku_auth::dkim::HickoryTxtResolver::from_name_server(address),
        None => haku_auth::dkim::HickoryTxtResolver::from_system(),
    }?;
    let compute = Arc::new(Compute {
        sending_limits: config.sending_limits,
        submission_retention: config.submission_retention,
        outbox: outbox::OutboxPublisher::new(config.retry_window_days),
        credential_cache: jmap::CredentialCache::new(&credential_cache_key),
        dkim: dkim::DkimService::new(
            config.key_encryption_key,
            dkim_resolver,
            config.dkim_retention,
        ),
        routing_revision: routing::listen(
            registry.clone(),
            uuid::Uuid::from_bytes(routing_revision),
        ),
        mail_changes: changes::listen(registry.clone()),
        registry,
        message_storage: MessageStorage::new(message_directory),
        test_message_storage: MessageStorage::new(test_message_directory),
        databases: InstanceDatabases::new(config.instance_directory),
        max_message_size: config.max_message_size,
        stand_in_password_hash,
        authenticator: haku_auth::Authenticator::from_system()
            .context("cannot read the system DNS configuration")?,
        jmap_concurrency: jmap::ConcurrencyLimits::new(&jmap::LIMITS),
    });
    tokio::spawn(outbox::publish(Arc::clone(&compute)));
    tokio::spawn(expiry::run(Arc::clone(&compute)));
    let application = router(
        compute,
        config.control_plane_secret,
        config.edge_secret,
        config.worker_secret,
    );

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .context("cannot listen on HAKU_COMPUTE_BIND")?;
    axum::serve(listener, application)
        .await
        .context("Compute HTTP server failed")
}

/// Builds the HTTP routes: the control plane's, behind its secret, and Edge's, behind Edge's secret.
fn router(
    compute: Arc<Compute>,
    control_plane_secret: SecretString,
    edge_secret: SecretString,
    worker_secret: SecretString,
) -> Router {
    let control_plane = Router::new()
        .route(
            CREATE_MAIL_ACCOUNT_PATH,
            post(create_mail_account).layer(DefaultBodyLimit::max(CREATE_MAIL_ACCOUNT_BODY_LIMIT)),
        )
        .route(
            REMOVE_MAIL_ACCOUNT_PATH,
            post(remove_mail_account)
                .layer(DefaultBodyLimit::max(delivery::CHECK_RECIPIENT_BODY_LIMIT)),
        )
        .route(
            DKIM_PATH,
            post(dkim::dkim).layer(DefaultBodyLimit::max(dkim::DKIM_BODY_LIMIT)),
        )
        .route(
            haku_contract::PREPARE_TEST_SEND_PATH,
            post(test_send::prepare),
        )
        .route_layer(middleware::from_fn_with_state(
            control_plane_secret,
            authenticate_service,
        ));
    let edge = Router::new()
        .route(ROUTING_CHANGES_PATH, get(routing::changes))
        .route(
            CHECK_RECIPIENT_PATH,
            post(delivery::check_recipient)
                .layer(DefaultBodyLimit::max(delivery::CHECK_RECIPIENT_BODY_LIMIT)),
        )
        .route(DELIVER_MESSAGE_PATH, post(delivery::deliver_message))
        .route(
            haku_contract::SUBMIT_MESSAGE_PATH,
            post(submission::submit_smtp),
        )
        .route(
            AUTHENTICATE_MAIL_ACCOUNT_PATH,
            post(access::authenticate).layer(DefaultBodyLimit::max(access::ACCESS_BODY_LIMIT)),
        )
        .route(
            LIST_MAILBOXES_PATH,
            post(access::list_mailboxes).layer(DefaultBodyLimit::max(access::ACCESS_BODY_LIMIT)),
        )
        .route(
            READ_MAILBOX_PATH,
            post(access::read_mailbox).layer(DefaultBodyLimit::max(access::ACCESS_BODY_LIMIT)),
        )
        .route(
            READ_MESSAGE_PATH,
            post(access::read_message).layer(DefaultBodyLimit::max(access::ACCESS_BODY_LIMIT)),
        )
        .merge(imap::routes())
        .route(JMAP_SESSION_PATH, get(jmap::session))
        .route(JMAP_EVENT_SOURCE_PATH, get(jmap::event_source))
        .route(
            JMAP_API_PATH,
            post(jmap::api).layer(DefaultBodyLimit::disable()),
        )
        .route(
            &format!("{JMAP_DOWNLOAD_PATH}/{{account_id}}/{{blob_id}}/{{name}}"),
            get(jmap::download),
        )
        .route(
            &format!("{JMAP_UPLOAD_PATH}/{{account_id}}"),
            post(jmap::upload).layer(DefaultBodyLimit::disable()),
        )
        .route(
            &format!("{JMAP_UPLOAD_PATH}/{{account_id}}/"),
            post(jmap::upload).layer(DefaultBodyLimit::disable()),
        )
        .route_layer(middleware::from_fn_with_state(
            edge_secret,
            authenticate_service,
        ));
    let worker = Router::new()
        .route(
            haku_contract::SUBMISSION_STATUS_PATH,
            post(status::apply).layer(DefaultBodyLimit::max(status::STATUS_BODY_LIMIT)),
        )
        .route(
            haku_contract::RELEASE_TEST_SEND_PATH,
            post(test_send::release),
        )
        .route_layer(middleware::from_fn_with_state(
            worker_secret,
            authenticate_service,
        ));
    control_plane
        .merge(edge)
        .merge(worker)
        .layer(middleware::from_fn(request_span))
        .with_state(compute)
}

async fn authenticate_service(
    State(secret): State<SecretString>,
    request: Request,
    next: Next,
) -> Response {
    if authorized(request.headers(), &secret) {
        next.run(request).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

/// Runs a request inside a span that names Edge's request ID, so every event logged for it carries
/// `request_id`.
async fn request_span(request: Request, next: Next) -> Response {
    let request_id = request_id(request.headers());
    let span = tracing::info_span!("request", request_id = request_id.as_deref());
    next.run(request).instrument(span).await
}

/// Reads Edge's request ID. A value that is not a UUID is dropped, so a client cannot write
/// arbitrary text into the logs.
fn request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<uuid::Uuid>().ok())
        .map(|id| id.to_string())
}

fn authorized(headers: &HeaderMap, secret: &SecretString) -> bool {
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
    else {
        return false;
    };
    token.len() == SERVICE_SECRET_LENGTH
        && bool::from(token.ct_eq(secret.expose_secret().as_bytes()))
}

async fn create_mail_account(
    State(compute): State<Arc<Compute>>,
    request: Result<Json<CreateMailAccountRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<(StatusCode, Json<CreateMailAccountResponse>), StatusCode> {
    // JSON rejection details can contain rejected input, including a credential.
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let password_length = request.password.expose_secret().len();
    if !(1..=MAX_MAIL_PASSWORD_LENGTH).contains(&password_length) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let instance_id = compute
        .route(request.address.domain())
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;

    let mut salt = [0; MAIL_PASSWORD_SALT_LENGTH];
    getrandom::fill(&mut salt).map_err(|cause| {
        internal_error_caused_by("cannot generate a mail credential salt", cause)
    })?;
    let password_hash =
        tokio::task::spawn_blocking(move || hash_password(&request.password, &salt))
            .await
            .map_err(|cause| {
                internal_error_caused_by("mail credential hashing task failed", cause)
            })?
            .map_err(|cause| internal_error_caused_by("cannot hash mail credential", cause))?;
    let created = compute
        .databases
        .create_mail_account(instance_id, &request.address, &password_hash)
        .await
        .map_err(|cause| internal_error_caused_by("cannot store mail account", cause))?;
    let status = if created {
        routing::account_changed(&compute).await;
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(CreateMailAccountResponse { created })))
}

async fn remove_mail_account(
    State(compute): State<Arc<Compute>>,
    Json(request): Json<RemoveMailAccountRequest>,
) -> Result<StatusCode, StatusCode> {
    let Some(instance_id) = compute.route(request.address.domain()).await? else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let removed = compute
        .databases
        .remove_mail_account(instance_id, &request.address)
        .await
        .map_err(|cause| internal_error_caused_by("cannot remove mail account", cause))?;
    if removed {
        routing::account_changed(&compute).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

impl Compute {
    /// Resolves the instance a domain is routed to in the platform registry.
    async fn route(&self, domain: &str) -> Result<Option<InstanceId>, StatusCode> {
        sqlx::query_scalar::<_, uuid::Uuid>(
            "SELECT instance_id FROM domain_routes WHERE domain = $1",
        )
        .bind(domain)
        .fetch_optional(&self.registry)
        .await
        .map(|instance| instance.map(InstanceId::from))
        .map_err(|cause| internal_error_caused_by("cannot resolve a domain route", cause))
    }
}

/// Hashes a random password once, to check sign-ins that name no mail account against.
async fn stand_in_password_hash() -> Result<String> {
    let mut password = [0; MAIL_PASSWORD_SALT_LENGTH];
    let mut salt = [0; MAIL_PASSWORD_SALT_LENGTH];
    getrandom::fill(&mut password).context("cannot generate a stand-in credential")?;
    getrandom::fill(&mut salt).context("cannot generate a stand-in credential salt")?;
    let password = SecretString::from(
        uuid::Builder::from_random_bytes(password)
            .into_uuid()
            .to_string(),
    );
    tokio::task::spawn_blocking(move || hash_password(&password, &salt))
        .await
        .context("stand-in credential task failed")?
        .map_err(|_hash_error| anyhow::anyhow!("cannot hash the stand-in credential"))
}

fn hash_password(
    password: &SecretString,
    salt: &[u8; MAIL_PASSWORD_SALT_LENGTH],
) -> argon2::password_hash::Result<String> {
    Argon2::default()
        .hash_password_with_salt(password.expose_secret().as_bytes(), salt)
        .map(|hash| hash.to_string())
}

/// Logs an internal failure that has no underlying error, and returns the status to send.
fn internal_error(message: &'static str) -> StatusCode {
    tracing::error!(event = "request.internal_error", message);
    StatusCode::INTERNAL_SERVER_ERROR
}

/// Logs an internal failure with the error that caused it, and returns the status to send.
fn internal_error_caused_by(message: &'static str, cause: impl Display) -> StatusCode {
    tracing::error!(event = "request.internal_error", %cause, message);
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod tests {
    use argon2::{ARGON2ID_IDENT, Argon2, PasswordHash, PasswordVerifier};
    use secrecy::{ExposeSecret, SecretString};

    use axum::http::{HeaderMap, HeaderValue};
    use haku_contract::{
        DKIM_PATH, PREPARE_TEST_SEND_PATH, RELEASE_TEST_SEND_PATH, REQUEST_ID_HEADER,
        SUBMISSION_STATUS_PATH, SUBMIT_MESSAGE_PATH,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::{MAIL_PASSWORD_SALT_LENGTH, hash_password, request_id, router};

    /// The status line Compute answers a bodiless `POST` to `path` with, for a bearer token.
    async fn post_status(
        address: std::net::SocketAddr,
        path: &str,
        token: &str,
    ) -> anyhow::Result<String> {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: compute\r\nAuthorization: Bearer {token}\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = String::new();
        stream.read_to_string(&mut response).await?;
        Ok(response.lines().next().unwrap_or_default().to_owned())
    }

    #[tokio::test]
    async fn each_internal_operation_requires_its_callers_secret() -> anyhow::Result<()> {
        let (_directory, compute) = crate::delivery::tests::test_compute(1024).await?;
        let control_plane = "c".repeat(64);
        let edge = "e".repeat(64);
        let worker = "a".repeat(64);
        let application = router(
            compute,
            SecretString::from(control_plane.clone()),
            SecretString::from(edge.clone()),
            SecretString::from(worker.clone()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        tokio::spawn(async move { axum::serve(listener, application).await });

        let missing_json = "HTTP/1.1 415 Unsupported Media Type";
        for (path, allowed, denied, handler_status) in [
            (DKIM_PATH, &control_plane, [&edge, &worker], missing_json),
            (
                PREPARE_TEST_SEND_PATH,
                &control_plane,
                [&edge, &worker],
                missing_json,
            ),
            (
                RELEASE_TEST_SEND_PATH,
                &worker,
                [&edge, &control_plane],
                missing_json,
            ),
            (
                SUBMISSION_STATUS_PATH,
                &worker,
                [&edge, &control_plane],
                missing_json,
            ),
            (
                SUBMIT_MESSAGE_PATH,
                &edge,
                [&control_plane, &worker],
                "HTTP/1.1 400 Bad Request",
            ),
        ] {
            for token in denied {
                assert_eq!(
                    post_status(address, path, token).await?,
                    "HTTP/1.1 401 Unauthorized",
                    "unexpected status from {path} for another caller"
                );
            }
            // The authorized caller reaches the handler, which requires request data.
            assert_eq!(
                post_status(address, path, allowed).await?,
                handler_status,
                "unexpected status from {path} for its authorized caller"
            );
        }
        Ok(())
    }

    #[test]
    fn request_id_keeps_a_uuid_and_drops_anything_else() {
        let mut headers = HeaderMap::new();
        headers.insert(
            REQUEST_ID_HEADER,
            HeaderValue::from_static("0f8fad5b-d9cb-469f-a165-70867728950e"),
        );
        assert_eq!(
            request_id(&headers).as_deref(),
            Some("0f8fad5b-d9cb-469f-a165-70867728950e")
        );
        headers.insert(
            REQUEST_ID_HEADER,
            HeaderValue::from_static("forged event=job.claimed"),
        );
        assert_eq!(request_id(&headers), None);
        assert_eq!(request_id(&HeaderMap::new()), None);
    }

    #[test]
    fn stored_credential_is_salted_argon2id_and_verifies() -> anyhow::Result<()> {
        let password = SecretString::from("synthetic credential");
        let first = hash_password(&password, &[1; MAIL_PASSWORD_SALT_LENGTH])?;
        let second = hash_password(&password, &[2; MAIL_PASSWORD_SALT_LENGTH])?;
        let hash = PasswordHash::new(&first)?;
        assert_eq!(hash.algorithm, ARGON2ID_IDENT);
        assert_ne!(hash.salt, PasswordHash::new(&second)?.salt);
        Argon2::default().verify_password(password.expose_secret().as_bytes(), &hash)?;
        Ok(())
    }
}
