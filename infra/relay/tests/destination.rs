//! Destination policy behavior, through its public interface with a scripted DNS resolver.

use std::{
    collections::{HashMap, HashSet},
    error::Error,
    future::Future,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    num::NonZeroUsize,
    sync::{Arc, Mutex, PoisonError},
};

use haku_relay::destination::{
    AddressFamilies, Candidate, DnsName, Failure, Policy, Settings, StaticRoutes,
    dns::{Answer, MxExchange, MxRecord, Resolver, Unavailable},
    random::Source,
};

type TestResult = Result<(), Box<dyn Error>>;

/// A resolver that answers from a script and records every query it receives.
#[derive(Clone, Default)]
struct ScriptedDns(Arc<Script>);

#[derive(Default)]
struct Script {
    mx: Mutex<HashMap<String, Result<Answer<MxRecord>, Unavailable>>>,
    addresses: Mutex<HashMap<String, Result<Answer<IpAddr>, Unavailable>>>,
    failed_lookups: Mutex<HashSet<(String, Family)>>,
    mx_queries: Mutex<Vec<String>>,
    address_queries: Mutex<Vec<String>>,
}

/// One of the two address lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Family {
    V4,
    V6,
}

impl ScriptedDns {
    fn set_mx(&self, domain: &str, answer: Result<Answer<MxRecord>, Unavailable>) {
        lock(&self.0.mx).insert(domain.to_owned(), answer);
    }

    fn set_addresses(&self, host: &str, answer: Result<Answer<IpAddr>, Unavailable>) {
        lock(&self.0.addresses).insert(host.to_owned(), answer);
    }

    /// Makes one family's lookup of `host` fail, whatever addresses the host was given.
    fn fail_lookup(&self, host: &str, family: Family) {
        lock(&self.0.failed_lookups).insert((host.to_owned(), family));
    }

    /// Answers one family's lookup from the host's scripted addresses.
    fn answer_family<A>(
        &self,
        host: &DnsName,
        family: Family,
        pick: fn(IpAddr) -> Option<A>,
    ) -> Result<Answer<A>, Unavailable> {
        lock(&self.0.address_queries).push(host.to_string());
        if lock(&self.0.failed_lookups).contains(&(host.to_string(), family)) {
            return Err(Unavailable);
        }
        let answer = lock(&self.0.addresses)
            .get(host.as_str())
            .cloned()
            .unwrap_or(Ok(Answer::NoRecords))?;
        Ok(match answer {
            Answer::Records(addresses) => {
                let records: Vec<A> = addresses.into_iter().filter_map(pick).collect();
                if records.is_empty() {
                    Answer::NoRecords
                } else {
                    Answer::Records(records)
                }
            }
            Answer::NoRecords => Answer::NoRecords,
            Answer::NameNotFound => Answer::NameNotFound,
        })
    }

    fn mx_queries(&self) -> Vec<String> {
        lock(&self.0.mx_queries).clone()
    }

    fn address_queries(&self) -> Vec<String> {
        lock(&self.0.address_queries).clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Resolver for ScriptedDns {
    fn mx_records(
        &self,
        domain: &DnsName,
    ) -> impl Future<Output = Result<Answer<MxRecord>, Unavailable>> + Send {
        lock(&self.0.mx_queries).push(domain.to_string());
        let answer = lock(&self.0.mx)
            .get(domain.as_str())
            .cloned()
            .unwrap_or(Ok(Answer::NameNotFound));
        std::future::ready(answer)
    }

    fn ipv4_addresses(
        &self,
        host: &DnsName,
    ) -> impl Future<Output = Result<Answer<Ipv4Addr>, Unavailable>> + Send {
        std::future::ready(
            self.answer_family(host, Family::V4, |address| match address {
                IpAddr::V4(address) => Some(address),
                IpAddr::V6(_) => None,
            }),
        )
    }

    fn ipv6_addresses(
        &self,
        host: &DnsName,
    ) -> impl Future<Output = Result<Answer<Ipv6Addr>, Unavailable>> + Send {
        std::future::ready(
            self.answer_family(host, Family::V6, |address| match address {
                IpAddr::V4(_) => None,
                IpAddr::V6(address) => Some(address),
            }),
        )
    }
}

/// A random source that always returns the same value, reduced below the bound.
struct Always(usize);

impl Source for Always {
    fn below(&self, bound: NonZeroUsize) -> usize {
        self.0 % bound
    }
}

/// A random source that returns the scripted values in turn.
struct Draws(Mutex<std::vec::IntoIter<usize>>);

impl Source for Draws {
    fn below(&self, bound: NonZeroUsize) -> usize {
        lock(&self.0).next().unwrap_or_default() % bound
    }
}

fn ip(text: &str) -> IpAddr {
    text.parse()
        .unwrap_or_else(|error| panic!("{text} is not an address: {error}"))
}

fn name(text: &str) -> Result<DnsName, Box<dyn Error>> {
    Ok(DnsName::new(text)?)
}

fn mx(preference: u16, host: &str) -> MxRecord {
    MxRecord {
        preference,
        exchange: MxExchange::Name(host.to_owned()),
    }
}

fn ips(list: &[&str]) -> Vec<IpAddr> {
    list.iter().map(|text| ip(text)).collect()
}

fn settings(
    max_mx_hosts: usize,
    max_addresses: usize,
    families: AddressFamilies,
) -> Result<Settings, Box<dyn Error>> {
    Ok(Settings::new(
        NonZeroUsize::new(max_mx_hosts).ok_or("limit must be at least 1")?,
        NonZeroUsize::new(max_addresses).ok_or("limit must be at least 1")?,
        families,
        StaticRoutes::default(),
    ))
}

async fn resolve(
    dns: &ScriptedDns,
    settings: Settings,
    domain: &str,
) -> Result<Vec<Candidate>, Box<dyn Error>> {
    let policy = Policy::new(dns.clone(), Always(0), settings);
    let domain = name(domain)?;
    policy
        .candidates(&domain)
        .await
        .map_err(|failure| format!("expected candidates, got {failure}").into())
}

async fn outcome(
    dns: &ScriptedDns,
    settings: Settings,
    domain: &str,
) -> Result<Failure, Box<dyn Error>> {
    let policy = Policy::new(dns.clone(), Always(0), settings);
    match policy.candidates(&name(domain)?).await {
        Err(failure) => Ok(failure),
        Ok(candidates) => Err(format!("expected a failure, got {candidates:?}").into()),
    }
}

fn socket_addresses(candidates: &[Candidate]) -> Vec<String> {
    candidates
        .iter()
        .map(|candidate| candidate.address().to_string())
        .collect()
}

fn server_names(candidates: &[Candidate]) -> Vec<String> {
    candidates
        .iter()
        .map(|candidate| candidate.server_name().to_owned())
        .collect()
}

/// Gives `host` one public address, so the test's MX host has something to connect to.
fn public_host(dns: &ScriptedDns, host: &str, address: &str) {
    dns.set_addresses(host, Ok(Answer::Records(ips(&[address]))));
}

#[tokio::test]
async fn lower_preference_mx_hosts_are_tried_first() -> TestResult {
    // Catches: MX hosts tried in the order the DNS server returned them.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(20, "b.test"),
            mx(10, "a.test"),
            mx(30, "c.test"),
        ])),
    );
    public_host(&dns, "a.test", "9.9.9.1");
    public_host(&dns, "b.test", "9.9.9.2");
    public_host(&dns, "c.test", "9.9.9.3");

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(server_names(&candidates), ["a.test", "b.test", "c.test"]);
    Ok(())
}

