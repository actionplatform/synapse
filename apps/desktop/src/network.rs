use std::net::{IpAddr, Ipv4Addr};

const VIRTUAL_PREFIXES: [&str; 21] = [
    "utun",
    "tun",
    "tap",
    "ppp",
    "ipsec",
    "wg",
    "zt",
    "tailscale",
    "nordlynx",
    "awdl",
    "llw",
    "bridge",
    "br-",
    "docker",
    "veth",
    "virbr",
    "vmnet",
    "vboxnet",
    "vnic",
    "lima",
    "feth",
];

const VIRTUAL_WORDS: [&str; 10] = [
    "vpn",
    "wireguard",
    "wintun",
    "zerotier",
    "virtualbox",
    "vmware",
    "hamachi",
    "vethernet (wsl",
    "vethernet (default switch",
    "loopback",
];

pub struct Interface {
    pub name: String,
    pub address: Ipv4Addr,
    pub up: bool,
    pub point_to_point: bool,
}

fn is_virtual(name: &str) -> bool {
    let name = name.to_ascii_lowercase();

    VIRTUAL_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || VIRTUAL_WORDS.iter().any(|word| name.contains(word))
}

pub fn lan_addresses(interfaces: &[Interface]) -> Vec<Ipv4Addr> {
    let mut addresses: Vec<Ipv4Addr> = interfaces
        .iter()
        .filter(|interface| interface.up && !interface.point_to_point && !is_virtual(&interface.name))
        .map(|interface| interface.address)
        .filter(Ipv4Addr::is_private)
        .collect();

    addresses.sort_by_key(|address| {
        let rank = match address.octets()[0] {
            192 => 0,
            10 => 1,
            _ => 2,
        };

        (rank, *address)
    });
    addresses.dedup();

    addresses
}

pub fn interfaces() -> Vec<Interface> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| match interface.ip() {
            IpAddr::V4(address) => Some(Interface {
                address,
                up: interface.is_oper_up(),
                point_to_point: interface.is_p2p(),
                name: interface.name,
            }),
            IpAddr::V6(_) => None,
        })
        .collect()
}
