//! A token bucket per source: what the public routes a directory host
//! serves (the pkarr relay, the record ingress) give each caller. A burst,
//! refilled at a steady rate; the table is cleared when it grows past its
//! cap, so a flood of sources costs memory once, not forever.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::time::Instant;

pub(crate) struct RateBudget<K> {
    burst: f64,
    per_minute: f64,
    cap: usize,
    buckets: HashMap<K, (f64, Instant)>,
}

impl<K: Eq + Hash + Clone> RateBudget<K> {
    pub(crate) fn new(burst: f64, per_minute: f64, cap: usize) -> Self {
        Self { burst, per_minute, cap, buckets: HashMap::new() }
    }

    /// Whether `key` has a token left now; takes it when it has.
    pub(crate) fn admit(&mut self, key: K, now: Instant) -> bool {
        if !self.has_token(&key, now) {
            return false;
        }
        if let Some((tokens, _)) = self.buckets.get_mut(&key) {
            *tokens -= 1.0;
        }
        true
    }

    /// Refills `key`'s bucket to `now` and says whether a token is there,
    /// without taking it.
    pub(crate) fn has_token(&mut self, key: &K, now: Instant) -> bool {
        if self.buckets.len() >= self.cap && !self.buckets.contains_key(key) {
            self.buckets.clear();
        }
        let burst = self.burst;
        let per_minute = self.per_minute;
        let (tokens, at) = self.buckets.entry(key.clone()).or_insert((burst, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * per_minute / 60.0).min(burst);
        *at = now;
        *tokens >= 1.0
    }
}

/// The network a source belongs to for a shared budget: its IPv4 /24 or
/// its IPv6 /48, the block one operator usually holds. An IPv4-mapped IPv6
/// address counts as its IPv4.
pub(crate) fn source_block(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, 0))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return source_block(IpAddr::V4(v4));
            }
            let s = v6.segments();
            IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], 0, 0, 0, 0, 0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_burst_then_a_steady_refill_per_key() {
        let mut budget = RateBudget::new(3.0, 60.0, 100);
        let now = Instant::now();
        for _ in 0..3 {
            assert!(budget.admit("a", now));
        }
        assert!(!budget.admit("a", now), "the burst is spent");
        assert!(budget.admit("b", now), "another key has its own budget");
        assert!(budget.admit("a", now + Duration::from_secs(1)), "one token a second");
        assert!(!budget.admit("a", now + Duration::from_secs(1)));
    }

    #[test]
    fn looking_takes_nothing() {
        let mut budget = RateBudget::new(1.0, 1.0, 100);
        let now = Instant::now();
        assert!(budget.has_token(&"a", now));
        assert!(budget.has_token(&"a", now));
        assert!(budget.admit("a", now));
        assert!(!budget.has_token(&"a", now));
    }

    #[test]
    fn sources_share_the_budget_of_their_block() {
        let block = |s: &str| source_block(s.parse().unwrap());
        assert_eq!(block("198.51.100.7"), block("198.51.100.200"));
        assert_ne!(block("198.51.100.7"), block("198.51.101.7"));
        assert_eq!(block("2001:db8:1:2::1"), block("2001:db8:1:ffff::9"));
        assert_ne!(block("2001:db8:1::1"), block("2001:db8:2::1"));
        assert_eq!(block("::ffff:198.51.100.7"), block("198.51.100.9"));
    }
}
