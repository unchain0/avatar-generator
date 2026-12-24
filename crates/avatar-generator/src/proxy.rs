//! Who the rate limiter believes about the client address.
//!
//! `X-Forwarded-For` is written by whoever sent the request, so it is only
//! evidence when the peer that delivered it is a proxy we configured. A peer
//! outside that list gets its own address, and a forged header buys nothing.

use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use axum::http::HeaderMap;

use crate::config::env_error;

/// One IPv4 or IPv6 network, as written in `TRUSTED_PROXY_CIDRS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    base: IpAddr,
    prefix: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CidrError {
    #[error("invalid trusted proxy `{value}`: expected an IP address or IP/prefix")]
    Invalid { value: String },
}

impl Cidr {
    /// Parses an IP address or CIDR block.
    ///
    /// # Errors
    ///
    /// Returns [`CidrError::Invalid`] when the address or prefix is malformed
    /// or the prefix exceeds the address width.
    pub fn parse(value: &str) -> Result<Self, CidrError> {
        let text = value.trim();
        let (address, prefix) = split_cidr(text);
        let base = IpAddr::from_str(address).map_err(|_| invalid_cidr(text))?;
        let width = prefix_width(&base);
        let prefix = prefix.map_or(Ok(width), |prefix| parse_prefix(prefix, width, text))?;
        Ok(Self { base, prefix })
    }

    #[must_use]
    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.base, address) {
            (IpAddr::V4(network), IpAddr::V4(address)) => {
                let mask = mask32(self.prefix);
                u32::from(network) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                let mask = mask128(self.prefix);
                u128::from(network) & mask == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

fn invalid_cidr(value: &str) -> CidrError {
    CidrError::Invalid {
        value: value.trim().to_string(),
    }
}

fn split_cidr(text: &str) -> (&str, Option<&str>) {
    match text.split_once('/') {
        Some((address, prefix)) => (address.trim(), Some(prefix.trim())),
        None => (text, None),
    }
}

const fn prefix_width(base: &IpAddr) -> u8 {
    if base.is_ipv4() {
        32
    } else {
        128
    }
}

fn parse_prefix(prefix: &str, width: u8, value: &str) -> Result<u8, CidrError> {
    let prefix = prefix.parse::<u8>().map_err(|_| invalid_cidr(value))?;
    if prefix > width {
        return Err(invalid_cidr(value));
    }
    Ok(prefix)
}

fn mask32(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}

fn mask128(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix))
    }
}

/// Comma-separated list; blanks are ignored so a trailing comma is not a boot failure.
///
/// # Errors
///
/// Returns [`CidrError::Invalid`] from the first malformed entry.
pub fn parse_list(value: &str) -> Result<Vec<Cidr>, CidrError> {
    value
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(Cidr::parse)
        .collect()
}

/// Reads `TRUSTED_PROXY_CIDRS`; a malformed list stops the process at boot
/// instead of silently trusting nobody or (worse) everybody.
#[must_use]
pub fn from_env() -> Vec<Cidr> {
    std::env::var("TRUSTED_PROXY_CIDRS").map_or_else(
        |_| Vec::new(),
        |value| parse_list(&value).unwrap_or_else(|error| env_error("TRUSTED_PROXY_CIDRS", error)),
    )
}

/// The address the limit is charged to.
///
/// Trusted peer: walk `X-Forwarded-For` from the right, skipping our own
/// proxies, and take the first address they did not write. Untrusted peer: its
/// own address, headers and all.
#[must_use]
pub fn client_ip(headers: &HeaderMap, peer: SocketAddr, trusted: &[Cidr]) -> IpAddr {
    if !trusted.iter().any(|network| network.contains(peer.ip())) {
        return peer.ip();
    }
    forwarded_ip(headers, trusted).unwrap_or_else(|| peer.ip())
}

/// Same policy when the transport may not report the peer.
///
/// Only the server-function path needs this: its request context carries the
/// headers, and the connect info only when the server was started with it. A
/// peer that the transport reported still wins; without one, the forwarded
/// chain decides and an unknown address falls back to the unspecified address,
/// which is one shared bucket rather than a forged identity.
#[must_use]
pub fn client_ip_opt(headers: &HeaderMap, peer: Option<SocketAddr>, trusted: &[Cidr]) -> IpAddr {
    peer.map_or_else(
        || forwarded_ip(headers, trusted).unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
        |peer| client_ip(headers, peer, trusted),
    )
}

