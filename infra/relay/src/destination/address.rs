//! Decides whether an address is globally reachable, from the IANA registries.
//!
//! The tables were checked on 2026-12-10 against the IPv4 Special-Purpose Address Registry
//! (last updated 2026-12-08), the IPv6 Special-Purpose Address Registry (2025-10-09) and
//! the IPv6 Address Space registry (2025-10-23). Check them again when a registry changes.
//!
//! IPv4 is accepted unless a table excludes it. IPv6 is refused unless it is global
//! unicast, because most of the IPv6 space is reserved rather than listed as special.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// An IPv4 prefix: every address whose first `length` bits equal `network`'s.
#[derive(Clone, Copy)]
struct Prefix4 {
    network: Ipv4Addr,
    length: u32,
}

impl Prefix4 {
    const fn new(network: Ipv4Addr, length: u32) -> Self {
        Self { network, length }
    }

    fn contains(self, address: Ipv4Addr) -> bool {
        let shift = 32 - self.length;
        (u32::from(address) >> shift) == (u32::from(self.network) >> shift)
    }
}

/// An IPv6 prefix: every address whose first `length` bits equal `network`'s.
#[derive(Clone, Copy)]
struct Prefix6 {
    network: Ipv6Addr,
    length: u32,
}

impl Prefix6 {
    const fn new(network: Ipv6Addr, length: u32) -> Self {
        Self { network, length }
    }

    fn contains(self, address: Ipv6Addr) -> bool {
        let shift = 128 - self.length;
        (u128::from(address) >> shift) == (u128::from(self.network) >> shift)
    }
}

/// IPv4 ranges the registry marks as not globally reachable. The registry lists
/// multicast (224.0.0.0/4) outside its table, and Haku excludes it too.
const NON_GLOBAL_IPV4: &[Prefix4] = &[
    // "This network", which includes the unspecified address.
    Prefix4::new(Ipv4Addr::UNSPECIFIED, 8),
    // Private-use networks (RFC 1918).
    Prefix4::new(Ipv4Addr::new(10, 0, 0, 0), 8),
    Prefix4::new(Ipv4Addr::new(172, 16, 0, 0), 12),
    Prefix4::new(Ipv4Addr::new(192, 168, 0, 0), 16),
    // Shared address space for carrier-grade NAT (RFC 6598).
    Prefix4::new(Ipv4Addr::new(100, 64, 0, 0), 10),
    Prefix4::new(Ipv4Addr::new(127, 0, 0, 0), 8),
    Prefix4::new(Ipv4Addr::new(169, 254, 0, 0), 16),
    // IETF protocol assignments; the globally reachable exceptions are checked first.
    Prefix4::new(Ipv4Addr::new(192, 0, 0, 0), 24),
    // Documentation (RFC 5737).
    Prefix4::new(Ipv4Addr::new(192, 0, 2, 0), 24),
    Prefix4::new(Ipv4Addr::new(198, 51, 100, 0), 24),
    Prefix4::new(Ipv4Addr::new(203, 0, 113, 0), 24),
    // Deprecated 6to4 relay anycast.
    Prefix4::new(Ipv4Addr::new(192, 88, 99, 0), 24),
    // Benchmarking (RFC 2544).
    Prefix4::new(Ipv4Addr::new(198, 18, 0, 0), 15),
    // Multicast.
    Prefix4::new(Ipv4Addr::new(224, 0, 0, 0), 4),
    // Reserved, which includes the limited broadcast address.
    Prefix4::new(Ipv4Addr::new(240, 0, 0, 0), 4),
];

/// IPv4 ranges inside a non-global range that the registry marks globally reachable.
const GLOBAL_IPV4_EXCEPTIONS: &[Prefix4] = &[
    // PCP and TURN anycast.
    Prefix4::new(Ipv4Addr::new(192, 0, 0, 9), 32),
    Prefix4::new(Ipv4Addr::new(192, 0, 0, 10), 32),
    // AS112 and AMT.
    Prefix4::new(Ipv4Addr::new(192, 31, 196, 0), 24),
    Prefix4::new(Ipv4Addr::new(192, 52, 193, 0), 24),
    Prefix4::new(Ipv4Addr::new(192, 175, 48, 0), 24),
];

