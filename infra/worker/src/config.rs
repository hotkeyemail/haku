//! Worker settings and startup-only Sending Connection configuration.

use std::{
    collections::BTreeMap,
    env, fs,
    net::IpAddr,
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use haku_contract::{
    DEFAULT_MAX_RETRY_WINDOW_DAYS, MAX_RETRY_DELAY_SECONDS_LIMIT, MAX_RETRY_WINDOW_DAYS_LIMIT,
};
use haku_delivery::relay::RelayClient;
use haku_jobs::{
    activation::LoadedConnection, retry::RetryPolicy, test_send::DEFAULT_INSTANCE_CLAIM_LIMIT,
};
use haku_telemetry::logging::Logging;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgConnectOptions;
use uuid::Uuid;

/// A service secret is 32 random bytes written as hex, like Compute's and Edge's.
const SERVICE_SECRET_HEX_LENGTH: usize = 64;
const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
/// Default retention for acknowledged Job diagnostics, in days.
const DEFAULT_DIAGNOSTIC_RETENTION_DAYS: u32 = 7;
/// Largest configurable retention, bounded to avoid unbounded registry growth.
const MAX_DIAGNOSTIC_RETENTION_DAYS: u32 = 365;

pub(crate) struct Config {
    pub(crate) registry: PgConnectOptions,
    pub(crate) sending: SendingConfig,
    pub(crate) relay: Option<RelayClient>,
    pub(crate) instance_claim_limit: NonZeroU32,
    pub(crate) retry: RetryPolicy,
    pub(crate) diagnostic_retention: Duration,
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
        let instance_claim_limit =
            instance_claim_limit(optional_setting("HAKU_WORKER_INSTANCE_CLAIM_LIMIT")?)?;
        let retry = retry_policy(optional_setting)?;
        let diagnostic_retention = diagnostic_retention(
            optional_setting("HAKU_JOB_DIAGNOSTIC_RETENTION_DAYS")?.as_deref(),
        )?;
        let relay = relay_client()?;
        let logging = Logging::new(
            optional_setting("HAKU_LOG_FORMAT")?.as_deref(),
            optional_setting("RUST_LOG")?.as_deref(),
        )?;
        Ok((
            Self {
                registry,
                sending,
                relay,
                instance_claim_limit,
                retry,
                diagnostic_retention,
                compute_url,
                compute_secret,
                message_directory,
            },
            logging,
        ))
    }
}

fn instance_claim_limit(value: Option<String>) -> Result<NonZeroU32> {
    value.map_or(Ok(DEFAULT_INSTANCE_CLAIM_LIMIT), |limit| {
        ensure!(
            limit.bytes().all(|byte| byte.is_ascii_digit()),
            "HAKU_WORKER_INSTANCE_CLAIM_LIMIT must be a positive integer"
        );
        limit
            .parse()
            .context("HAKU_WORKER_INSTANCE_CLAIM_LIMIT must be a positive integer")
    })
}

fn diagnostic_retention(value: Option<&str>) -> Result<Duration> {
    let days = match value {
        None => DEFAULT_DIAGNOSTIC_RETENTION_DAYS,
        Some(value) => value
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| value.parse::<u32>().ok())
            .flatten()
            .filter(|days| (1..=MAX_DIAGNOSTIC_RETENTION_DAYS).contains(days))
            .context("HAKU_JOB_DIAGNOSTIC_RETENTION_DAYS must be a whole number from 1 to 365")?,
    };
    Ok(Duration::from_secs(u64::from(days) * SECONDS_PER_DAY))
}

/// Relay uses a dedicated credential and a private HTTP listener.
fn relay_client() -> Result<Option<RelayClient>> {
    let Some(credential) = optional_setting("HAKU_RELAY_SECRET")? else {
        return Ok(None);
    };
    ensure!(
        credential.len() == SERVICE_SECRET_HEX_LENGTH
            && credential.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "HAKU_RELAY_SECRET must contain 64 hexadecimal digits"
    );
    let address = setting("HAKU_RELAY_ADDRESS")?
        .parse::<http::uri::Authority>()
        .map_err(|_invalid| anyhow::anyhow!("HAKU_RELAY_ADDRESS must be a host and port"))?;
    ensure!(
        !address.as_str().contains('@') && address.port_u16().is_some_and(|port| port != 0),
        "HAKU_RELAY_ADDRESS must be a host and nonzero port"
    );
    Ok(Some(RelayClient::new(address, credential.into())))
}

