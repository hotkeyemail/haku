//! Read and validate Compute settings before serving HTTP.

use std::{env, net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, ensure};
use haku_auth::dkim::KeyEncryptionKey;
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
    pub(crate) key_encryption_key: Option<KeyEncryptionKey>,
    pub(crate) dns_server: Option<SocketAddr>,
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
        let key_encryption_key =
            key_encryption_key(optional_setting("HAKU_DKIM_KEY_ENCRYPTION_KEY")?)?;
        let dns_server = optional_setting("HAKU_DKIM_DNS_SERVER")?
            .map(|address| {
                address
                    .parse()
                    .context("HAKU_DKIM_DNS_SERVER must be a socket address")
            })
            .transpose()?;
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
            key_encryption_key,
            dns_server,
            logging,
        })
    }
}

/// Reads the optional key-encryption key. Compute starts without one; DKIM operations that need
/// it are then refused, but a malformed key stops the start.
fn key_encryption_key(value: Option<String>) -> Result<Option<KeyEncryptionKey>> {
    value
        .map(|hex| {
            KeyEncryptionKey::from_hex(&hex).map_err(|_invalid| {
                anyhow::anyhow!("HAKU_DKIM_KEY_ENCRYPTION_KEY must contain 64 hexadecimal digits")
            })
        })
        .transpose()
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

#[cfg(test)]
mod tests {
    use super::key_encryption_key;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn compute_starts_without_a_key_encryption_key() -> anyhow::Result<()> {
        assert!(key_encryption_key(None)?.is_none());
        assert!(key_encryption_key(Some(KEY.to_owned()))?.is_some());
        Ok(())
    }

    #[test]
    fn a_malformed_key_encryption_key_stops_the_start_and_names_the_setting() {
        let error = key_encryption_key(Some("not hex".to_owned()));
        assert!(
            error.is_err_and(|error| error.to_string().contains("HAKU_DKIM_KEY_ENCRYPTION_KEY"))
        );
    }
}