#[tokio::test]
async fn equal_preference_mx_hosts_are_shuffled_within_their_preference() -> TestResult {
    // Catches: equal preferences always tried in DNS order, which piles load on one host.
    // Catches: the shuffle moving a host across a preference boundary.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(5, "x.test"),
            mx(10, "a.test"),
            mx(10, "b.test"),
        ])),
    );
    public_host(&dns, "x.test", "9.9.9.1");
    public_host(&dns, "a.test", "9.9.9.2");
    public_host(&dns, "b.test", "9.9.9.3");

    let in_order = Policy::new(dns.clone(), Always(1), Settings::default())
        .candidates(&name("example.test")?)
        .await
        .map_err(|failure| failure.to_string())?;
    let swapped = Policy::new(dns.clone(), Always(0), Settings::default())
        .candidates(&name("example.test")?)
        .await
        .map_err(|failure| failure.to_string())?;

    assert_eq!(server_names(&in_order), ["x.test", "a.test", "b.test"]);
    assert_eq!(server_names(&swapped), ["x.test", "b.test", "a.test"]);
    Ok(())
}

#[tokio::test]
async fn every_order_of_equal_preference_hosts_comes_from_exactly_one_draw() -> TestResult {
    // Catches: a biased shuffle, where some hosts are tried first more often than others.
    // Three hosts take a draw below 3 then one below 2: six draws for six orders.
    let mut orders = HashSet::new();
    for first in 0..3 {
        for second in 0..2 {
            let dns = ScriptedDns::default();
            dns.set_mx(
                "example.test",
                Ok(Answer::Records(vec![
                    mx(10, "a.test"),
                    mx(10, "b.test"),
                    mx(10, "c.test"),
                ])),
            );
            public_host(&dns, "a.test", "9.9.9.1");
            public_host(&dns, "b.test", "9.9.9.2");
            public_host(&dns, "c.test", "9.9.9.3");
            let draws = Draws(Mutex::new(vec![first, second].into_iter()));

            let candidates = Policy::new(dns, draws, Settings::default())
                .candidates(&name("example.test")?)
                .await
                .map_err(|failure| failure.to_string())?;

            orders.insert(server_names(&candidates));
        }
    }

    assert_eq!(orders.len(), 6, "{orders:?}");
    Ok(())
}

#[tokio::test]
async fn domain_addresses_are_the_implicit_mx_when_no_mx_records_exist() -> TestResult {
    // Catches: a domain without MX records failing instead of using its own address records.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::NoRecords));
    dns.set_addresses("example.test", Ok(Answer::Records(ips(&["9.9.9.9"]))));

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["9.9.9.9:25"]);
    assert_eq!(server_names(&candidates), ["example.test"]);
    Ok(())
}

#[tokio::test]
async fn domain_addresses_are_ignored_when_mx_records_exist() -> TestResult {
    // Catches: using the implicit MX fallback when MX records are present, which sends mail
    // to a host the domain did not choose for mail.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    public_host(&dns, "mx.test", "9.9.9.1");
    dns.set_addresses("example.test", Ok(Answer::Records(ips(&["9.9.9.99"]))));

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["9.9.9.1:25"]);
    assert!(!dns.address_queries().contains(&"example.test".to_owned()));
    Ok(())
}

