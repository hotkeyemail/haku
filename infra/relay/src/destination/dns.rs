//! The DNS lookups the destination policy needs, behind an interface a test can replace,
//! and the production resolver built on `hickory-resolver`.

use std::{future::Future, net::IpAddr, net::SocketAddr};

use hickory_resolver::{
    ResolverBuilder, TokioResolver,
    config::{ConnectionConfig, NameServerConfig, ResolverConfig},
    lookup::Lookup,
    net::{DnsError, NetError, NoRecords, runtime::TokioRuntimeProvider},
    proto::{
        op::ResponseCode,
        rr::{RData, Record, RecordType},
    },
};

use super::DnsName;

/// How long one DNS query may take before it counts as unavailable.
/// Matches Compute's DNS timeout in `haku-auth`, so both resolve on the same terms.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Maximum DNS responses the resolver cache keeps. Matches Compute's cache size in `haku-auth`.
pub const CACHE_SIZE: u64 = 8_192;

/// A DNS lookup that timed out or failed on the server side, so its answer is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("DNS lookup failed temporarily")]
pub struct Unavailable;

/// What a lookup found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer<T> {
    /// The name has records of the requested type.
    Records(Vec<T>),
    /// The name exists but has no records of the requested type.
    NoRecords,
    /// The name does not exist.
    NameNotFound,
}

/// The target of one MX record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MxExchange {
    /// The root name, which RFC 7505 defines as a null MX: the domain accepts no mail.
    Null,
    /// A host name, or a target that is not one. The policy decides which, so the
    /// resolver passes the name as written, without the trailing dot.
    Name(String),
}

/// One MX record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MxRecord {
    /// The record's preference. Lower values are tried first.
    pub preference: u16,
    /// Where the record points.
    pub exchange: MxExchange,
}

/// Looks up the records the destination policy needs.
///
/// Each method performs one network query per call. The policy calls each once per request.
pub trait Resolver: Send + Sync {
    /// Looks up the MX records of `domain`.
    ///
    /// # Errors
    ///
    /// Returns [`Unavailable`] when the lookup timed out or the server failed.
    fn mx_records(
        &self,
        domain: &DnsName,
    ) -> impl Future<Output = Result<Answer<MxRecord>, Unavailable>> + Send;

    /// Looks up the IPv4 and IPv6 addresses of `host`.
    ///
    /// # Errors
    ///
    /// Returns [`Unavailable`] when either the A or the AAAA lookup timed out or the server failed.
    fn addresses(
        &self,
        host: &DnsName,
    ) -> impl Future<Output = Result<Answer<IpAddr>, Unavailable>> + Send;
}

/// The production resolver: `hickory-resolver` with a TTL-respecting cache.
pub struct HickoryResolver {
    inner: TokioResolver,
}

impl std::fmt::Debug for HickoryResolver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HickoryResolver")
            .finish_non_exhaustive()
    }
}

impl HickoryResolver {
    /// Builds a resolver from the system's DNS configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the system configuration cannot be read or the resolver cannot be built.
    pub fn from_system() -> Result<Self, NetError> {
        Self::build(TokioResolver::builder_tokio()?)
    }

    /// Builds a resolver that queries these name servers over UDP only.
    ///
    /// # Errors
    ///
    /// Returns an error if the resolver cannot be built.
    pub fn with_name_servers(name_servers: &[SocketAddr]) -> Result<Self, NetError> {
        let servers = name_servers
            .iter()
            .map(|address| {
                let mut connection = ConnectionConfig::udp();
                connection.port = address.port();
                NameServerConfig::new(address.ip(), true, vec![connection])
            })
            .collect();
        Self::build(TokioResolver::builder_with_config(
            ResolverConfig::from_name_servers(servers),
            TokioRuntimeProvider::default(),
        ))
    }

    /// Applies the settings Compute uses, so both services resolve mail names the same way.
    fn build(mut builder: ResolverBuilder<TokioRuntimeProvider>) -> Result<Self, NetError> {
        let options = builder.options_mut();
        options.timeout = TIMEOUT;
        options.attempts = 1;
        options.cache_size = CACHE_SIZE;
        options.positive_min_ttl = None;
        options.negative_min_ttl = None;
        Ok(Self {
            inner: builder.build()?,
        })
    }

    /// Queries the absolute name, so the system's search domains are never appended to it.
    async fn lookup(&self, name: &DnsName, record_type: RecordType) -> Result<Lookup, NetError> {
        let absolute = format!("{name}.");
        self.inner.lookup(absolute.as_str(), record_type).await
    }
}

impl Resolver for HickoryResolver {
    async fn mx_records(&self, domain: &DnsName) -> Result<Answer<MxRecord>, Unavailable> {
        match self.lookup(domain, RecordType::MX).await {
            Ok(lookup) => Ok(Answer::from_list(
                lookup.answers().iter().filter_map(mx_record).collect(),
            )),
            Err(error) => classify(&error),
        }
    }

    async fn addresses(&self, host: &DnsName) -> Result<Answer<IpAddr>, Unavailable> {
        let mut addresses = Vec::new();
        for record_type in [RecordType::A, RecordType::AAAA] {
            match self.lookup(host, record_type).await {
                Ok(lookup) => addresses.extend(lookup.answers().iter().filter_map(address_record)),
                // NXDOMAIN and NODATA mean this record type has no addresses.
                Err(error) => {
                    classify::<IpAddr>(&error)?;
                }
            }
        }
        Ok(Answer::from_list(addresses))
    }
}

impl<T> Answer<T> {
    fn from_list(items: Vec<T>) -> Self {
        if items.is_empty() {
            Self::NoRecords
        } else {
            Self::Records(items)
        }
    }
}

fn address_record(record: &Record) -> Option<IpAddr> {
    if let RData::A(address) = &record.data {
        return Some(IpAddr::V4(address.0));
    }
    if let RData::AAAA(address) = &record.data {
        return Some(IpAddr::V6(address.0));
    }
    None
}

fn mx_record(record: &Record) -> Option<MxRecord> {
    let RData::MX(mx) = &record.data else {
        return None;
    };
    let exchange = if mx.exchange.is_root() {
        MxExchange::Null
    } else {
        MxExchange::Name(mx.exchange.to_ascii().trim_end_matches('.').to_owned())
    };
    Some(MxRecord {
        preference: mx.preference,
        exchange,
    })
}

/// Maps a failed lookup to an answer or to [`Unavailable`].
///
/// NXDOMAIN and NODATA are answers, and any other failure, including SERVFAIL and
/// timeouts, is unavailable: its outcome is unknown, so it must not become a permanent one.
fn classify<T>(error: &NetError) -> Result<Answer<T>, Unavailable> {
    if error.is_nx_domain() {
        return Ok(Answer::NameNotFound);
    }
    if let NetError::Dns(DnsError::NoRecordsFound(NoRecords {
        response_code: ResponseCode::NoError,
        ..
    })) = error
    {
        return Ok(Answer::NoRecords);
    }
    Err(Unavailable)
}
