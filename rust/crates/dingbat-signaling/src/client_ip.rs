//! Which client a connection counts against for the per-address limits.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// An IPv4 address, an IPv6 /64 (one subscriber's usual allocation, so
/// hopping addresses inside it buys nothing), or whatever text the proxy
/// sent that is not an address. `V6Wide` is a /48, the most a tunnel broker
/// hands one person for free: counted beside the /64 (`wide`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ClientKey {
    V4(Ipv4Addr),
    V6Net([u8; 8]),
    V6Wide([u8; 6]),
    Other(Box<[u8]>),
}

impl ClientKey {
    /// The /48 an IPv6 /64 sits in; none for anything else.
    pub fn wide(&self) -> Option<ClientKey> {
        match self {
            ClientKey::V6Net(n) => Some(ClientKey::V6Wide(n[..6].try_into().expect("6 bytes"))),
            _ => None,
        }
    }
}

impl From<IpAddr> for ClientKey {
    fn from(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(a) => ClientKey::V4(a),
            IpAddr::V6(a) => match a.to_ipv4_mapped() {
                Some(v4) => ClientKey::V4(v4),
                None => ClientKey::V6Net(a.octets()[..8].try_into().expect("8 bytes")),
            },
        }
    }
}

fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a == Ipv4Addr::LOCALHOST,
        IpAddr::V6(a) => a == Ipv6Addr::LOCALHOST || a.to_ipv4_mapped() == Some(Ipv4Addr::LOCALHOST),
    }
}

/// Behind the reverse proxy every direct peer is localhost: then, and only
/// then, the last X-Forwarded-For entry (the one the proxy appended; earlier
/// ones are the client's own say).
pub fn client_key(direct: IpAddr, forwarded_for: &[u8]) -> ClientKey {
    if is_local(direct) && !forwarded_for.is_empty() {
        let last = forwarded_for.rsplit(|&b| b == b',').next().unwrap_or_default().trim_ascii();
        if !last.is_empty() {
            return match std::str::from_utf8(last).ok().and_then(|s| s.parse::<IpAddr>().ok()) {
                Some(ip) => ip.into(),
                None => ClientKey::Other(last.into()),
            };
        }
    }
    direct.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn direct_peer_unless_local() {
        assert_eq!(client_key(ip("10.0.0.1"), b"1.2.3.4"), ClientKey::V4("10.0.0.1".parse().unwrap()));
        assert_eq!(client_key(ip("127.0.0.1"), b""), ClientKey::V4(Ipv4Addr::LOCALHOST));
        // 127.0.0.2 is loopback but not the proxy.
        assert_eq!(client_key(ip("127.0.0.2"), b"1.2.3.4"), ClientKey::V4("127.0.0.2".parse().unwrap()));
    }

    #[test]
    fn last_forwarded_entry() {
        for local in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
            assert_eq!(client_key(ip(local), b"6.6.6.6, 1.2.3.4 "), ClientKey::V4("1.2.3.4".parse().unwrap()));
        }
        // An empty last entry falls back to the direct peer.
        assert_eq!(client_key(ip("127.0.0.1"), b"1.2.3.4, "), ClientKey::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(client_key(ip("127.0.0.1"), b"unknown"), ClientKey::Other(b"unknown".to_vec().into()));
    }

    #[test]
    fn ipv6_counts_by_its_64() {
        let a = client_key(ip("127.0.0.1"), b"2001:db8:1:2:aaaa::1");
        let b = client_key(ip("127.0.0.1"), b"2001:db8:1:2:ffff:1:2:3");
        let c = client_key(ip("127.0.0.1"), b"2001:db8:1:3::1");
        assert_eq!(a, b);
        assert_ne!(a, c);
        // Both /64s are in one /48; an IPv4 address has none.
        assert_eq!(a.wide(), c.wide());
        assert!(a.wide().is_some());
        assert_ne!(a.wide(), client_key(ip("127.0.0.1"), b"2001:db9:1:2::1").wide());
        assert_eq!(client_key(ip("127.0.0.1"), b"1.2.3.4").wide(), None);
        // A mapped IPv4 address is that address.
        assert_eq!(client_key(ip("127.0.0.1"), b"::ffff:1.2.3.4"), client_key(ip("127.0.0.1"), b"1.2.3.4"));
    }
}