#[tokio::test]
async fn null_mx_is_a_permanent_failure_with_status_5_1_10() -> TestResult {
    // Catches: a null MX treated as an unreachable host, so the sender retries for days.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![MxRecord {
            preference: 0,
            exchange: MxExchange::Null,
        }])),
    );

    let failure = outcome(&dns, Settings::default(), "example.test").await?;

    assert_eq!(failure, Failure::NullMx);
    assert!(failure.is_permanent());
    assert_eq!(failure.enhanced_status(), Some("5.1.10"));
    Ok(())
}

fn root_mx(preference: u16) -> MxRecord {
    MxRecord {
        preference,
        exchange: MxExchange::Null,
    }
}

#[tokio::test]
async fn a_root_target_beside_other_mx_records_is_skipped() -> TestResult {
    // Catches: a stray "." record beside working MX hosts permanently failing all the
    // domain's mail. RFC 7505 section 3 defines a null MX as the only record.
    for preference in [0, 20] {
        let dns = ScriptedDns::default();
        dns.set_mx(
            "example.test",
            Ok(Answer::Records(vec![
                root_mx(preference),
                mx(10, "mx.test"),
            ])),
        );
        public_host(&dns, "mx.test", "9.9.9.1");

        let candidates = resolve(&dns, Settings::default(), "example.test").await?;

        assert_eq!(server_names(&candidates), ["mx.test"], "{preference}");
    }
    Ok(())
}

#[tokio::test]
async fn a_root_target_in_any_other_shape_is_not_a_null_mx() -> TestResult {
    // Catches: a malformed record set reported as "this domain accepts no mail" (5.1.10).
    for records in [vec![root_mx(10)], vec![root_mx(0), root_mx(10)]] {
        let dns = ScriptedDns::default();
        dns.set_mx("example.test", Ok(Answer::Records(records.clone())));
        dns.set_addresses("example.test", Ok(Answer::Records(ips(&["9.9.9.9"]))));

        let failure = outcome(&dns, Settings::default(), "example.test").await?;

        assert_eq!(failure, Failure::NoUsableAddress, "{records:?}");
    }
    Ok(())
}

#[tokio::test]
async fn mx_targets_written_as_ip_addresses_are_skipped() -> TestResult {
    // Catches: connecting to an IP literal target that bypasses the public-address check
    // on its host name, or treating the literal as a host name to resolve.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(5, "[192.0.2.1]"),
            mx(6, "198.51.100.7"),
            mx(7, "203.0.113.5."),
            mx(10, "mx.test"),
        ])),
    );
    public_host(&dns, "mx.test", "9.9.9.1");

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(server_names(&candidates), ["mx.test"]);
    assert!(
        dns.address_queries().iter().all(|query| query == "mx.test"),
        "{:?}",
        dns.address_queries()
    );
    Ok(())
}

#[tokio::test]
async fn domain_with_only_ip_literal_mx_targets_has_no_usable_address() -> TestResult {
    // Catches: falling back to the domain's own addresses when its MX records exist but
    // point at literals, which RFC 5321 does not allow.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![mx(10, "[192.0.2.1]")])),
    );
    dns.set_addresses("example.test", Ok(Answer::Records(ips(&["9.9.9.9"]))));

    let failure = outcome(&dns, Settings::default(), "example.test").await?;

    assert_eq!(failure, Failure::NoUsableAddress);
    assert_eq!(failure.enhanced_status(), Some("5.1.2"));
    assert_eq!(failure.reason(), Some("no_usable_address"));
    Ok(())
}

#[tokio::test]
async fn at_most_five_mx_hosts_are_resolved_by_default() -> TestResult {
    // Catches: resolving and trying more MX hosts than the limit, each one a DNS and TCP cost.
    let dns = ScriptedDns::default();
    let hosts: Vec<MxRecord> = (1..=7)
        .map(|index| mx(index, &format!("h{index}.test")))
        .collect();
    dns.set_mx("example.test", Ok(Answer::Records(hosts)));
    for index in 1..=7 {
        public_host(&dns, &format!("h{index}.test"), &format!("9.9.9.{index}"));
    }

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(
        server_names(&candidates),
        ["h1.test", "h2.test", "h3.test", "h4.test", "h5.test"]
    );
    let queried = dns.address_queries();
    assert!(
        !queried
            .iter()
            .any(|query| query == "h6.test" || query == "h7.test")
    );
    Ok(())
}

#[tokio::test]
async fn a_repeated_mx_host_is_resolved_once_and_takes_one_place_in_the_limit() -> TestResult {
    // Catches: one host listed under several spellings using up the MX host limit, so the
    // domain's real backup hosts are never tried.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(30, "a.test"),
            mx(10, "A.TEST."),
            mx(15, "a.test."),
            mx(20, "b.test"),
        ])),
    );
    public_host(&dns, "a.test", "9.9.9.1");
    public_host(&dns, "b.test", "9.9.9.2");

    let candidates = resolve(
        &dns,
        settings(2, 10, AddressFamilies::Both)?,
        "example.test",
    )
    .await?;

    assert_eq!(server_names(&candidates), ["a.test", "b.test"]);
    // One A and one AAAA lookup for each host.
    assert_eq!(
        dns.address_queries(),
        ["a.test", "a.test", "b.test", "b.test"]
    );
    Ok(())
}