/// The client the forwarding chain names, if any hop can be trusted.
fn forwarded_ip(headers: &HeaderMap, trusted: &[Cidr]) -> Option<IpAddr> {
    if let Some(chain) = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
    {
        if let Some(client) = chain
            .split(',')
            .rev()
            .filter_map(|hop| IpAddr::from_str(hop.trim()).ok())
            .find(|address| !trusted.iter().any(|network| network.contains(*address)))
        {
            return Some(client);
        }
    }
    headers
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| IpAddr::from_str(value.trim()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                axum::http::HeaderName::from_str(name).unwrap(),
                axum::http::HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    fn peer(address: [u8; 4]) -> SocketAddr {
        SocketAddr::from((address, 40000))
    }

    #[test]
    fn parses_bare_addresses_and_prefixes() {
        assert!(Cidr::parse("203.0.113.7")
            .unwrap()
            .contains("203.0.113.7".parse().unwrap()));
        assert!(Cidr::parse("203.0.113.0/24")
            .unwrap()
            .contains("203.0.113.9".parse().unwrap()));
        assert!(!Cidr::parse("203.0.113.0/24")
            .unwrap()
            .contains("198.51.100.9".parse().unwrap()));
        assert!(Cidr::parse(" 2001:db8::/32 ")
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
        assert!(!Cidr::parse("2001:db8::/32")
            .unwrap()
            .contains("2001:db9::1".parse().unwrap()));
    }

    #[test]
    fn zero_prefix_matches_every_address_of_its_family() {
        assert!(Cidr::parse("0.0.0.0/0")
            .unwrap()
            .contains("198.51.100.4".parse().unwrap()));
        assert!(Cidr::parse("::/0")
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
        assert!(!Cidr::parse("0.0.0.0/0")
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
    }

    #[test]
    fn rejects_malformed_networks() {
        for bad in ["not-an-ip", "203.0.113.0/33", "::/129", "203.0.113.0/six"] {
            assert!(
                matches!(Cidr::parse(bad), Err(CidrError::Invalid { .. })),
                "{bad}"
            );
        }
        assert!(Cidr::parse("203.0.113.7")
            .unwrap()
            .contains("203.0.113.7".parse().unwrap()));
    }

    #[test]
    fn parses_lists_with_blanks_and_reports_the_bad_entry() {
        let list = parse_list("203.0.113.0/24, ,2001:db8::/32,").unwrap();
        assert_eq!(list.len(), 2);
        let error = parse_list("203.0.113.0/24, nope").unwrap_err();
        assert!(error.to_string().contains("nope"));
    }

    #[test]
    fn untrusted_peer_keeps_its_bucket_whatever_the_header_says() {
        let trusted = parse_list("203.0.113.0/24").unwrap();
        let forged = headers(&[
            ("x-forwarded-for", "198.51.100.77"),
            ("x-real-ip", "192.0.2.5"),
        ]);
        assert_eq!(
            client_ip(&forged, peer([127, 0, 0, 1]), &trusted),
            "127.0.0.1".parse::<IpAddr>().unwrap()
        );
        assert_eq!(
            client_ip(&forged, peer([127, 0, 0, 1]), &[]),
            "127.0.0.1".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn trusted_peer_takes_the_rightmost_address_it_did_not_write() {
        let trusted = parse_list("127.0.0.1/32").unwrap();
        let chain = headers(&[("x-forwarded-for", "198.51.100.77, 203.0.113.9")]);
        assert_eq!(
            client_ip(&chain, peer([127, 0, 0, 1]), &trusted),
            "203.0.113.9".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn forwarded_chain_of_only_trusted_hops_falls_back_to_real_ip_then_peer() {
        let trusted = parse_list("127.0.0.1/32").unwrap();
        let all_trusted = headers(&[("x-forwarded-for", "127.0.0.1"), ("x-real-ip", "192.0.2.5")]);
        assert_eq!(
            client_ip(&all_trusted, peer([127, 0, 0, 1]), &trusted),
            "192.0.2.5".parse::<IpAddr>().unwrap()
        );
        let unparsable = headers(&[("x-forwarded-for", "unknown")]);
        assert_eq!(
            client_ip(&unparsable, peer([127, 0, 0, 1]), &trusted),
            "127.0.0.1".parse::<IpAddr>().unwrap()
        );
        let absent = headers(&[]);
        assert_eq!(
            client_ip(&absent, peer([127, 0, 0, 1]), &trusted),
            "127.0.0.1".parse::<IpAddr>().unwrap()
        );
    }
}
