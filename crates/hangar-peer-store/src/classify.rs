//! Classificação de endereços de servidor par para telemetria e políticas de entrega.
use std::net::IpAddr;

use hangar_telemetry::events::PeerKind;

pub fn classify(base_url: &str) -> Option<PeerKind> {
    let url = reqwest::Url::parse(base_url).ok()?;
    let host = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(ip_kind(ip));
    }
    // ponytail: nome sem ponto (hosts, DNS da casa) conta como rede local; nome curto do MagicDNS cai aqui também.
    let local = !host.contains('.')
        || [".local", ".lan", ".home.arpa", ".internal"]
            .iter()
            .any(|suffix| host.ends_with(suffix));
    Some(if host.ends_with(".ts.net") {
        PeerKind::Tailscale
    } else if host.ends_with(".hangar.dev.br") {
        PeerKind::Connect
    } else if local {
        PeerKind::Lan
    } else {
        PeerKind::Public
    })
}

/// 100.64.0.0/10 e fd7a:115c:a1e0::/48 são as faixas que o Tailscale distribui.
fn ip_kind(ip: IpAddr) -> PeerKind {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            if a == 100 && (64..128).contains(&b) {
                PeerKind::Tailscale
            } else if v4.is_private() || v4.is_loopback() || v4.is_link_local() {
                PeerKind::Lan
            } else {
                PeerKind::Public
            }
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0 {
                PeerKind::Tailscale
            } else if v6.is_loopback() || s[0] & 0xfe00 == 0xfc00 || s[0] & 0xffc0 == 0xfe80 {
                PeerKind::Lan
            } else {
                PeerKind::Public
            }
        }
    }
}