#[tokio::test]
async fn a_repeated_mx_host_keeps_its_best_preference() -> TestResult {
    // Catches: the duplicate with the worse preference deciding the host's place in line.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(30, "a.test"),
            mx(20, "b.test"),
            mx(10, "a.test"),
        ])),
    );
    public_host(&dns, "a.test", "9.9.9.1");
    public_host(&dns, "b.test", "9.9.9.2");

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(server_names(&candidates), ["a.test", "b.test"]);
    Ok(())
}

#[tokio::test]
async fn at_most_ten_addresses_are_returned_in_order() -> TestResult {
    // Catches: one host with many addresses exhausting the attempt budget elsewhere.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    let twelve: Vec<String> = (1..=12).map(|index| format!("9.9.9.{index}")).collect();
    let refs: Vec<&str> = twelve.iter().map(String::as_str).collect();
    dns.set_addresses("mx.test", Ok(Answer::Records(ips(&refs))));

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(candidates.len(), 10);
    assert_eq!(socket_addresses(&candidates)[9], "9.9.9.10:25");
    Ok(())
}

#[tokio::test]
async fn configured_limits_replace_the_defaults() -> TestResult {
    // Catches: the configured MX host and address limits being ignored.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(1, "a.test"),
            mx(2, "b.test"),
            mx(3, "c.test"),
        ])),
    );
    dns.set_addresses("a.test", Ok(Answer::Records(ips(&["9.9.9.1", "9.9.9.2"]))));
    dns.set_addresses("b.test", Ok(Answer::Records(ips(&["9.9.9.3", "9.9.9.4"]))));
    dns.set_addresses("c.test", Ok(Answer::Records(ips(&["9.9.9.5"]))));

    let candidates = resolve(&dns, settings(2, 3, AddressFamilies::Both)?, "example.test").await?;

    assert_eq!(
        socket_addresses(&candidates),
        ["9.9.9.1:25", "9.9.9.2:25", "9.9.9.3:25"]
    );
    assert!(!dns.address_queries().contains(&"c.test".to_owned()));
    Ok(())
}

#[tokio::test]
async fn an_address_appearing_twice_is_attempted_once() -> TestResult {
    // Catches: the same address spending two attempts from the address budget.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![mx(1, "a.test"), mx(2, "b.test")])),
    );
    public_host(&dns, "a.test", "9.9.9.1");
    public_host(&dns, "b.test", "9.9.9.1");

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["9.9.9.1:25"]);
    Ok(())
}

/// Every address class the registries exclude, each checked as the only address of a host.
const NON_PUBLIC: &[&str] = &[
    // IPv4: this network, private, shared, loopback, link-local, IETF assignments,
    // documentation, deprecated 6to4 relay, benchmarking, multicast, reserved, broadcast.
    "0.0.0.0",
    "0.1.2.3",
    "10.1.2.3",
    "100.64.0.1",
    "127.0.0.1",
    "169.254.1.1",
    "172.16.0.1",
    "172.31.255.255",
    "192.0.0.1",
    "192.0.2.1",
    "192.88.99.1",
    "192.168.1.1",
    "198.18.0.1",
    "198.19.255.255",
    "198.51.100.1",
    "203.0.113.1",
    "224.0.0.1",
    "239.1.2.3",
    "240.0.0.1",
    "255.255.255.255",
    // IPv6 outside 2000::/3: unspecified, loopback, IPv4-compatible, IPv4-translated
    // (SIIT, even around a public address), the rest of ::/8, local-use translation,
    // discard, dummy, and the rest of 100::/8.
    "::",
    "::1",
    "::1.2.3.4",
    "::ffff:0:127.0.0.1",
    "::ffff:0:8.8.8.8",
    "::1:0:0:1",
    "64:ff9b:0:1::1",
    "64:ff9b:1::1",
    "ff::1",
    "100::1",
    "100::1:1",
    "100:0:0:1::1",
    "100:0:0:2::1",
    "1ff::1",
    // Each block the address space registry reserves, then SRv6, unique-local,
    // link-local, site-local and multicast.
    "200::1",
    "400::1",
    "800::1",
    "1000::1",
    "1fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    "4000::1",
    "5f00::1",
    "6000::1",
    "8000::1",
    "a000::1",
    "c000::1",
    "e000::1",
    "f000::1",
    "f800::1",
    "fc00::1",
    "fd12:3456::1",
    "fe00::1",
    "fe80::1",
    "fec0::1",
    "ff02::1",
    // Inside 2000::/3: IETF assignments (Teredo, benchmarking, deprecated ORCHID, the
    // neighbours of the reachable exceptions, the end of the block), documentation, 6to4.
    "2001::1",
    "2001:1::",
    "2001:1::4",
    "2001:2::1",
    "2001:4:113::1",
    "2001:10::1",
    "2001:1f:ffff:ffff:ffff:ffff:ffff:ffff",
    "2001:40::1",
    "2001:100::1",
    "2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff",
    "2001:db8::1",
    "2002:c000:201::1",
    "3fff::1",
    "3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff",
];

