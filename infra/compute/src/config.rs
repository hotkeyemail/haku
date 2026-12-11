//! Read and validate Compute settings before serving HTTP.

use std::{env, net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, ensure};
use haku_auth::dkim::KeyEncryptionKey;
use haku_contract::{
    DEFAULT_MAX_MESSAGE_SIZE, DEFAULT_MAX_RETRY_WINDOW_DAYS, MAX_RETRY_WINDOW_DAYS_LIMIT,
};
use haku_storage::{RetentionSeconds, SendingLimits};
use haku_telemetry::logging::Logging;
use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgConnectOptions;

/// Days that providers and intermediate servers may take to deliver a Message they accepted,
/// overridden by `HAKU_DKIM_TRANSIT_MARGIN_DAYS`.
const DEFAULT_DKIM_TRANSIT_MARGIN_DAYS: u32 = 7;

/// Days a Submission's record is kept after its delivery ends, overridden by
/// `HAKU_SUBMISSION_RETENTION_DAYS`.
const DEFAULT_SUBMISSION_RETENTION_DAYS: u32 = 30;

/// Seconds in a configured day.
pub(crate) const SECONDS_PER_DAY: i64 = 86_400;

/// Default Submission retention in seconds, as used in Compute test fixtures.
#[cfg(test)]
pub(crate) const DEFAULT_SUBMISSION_RETENTION: u64 =
    DEFAULT_SUBMISSION_RETENTION_DAYS as u64 * SECONDS_PER_DAY.unsigned_abs();

/// Compute's deployment settings.
pub(crate) struct Config {
    pub(crate) bind: SocketAddr,
    pub(crate) registry: PgConnectOptions,
    pub(crate) instance_directory: PathBuf,
    pub(crate) control_plane_secret: SecretString,
    pub(crate) edge_secret: SecretString,
    pub(crate) worker_secret: SecretString,
    pub(crate) max_message_size: u64,
    pub(crate) sending_limits: SendingLimits,
    /// Seconds a Submission's record is kept after Compute applies its terminal status.
    pub(crate) submission_retention: u64,
    pub(crate) key_encryption_key: Option<KeyEncryptionKey>,
    pub(crate) dns_server: Option<SocketAddr>,
    /// Days since Submission acceptance during which Worker can start delivery.
    pub(crate) retry_window_days: u32,
    /// How long a demoted selector's record stays published before it may be removed.
    pub(crate) dkim_retention: RetentionSeconds,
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
        let max_message_size = message_size(optional_setting("HAKU_MAX_MESSAGE_SIZE")?)?;
        let key_encryption_key =
            key_encryption_key(optional_setting("HAKU_DKIM_KEY_ENCRYPTION_KEY")?)?;
        let dns_server = optional_setting("HAKU_DKIM_DNS_SERVER")?
            .map(|address| {
                address
                    .parse()
                    .context("HAKU_DKIM_DNS_SERVER must be a socket address")
            })
            .transpose()?;
        let (retry_window_days, dkim_retention) = sending_retention(
            optional_setting("HAKU_MAX_RETRY_WINDOW_DAYS")?,
            optional_setting("HAKU_DKIM_TRANSIT_MARGIN_DAYS")?,
        )?;
        let sending_limits = sending_limits(
            optional_setting(MAIL_ACCOUNT_RECIPIENT_LIMIT)?,
            optional_setting(INSTANCE_RECIPIENT_LIMIT)?,
        )?;
        let submission_retention =
            submission_retention(optional_setting("HAKU_SUBMISSION_RETENTION_DAYS")?)?;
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
            worker_secret,
            max_message_size,
            sending_limits,
            submission_retention,
            key_encryption_key,
            dns_server,
            retry_window_days,
            dkim_retention,
            logging,
        })
    }
}

const MAIL_ACCOUNT_RECIPIENT_LIMIT: &str = "HAKU_MAIL_ACCOUNT_DAILY_RECIPIENT_LIMIT";
const INSTANCE_RECIPIENT_LIMIT: &str = "HAKU_INSTANCE_DAILY_RECIPIENT_LIMIT";

fn sending_limits(mail_account: Option<String>, instance: Option<String>) -> Result<SendingLimits> {
    let defaults = SendingLimits::default();
    Ok(SendingLimits {
        mail_account: recipient_limit(
            MAIL_ACCOUNT_RECIPIENT_LIMIT,
            mail_account,
            defaults.mail_account,
        )?,
        instance: recipient_limit(INSTANCE_RECIPIENT_LIMIT, instance, defaults.instance)?,
    })
}

