//! Read and validate Edge settings before accepting connections.

use std::{env, net::SocketAddr};

use anyhow::{Context, Result, ensure};
use haku_contract::DEFAULT_MAX_MESSAGE_SIZE;
use haku_protocol::smtp::SessionConfig;
use haku_telemetry::logging::Logging;
use reqwest::Url;
use secrecy::{ExposeSecret, SecretString};

use crate::tls::CertificateFiles;

/// Edge's token for Compute is 32 random bytes encoded in hex.
const EDGE_SECRET_LENGTH: usize = 64;

/// SMTP listeners and their shared session settings.
pub(crate) struct SmtpConfig {
    pub(crate) inbound: SocketAddr,
    pub(crate) submission: SocketAddr,
    pub(crate) submissions: SocketAddr,
    pub(crate) session: SessionConfig,
}

/// Edge's deployment settings.
pub(crate) struct Config {
    pub(crate) smtp: SmtpConfig,
    pub(crate) imap_bind: SocketAddr,
    pub(crate) imap_tls_bind: SocketAddr,
    pub(crate) jmap_bind: SocketAddr,
    /// The origin clients reach JMAP at, such as `https://mail.example.com`.
    pub(crate) jmap_origin: String,
    pub(crate) compute_url: Url,
    pub(crate) edge_secret: SecretString,
    pub(crate) max_message_size: u64,
    pub(crate) certificate_files: CertificateFiles,
    pub(crate) logging: Logging,
}

impl Config {
    pub(crate) fn read() -> Result<Self> {
        let smtp_bind = setting("HAKU_EDGE_SMTP_BIND")?
            .parse()
            .context("HAKU_EDGE_SMTP_BIND must be a socket address")?;
        let starttls_bind = setting("HAKU_EDGE_SUBMISSION_BIND")?
            .parse()
            .context("HAKU_EDGE_SUBMISSION_BIND must be a socket address")?;
        let implicit_tls_bind = setting("HAKU_EDGE_SUBMISSIONS_BIND")?
            .parse()
            .context("HAKU_EDGE_SUBMISSIONS_BIND must be a socket address")?;
        let imap_bind = setting("HAKU_EDGE_IMAP_BIND")?
            .parse()
            .context("HAKU_EDGE_IMAP_BIND must be a socket address")?;
        let imap_tls_bind = setting("HAKU_EDGE_IMAP_TLS_BIND")?
            .parse()
            .context("HAKU_EDGE_IMAP_TLS_BIND must be a socket address")?;
        let jmap_bind = setting("HAKU_EDGE_JMAP_BIND")?
            .parse()
            .context("HAKU_EDGE_JMAP_BIND must be a socket address")?;
        let jmap_origin = jmap_origin(&setting("HAKU_EDGE_JMAP_ORIGIN")?)?;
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
        let max_message_size = message_size(optional_setting("HAKU_MAX_MESSAGE_SIZE")?)?;
        let certificate_files = CertificateFiles {
            chain: setting("HAKU_TLS_CERTIFICATE")?.into(),
            key: setting("HAKU_TLS_KEY")?.into(),
        };
        let logging = Logging::new(
            optional_setting("HAKU_LOG_FORMAT")?.as_deref(),
            optional_setting("RUST_LOG")?.as_deref(),
        )?;
        Ok(Self {
            smtp: SmtpConfig {
                inbound: smtp_bind,
                submission: starttls_bind,
                submissions: implicit_tls_bind,
                session: SessionConfig {
                    hostname,
                    max_message_size,
                },
            },
            imap_bind,
            imap_tls_bind,
            jmap_bind,
            jmap_origin,
            compute_url,
            edge_secret,
            max_message_size,
            certificate_files,
            logging,
        })
    }
}

/// Checks the public JMAP origin: a scheme, host and optional port, nothing more.
fn jmap_origin(value: &str) -> Result<String> {
    let url: Url = value
        .parse()
        .context("HAKU_EDGE_JMAP_ORIGIN must be a URL")?;
    ensure!(
        matches!(url.scheme(), "https" | "http")
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "HAKU_EDGE_JMAP_ORIGIN must be an http or https origin, without a path"
    );
    Ok(url.origin().ascii_serialization())
}

fn setting(name: &str) -> Result<String> {
    // VarError::NotUnicode can contain the original value.
    let value = env::var(name)
        .map_err(|_environment_error| anyhow::anyhow!("{name} must be set to valid UTF-8"))?;
    ensure!(!value.is_empty(), "{name} must not be empty");
    Ok(value)
}

fn message_size(value: Option<String>) -> Result<u64> {
    let size: u64 = value.map_or(Ok(DEFAULT_MAX_MESSAGE_SIZE), |size| {
        size.parse()
            .context("HAKU_MAX_MESSAGE_SIZE must be a number of octets")
    })?;
    ensure!(size > 0, "HAKU_MAX_MESSAGE_SIZE must be positive");
    Ok(size)
}

fn optional_setting(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{name} must be valid UTF-8"),
    }
}

#[cfg(test)]
mod message_size_tests {
    use super::message_size;

    #[test]
    fn zero_message_size_prevents_startup() {
        assert!(
            message_size(Some("0".into()))
                .is_err_and(|error| error.to_string().contains("HAKU_MAX_MESSAGE_SIZE"))
        );
        assert_eq!(message_size(Some("1".into())).ok(), Some(1));
    }
}
