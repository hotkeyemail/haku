//! Read and validate Compute settings before serving HTTP.

use std::{env, net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, ensure};
use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgConnectOptions;

/// Compute's deployment settings.
pub(crate) struct Config {
    pub(crate) bind: SocketAddr,
    pub(crate) registry: PgConnectOptions,
    pub(crate) instance_directory: PathBuf,
    pub(crate) control_plane_secret: SecretString,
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
        let control_plane_secret = SecretString::from(setting("HAKU_CONTROL_PLANE_SECRET")?);
        let secret = control_plane_secret.expose_secret();
        ensure!(
            secret.len() == crate::CONTROL_PLANE_SECRET_LENGTH
                && secret.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "HAKU_CONTROL_PLANE_SECRET must contain 64 hexadecimal digits"
        );
        Ok(Self {
            bind,
            registry,
            instance_directory,
            control_plane_secret,
        })
    }
}

fn setting(name: &str) -> Result<String> {
    // VarError::NotUnicode can contain the original value.
    let value = env::var(name)
        .map_err(|_environment_error| anyhow::anyhow!("{name} must be set to valid UTF-8"))?;
    ensure!(!value.is_empty(), "{name} must not be empty");
    Ok(value)
}
