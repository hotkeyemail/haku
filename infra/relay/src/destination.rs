//! The destination policy: which socket addresses the relay connects to for a destination
//! domain, and the outcome every recipient gets when there are none.
//!
//! [`Policy::candidates`] resolves a domain once per call and returns the addresses to try,
//! in order, each with the name to use for TLS server name indication. The SMTP client
//! connects only to those addresses, never to a host name, so a name that resolves
//! differently later cannot move a connection to a non-public address.

use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    net::{IpAddr, SocketAddr},
    num::NonZeroUsize,
    str::FromStr,
};

mod address;
pub mod dns;
pub mod random;

use dns::{Answer, MxExchange, MxRecord, Resolver, Unavailable};
use random::Source;

/// The port every MX host and implicit MX address is contacted on.
const SMTP_PORT: u16 = 25;

/// The most MX hosts one request tries, unless the relay is configured otherwise.
/// The spec fixes this default; it bounds the DNS work one request can cause.
pub const DEFAULT_MAX_MX_HOSTS: NonZeroUsize = match NonZeroUsize::new(5) {
    Some(limit) => limit,
    None => NonZeroUsize::MIN,
};

/// The most socket addresses one request tries, counting every failed connection,
/// unless the relay is configured otherwise.
pub const DEFAULT_MAX_ADDRESSES: NonZeroUsize = match NonZeroUsize::new(10) {
    Some(limit) => limit,
    None => NonZeroUsize::MIN,
};

/// A null MX, which RFC 7505 section 3 defines as the domain's only MX record.
const NULL_MX: MxRecord = MxRecord {
    preference: 0,
    exchange: MxExchange::Null,
};

/// The longest DNS name in presentation form, RFC 1035 section 2.3.4.
const MAX_NAME_LENGTH: usize = 253;

/// The longest DNS label, RFC 1035 section 2.3.4.
const MAX_LABEL_LENGTH: usize = 63;

/// A DNS host name in canonical form: ASCII lowercase, without a trailing dot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DnsName(String);

impl DnsName {
    /// Parses `name`, accepting any ASCII case and one optional trailing dot.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is empty or too long, or a label is empty, too long,
    /// or contains a character other than an ASCII letter, digit or hyphen at its edges or middle.
    pub fn new(name: &str) -> Result<Self, InvalidDnsName> {
        let trimmed = name.strip_suffix('.').unwrap_or(name);
        let valid = !trimmed.is_empty()
            && trimmed.len() <= MAX_NAME_LENGTH
            && trimmed.split('.').all(valid_label);
        if !valid {
            return Err(InvalidDnsName(name.to_owned()));
        }
        Ok(Self(trimmed.to_ascii_lowercase()))
    }

    /// Returns the name in canonical form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn valid_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    let edges_ok = bytes
        .first()
        .zip(bytes.last())
        .is_some_and(|(first, last)| *first != b'-' && *last != b'-');
    edges_ok
        && bytes.len() <= MAX_LABEL_LENGTH
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
}

impl fmt::Display for DnsName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for DnsName {
    type Err = InvalidDnsName;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::new(name)
    }
}

/// A string that is not a DNS host name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidDnsName(String);

impl fmt::Display for InvalidDnsName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?} is not a DNS host name", self.0)
    }
}

impl std::error::Error for InvalidDnsName {}

/// The address families the relay connects over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddressFamilies {
    /// Only IPv4.
    Ipv4,
    /// Only IPv6.
    Ipv6,
    /// Both, alternating between the families. This is the default.
    #[default]
    Both,
}

impl FromStr for AddressFamilies {
    type Err = InvalidAddressFamilies;

    fn from_str(setting: &str) -> Result<Self, Self::Err> {
        match setting {
            "ipv4" => Ok(Self::Ipv4),
            "ipv6" => Ok(Self::Ipv6),
            "both" => Ok(Self::Both),
            other => Err(InvalidAddressFamilies(other.to_owned())),
        }
    }
}

/// An address-family setting that is not `ipv4`, `ipv6` or `both`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidAddressFamilies(String);

impl fmt::Display for InvalidAddressFamilies {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "address family must be ipv4, ipv6 or both, not {:?}",
            self.0
        )
    }
}

impl std::error::Error for InvalidAddressFamilies {}

/// Where a static route sends a domain's mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteHost {
    /// A host name, resolved like any other name, without the public-address check.
    Name(DnsName),
    /// An address that needs no lookup.
    Address(IpAddr),
}