fn recipient_limit(name: &str, value: Option<String>, default: i64) -> Result<i64> {
    let Some(value) = value else {
        return Ok(default);
    };
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
        .filter(|limit| *limit > 0)
        .with_context(|| format!("{name} must be a positive whole number of recipients"))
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

/// The retry window in days and the DKIM retention in seconds.
fn sending_retention(
    retry_window: Option<String>,
    transit_margin: Option<String>,
) -> Result<(u32, RetentionSeconds)> {
    let retry_window = days(
        "HAKU_MAX_RETRY_WINDOW_DAYS",
        retry_window,
        DEFAULT_MAX_RETRY_WINDOW_DAYS,
        MAX_RETRY_WINDOW_DAYS_LIMIT,
    )?;
    let transit_margin = days(
        "HAKU_DKIM_TRANSIT_MARGIN_DAYS",
        transit_margin,
        DEFAULT_DKIM_TRANSIT_MARGIN_DAYS,
        u32::MAX,
    )?;
    let retention = (RetentionSeconds::from(retry_window) + RetentionSeconds::from(transit_margin))
        * SECONDS_PER_DAY;
    Ok((retry_window, retention))
}

/// How long a finished Submission's record is kept, in seconds.
fn submission_retention(days_setting: Option<String>) -> Result<u64> {
    let days = days(
        "HAKU_SUBMISSION_RETENTION_DAYS",
        days_setting,
        DEFAULT_SUBMISSION_RETENTION_DAYS,
        u32::MAX,
    )?;
    Ok(u64::from(days) * SECONDS_PER_DAY.unsigned_abs())
}

/// Reads an optional whole number of days from 1 to `limit`.
fn days(name: &str, value: Option<String>, default: u32, limit: u32) -> Result<u32> {
    let Some(value) = value else {
        return Ok(default);
    };
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
        .filter(|days| (1..=limit).contains(days))
        .with_context(|| {
            if limit == u32::MAX {
                format!("{name} must be a positive whole number of days")
            } else {
                format!("{name} must be a whole number of days from 1 to {limit}")
            }
        })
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
    use super::{key_encryption_key, sending_limits, sending_retention, submission_retention};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn recipient_limits_have_independent_defaults_and_overrides() -> anyhow::Result<()> {
        let limits = sending_limits(None, None)?;
        assert_eq!((limits.mail_account, limits.instance), (500, 5_000));
        let limits = sending_limits(Some("40".into()), None)?;
        assert_eq!((limits.mail_account, limits.instance), (40, 5_000));
        let limits = sending_limits(None, Some("90".into()))?;
        assert_eq!((limits.mail_account, limits.instance), (500, 90));
        Ok(())
    }

    #[test]
    fn an_invalid_recipient_limit_stops_startup_and_names_the_setting() {
        for invalid in ["0", "-1", "+5", "1.5", "5d", " 5", "9223372036854775808"] {
            let value = Some(invalid.to_owned());
            assert!(
                sending_limits(value.clone(), None).is_err_and(|error| error
                    .to_string()
                    .contains("HAKU_MAIL_ACCOUNT_DAILY_RECIPIENT_LIMIT")),
                "{invalid:?}"
            );
            assert!(
                sending_limits(None, value).is_err_and(|error| error
                    .to_string()
                    .contains("HAKU_INSTANCE_DAILY_RECIPIENT_LIMIT")),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn compute_starts_without_a_key_encryption_key() -> anyhow::Result<()> {
        assert!(key_encryption_key(None)?.is_none());
        assert!(key_encryption_key(Some(KEY.to_owned()))?.is_some());
        Ok(())
    }

    const DAY: i64 = 86_400;

    #[test]
    fn a_retired_record_stays_published_for_five_plus_seven_days_by_default() -> anyhow::Result<()>
    {
        assert_eq!(sending_retention(None, None)?, (5, 12 * DAY));
        Ok(())
    }

    #[test]
    fn each_retention_setting_overrides_its_own_part_of_the_window() -> anyhow::Result<()> {
        let days = |text: &str| Some(text.to_owned());
        assert_eq!(sending_retention(days("2"), None)?, (2, 9 * DAY));
        assert_eq!(sending_retention(None, days("1"))?, (5, 6 * DAY));
        assert_eq!(sending_retention(days("10"), days("20"))?, (10, 30 * DAY));
        Ok(())
    }

    #[test]
    fn the_retry_window_is_bounded_where_the_database_can_still_add_it() -> anyhow::Result<()> {
        let days = |text: &str| Some(text.to_owned());
        assert_eq!(sending_retention(days("365"), None)?.0, 365);
        assert!(
            sending_retention(days("366"), None)
                .is_err_and(|error| error.to_string().contains("HAKU_MAX_RETRY_WINDOW_DAYS"))
        );
        Ok(())
    }

    #[test]
    fn a_retention_setting_that_is_not_a_positive_number_of_days_stops_the_start() {
        for invalid in ["0", "-1", "+5", "1.5", "5d", " 5", "4294967296"] {
            let value = Some(invalid.to_owned());
            assert!(
                sending_retention(value.clone(), None)
                    .is_err_and(|error| error.to_string().contains("HAKU_MAX_RETRY_WINDOW_DAYS")),
                "{invalid:?}"
            );
            assert!(
                sending_retention(None, value).is_err_and(|error| error
                    .to_string()
                    .contains("HAKU_DKIM_TRANSIT_MARGIN_DAYS")),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn finished_submissions_are_kept_for_30_days_unless_set_otherwise() -> anyhow::Result<()> {
        assert_eq!(submission_retention(None)?, 30 * DAY.unsigned_abs());
        assert_eq!(
            submission_retention(Some("1".to_owned()))?,
            DAY.unsigned_abs()
        );
        for invalid in ["0", "-1", "1.5", "30d", "4294967296"] {
            assert!(
                submission_retention(Some(invalid.to_owned())).is_err_and(|error| error
                    .to_string()
                    .contains("HAKU_SUBMISSION_RETENTION_DAYS")),
                "{invalid:?}"
            );
        }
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
