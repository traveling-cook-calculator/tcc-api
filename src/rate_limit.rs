//! Client identification for the per-IP rate limiter.
//!
//! The former `SmartIpKeyExtractor` took the left-most entry of
//! `X-Forwarded-For`. That entry is written by the caller, so anybody could
//! pick a new "IP" with every request and the limiter did nothing. A reverse
//! proxy only ever *appends* the address it saw, so the trustworthy entry is
//! counted from the right: with `hops` trusted proxies in front of the service
//! it is the `hops`-th entry from the end.
//!
//! * `hops = 0`: the header is ignored, the address of the TCP connection is
//!   used (the service is reached directly).
//! * `hops = 1`: one ingress / load balancer in front (the usual case).
//!
//! If the header is shorter than expected the connection address is used.

use std::net::{IpAddr, SocketAddr};

use std::{sync::Arc, time::Duration};

use axum::extract::ConnectInfo;
use axum::http::Request;
use tower_governor::{
    GovernorError,
    governor::{GovernorConfig, GovernorConfigBuilder},
    key_extractor::KeyExtractor,
};

/// Interval after which a bucket gets one request back, for a rate of `per_second` requests
/// per second. (`GovernorConfigBuilder::per_second(n)` means "one request every n SECONDS",
/// which is the opposite of what the configuration value says.)
pub fn refill_period_for_rate(requests: u64, per: Duration) -> Duration {
    per.div_f64(requests.max(1) as f64)
        .max(Duration::from_millis(1))
}

pub type LimitConfig =
    Arc<GovernorConfig<ClientIpExtractor, ::governor::middleware::StateInformationMiddleware>>;

/// One token bucket per client address: it refills at `requests` per `per` and holds `burst`.
pub fn limit_config(requests: u64, per: Duration, burst: u32, trusted_hops: usize) -> LimitConfig {
    Arc::new(
        GovernorConfigBuilder::default()
            .period(refill_period_for_rate(requests, per))
            .burst_size(burst)
            .use_headers()
            .key_extractor(ClientIpExtractor { trusted_hops })
            .finish()
            .expect("Rate limiter configuration is valid"),
    )
}

#[derive(Debug, Clone, Copy)]
pub struct ClientIpExtractor {
    pub trusted_hops: usize,
}

/// The decision itself, separate from the request so that it can be tested.
pub fn client_ip(forwarded_for: Option<&str>, peer: Option<IpAddr>, hops: usize) -> Option<IpAddr> {
    let from_header = forwarded_for.filter(|_| hops > 0).and_then(|header| {
        let entries: Vec<&str> = header.split(',').map(str::trim).collect();
        // the entry `hops` places from the end was written by our own proxy
        let index = entries.len().checked_sub(hops)?;
        entries[index].parse::<IpAddr>().ok()
    });
    from_header.or(peer)
}

impl KeyExtractor for ClientIpExtractor {
    type Key = IpAddr;

    fn extract<T>(&self, req: &Request<T>) -> Result<Self::Key, GovernorError> {
        let forwarded = req
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok());
        let peer = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip());
        client_ip(forwarded, peer, self.trusted_hops).ok_or(GovernorError::UnableToExtractKey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_refill_period_follows_the_rate() {
        assert_eq!(
            refill_period_for_rate(50, Duration::from_secs(1)),
            Duration::from_millis(20)
        );
        assert_eq!(
            refill_period_for_rate(20, Duration::from_secs(60)),
            Duration::from_secs(3)
        );
        // never zero (the governor refuses a zero period)
        assert!(
            refill_period_for_rate(1_000_000, Duration::from_secs(1)) >= Duration::from_millis(1)
        );
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn a_spoofed_left_entry_is_ignored() {
        // the client sent "1.2.3.4", the proxy appended the real address
        assert_eq!(
            client_ip(Some("1.2.3.4, 203.0.113.7"), Some(ip("10.0.0.1")), 1),
            Some(ip("203.0.113.7"))
        );
    }

    #[test]
    fn two_proxies_use_the_second_entry_from_the_right() {
        assert_eq!(
            client_ip(
                Some("6.6.6.6, 203.0.113.7, 10.1.1.1"),
                Some(ip("10.0.0.1")),
                2
            ),
            Some(ip("203.0.113.7"))
        );
    }

    #[test]
    fn without_trusted_proxy_the_header_is_ignored() {
        assert_eq!(
            client_ip(Some("1.2.3.4"), Some(ip("198.51.100.9")), 0),
            Some(ip("198.51.100.9"))
        );
    }

    #[test]
    fn short_or_broken_headers_fall_back_to_the_peer() {
        let peer = Some(ip("198.51.100.9"));
        assert_eq!(client_ip(None, peer, 1), peer);
        assert_eq!(client_ip(Some("not-an-ip"), peer, 1), peer);
        assert_eq!(client_ip(Some("1.2.3.4"), peer, 2), peer);
    }

    #[test]
    fn ipv6_is_supported() {
        assert_eq!(
            client_ip(Some("2001:db8::1"), None, 1),
            Some(ip("2001:db8::1"))
        );
    }
}