/// A static route: the host and port a destination domain is sent to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticRoute {
    host: RouteHost,
    port: u16,
}

impl StaticRoute {
    /// Returns where the route sends mail.
    #[must_use]
    pub fn host(&self) -> &RouteHost {
        &self.host
    }

    /// Returns the port the route connects to.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }
}

/// The static routes, keyed by destination domain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaticRoutes(BTreeMap<DnsName, StaticRoute>);

impl StaticRoutes {
    /// Returns the route for `domain`, if one is configured.
    #[must_use]
    pub fn get(&self, domain: &DnsName) -> Option<&StaticRoute> {
        self.0.get(domain)
    }

    /// Iterates over the routes in domain order.
    pub fn iter(&self) -> impl Iterator<Item = (&DnsName, &StaticRoute)> {
        self.0.iter()
    }
}

impl FromStr for StaticRoutes {
    type Err = InvalidStaticRoutes;

    /// Parses `domain=host:port` entries separated by commas. An IPv6 host is written in
    /// brackets, as in `example.test=[2001:db8::1]:25`. An empty string configures no routes.
    fn from_str(setting: &str) -> Result<Self, Self::Err> {
        let mut routes = BTreeMap::new();
        for entry in setting
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let (domain, target) = entry
                .split_once('=')
                .ok_or_else(|| InvalidStaticRoutes::Malformed(entry.to_owned()))?;
            let domain = DnsName::new(domain.trim())?;
            let (host, port) = parse_target(target.trim())
                .ok_or_else(|| InvalidStaticRoutes::Malformed(entry.to_owned()))?;
            let route = StaticRoute {
                host: parse_host(host)?,
                port,
            };
            if routes.insert(domain.clone(), route).is_some() {
                return Err(InvalidStaticRoutes::Duplicate(domain));
            }
        }
        Ok(Self(routes))
    }
}

/// Splits `[host]:port` or `host:port` into the host and the port, which must be 1 to 65535.
/// An unbracketed IPv6 address is rejected, because its colons cannot be told from the port's.
fn parse_target(target: &str) -> Option<(&str, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let host = if let Some(bracketed) = host.strip_prefix('[') {
        bracketed.strip_suffix(']')?
    } else if host.contains(':') {
        return None;
    } else {
        host
    };
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    (!host.is_empty()).then_some((host, port))
}

fn parse_host(host: &str) -> Result<RouteHost, InvalidStaticRoutes> {
    match host.parse::<IpAddr>() {
        Ok(address) => Ok(RouteHost::Address(address.to_canonical())),
        Err(_) => Ok(RouteHost::Name(DnsName::new(host)?)),
    }
}

/// A static route setting that does not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidStaticRoutes {
    /// An entry is not `domain=host:port`, or its port is not 1 to 65535.
    Malformed(String),
    /// A domain or host in an entry is not a DNS name.
    InvalidName(InvalidDnsName),
    /// A domain appears in two entries.
    Duplicate(DnsName),
}

impl fmt::Display for InvalidStaticRoutes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(entry) => write!(
                formatter,
                "static route {entry:?} is not domain=host:port with a port from 1 to 65535"
            ),
            Self::InvalidName(_) => formatter.write_str("static route has an invalid name"),
            Self::Duplicate(domain) => {
                write!(formatter, "static route for {domain} is configured twice")
            }
        }
    }
}

impl std::error::Error for InvalidStaticRoutes {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidName(cause) => Some(cause),
            Self::Malformed(_) | Self::Duplicate(_) => None,
        }
    }
}

impl From<InvalidDnsName> for InvalidStaticRoutes {
    fn from(cause: InvalidDnsName) -> Self {
        Self::InvalidName(cause)
    }
}

/// The relay's destination settings, checked once at startup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    max_mx_hosts: NonZeroUsize,
    max_addresses: NonZeroUsize,
    address_families: AddressFamilies,
    static_routes: StaticRoutes,
}

impl Settings {
    /// Creates settings from the limits, the address-family setting and the static routes.
    #[must_use]
    pub fn new(
        max_mx_hosts: NonZeroUsize,
        max_addresses: NonZeroUsize,
        address_families: AddressFamilies,
        static_routes: StaticRoutes,
    ) -> Self {
        Self {
            max_mx_hosts,
            max_addresses,
            address_families,
            static_routes,
        }
    }

    /// Returns the most MX hosts one request tries.
    #[must_use]
    pub fn max_mx_hosts(&self) -> NonZeroUsize {
        self.max_mx_hosts
    }