#[tokio::test]
async fn each_non_public_address_class_is_excluded() -> TestResult {
    // Catches: any excluded class being connected to, which could reach the relay's own network.
    for address in NON_PUBLIC {
        let dns = ScriptedDns::default();
        dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
        dns.set_addresses("mx.test", Ok(Answer::Records(ips(&[address]))));

        let failure = outcome(&dns, Settings::default(), "example.test").await?;

        assert_eq!(failure, Failure::DestinationNotPublic, "{address}");
        assert_eq!(failure.enhanced_status(), Some("5.1.2"), "{address}");
        assert_eq!(
            failure.reason(),
            Some("destination_not_public"),
            "{address}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn non_public_addresses_are_dropped_and_public_ones_kept() -> TestResult {
    // Catches: one non-public record poisoning a host that also has a public address.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses(
        "mx.test",
        Ok(Answer::Records(ips(&["10.0.0.1", "9.9.9.9"]))),
    );

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["9.9.9.9:25"]);
    Ok(())
}

#[tokio::test]
async fn ipv4_mapped_and_nat64_addresses_are_judged_by_their_embedded_ipv4() -> TestResult {
    // Catches: a non-public IPv4 address reached through an IPv6 wrapper, such as
    // ::ffff:10.1.2.3 or 64:ff9b::192.168.1.1, and a public one wrongly rejected.
    let cases = [
        ("::ffff:8.8.8.8", Some("8.8.8.8:25")),
        ("::ffff:10.1.2.3", None),
        ("64:ff9b::8.8.8.8", Some("[64:ff9b::808:808]:25")),
        ("64:ff9b::192.168.1.1", None),
    ];
    for (address, expected) in cases {
        let dns = ScriptedDns::default();
        dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
        dns.set_addresses("mx.test", Ok(Answer::Records(ips(&[address]))));
        let result = resolve(&dns, Settings::default(), "example.test").await;

        assert_eq!(
            result
                .ok()
                .map(|candidates| socket_addresses(&candidates).join(" ")),
            expected.map(str::to_owned),
            "{address}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_ipv4_mapped_address_is_the_ipv4_address_it_wraps() -> TestResult {
    // Catches: one server attempted twice, as itself and as its mapped form, and the mapped
    // form spending an attempt from the address limit.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses(
        "mx.test",
        Ok(Answer::Records(ips(&["8.8.8.8", "::ffff:8.8.8.8"]))),
    );

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["8.8.8.8:25"]);
    Ok(())
}

#[tokio::test]
async fn an_ipv4_mapped_address_follows_the_ipv4_family_setting() -> TestResult {
    // Catches: an IPv6-only relay connecting over IPv4 through a mapped AAAA record, and an
    // IPv4-only relay refusing an address it can reach.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses("mx.test", Ok(Answer::Records(ips(&["::ffff:8.8.8.8"]))));

    let ipv6_only = outcome(
        &dns,
        settings(5, 10, AddressFamilies::Ipv6)?,
        "example.test",
    )
    .await?;
    let ipv4_only = resolve(
        &dns,
        settings(5, 10, AddressFamilies::Ipv4)?,
        "example.test",
    )
    .await?;

    assert_eq!(ipv6_only, Failure::NoAddressForFamily);
    assert_eq!(socket_addresses(&ipv4_only), ["8.8.8.8:25"]);
    Ok(())
}

#[tokio::test]
async fn globally_reachable_exceptions_inside_special_blocks_are_accepted() -> TestResult {
    // Catches: addresses the registry marks reachable being excluded, whether inside a
    // non-global block, such as PCP anycast, or listed on their own, such as AS112.
    let reachable = [
        "192.0.0.9",
        "192.0.0.10",
        "192.31.196.1",
        "192.52.193.1",
        "192.175.48.1",
        "2001:1::1",
        "2001:1::2",
        "2001:1::3",
        "2001:20::1",
        "2001:2f:ffff:ffff:ffff:ffff:ffff:ffff",
        "2001:30::1",
        "2001:3f:ffff:ffff:ffff:ffff:ffff:ffff",
        "2001:3::1",
        "2001:4:112::1",
        "2620:4f:8000::1",
        "8.8.8.8",
        "2606:4700:4700::1111",
    ];
    for address in reachable {
        let dns = ScriptedDns::default();
        dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
        dns.set_addresses("mx.test", Ok(Answer::Records(ips(&[address]))));

        let candidates = resolve(&dns, Settings::default(), "example.test").await?;

        assert_eq!(server_names(&candidates), ["mx.test"], "{address}");
    }
    Ok(())
}

#[tokio::test]
async fn global_unicast_next_to_the_excluded_blocks_is_accepted() -> TestResult {
    // Catches: an exclusion or the global unicast bound drawn too wide, which would
    // permanently fail mail to ordinary public hosts.
    let reachable = [
        "2000::1",
        "2001:200::1",
        "2001:db7::1",
        "2001:db9::1",
        "2003::1",
        "3fff:1000::1",
        "3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    ];
    for address in reachable {
        let dns = ScriptedDns::default();
        dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
        dns.set_addresses("mx.test", Ok(Answer::Records(ips(&[address]))));

        let candidates = resolve(&dns, Settings::default(), "example.test").await?;

        assert_eq!(server_names(&candidates), ["mx.test"], "{address}");
    }
    Ok(())
}

#[tokio::test]
async fn the_ipv4_setting_drops_ipv6_candidates() -> TestResult {
    // Catches: IPv6 addresses tried when the relay is configured for IPv4 only.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses(
        "mx.test",
        Ok(Answer::Records(ips(&["2620:fe::fe", "9.9.9.9"]))),
    );

    let candidates = resolve(
        &dns,
        settings(5, 10, AddressFamilies::Ipv4)?,
        "example.test",
    )
    .await?;

    assert_eq!(socket_addresses(&candidates), ["9.9.9.9:25"]);
    Ok(())
}

