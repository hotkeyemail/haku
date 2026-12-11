//! Relay settings read and validated at startup.

use std::{env, net::SocketAddr, str::FromStr};

use anyhow::{Context, Result, anyhow, ensure};
use haku_contract::DEFAULT_MAX_MESSAGE_SIZE;
use haku_core::submission::PREPARED_MESSAGE_OVERHEAD;
use haku_relay::{
    destination::{
        AddressFamilies, DEFAULT_MAX_ADDRESSES, DEFAULT_MAX_MX_HOSTS, DnsName, Settings,
        StaticRoutes,
    },
    service::Concurrency,
};
use haku_telemetry::logging::Logging;
use secrecy::SecretString;

/// Standalone Relay binds only to loopback unless the deployment opts into a network bind.
const DEFAULT_BIND: SocketAddr = SocketAddr::V4(std::net::SocketAddrV4::new(
    std::net::Ipv4Addr::LOCALHOST,
    8082,
));
/// The dedicated Worker-to-Relay credential is 32 random bytes written as hex.
const SECRET_LENGTH: usize = 64;

pub(crate) struct Config {
    pub(crate) bind: SocketAddr,
    pub(crate) hostname: DnsName,
    pub(crate) credential: SecretString,
    pub(crate) destination: Settings,
    pub(crate) concurrency: Concurrency,
    pub(crate) body_limit: u64,
    pub(crate) logging: Logging,
}

impl Config {
    pub(crate) fn read() -> Result<Self> {
        let defaults = Concurrency::default();
        let concurrency = Concurrency {
            global: positive_concurrency("HAKU_RELAY_GLOBAL_CONCURRENCY", defaults.global)?,
            per_domain: positive_concurrency(
                "HAKU_RELAY_PER_DOMAIN_CONCURRENCY",
                defaults.per_domain,
            )?,
        };
        validate_concurrency(concurrency)?;
        let message_size = parse_or("HAKU_MAX_MESSAGE_SIZE", DEFAULT_MAX_MESSAGE_SIZE)?;
        validate_message_size(message_size)?;
        let body_limit = message_size
            .checked_add(PREPARED_MESSAGE_OVERHEAD)
            .context("HAKU_MAX_MESSAGE_SIZE leaves no room for preparation headers")?;
        Ok(Self {
            bind: parse_or("HAKU_RELAY_BIND", DEFAULT_BIND)?,
            hostname: required("HAKU_RELAY_HOSTNAME")?
                .parse()
                .map_err(|_error| anyhow!("HAKU_RELAY_HOSTNAME must be a DNS host name"))?,
            credential: credential()?,
            destination: Settings::new(
                parse_or("HAKU_RELAY_MAX_MX_HOSTS", DEFAULT_MAX_MX_HOSTS)?,
                parse_or("HAKU_RELAY_MAX_ADDRESSES", DEFAULT_MAX_ADDRESSES)?,
                parse_or("HAKU_RELAY_ADDRESS_FAMILIES", AddressFamilies::Both)?,
                parse_or("HAKU_RELAY_STATIC_ROUTES", StaticRoutes::default())?,
            ),
            concurrency,
            body_limit,
            logging: Logging::new(
                optional("HAKU_LOG_FORMAT")?.as_deref(),
                optional("RUST_LOG")?.as_deref(),
            )?,
        })
    }
}

fn positive_concurrency(
    name: &str,
    default: std::num::NonZeroUsize,
) -> Result<std::num::NonZeroUsize> {
    parse_concurrency(name, optional(name)?.as_deref(), default)
}

fn parse_concurrency(
    name: &str,
    value: Option<&str>,
    default: std::num::NonZeroUsize,
) -> Result<std::num::NonZeroUsize> {
    value.map_or(Ok(default), |value| {
        ensure!(
            value.bytes().all(|byte| byte.is_ascii_digit()),
            "invalid {name}"
        );
        value.parse().map_err(|_error| anyhow!("invalid {name}"))
    })
}

fn validate_concurrency(limits: Concurrency) -> Result<()> {
    ensure!(
        limits.per_domain <= limits.global,
        "HAKU_RELAY_PER_DOMAIN_CONCURRENCY must not exceed HAKU_RELAY_GLOBAL_CONCURRENCY"
    );
    Ok(())
}

fn validate_message_size(size: u64) -> Result<()> {
    ensure!(size > 0, "HAKU_MAX_MESSAGE_SIZE must be positive");
    Ok(())
}

fn credential() -> Result<SecretString> {
    let value = required("HAKU_RELAY_SECRET")?;
    ensure!(
        value.len() == SECRET_LENGTH && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "HAKU_RELAY_SECRET must contain 64 hexadecimal digits"
    );
    Ok(value.into())
}

fn required(name: &str) -> Result<String> {
    optional(name)?.ok_or_else(|| anyhow!("set {name}"))
}

fn parse_or<T: FromStr>(name: &str, default: T) -> Result<T> {
    optional(name)?.map_or(Ok(default), |value| {
        value.parse().map_err(|_error| anyhow!("invalid {name}"))
    })
}

fn optional(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(anyhow!("{name} must be UTF-8")),
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_concurrency, validate_concurrency, validate_message_size};
    use haku_relay::service::Concurrency;
    use std::num::NonZeroUsize;

    #[test]
    fn concurrency_requires_positive_digits_and_valid_relationship() {
        let one = NonZeroUsize::new(1).expect("one is nonzero");
        let two = NonZeroUsize::new(2).expect("two is nonzero");
        for name in [
            "HAKU_RELAY_GLOBAL_CONCURRENCY",
            "HAKU_RELAY_PER_DOMAIN_CONCURRENCY",
        ] {
            for value in ["+1", "0", "-1", "1a"] {
                assert!(
                    parse_concurrency(name, Some(value), one)
                        .is_err_and(|error| error.to_string().contains(name))
                );
            }
            assert_eq!(parse_concurrency(name, Some("2"), one).ok(), Some(two));
        }
        assert!(
            validate_concurrency(Concurrency {
                global: one,
                per_domain: two
            })
            .is_err()
        );
        assert!(
            validate_concurrency(Concurrency {
                global: two,
                per_domain: two
            })
            .is_ok()
        );
    }

    #[test]
    fn zero_message_size_prevents_startup() {
        assert!(
            validate_message_size(0)
                .is_err_and(|error| error.to_string().contains("HAKU_MAX_MESSAGE_SIZE"))
        );
        assert!(validate_message_size(1).is_ok());
    }
}
