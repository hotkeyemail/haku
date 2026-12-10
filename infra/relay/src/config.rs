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
            global: parse_or("HAKU_RELAY_GLOBAL_CONCURRENCY", defaults.global)?,
            per_domain: parse_or("HAKU_RELAY_PER_DOMAIN_CONCURRENCY", defaults.per_domain)?,
        };
        let message_size = parse_or("HAKU_MAX_MESSAGE_SIZE", DEFAULT_MAX_MESSAGE_SIZE)?;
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