#[tokio::test]
async fn the_ipv6_setting_drops_ipv4_candidates() -> TestResult {
    // Catches: IPv4 addresses tried when the relay is configured for IPv6 only.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses(
        "mx.test",
        Ok(Answer::Records(ips(&["2620:fe::fe", "9.9.9.9"]))),
    );

    let candidates = resolve(
        &dns,
        settings(5, 10, AddressFamilies::Ipv6)?,
        "example.test",
    )
    .await?;

    assert_eq!(socket_addresses(&candidates), ["[2620:fe::fe]:25"]);
    Ok(())
}

#[tokio::test]
async fn both_families_alternate_starting_with_ipv4() -> TestResult {
    // Catches: one family being tried to exhaustion before the other, so a broken family
    // uses up the whole address budget.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses(
        "mx.test",
        Ok(Answer::Records(ips(&[
            "2620:fe::1",
            "9.9.9.1",
            "2620:fe::2",
            "9.9.9.2",
            "2620:fe::3",
        ]))),
    );

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(
        socket_addresses(&candidates),
        [
            "9.9.9.1:25",
            "[2620:fe::1]:25",
            "9.9.9.2:25",
            "[2620:fe::2]:25",
            "[2620:fe::3]:25"
        ]
    );
    Ok(())
}

#[tokio::test]
async fn public_addresses_excluded_only_by_the_family_setting_are_no_address_for_family()
-> TestResult {
    // Catches: reporting "not public" for a destination that is reachable over the other family.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
    dns.set_addresses(
        "mx.test",
        Ok(Answer::Records(ips(&["10.0.0.1", "2620:fe::fe"]))),
    );

    let failure = outcome(
        &dns,
        settings(5, 10, AddressFamilies::Ipv4)?,
        "example.test",
    )
    .await?;

    assert_eq!(failure, Failure::NoAddressForFamily);
    assert_eq!(failure.enhanced_status(), Some("5.1.2"));
    assert_eq!(failure.reason(), Some("no_address_for_family"));
    Ok(())
}

#[tokio::test]
async fn nxdomain_on_the_mx_lookup_is_a_permanent_no_such_domain() -> TestResult {
    // Catches: a missing domain retried as if the DNS server had failed.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Ok(Answer::NameNotFound));

    let failure = outcome(&dns, Settings::default(), "example.test").await?;

    assert_eq!(failure, Failure::NoSuchDomain);
    assert!(failure.is_permanent());
    assert_eq!(failure.enhanced_status(), Some("5.1.2"));
    Ok(())
}

#[tokio::test]
async fn a_dns_timeout_on_the_mx_lookup_is_temporary() -> TestResult {
    // Catches: a DNS timeout reported as a permanent failure, which drops mail.
    let dns = ScriptedDns::default();
    dns.set_mx("example.test", Err(Unavailable));

    let failure = outcome(&dns, Settings::default(), "example.test").await?;

    assert_eq!(failure, Failure::DnsUnavailable);
    assert!(!failure.is_permanent());
    assert_eq!(failure.enhanced_status(), None);
    Ok(())
}

#[tokio::test]
async fn an_unknown_address_lookup_never_becomes_a_permanent_failure() -> TestResult {
    // Catches: a host whose address lookup failed being counted as non-public, which would
    // permanently fail mail that a retry could deliver.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![
            mx(5, "down.test"),
            mx(10, "private.test"),
        ])),
    );
    dns.set_addresses("down.test", Err(Unavailable));
    dns.set_addresses("private.test", Ok(Answer::Records(ips(&["10.0.0.1"]))));

    let failure = outcome(&dns, Settings::default(), "example.test").await?;

    assert_eq!(failure, Failure::DnsUnavailable);
    Ok(())
}

#[tokio::test]
async fn a_lookup_failure_on_one_host_does_not_hide_the_others() -> TestResult {
    // Catches: one host's DNS failure stopping every other host from being tried.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![mx(5, "down.test"), mx(10, "up.test")])),
    );
    dns.set_addresses("down.test", Err(Unavailable));
    public_host(&dns, "up.test", "9.9.9.9");

    let candidates = resolve(&dns, Settings::default(), "example.test").await?;

    assert_eq!(server_names(&candidates), ["up.test"]);
    Ok(())
}

