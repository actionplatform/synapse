use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::request::Parts;

const FORWARDED: &str = "x-forwarded-for";
const VISITOR: &str = "x-synapse-visitor";

fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            !(address.is_private() || address.is_loopback() || address.is_link_local() || address.is_unspecified())
        }
        IpAddr::V6(address) => {
            !(address.is_unique_local() || address.is_loopback() || address.is_unicast_link_local() || address.is_unspecified())
        }
    }
}

/// One IPv6 customer gets at least a /64, so the rest of the address says nothing.
fn network(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(address) => IpAddr::V6(Ipv6Addr::from(u128::from(address) >> 64 << 64)),
        address => address,
    }
}

fn parse(address: &str) -> Option<IpAddr> {
    Some(address.trim().parse::<IpAddr>().ok()?.to_canonical())
}

/// The public address of a client, or nothing when it cannot be told. The forwarded header is read only when the
/// connection comes from a private address, where a proxy runs, and only its last entry, which that proxy wrote. The
/// visitor header is read only from a dashboard: a listed address or a private one.
fn client(peer: IpAddr, forwarded: Option<&str>, visitor: Option<&str>, dashboards: &[IpAddr]) -> Option<IpAddr> {
    let peer = peer.to_canonical();

    let caller = match forwarded {
        Some(forwarded) if !public(peer) => parse(forwarded.rsplit(',').next()?)?,
        _ => peer,
    };

    let address =
        if public(caller) && !dashboards.contains(&caller) { caller } else { visitor.and_then(parse).unwrap_or(caller) };

    public(address).then(|| network(address))
}

fn last<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    parts.headers.get_all(name).iter().next_back().and_then(|value| value.to_str().ok())
}

pub fn of(parts: &Parts, dashboards: &[IpAddr]) -> Option<IpAddr> {
    let ConnectInfo(peer) = parts.extensions.get::<ConnectInfo<SocketAddr>>()?;

    client(peer.ip(), last(parts, FORWARDED), last(parts, VISITOR), dashboards)
}

/// The machine at the other end of the connection, which may be a proxy.
pub fn peer(parts: &Parts) -> IpAddr {
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| peer.ip().to_canonical());

    network(peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn only_a_proxy_can_name_the_client() {
        assert_eq!(client(ip("8.8.8.8"), Some("1.1.1.1"), None, &[]), Some(ip("8.8.8.8")));
        assert_eq!(client(ip("10.0.1.2"), Some("9.9.9.9, 1.1.1.1"), None, &[]), Some(ip("1.1.1.1")));
        assert_eq!(client(ip("::ffff:10.0.1.2"), Some("1.1.1.1"), None, &[]), Some(ip("1.1.1.1")));
    }

    #[test]
    fn a_private_or_unknown_address_is_nobody() {
        for forwarded in [None, Some(""), Some("unknown"), Some("192.168.0.4"), Some("127.0.0.1")] {
            assert_eq!(client(ip("127.0.0.1"), forwarded, None, &[]), None, "{forwarded:?}");
        }
    }

    #[test]
    fn an_ipv6_network_is_one_client() {
        let peer = ip("127.0.0.1");

        assert_eq!(client(peer, Some("2600:1:2:3:aaaa::1"), None, &[]), client(peer, Some("2600:1:2:3:bbbb::2"), None, &[]));
        assert_ne!(client(peer, Some("2600:1:2:3::1"), None, &[]), client(peer, Some("2600:1:2:4::1"), None, &[]));
    }

    #[test]
    fn only_a_dashboard_can_name_its_visitor() {
        let dashboard = ip("9.9.9.9");
        let visitor = Some("1.1.1.1");

        assert_eq!(client(ip("8.8.8.8"), None, visitor, &[dashboard]), Some(ip("8.8.8.8")));
        assert_eq!(client(ip("10.0.1.2"), Some("8.8.8.8"), visitor, &[dashboard]), Some(ip("8.8.8.8")));
        assert_eq!(client(ip("10.0.1.2"), Some("9.9.9.9"), visitor, &[dashboard]), Some(ip("1.1.1.1")));
        assert_eq!(client(ip("10.0.1.2"), Some("10.0.1.9"), visitor, &[]), Some(ip("1.1.1.1")));
        assert_eq!(client(ip("10.0.1.9"), None, visitor, &[]), Some(ip("1.1.1.1")));
        assert_eq!(client(ip("10.0.1.9"), None, Some("unknown"), &[]), None);
        assert_eq!(client(dashboard, None, None, &[dashboard]), Some(dashboard));
    }
}