    /// Returns the most socket addresses one request tries.
    #[must_use]
    pub fn max_addresses(&self) -> NonZeroUsize {
        self.max_addresses
    }

    /// Returns the address families the relay connects over.
    #[must_use]
    pub fn address_families(&self) -> AddressFamilies {
        self.address_families
    }

    /// Returns the configured static routes.
    #[must_use]
    pub fn static_routes(&self) -> &StaticRoutes {
        &self.static_routes
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::new(
            DEFAULT_MAX_MX_HOSTS,
            DEFAULT_MAX_ADDRESSES,
            AddressFamilies::default(),
            StaticRoutes::default(),
        )
    }
}

/// One socket address the relay may connect to, and the name to present for TLS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    address: SocketAddr,
    server_name: String,
}

impl Candidate {
    /// Returns the checked address to connect to.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Returns the name for TLS server name indication: the MX host, the domain for an
    /// implicit MX, or the static route's host.
    #[must_use]
    pub fn server_name(&self) -> &str {
        &self.server_name
    }
}

/// Why a destination has no usable candidates. Every recipient in the request gets the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The lookup timed out or the DNS server failed, so the destination's state is unknown.
    DnsUnavailable,
    /// The domain does not exist (NXDOMAIN).
    NoSuchDomain,
    /// The domain has a null MX (RFC 7505), so it accepts no mail.
    NullMx,
    /// The destination resolved to no address at all.
    NoUsableAddress,
    /// The destination has public addresses, but the relay's address-family setting excludes all of them.
    NoAddressForFamily,
    /// Every address the destination resolved to is not globally reachable.
    DestinationNotPublic,
    /// Every candidate refused or timed out. The caller reports this once it has tried each
    /// candidate; the policy names it so every outcome is classified in one place.
    AllCandidatesFailed,
}

impl Failure {
    /// Reports whether the outcome is final, so Worker must not retry it.
    #[must_use]
    pub const fn is_permanent(self) -> bool {
        match self {
            Self::DnsUnavailable | Self::AllCandidatesFailed => false,
            Self::NoSuchDomain
            | Self::NullMx
            | Self::NoUsableAddress
            | Self::NoAddressForFamily
            | Self::DestinationNotPublic => true,
        }
    }

    /// Returns the enhanced status code for a permanent failure, and `None` for a temporary one.
    #[must_use]
    pub const fn enhanced_status(self) -> Option<&'static str> {
        match self {
            Self::DnsUnavailable | Self::AllCandidatesFailed => None,
            Self::NullMx => Some("5.1.10"),
            Self::NoSuchDomain
            | Self::NoUsableAddress
            | Self::NoAddressForFamily
            | Self::DestinationNotPublic => Some("5.1.2"),
        }
    }

    /// Returns the reason that accompanies a permanent failure, when the code alone does not say why.
    #[must_use]
    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::NoUsableAddress => Some("no_usable_address"),
            Self::NoAddressForFamily => Some("no_address_for_family"),
            Self::DestinationNotPublic => Some("destination_not_public"),
            Self::DnsUnavailable
            | Self::NoSuchDomain
            | Self::NullMx
            | Self::AllCandidatesFailed => None,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let description = match self {
            Self::DnsUnavailable => "DNS lookup failed temporarily",
            Self::NoSuchDomain => "domain does not exist",
            Self::NullMx => "domain has a null MX and accepts no mail",
            Self::NoUsableAddress => "destination has no usable address",
            Self::NoAddressForFamily => "no public address in the configured address families",
            Self::DestinationNotPublic => "destination resolves only to non-public addresses",
            Self::AllCandidatesFailed => "every candidate address refused or timed out",
        };
        formatter.write_str(description)
    }
}

/// Resolves destinations to the candidates a relay may connect to.
pub struct Policy<R, S> {
    dns: R,
    random: S,
    settings: Settings,
}

impl<R, S> fmt::Debug for Policy<R, S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Policy")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// What one host's A and AAAA lookups found between them.
///
/// An IPv4-mapped IPv6 address (`::ffff:0:0/96`) is stored as the IPv4 address it wraps, so
/// the public-address check, the family setting and deduplication all see what a connection
/// to it would use.
#[derive(Default)]
struct HostAddresses {
    addresses: Vec<IpAddr>,
    /// Whether either lookup failed temporarily, so the host may have addresses not listed.
    unavailable: bool,
}