/// The only IPv6 block IANA assigns as global unicast (IPv6 Address Space registry).
/// Everything outside it is reserved, local or multicast.
const GLOBAL_UNICAST_IPV6: Prefix6 = Prefix6::new(Ipv6Addr::new(0x2000, 0, 0, 0, 0, 0, 0, 0), 3);

/// Ranges inside [`GLOBAL_UNICAST_IPV6`] that the special-purpose registry does not mark
/// globally reachable.
const NON_GLOBAL_IPV6: &[Prefix6] = &[
    // IETF protocol assignments, which include Teredo, benchmarking and the deprecated
    // ORCHID block; the globally reachable exceptions are checked first.
    Prefix6::new(Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 23),
    // Documentation (RFC 3849 and RFC 9637).
    Prefix6::new(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    Prefix6::new(Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0), 20),
    // 6to4 (RFC 3056), whose reachability the registry gives as "N/A".
    Prefix6::new(Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
];

/// IPv6 ranges inside a non-global range that the registry marks globally reachable.
const GLOBAL_IPV6_EXCEPTIONS: &[Prefix6] = &[
    // PCP, TURN and DNS-SD Service Registration Protocol anycast.
    Prefix6::new(Ipv6Addr::new(0x2001, 1, 0, 0, 0, 0, 0, 1), 128),
    Prefix6::new(Ipv6Addr::new(0x2001, 1, 0, 0, 0, 0, 0, 2), 128),
    Prefix6::new(Ipv6Addr::new(0x2001, 1, 0, 0, 0, 0, 0, 3), 128),
    // AMT and AS112.
    Prefix6::new(Ipv6Addr::new(0x2001, 3, 0, 0, 0, 0, 0, 0), 32),
    Prefix6::new(Ipv6Addr::new(0x2001, 4, 0x112, 0, 0, 0, 0, 0), 48),
    // ORCHIDv2 (RFC 7343) and Drone Remote ID entity tags (RFC 9374).
    Prefix6::new(Ipv6Addr::new(0x2001, 0x20, 0, 0, 0, 0, 0, 0), 28),
    Prefix6::new(Ipv6Addr::new(0x2001, 0x30, 0, 0, 0, 0, 0, 0), 28),
];

/// The IPv4-IPv6 translation prefix (RFC 6052), whose low 32 bits are an IPv4 address.
const NAT64_WELL_KNOWN: Prefix6 = Prefix6::new(Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0), 96);

/// Reports whether `address` is globally reachable, so Haku may connect to it.
///
/// A NAT64 address is judged by the IPv4 address it embeds, and any other IPv6 address must
/// be global unicast. The caller unwraps IPv4-mapped addresses to IPv4 first; one still
/// mapped here is refused.
pub fn is_globally_reachable(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => ipv4_is_globally_reachable(address),
        IpAddr::V6(address) => ipv6_is_globally_reachable(address),
    }
}

fn ipv4_is_globally_reachable(address: Ipv4Addr) -> bool {
    if GLOBAL_IPV4_EXCEPTIONS
        .iter()
        .any(|prefix| prefix.contains(address))
    {
        return true;
    }
    !NON_GLOBAL_IPV4
        .iter()
        .any(|prefix| prefix.contains(address))
}

fn ipv6_is_globally_reachable(address: Ipv6Addr) -> bool {
    if NAT64_WELL_KNOWN.contains(address) {
        return ipv4_is_globally_reachable(embedded_nat64(address));
    }
    if !GLOBAL_UNICAST_IPV6.contains(address) {
        return false;
    }
    if GLOBAL_IPV6_EXCEPTIONS
        .iter()
        .any(|prefix| prefix.contains(address))
    {
        return true;
    }
    !NON_GLOBAL_IPV6
        .iter()
        .any(|prefix| prefix.contains(address))
}

/// The IPv4 address in the low 32 bits of a `64:ff9b::/96` address.
fn embedded_nat64(address: Ipv6Addr) -> Ipv4Addr {
    let [.., high, low] = address.segments();
    let [a, b] = high.to_be_bytes();
    let [c, d] = low.to_be_bytes();
    Ipv4Addr::new(a, b, c, d)
}
