//! Read and validate Compute settings before serving HTTP.

use std::{env, net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, ensure};
use haku_contract::DEFAULT_MAX_MESSAGE_SIZE;
use haku_telemetry::logging::Logging;
use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgConnectOptions;

/// Compute's deployment settings.
pub(crate) struct Config {
    pub(crate) bind: SocketAddr,
    pub(crate) registry: PgConnectOptions,
    pub(crate) instance_directory: PathBuf,
    pub(crate) control_plane_secret: SecretString,
    pub(crate) edge_secret: SecretString,
    _worker_secret: SecretString,
    pub(crate) max_message_size: u64,
    pub(crate) logging: Logging,
}

impl Config {
    pub(crate) fn read() -> Result<Self> {
        let bind = setting("HAKU_COMPUTE_BIND")?
            .parse()
            .context("HAKU_COMPUTE_BIND must be a socket address")?;
        // Connection parsing errors can include the supplied URL.
        let registry = setting("HAKU_REGISTRY_URL")?
            .parse()
            .map_err(|_connection_url_error| {
                anyhow::anyhow!("HAKU_REGISTRY_URL must be a PostgreSQL connection URL")
            })?;
        let instance_directory = PathBuf::from(setting("HAKU_INSTANCE_DIRECTORY")?);
        let control_plane_secret = service_secret("HAKU_CONTROL_PLANE_SECRET")?;
        let edge_secret = service_secret("HAKU_EDGE_SECRET")?;
        ensure!(
            edge_secret.expose_secret() != control_plane_secret.expose_secret(),
            "HAKU_EDGE_SECRET must differ from HAKU_CONTROL_PLANE_SECRET"
        );
        let worker_secret = service_secret("HAKU_WORKER_SECRET")?;
        ensure!(
            worker_secret.expose_secret() != control_plane_secret.expose_secret()
                && worker_secret.expose_secret() != edge_secret.expose_secret(),
            "HAKU_WORKER_SECRET must differ from the control-plane and Edge secrets"
        );
        let max_message_size = match optional_setting("HAKU_MAX_MESSAGE_SIZE")? {
            Some(size) => size
                .parse()
                .context("HAKU_MAX_MESSAGE_SIZE must be a number of octets")?,
            None => DEFAULT_MAX_MESSAGE_SIZE,
        };
        let logging = Logging::new(
            optional_setting("HAKU_LOG_FORMAT")?.as_deref(),
            optional_setting("RUST_LOG")?.as_deref(),
        )?;
        Ok(Self {
            bind,
            registry,
            instance_directory,
            control_plane_secret,
            edge_secret,
            _worker_secret: worker_secret,
            max_message_size,
            logging,
        })
    }
}

/// Reads a calling service's secret: 32 random bytes encoded in hex.
fn service_secret(name: &str) -> Result<SecretString> {
    let secret = SecretString::from(setting(name)?);
    let value = secret.expose_secret();
    ensure!(
        value.len() == crate::SERVICE_SECRET_LENGTH
            && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{name} must contain 64 hexadecimal digits"
    );
    Ok(secret)
}

fn optional_setting(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{name} must be valid UTF-8"),
    }
}

fn setting(name: &str) -> Result<String> {
    let value = match env::var(name) {
        Ok(value) => value,
        Err(env::VarError::NotPresent) => anyhow::bail!("{name} must be set"),
        // VarError::NotUnicode can contain the original value, so it is not reported.
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{name} must be valid UTF-8"),
    };
    ensure!(!value.is_empty(), "{name} must not be empty");
    Ok(value)
}
