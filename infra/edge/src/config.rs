//! Read and validate Edge settings before accepting connections.

use std::{env, net::SocketAddr};

use anyhow::{Context, Result, ensure};
use haku_contract::DEFAULT_MAX_MESSAGE_SIZE;
use reqwest::Url;
use secrecy::{ExposeSecret, SecretString};

use crate::tls::CertificateFiles;

/// Edge's token for Compute is 32 random bytes encoded in hex.
const EDGE_SECRET_LENGTH: usize = 64;

/// Edge's deployment settings.
pub(crate) struct Config {
    pub(crate) smtp_bind: SocketAddr,
    pub(crate) imap_bind: SocketAddr,
    pub(crate) hostname: String,
    pub(crate) compute_url: Url,
    pub(crate) edge_secret: SecretString,
    pub(crate) max_message_size: u64,
    pub(crate) certificate_files: CertificateFiles,
}

impl Config {
    pub(crate) fn read() -> Result<Self> {
        let smtp_bind = setting("HAKU_EDGE_SMTP_BIND")?
            .parse()
            .context("HAKU_EDGE_SMTP_BIND must be a socket address")?;
        let imap_bind = setting("HAKU_EDGE_IMAP_BIND")?
            .parse()
            .context("HAKU_EDGE_IMAP_BIND must be a socket address")?;
        let hostname = setting("HAKU_EDGE_HOSTNAME")?;
        ensure!(
            hostname
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.'),
            "HAKU_EDGE_HOSTNAME must be a domain name"
        );
        let compute_url: Url = setting("HAKU_COMPUTE_URL")?
            .parse()
            .context("HAKU_COMPUTE_URL must be a URL")?;
        ensure!(
            compute_url.scheme() == "http",
            "HAKU_COMPUTE_URL must be an http origin on a private network"
        );
        let edge_secret = SecretString::from(setting("HAKU_EDGE_SECRET")?);
        let secret = edge_secret.expose_secret();
        ensure!(
            secret.len() == EDGE_SECRET_LENGTH
                && secret.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "HAKU_EDGE_SECRET must contain 64 hexadecimal digits"
        );
        let max_message_size = match optional_setting("HAKU_MAX_MESSAGE_SIZE")? {
            Some(size) => size
                .parse()
                .context("HAKU_MAX_MESSAGE_SIZE must be a number of octets")?,
            None => DEFAULT_MAX_MESSAGE_SIZE,
        };
        let certificate_files = CertificateFiles {
            chain: setting("HAKU_TLS_CERTIFICATE")?.into(),
            key: setting("HAKU_TLS_KEY")?.into(),
        };
        Ok(Self {
            smtp_bind,
            imap_bind,
            hostname,
            compute_url,
            edge_secret,
            max_message_size,
            certificate_files,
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

fn optional_setting(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{name} must be valid UTF-8"),
    }
}
