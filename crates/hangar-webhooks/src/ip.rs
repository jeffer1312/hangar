//! Validação e comparação de IPs e CIDRs (IPv4 e IPv6) na lista opcional de origens permitidas.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use axum::http::HeaderMap;

/// Regra de IP exato ou sub-rede CIDR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpRule {
    V4 { network: u32, prefix: u8 },
    V6 { network: u128, prefix: u8 },
}

impl IpRule {
    pub fn matches(&self, addr: IpAddr) -> bool {
        let addr = normalize_ip(addr);
        match (*self, addr) {
            (Self::V4 { network, prefix }, IpAddr::V4(ip)) => {
                let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
                (u32::from(ip) & mask) == (network & mask)
            }
            (Self::V6 { network, prefix }, IpAddr::V6(ip)) => {
                let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) };
                (u128::from(ip) & mask) == (network & mask)
            }
            _ => false,
        }
    }
}

fn normalize_ip(addr: IpAddr) -> IpAddr {
    match addr {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

/// Faz o parse de um IP (`54.187.205.235`) ou CIDR (`54.187.205.0/24`, `2001:db8::/32`).
pub fn parse_ip_rule(raw: &str) -> Option<IpRule> {
    let text = raw.trim();
    if let Some((ip_part, prefix_part)) = text.split_once('/') {
        let prefix: u8 = prefix_part.parse().ok()?;
        match ip_part.parse::<IpAddr>().ok()? {
            IpAddr::V4(v4) if prefix <= 32 => Some(IpRule::V4 { network: u32::from(v4), prefix }),
            IpAddr::V6(v6) if prefix <= 128 => {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    if prefix >= 96 {
                        return Some(IpRule::V4 { network: u32::from(v4), prefix: prefix - 96 });
                    }
                    return None;
                }
                Some(IpRule::V6 { network: u128::from(v6), prefix })
            }
            _ => None,
        }
    } else {
        match normalize_ip(text.parse::<IpAddr>().ok()?) {
            IpAddr::V4(v4) => Some(IpRule::V4 { network: u32::from(v4), prefix: 32 }),
            IpAddr::V6(v6) => Some(IpRule::V6 { network: u128::from(v6), prefix: 128 }),
        }
    }
}

/// Extrai o IP de origem vindo do Caddy local (`X-Forwarded-For` ou `X-Real-Ip`) quando disponível,
/// caindo para o peer TCP. Como o listener `8770` só escuta em loopback atrás do Caddy local,
/// o Caddy acrescenta o IP real no último salto de `X-Forwarded-For`.
pub(crate) fn extract_source_ip(headers: &HeaderMap, peer: Option<IpAddr>) -> Option<IpAddr> {
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        // O último valor acrescentado pelo proxy local (Caddy) é o menos falsificável pelo cliente externo.
        if let Some(ip) = xff.rsplit(',').find_map(|part| part.trim().parse::<IpAddr>().ok()) {
            return Some(normalize_ip(ip));
        }
    }
    if let Some(real) = headers.get("x-real-ip").and_then(|v| v.to_str().ok())
        && let Ok(ip) = real.trim().parse::<IpAddr>()
    {
        return Some(normalize_ip(ip));
    }
    peer.map(normalize_ip)
}

#[allow(dead_code)]
fn _assert_types(_: Ipv4Addr, _: Ipv6Addr) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_ipv4_single_and_cidr() {
        let exact = parse_ip_rule("54.187.205.235").unwrap();
        assert!(exact.matches("54.187.205.235".parse().unwrap()));
        assert!(!exact.matches("54.187.205.236".parse().unwrap()));

        let cidr = parse_ip_rule("54.187.205.0/24").unwrap();
        assert!(cidr.matches("54.187.205.235".parse().unwrap()));
        assert!(cidr.matches("::ffff:54.187.205.12".parse().unwrap()));
        assert!(!cidr.matches("54.187.206.1".parse().unwrap()));
    }

    #[test]
    fn matches_ipv6_cidr_and_rejects_invalid() {
        let v6 = parse_ip_rule("2001:db8::/32").unwrap();
        assert!(v6.matches("2001:db8:1::42".parse().unwrap()));
        assert!(!v6.matches("2001:db9::1".parse().unwrap()));

        assert!(parse_ip_rule("54.187.205.0/33").is_none());
        assert!(parse_ip_rule("2001:db8::/129").is_none());
        assert!(parse_ip_rule("not-an-ip").is_none());
    }
}
