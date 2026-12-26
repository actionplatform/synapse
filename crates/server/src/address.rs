use std::net::{IpAddr, Ipv6Addr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::request::Parts;

const FORWARDED: &str = "x-forwarded-for";

fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            !(address.is_private() || address.is_loopback() || address.is_link_local() || address.is_unspecified())
        }
        IpAddr::V6(address) => {
            !(address.is_unique_local()
                || address.is_loopback()
                || address.is_unicast_link_local()
                || address.is_unspecified())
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

/// The public address of a client, or nothing when it cannot be told. The header is read only when the connection
/// comes from a private address, where a proxy runs, and only its last entry, which that proxy wrote.
fn client(peer: IpAddr, forwarded: Option<&str>) -> Option<IpAddr> {
    let peer = peer.to_canonical();

    let address = if public(peer) {
        peer
    } else {
        forwarded?.rsplit(',').next()?.trim().parse::<IpAddr>().ok()?.to_canonical()
    };

    public(address).then(|| network(address))
}

pub fn of(parts: &Parts) -> Option<IpAddr> {
    let ConnectInfo(peer) = parts.extensions.get::<ConnectInfo<SocketAddr>>()?;
    let forwarded = parts.headers.get_all(FORWARDED).iter().next_back().and_then(|value| value.to_str().ok());

    client(peer.ip(), forwarded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn only_a_proxy_can_name_the_client() {
        assert_eq!(client(ip("8.8.8.8"), Some("1.1.1.1")), Some(ip("8.8.8.8")));
        assert_eq!(client(ip("10.0.1.2"), Some("9.9.9.9, 1.1.1.1")), Some(ip("1.1.1.1")));
        assert_eq!(client(ip("::ffff:10.0.1.2"), Some("1.1.1.1")), Some(ip("1.1.1.1")));
    }

    #[test]
    fn a_private_or_unknown_address_is_nobody() {
        for forwarded in [None, Some(""), Some("unknown"), Some("192.168.0.4"), Some("127.0.0.1")] {
            assert_eq!(client(ip("127.0.0.1"), forwarded), None, "{forwarded:?}");
        }
    }

    #[test]
    fn an_ipv6_network_is_one_client() {
        let peer = ip("127.0.0.1");

        assert_eq!(client(peer, Some("2600:1:2:3:aaaa::1")), client(peer, Some("2600:1:2:3:bbbb::2")));
        assert_ne!(client(peer, Some("2600:1:2:3::1")), client(peer, Some("2600:1:2:4::1")));
    }
}