impl HostAddresses {
    fn add<A: Into<IpAddr>>(&mut self, host: &DnsName, answer: Result<Answer<A>, Unavailable>) {
        match answer {
            Ok(Answer::Records(records)) => {
                let addresses = records
                    .into_iter()
                    .map(|record| record.into().to_canonical());
                self.addresses.extend(addresses);
            }
            Ok(Answer::NoRecords | Answer::NameNotFound) => {}
            Err(Unavailable) => {
                // The other family's addresses are still usable, so the failure does not
                // end the request unless nothing else can be used.
                tracing::debug!(
                    event = "destination.address_lookup_unavailable",
                    %host,
                    "address lookup failed temporarily"
                );
                self.unavailable = true;
            }
        }
    }
}

/// The addresses one MX host or static route yielded, with the name and port to connect with.
struct Group {
    server_name: String,
    port: u16,
    addresses: Vec<IpAddr>,
}

impl<R: Resolver, S: Source> Policy<R, S> {
    /// Creates a policy that looks names up through `dns`, orders equal MX preferences with
    /// `random`, and applies `settings`.
    #[must_use]
    pub fn new(dns: R, random: S, settings: Settings) -> Self {
        Self {
            dns,
            random,
            settings,
        }
    }

    /// Returns the addresses to connect to for `domain`, in the order to try them.
    ///
    /// The list is at most the configured address limit. Each failed connection uses up one of
    /// those entries, so the caller stops trying once the list is exhausted.
    ///
    /// # Errors
    ///
    /// Returns the [`Failure`] that applies to every recipient of `domain` when no candidate
    /// is usable.
    pub async fn candidates(&self, domain: &DnsName) -> Result<Vec<Candidate>, Failure> {
        if let Some(route) = self.settings.static_routes.get(domain) {
            return self.static_route_candidates(route).await;
        }
        let hosts = self.mx_hosts(domain).await?;
        let mut groups = Vec::with_capacity(hosts.len());
        let mut unavailable = false;
        for host in hosts {
            let found = self.host_addresses(&host).await;
            unavailable |= found.unavailable;
            groups.push(Group {
                server_name: host.as_str().to_owned(),
                port: SMTP_PORT,
                addresses: found.addresses,
            });
        }
        self.select(&groups, true, unavailable)
    }

    /// Looks up both address families of `host`. Each lookup counts on its own, so a failure
    /// in one family keeps the addresses of the other.
    async fn host_addresses(&self, host: &DnsName) -> HostAddresses {
        let (ipv4, ipv6) =
            tokio::join!(self.dns.ipv4_addresses(host), self.dns.ipv6_addresses(host));
        let mut found = HostAddresses::default();
        found.add(host, ipv4);
        found.add(host, ipv6);
        found
    }

    async fn static_route_candidates(
        &self,
        route: &StaticRoute,
    ) -> Result<Vec<Candidate>, Failure> {
        let (server_name, found) = match &route.host {
            RouteHost::Address(address) => {
                let literal = HostAddresses {
                    addresses: vec![*address],
                    unavailable: false,
                };
                (address.to_string(), literal)
            }
            RouteHost::Name(name) => (name.as_str().to_owned(), self.host_addresses(name).await),
        };
        let group = Group {
            server_name,
            port: route.port,
            addresses: found.addresses,
        };
        self.select(&[group], false, found.unavailable)
    }

    /// Returns the MX hosts to try, in order, or the implicit MX (the domain itself).
    async fn mx_hosts(&self, domain: &DnsName) -> Result<Vec<DnsName>, Failure> {
        match self.dns.mx_records(domain).await {
            Err(Unavailable) => Err(Failure::DnsUnavailable),
            Ok(Answer::NameNotFound) => Err(Failure::NoSuchDomain),
            // Without MX records the domain's own address records are the implicit MX (RFC 5321 section 5.1).
            Ok(Answer::NoRecords) => Ok(vec![domain.clone()]),
            Ok(Answer::Records(records)) => self.ordered_hosts(&records),
        }
    }

    /// Orders the MX records into the hosts to try. A name listed more than once counts once,
    /// at its best preference, before the host limit applies.
    fn ordered_hosts(&self, records: &[MxRecord]) -> Result<Vec<DnsName>, Failure> {
        if records == [NULL_MX] {
            return Err(Failure::NullMx);
        }
        let mut targets: Vec<(u16, DnsName)> = records
            .iter()
            .filter_map(|record| match &record.exchange {
                MxExchange::Name(target) => {
                    host_target(target).map(|name| (record.preference, name))
                }
                MxExchange::Null => None,
            })
            .collect();
        targets.sort_by_key(|(preference, _)| *preference);
        let mut seen = HashSet::new();
        targets.retain(|(_, name)| seen.insert(name.clone()));
        shuffle_equal_preferences(&mut targets, &self.random);
        let hosts: Vec<DnsName> = targets
            .into_iter()
            .map(|(_, name)| name)
            .take(self.settings.max_mx_hosts.get())
            .collect();
        if hosts.is_empty() {
            return Err(Failure::NoUsableAddress);
        }
        Ok(hosts)
    }