/// Reads the optional retry settings. The window is the variable Compute reads for DKIM
/// retention, so the two cannot drift.
fn retry_policy(setting: impl Fn(&str) -> Result<Option<String>>) -> Result<RetryPolicy> {
    let positive = |name: &str, limit: u32, unit: &str| -> Result<Option<u32>> {
        setting(name)?
            .map(|value| {
                value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit())
                    .then(|| value.parse().ok())
                    .flatten()
                    .filter(|number| (1..=limit).contains(number))
                    .with_context(|| {
                        format!("{name} must be a whole number of {unit} from 1 to {limit}")
                    })
            })
            .transpose()
    };
    let seconds = |name: &str, default: Duration| -> Result<Duration> {
        Ok(positive(name, MAX_RETRY_DELAY_SECONDS_LIMIT, "seconds")?
            .map_or(default, |seconds| Duration::from_secs(seconds.into())))
    };
    let defaults = RetryPolicy::default();
    let window_days = positive(
        "HAKU_MAX_RETRY_WINDOW_DAYS",
        MAX_RETRY_WINDOW_DAYS_LIMIT,
        "days",
    )?
    .unwrap_or(DEFAULT_MAX_RETRY_WINDOW_DAYS);
    let policy = RetryPolicy {
        first_delay: seconds("HAKU_RETRY_FIRST_DELAY_SECONDS", defaults.first_delay)?,
        max_delay: seconds("HAKU_RETRY_MAX_DELAY_SECONDS", defaults.max_delay)?,
        saturation_delay: seconds(
            "HAKU_RETRY_SATURATION_DELAY_SECONDS",
            defaults.saturation_delay,
        )?,
        window: Duration::from_secs(u64::from(window_days) * SECONDS_PER_DAY),
    };
    ensure!(
        policy.first_delay <= policy.max_delay,
        "HAKU_RETRY_MAX_DELAY_SECONDS must not be shorter than HAKU_RETRY_FIRST_DELAY_SECONDS"
    );
    Ok(policy)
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
    pub(crate) fn loaded_connections(
        &self,
        relay_available: bool,
    ) -> BTreeMap<String, LoadedConnection> {
        self.connections
            .iter()
            .filter(|(_, connection)| {
                relay_available || !matches!(connection.settings, ConnectionSettings::HakuRelay)
            })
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use haku_jobs::retry::RetryPolicy;

    use super::{diagnostic_retention, retry_policy};

    #[test]
    fn diagnostic_retention_accepts_only_days_in_range() -> anyhow::Result<()> {
        for (value, days) in [(None, 7), (Some("1"), 1), (Some("365"), 365)] {
            assert_eq!(
                diagnostic_retention(value)?,
                Duration::from_secs(days * 86400)
            );
        }
        for value in ["+7", "-1", "7d", "0", "366", ""] {
            assert!(diagnostic_retention(Some(value)).is_err());
        }
        Ok(())
    }

    fn read(settings: &[(&str, &str)]) -> anyhow::Result<RetryPolicy> {
        retry_policy(|name| {
            Ok(settings
                .iter()
                .find(|(setting, _)| *setting == name)
                .map(|(_, value)| (*value).to_owned()))
        })
    }

    #[test]
    fn every_part_of_the_retry_policy_is_configurable() -> anyhow::Result<()> {
        assert_eq!(read(&[])?, RetryPolicy::default());
        assert_eq!(
            read(&[
                ("HAKU_RETRY_FIRST_DELAY_SECONDS", "2"),
                ("HAKU_RETRY_MAX_DELAY_SECONDS", "8"),
                ("HAKU_RETRY_SATURATION_DELAY_SECONDS", "1"),
                ("HAKU_MAX_RETRY_WINDOW_DAYS", "3"),
            ])?,
            RetryPolicy {
                first_delay: Duration::from_secs(2),
                max_delay: Duration::from_secs(8),
                saturation_delay: Duration::from_secs(1),
                window: Duration::from_hours(72),
            }
        );
        Ok(())
    }

    #[test]
    fn the_largest_accepted_retry_settings_are_the_limits() -> anyhow::Result<()> {
        let policy = read(&[
            ("HAKU_RETRY_FIRST_DELAY_SECONDS", "31536000"),
            ("HAKU_RETRY_MAX_DELAY_SECONDS", "31536000"),
            ("HAKU_MAX_RETRY_WINDOW_DAYS", "365"),
        ])?;
        assert_eq!(policy.window, Duration::from_hours(24 * 365));
        assert_eq!(policy.first_delay, Duration::from_hours(24 * 365));
        Ok(())
    }

    #[test]
    fn an_unusable_retry_setting_stops_the_start_and_is_named() {
        for (name, value) in [
            ("HAKU_RETRY_FIRST_DELAY_SECONDS", "0"),
            ("HAKU_RETRY_MAX_DELAY_SECONDS", "4h"),
            // Shorter than the default first delay.
            ("HAKU_RETRY_MAX_DELAY_SECONDS", "60"),
            ("HAKU_RETRY_SATURATION_DELAY_SECONDS", "-1"),
            ("HAKU_MAX_RETRY_WINDOW_DAYS", "+5"),
            ("HAKU_MAX_RETRY_WINDOW_DAYS", "366"),
            ("HAKU_RETRY_FIRST_DELAY_SECONDS", "31536001"),
            ("HAKU_RETRY_SATURATION_DELAY_SECONDS", "4294967295"),
        ] {
            assert!(
                read(&[(name, value)]).is_err_and(|error| error.to_string().contains(name)),
                "{name}={value}"
            );
        }
    }
}

#[cfg(test)]
mod claim_limit_tests {
    use super::instance_claim_limit;
    #[test]
    fn claim_limit_requires_positive_digits() {
        for value in ["+1", "0", "-1", "1a"] {
            assert!(instance_claim_limit(Some(value.into())).is_err());
        }
        assert_eq!(
            instance_claim_limit(Some("1".into()))
                .ok()
                .map(std::num::NonZeroU32::get),
            Some(1)
        );
    }
}