#[tokio::test]
async fn one_familys_failed_lookup_keeps_the_other_family_in_every_setting() -> TestResult {
    // Catches: a failed A or AAAA lookup discarding the addresses the other lookup found,
    // and a setting that needs the failed family reporting a permanent failure.
    use AddressFamilies::{Both, Ipv4, Ipv6};
    use Failure::DnsUnavailable;
    let v4 = "9.9.9.9:25";
    let v6 = "[2620:fe::fe]:25";
    let cases = [
        (Family::V4, Both, Ok(v6)),
        (Family::V4, Ipv6, Ok(v6)),
        (Family::V4, Ipv4, Err(DnsUnavailable)),
        (Family::V6, Both, Ok(v4)),
        (Family::V6, Ipv4, Ok(v4)),
        (Family::V6, Ipv6, Err(DnsUnavailable)),
    ];
    for (failed, families, expected) in cases {
        let dns = ScriptedDns::default();
        dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
        dns.set_addresses(
            "mx.test",
            Ok(Answer::Records(ips(&["9.9.9.9", "2620:fe::fe"]))),
        );
        dns.fail_lookup("mx.test", failed);
        let policy = Policy::new(dns, Always(0), settings(5, 10, families)?);

        let result = policy.candidates(&name("example.test")?).await;

        assert_eq!(
            result.map(|candidates| socket_addresses(&candidates)),
            expected.map(|address| vec![address.to_owned()]),
            "{failed:?} failed with {families:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_failed_family_lookup_makes_an_unusable_destination_temporary() -> TestResult {
    // Catches: "no address", "not public" or "wrong family" reported permanently when the
    // lookup that failed could have returned a usable address.
    for (failed, found) in [
        (Family::V4, &[][..]),
        (Family::V4, &["fd00::1"][..]),
        (Family::V6, &[][..]),
        (Family::V6, &["10.0.0.1"][..]),
    ] {
        for families in [
            AddressFamilies::Both,
            AddressFamilies::Ipv4,
            AddressFamilies::Ipv6,
        ] {
            let dns = ScriptedDns::default();
            dns.set_mx("example.test", Ok(Answer::Records(vec![mx(10, "mx.test")])));
            dns.set_addresses("mx.test", Ok(Answer::Records(ips(found))));
            dns.fail_lookup("mx.test", failed);

            let failure = outcome(&dns, settings(5, 10, families)?, "example.test").await?;

            assert_eq!(
                failure,
                Failure::DnsUnavailable,
                "{failed:?} failed, {found:?} found, {families:?}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_static_route_host_keeps_the_family_whose_lookup_worked() -> TestResult {
    // Catches: static routes still failing outright when only one family's lookup fails.
    let dns = ScriptedDns::default();
    dns.set_addresses("receiver.test", Ok(Answer::Records(ips(&["10.0.0.5"]))));
    dns.fail_lookup("receiver.test", Family::V6);
    let routes: StaticRoutes = "example.test=receiver.test:25"
        .parse()
        .map_err(|error| format!("{error}"))?;
    let settings = Settings::new(
        NonZeroUsize::MIN,
        NonZeroUsize::MIN,
        AddressFamilies::Both,
        routes,
    );

    let candidates = resolve(&dns, settings, "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["10.0.0.5:25"]);
    Ok(())
}

#[tokio::test]
async fn a_host_with_no_addresses_is_no_usable_address() -> TestResult {
    // Catches: a host with no address records treated as a temporary failure forever.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "example.test",
        Ok(Answer::Records(vec![mx(10, "empty.test")])),
    );
    dns.set_addresses("empty.test", Ok(Answer::NoRecords));

    let failure = outcome(&dns, Settings::default(), "example.test").await?;

    assert_eq!(failure, Failure::NoUsableAddress);
    assert_eq!(failure.enhanced_status(), Some("5.1.2"));
    assert_eq!(failure.reason(), Some("no_usable_address"));
    Ok(())
}

#[tokio::test]
async fn a_static_route_skips_the_mx_lookup_and_the_public_address_check() -> TestResult {
    // Catches: a static route still doing an MX lookup, or rejecting the private receiver.
    let dns = ScriptedDns::default();
    dns.set_addresses("receiver.test", Ok(Answer::Records(ips(&["10.0.0.5"]))));
    let routes: StaticRoutes = "example.test=receiver.test:2525"
        .parse()
        .map_err(|error| format!("{error}"))?;
    let settings = Settings::new(
        NonZeroUsize::MIN.saturating_add(4),
        NonZeroUsize::MIN.saturating_add(9),
        AddressFamilies::Both,
        routes,
    );

    let candidates = resolve(&dns, settings, "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["10.0.0.5:2525"]);
    assert_eq!(server_names(&candidates), ["receiver.test"]);
    assert_eq!(dns.mx_queries(), Vec::<String>::new());
    Ok(())
}

#[tokio::test]
async fn a_static_route_given_as_an_address_needs_no_lookup() -> TestResult {
    // Catches: a literal route target sent to DNS, which has no answer to give.
    let dns = ScriptedDns::default();
    let routes: StaticRoutes = "example.test=[10.0.0.9]:587"
        .parse()
        .map_err(|error| format!("{error}"))?;
    let settings = Settings::new(
        NonZeroUsize::MIN,
        NonZeroUsize::MIN.saturating_add(9),
        AddressFamilies::Both,
        routes,
    );

    let candidates = resolve(&dns, settings, "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["10.0.0.9:587"]);
    assert_eq!(dns.address_queries(), Vec::<String>::new());
    Ok(())
}

#[tokio::test]
async fn a_static_route_to_a_mapped_address_connects_over_ipv4() -> TestResult {
    // Catches: a mapped route target treated as IPv6, which an IPv4-only relay would refuse.
    let dns = ScriptedDns::default();
    let routes: StaticRoutes = "example.test=[::ffff:10.0.0.9]:25"
        .parse()
        .map_err(|error| format!("{error}"))?;
    let settings = Settings::new(
        NonZeroUsize::MIN,
        NonZeroUsize::MIN,
        AddressFamilies::Ipv4,
        routes,
    );

    let candidates = resolve(&dns, settings, "example.test").await?;

    assert_eq!(socket_addresses(&candidates), ["10.0.0.9:25"]);
    assert_eq!(server_names(&candidates), ["10.0.0.9"]);
    Ok(())
}

#[tokio::test]
async fn domains_without_a_static_route_still_use_mx() -> TestResult {
    // Catches: a route for one domain applied to every domain.
    let dns = ScriptedDns::default();
    dns.set_mx(
        "other.test",
        Ok(Answer::Records(vec![mx(10, "mx.other.test")])),
    );
    public_host(&dns, "mx.other.test", "9.9.9.9");
    let routes: StaticRoutes = "example.test=receiver.test:2525"
        .parse()
        .map_err(|error| format!("{error}"))?;
    let settings = Settings::new(
        NonZeroUsize::MIN.saturating_add(4),
        NonZeroUsize::MIN.saturating_add(9),
        AddressFamilies::Both,
        routes,
    );

    let candidates = resolve(&dns, settings, "other.test").await?;

    assert_eq!(socket_addresses(&candidates), ["9.9.9.9:25"]);
    Ok(())
}

#[tokio::test]
async fn static_route_hosts_are_still_checked_against_the_family_setting() -> TestResult {
    // Catches: the family setting ignored for static routes, sending IPv6 to an IPv4-only relay.
    let dns = ScriptedDns::default();
    dns.set_addresses("receiver.test", Ok(Answer::Records(ips(&["2001:db8::5"]))));
    let routes: StaticRoutes = "example.test=receiver.test:25"
        .parse()
        .map_err(|error| format!("{error}"))?;
    let settings = Settings::new(
        NonZeroUsize::MIN,
        NonZeroUsize::MIN.saturating_add(9),
        AddressFamilies::Ipv4,
        routes,
    );

    let failure = outcome(&dns, settings, "example.test").await?;

    assert_eq!(failure, Failure::NoAddressForFamily);
    Ok(())
}

#[test]
fn dns_names_are_canonical_and_validated() -> TestResult {
    // Catches: case-differing spellings of one domain treated as two, and malformed names
    // reaching DNS.
    assert_eq!(name("Example.TEST.")?.as_str(), "example.test");
    assert_eq!(name("example.test")?, name("EXAMPLE.test")?);
    for invalid in [
        "",
        ".",
        "a..b",
        "-a.test",
        "a-.test",
        "under_score.test",
        "exa mple.test",
        "exämple.test",
    ] {
        assert!(
            DnsName::new(invalid).is_err(),
            "{invalid:?} must be rejected"
        );
    }
    let long_label = format!("{}.test", "a".repeat(64));
    assert!(DnsName::new(&long_label).is_err());
    let long_name = format!("{}.test", "abcdefghi.".repeat(26));
    assert!(DnsName::new(&long_name).is_err());
    Ok(())
}

#[test]
fn static_routes_parse_entries_and_reject_bad_ones() -> TestResult {
    // Catches: a route to a port 0 or an unbracketed IPv6 target being accepted, and
    // duplicate domains silently overriding each other.
    let routes: StaticRoutes = "a.test=receiver.test:2525, b.test=[2001:db8::5]:587"
        .parse()
        .map_err(|error| format!("{error}"))?;
    assert_eq!(routes.iter().count(), 2);
    assert!(
        "".parse::<StaticRoutes>()
            .is_ok_and(|routes| routes.iter().count() == 0)
    );
    for invalid in [
        "a.test=host",
        "a.test=host:0",
        "a.test=host:70000",
        "a.test=2001:db8::5:25",
        "a.test=[2001:db8::5]",
        "a.test=:25",
        "bad domain=host:25",
        "a.test=x.test:25,a.test=y.test:25",
    ] {
        assert!(
            invalid.parse::<StaticRoutes>().is_err(),
            "{invalid:?} must be rejected"
        );
    }
    Ok(())
}

#[test]
fn address_family_setting_accepts_exactly_three_values() {
    // Catches: a misspelled family setting silently meaning "both".
    assert_eq!("ipv4".parse::<AddressFamilies>(), Ok(AddressFamilies::Ipv4));
    assert_eq!("ipv6".parse::<AddressFamilies>(), Ok(AddressFamilies::Ipv6));
    assert_eq!("both".parse::<AddressFamilies>(), Ok(AddressFamilies::Both));
    for invalid in ["IPv4", "", "4", "dual"] {
        assert!(invalid.parse::<AddressFamilies>().is_err(), "{invalid:?}");
    }
}

#[test]
fn failure_statuses_match_the_delivery_contract() {
    // Catches: a permanent outcome sent with the wrong enhanced status, or a temporary one
    // reported as permanent.
    let permanent = [
        (Failure::NoSuchDomain, Some("5.1.2"), None),
        (Failure::NullMx, Some("5.1.10"), None),
        (
            Failure::NoUsableAddress,
            Some("5.1.2"),
            Some("no_usable_address"),
        ),
        (
            Failure::NoAddressForFamily,
            Some("5.1.2"),
            Some("no_address_for_family"),
        ),
        (
            Failure::DestinationNotPublic,
            Some("5.1.2"),
            Some("destination_not_public"),
        ),
    ];
    for (failure, status, reason) in permanent {
        assert!(failure.is_permanent(), "{failure:?}");
        assert_eq!(failure.enhanced_status(), status, "{failure:?}");
        assert_eq!(failure.reason(), reason, "{failure:?}");
    }
    for temporary in [Failure::DnsUnavailable, Failure::AllCandidatesFailed] {
        assert!(!temporary.is_permanent(), "{temporary:?}");
        assert_eq!(temporary.enhanced_status(), None, "{temporary:?}");
    }
}