    /// Checks the groups' addresses and returns the candidates. `public_only` applies the
    /// public-address check, which static routes skip. `unavailable` records a failed lookup,
    /// so a permanent outcome is never returned while some destination is still unknown.
    fn select(
        &self,
        groups: &[Group],
        public_only: bool,
        unavailable: bool,
    ) -> Result<Vec<Candidate>, Failure> {
        let uncertain = |permanent: Failure| {
            if unavailable {
                Failure::DnsUnavailable
            } else {
                permanent
            }
        };
        let any_address = groups.iter().any(|group| !group.addresses.is_empty());
        if !any_address {
            return Err(uncertain(Failure::NoUsableAddress));
        }
        let reachable: Vec<Group> = groups
            .iter()
            .map(|group| Group {
                server_name: group.server_name.clone(),
                port: group.port,
                addresses: group
                    .addresses
                    .iter()
                    .copied()
                    .filter(|address| !public_only || address::is_globally_reachable(*address))
                    .collect(),
            })
            .filter(|group| !group.addresses.is_empty())
            .collect();
        if reachable.is_empty() {
            return Err(uncertain(Failure::DestinationNotPublic));
        }
        let candidates = self.arrange(&reachable);
        if candidates.is_empty() {
            return Err(uncertain(Failure::NoAddressForFamily));
        }
        Ok(candidates)
    }

    /// Orders the addresses of each group by the family setting, removes duplicates, and
    /// truncates the list to the address limit.
    fn arrange(&self, groups: &[Group]) -> Vec<Candidate> {
        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        for group in groups {
            for address in self.order_families(&group.addresses) {
                if seen.insert(address) {
                    candidates.push(Candidate {
                        address: SocketAddr::new(address, group.port),
                        server_name: group.server_name.clone(),
                    });
                }
            }
        }
        candidates.truncate(self.settings.max_addresses.get());
        candidates
    }

    fn order_families(&self, addresses: &[IpAddr]) -> Vec<IpAddr> {
        let (ipv4, ipv6): (Vec<IpAddr>, Vec<IpAddr>) =
            addresses.iter().copied().partition(IpAddr::is_ipv4);
        match self.settings.address_families {
            AddressFamilies::Ipv4 => ipv4,
            AddressFamilies::Ipv6 => ipv6,
            AddressFamilies::Both => alternate(ipv4, ipv6),
        }
    }
}

/// Interleaves two lists, starting with the first and continuing with whichever has items left.
fn alternate<T>(first: Vec<T>, second: Vec<T>) -> Vec<T> {
    let mut first = first.into_iter();
    let mut second = second.into_iter();
    let mut merged = Vec::new();
    loop {
        match (first.next(), second.next()) {
            (None, None) => return merged,
            (left, right) => {
                merged.extend(left);
                merged.extend(right);
            }
        }
    }
}

/// Shuffles each run of equal preferences in targets already sorted by preference.
fn shuffle_equal_preferences(targets: &mut [(u16, DnsName)], random: &impl Source) {
    for run in targets.chunk_by_mut(|(first, _), (second, _)| first == second) {
        shuffle(run, random);
    }
}

/// Fisher–Yates shuffle, drawing each index from the injected source.
fn shuffle<T>(items: &mut [T], random: &impl Source) {
    for index in (1..items.len()).rev() {
        items.swap(index, random.below(NonZeroUsize::MIN.saturating_add(index)));
    }
}

/// Returns the MX target as a host name, or `None` when it is an IP literal or not a valid name.
/// Such a target can never be reached through the policy, so it is skipped.
fn host_target(target: &str) -> Option<DnsName> {
    let literal = target
        .strip_suffix('.')
        .unwrap_or(target)
        .trim_matches(['[', ']']);
    if literal.parse::<IpAddr>().is_ok() {
        return None;
    }
    match DnsName::new(target) {
        Ok(name) => Some(name),
        Err(error) => {
            tracing::debug!(%error, "skipping MX target that is not a host name");
            None
        }
    }
}
