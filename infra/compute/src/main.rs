//! Compute service for mail operations.

mod config;

use std::sync::Arc;

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHasher};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use haku_contract::{
    CREATE_MAIL_ACCOUNT_PATH, CreateMailAccountRequest, CreateMailAccountResponse,
};
use haku_storage::{InstanceDatabases, InstanceId};
use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgPoolOptions;
use subtle::ConstantTimeEq;

use config::Config;

/// The control plane provisions this token using 32 random bytes encoded in hex.
const CONTROL_PLANE_SECRET_LENGTH: usize = 64;
/// Allows a full address and a password encoded with JSON escapes.
const CREATE_MAIL_ACCOUNT_BODY_LIMIT: usize = 16 * 1024;
/// Limit the amount of data fed to the password hasher.
const MAX_MAIL_PASSWORD_LENGTH: usize = 1024;
/// RFC 9106 recommends a fresh 128-bit random salt per credential.
const MAIL_PASSWORD_SALT_LENGTH: usize = 16;

struct Compute {
    registry: sqlx::PgPool,
    databases: InstanceDatabases,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let config = Config::read()?;
    tokio::fs::create_dir_all(&config.instance_directory)
        .await
        .context("cannot create HAKU_INSTANCE_DIRECTORY")?;
    // Driver errors can include deployment credentials or connection details.
    let registry = PgPoolOptions::new()
        .connect_with(config.registry)
        .await
        .map_err(|_connection_error| anyhow::anyhow!("cannot connect using HAKU_REGISTRY_URL"))?;
    let compute = Arc::new(Compute {
        registry,
        databases: InstanceDatabases::new(config.instance_directory),
    });
    let application = Router::new()
        .route(
            CREATE_MAIL_ACCOUNT_PATH,
            post(create_mail_account).route_layer(middleware::from_fn_with_state(
                config.control_plane_secret,
                authenticate_control_plane,
            )),
        )
        .layer(DefaultBodyLimit::max(CREATE_MAIL_ACCOUNT_BODY_LIMIT))
        .with_state(compute);

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .context("cannot listen on HAKU_COMPUTE_BIND")?;
    axum::serve(listener, application)
        .await
        .context("Compute HTTP server failed")
}

async fn authenticate_control_plane(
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

fn authorized(headers: &HeaderMap, secret: &SecretString) -> bool {
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
    else {
        return false;
    };
    token.len() == CONTROL_PLANE_SECRET_LENGTH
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
    let instance_id = sqlx::query_scalar::<_, uuid::Uuid>(
        "SELECT instance_id FROM domain_routes WHERE domain = $1",
    )
    .bind(request.address.domain())
    .fetch_optional(&compute.registry)
    .await
    .map_err(|_registry_error| internal_error("cannot resolve mail account domain"))?
    .map(InstanceId::from)
    .ok_or(StatusCode::NOT_FOUND)?;

    let mut salt = [0; MAIL_PASSWORD_SALT_LENGTH];
    getrandom::fill(&mut salt)
        .map_err(|_random_error| internal_error("cannot generate a mail credential salt"))?;
    let password_hash =
        tokio::task::spawn_blocking(move || hash_password(&request.password, &salt))
            .await
            .map_err(|_join_error| internal_error("mail credential hashing task failed"))?
            .map_err(|_hash_error| internal_error("cannot hash mail credential"))?;
    let created = compute
        .databases
        .create_mail_account(instance_id, &request.address, &password_hash)
        .await
        .map_err(|_storage_error| internal_error("cannot store mail account"))?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(CreateMailAccountResponse { created })))
}

fn hash_password(
    password: &SecretString,
    salt: &[u8; MAIL_PASSWORD_SALT_LENGTH],
) -> argon2::password_hash::Result<String> {
    Argon2::default()
        .hash_password_with_salt(password.expose_secret().as_bytes(), salt)
        .map(|hash| hash.to_string())
}

fn internal_error(message: &'static str) -> StatusCode {
    tracing::error!(message);
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod tests {
    use argon2::{ARGON2ID_IDENT, Argon2, PasswordHash, PasswordVerifier};
    use secrecy::{ExposeSecret, SecretString};

    use super::{MAIL_PASSWORD_SALT_LENGTH, hash_password};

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
