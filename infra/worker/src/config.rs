//! Worker settings and startup-only Sending Connection configuration.

use std::{
    collections::BTreeMap,
    env, fs,
    net::IpAddr,
    num::NonZeroU32,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use haku_jobs::{activation::LoadedConnection, test_send::DEFAULT_INSTANCE_CLAIM_LIMIT};
use haku_telemetry::logging::Logging;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgConnectOptions;
use uuid::Uuid;

/// A service secret is 32 random bytes written as hex, like Compute's and Edge's.
const SERVICE_SECRET_HEX_LENGTH: usize = 64;

pub(crate) struct Config {
    pub(crate) registry: PgConnectOptions,
    pub(crate) sending: SendingConfig,
    pub(crate) instance_claim_limit: NonZeroU32,
    pub(crate) compute_url: reqwest::Url,
    pub(crate) compute_secret: SecretString,
    pub(crate) message_directory: PathBuf,
}

impl Config {
    pub(crate) fn read() -> Result<(Self, Logging)> {
        let sending = optional_setting("HAKU_SENDING_CONFIG")?.map_or_else(
            || Ok(SendingConfig::default()),
            |path| SendingConfig::read(Path::new(&path)),
        )?;
        let registry = setting("HAKU_REGISTRY_URL")?
            .parse()
            .map_err(|_url_error| {
                anyhow::anyhow!("HAKU_REGISTRY_URL must be a PostgreSQL connection URL")
            })?;
        let compute_url = reqwest::Url::parse(&setting("HAKU_COMPUTE_URL")?)
            .context("HAKU_COMPUTE_URL must be an HTTP origin")?;
        ensure!(
            matches!(compute_url.scheme(), "http" | "https")
                && compute_url.host().is_some()
                && compute_url.username().is_empty()
                && compute_url.password().is_none()
                && compute_url.path() == "/"
                && compute_url.query().is_none()
                && compute_url.fragment().is_none(),
            "HAKU_COMPUTE_URL must be an HTTP origin without credentials"
        );
        let compute_secret = SecretString::from(setting("HAKU_WORKER_SECRET")?);
        ensure!(
            compute_secret.expose_secret().len() == SERVICE_SECRET_HEX_LENGTH
                && compute_secret
                    .expose_secret()
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "HAKU_WORKER_SECRET must contain 64 hexadecimal digits"
        );
        let message_directory = PathBuf::from(setting("HAKU_MESSAGE_DIRECTORY")?);
        ensure!(
            message_directory.is_dir(),
            "HAKU_MESSAGE_DIRECTORY must be an accessible directory"
        );
        let instance_claim_limit = optional_setting("HAKU_WORKER_INSTANCE_CLAIM_LIMIT")?
            .map_or(Ok(DEFAULT_INSTANCE_CLAIM_LIMIT), |limit| limit.parse())
            .context("HAKU_WORKER_INSTANCE_CLAIM_LIMIT must be a positive integer")?;
        let logging = Logging::new(
            optional_setting("HAKU_LOG_FORMAT")?.as_deref(),
            optional_setting("RUST_LOG")?.as_deref(),
        )?;
        Ok((
            Self {
                registry,
                sending,
                instance_claim_limit,
                compute_url,
                compute_secret,
                message_directory,
            },
            logging,
        ))
    }
}

/// Passwords stay in memory alongside the public settings they apply to.
#[derive(Default)]
pub(crate) struct SendingConfig {
    connections: BTreeMap<String, SendingConnection>,
    pub(crate) assignments: BTreeMap<Uuid, Assignment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendingConfigFile {
    #[serde(default)]
    connections: BTreeMap<String, ConnectionConfig>,
    #[serde(default)]
    assignments: BTreeMap<Uuid, Assignment>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ConnectionConfig {
    ExternalSmtp {
        host: String,
        port: u16,
        tls: SmtpTls,
        username: String,
        password_file: PathBuf,
    },
    HakuRelay {},
}

pub(crate) struct SendingConnection {
    pub(crate) settings: ConnectionSettings,
    pub(crate) password: Option<SecretString>,
}

/// The only connection representation allowed to be serialized into the catalog.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ConnectionSettings {
    ExternalSmtp {
        host: String,
        port: u16,
        tls: SmtpTls,
        username: String,
    },
    HakuRelay,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SmtpTls {
    ImplicitTls,
    Starttls,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Assignment {
    default: Option<String>,
    #[serde(default)]
    domains: BTreeMap<String, String>,
}

impl SendingConfig {
    fn read(path: &Path) -> Result<Self> {
        let contents = fs::read(path).context("cannot read HAKU_SENDING_CONFIG")?;
        let file: SendingConfigFile = serde_json::from_slice(&contents).map_err(|error| {
            anyhow::anyhow!(
                "invalid Sending Connection configuration at line {}, column {}",
                error.line(),
                error.column()
            )
        })?;
        for name in file.connections.keys() {
            ensure!(
                valid_connection_name(name),
                "invalid Sending Connection name"
            );
        }
        for assignment in file.assignments.values() {
            ensure!(
                assignment.domains.keys().all(|domain| {
                    valid_dns_name(domain) && !domain.bytes().any(|byte| byte.is_ascii_uppercase())
                }),
                "assignment Domain overrides must use canonical DNS names"
            );
            ensure!(
                assignment
                    .default
                    .iter()
                    .chain(assignment.domains.values())
                    .all(|name| file.connections.contains_key(name)),
                "assignment refers to an unknown Sending Connection"
            );
        }
        let directory = path
            .parent()
            .context("HAKU_SENDING_CONFIG must name a file")?;
        let connections = file
            .connections
            .into_iter()
            .map(|(name, connection)| Ok((name, connection.load(directory)?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            connections,
            assignments: file.assignments,
        })
    }

    pub(crate) fn connection(&self, name: &str) -> Option<&SendingConnection> {
        self.connections.get(name)
    }

    /// The connections Sending Activations are verified against, with settings as the catalog shows them.
    pub(crate) fn loaded_connections(&self) -> BTreeMap<String, LoadedConnection> {
        self.connections
            .iter()
            .map(|(name, connection)| {
                // Plain structs of strings and numbers always serialize to a JSON object.
                let settings = serde_json::to_value(&connection.settings)
                    .expect("a Sending Connection serializes to JSON");
                let loaded = LoadedConnection {
                    settings,
                    password: connection.password.clone(),
                };
                (name.clone(), loaded)
            })
            .collect()
    }

    pub(crate) fn connection_settings(&self) -> BTreeMap<&str, &ConnectionSettings> {
        self.connections
            .iter()
            .map(|(name, connection)| (name.as_str(), &connection.settings))
            .collect()
    }
}

impl ConnectionConfig {
    fn load(self, directory: &Path) -> Result<SendingConnection> {
        match self {
            Self::ExternalSmtp {
                host,
                port,
                tls,
                username,
                password_file,
            } => {
                let dns_host = host.strip_suffix('.').unwrap_or(&host);
                ensure!(
                    valid_dns_name(dns_host) || host.parse::<IpAddr>().is_ok(),
                    "external_smtp host must be a DNS name or IP address"
                );
                ensure!(port != 0, "external_smtp port must be nonzero");
                ensure!(
                    !username.trim().is_empty() && !username.chars().any(char::is_control),
                    "external_smtp username must contain non-control text"
                );
                Ok(SendingConnection {
                    settings: ConnectionSettings::ExternalSmtp {
                        host,
                        port,
                        tls,
                        username,
                    },
                    password: Some(read_password(&directory.join(password_file))?),
                })
            }
            Self::HakuRelay {} => Ok(SendingConnection {
                settings: ConnectionSettings::HakuRelay,
                password: None,
            }),
        }
    }
}

fn read_password(path: &Path) -> Result<SecretString> {
    let mut password =
        fs::read_to_string(path).context("cannot read external_smtp password file")?;
    if password.ends_with('\n') {
        password.truncate(password.len() - if password.ends_with("\r\n") { 2 } else { 1 });
    }
    ensure!(
        !password.is_empty() && !password.contains(['\r', '\n', '\0']),
        "external_smtp password file must contain one nonempty password"
    );
    Ok(SecretString::from(password))
}

fn valid_connection_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && name != "none"
}

fn valid_dns_name(name: &str) -> bool {
    /// RFC 1035 §2.3.4: a name is at most 253 characters in text form, a label at most 63.
    const DNS_NAME_LIMIT: usize = 253;
    /// RFC 1035 §2.3.4.
    const DNS_LABEL_LIMIT: usize = 63;
    name.len() <= DNS_NAME_LIMIT
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= DNS_LABEL_LIMIT
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn setting(name: &str) -> Result<String> {
    optional_setting(name)?.with_context(|| format!("{name} must be set"))
}

fn optional_setting(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => bail!("{name} must be valid UTF-8"),
    }
}
