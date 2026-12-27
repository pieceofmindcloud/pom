//! Whether an address is one the internet reaches: the rule the web tools
//! apply before fetching a page and the public directory applies to the
//! hosts it learns, so neither dials into a LAN, loopback or a cloud
//! metadata address on someone else's word.

use std::net::IpAddr;

/// Whether an address is one the internet reaches.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                // carrier-grade NAT (also Tailscale's addresses)
                || (a == 100 && (64..128).contains(&b))
                // benchmarking and reserved
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            // IPv4-mapped and IPv4-compatible forms carry an IPv4 address.
            if let Some(v4) = v6.to_ipv4() {
                if !v6.is_loopback() && !v6.is_unspecified() {
                    return is_public(IpAddr::V4(v4));
                }
            }
            let segments = v6.segments();
            let first = segments[0];
            // NAT64 (64:ff9b::/96 and 64:ff9b:1::/48) and 6to4 (2002::/16)
            // reach the IPv4 address they embed.
            let embedded =
                |high: u16, low: u16| std::net::Ipv4Addr::from(((high as u32) << 16) | low as u32);
            if first == 0x64 && segments[1] == 0xff9b {
                return is_public(IpAddr::V4(embedded(segments[6], segments[7])));
            }
            if first == 0x2002 {
                return is_public(IpAddr::V4(embedded(segments[1], segments[2])));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00 // unique local
                || (first & 0xffc0) == 0xfe80 // link local
                || (first & 0xffc0) == 0xfec0 // site local (deprecated)
                || (first == 0x2001 && segments[1] == 0x0db8)) // documentation
        }
    }
}
