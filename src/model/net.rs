//! Which addresses belong to the public internet.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn public4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || a >= 240
        || a == 100 && (64..128).contains(&b)
        || a == 192 && b == 0 && c == 0
        || a == 192 && b == 88 && c == 99
        || a == 198 && (b == 18 || b == 19))
}

fn public6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public4(v4);
    }
    let s = ip.segments();
    // Global unicast only, without the ranges that carry an IPv4 address inside
    // (6to4, Teredo) or are for documentation. NAT64 is outside 2000::/3.
    s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] == 0 || s[1] == 0xdb8))
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => public4(v),
        IpAddr::V6(v) => public6(v),
    }
}

fn parts(range: &str) -> Option<(IpAddr, u8)> {
    let (ip, bits) = range.split_once('/').map_or((range, None), |(a, b)| (a, Some(b)));
    let ip: IpAddr = ip.parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let bits = match bits {
        Some(b) => b.chars().all(|c| c.is_ascii_digit()).then(|| b.parse::<u8>().ok()).flatten().filter(|b| *b <= max)?,
        None => max,
    };
    Some((ip, bits))
}

/// An address, or a network such as 203.0.113.0/24.
pub fn is_range(range: &str) -> bool {
    parts(range).is_some()
}

pub fn contains(range: &str, ip: IpAddr) -> bool {
    match (parts(range), ip.to_canonical()) {
        (Some((IpAddr::V4(n), b)), IpAddr::V4(i)) => b == 0 || (u32::from(n) ^ u32::from(i)) >> (32 - b) == 0,
        (Some((IpAddr::V6(n), b)), IpAddr::V6(i)) => b == 0 || (u128::from(n) ^ u128::from(i)) >> (128 - b) == 0,
        _ => false,
    }
}

/// One of this server's own addresses. Only those can be bound.
pub fn is_own(ip: IpAddr) -> bool {
    std::net::UdpSocket::bind((ip, 0)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let has = |r: &str, i: &str| contains(r, i.parse().unwrap());
        assert!(has("203.0.113.0/24", "203.0.113.9") && has("203.0.113.9", "::ffff:203.0.113.9") && has("0.0.0.0/0", "1.2.3.4") && has("2001:db8::/32", "2001:db8:1::1"));
        assert!(!has("203.0.113.0/24", "203.0.114.9") && !has("0.0.0.0/0", "2001:db8::1") && !has("x", "1.2.3.4"));
        assert!(!is_range("1.2.3.4/33") && !is_range("1.2.3.4/+8") && !is_range("host/8"));
    }

    #[test]
    fn internal_addresses_are_not_public() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.17.0.1", "192.168.1.1", "169.254.169.254", "100.100.100.200", "0.0.0.0", "255.255.255.255", "224.0.0.1", "198.18.0.1",
            "::1", "::", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::", "2001:db8::1", "ff02::1", "::127.0.0.1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "140.82.112.3", "2606:4700:4700::1111", "::ffff:1.1.1.1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
