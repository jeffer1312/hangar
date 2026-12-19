//! A página da web que a rodada do Assistente lê (`assistant_web_read`). O endereço vem do modelo, que pode ter lido
//! texto de terceiros: só vale endereço público, conferido em cada salto, para a rodada não alcançar o próprio servidor
//! nem a rede do dono.
use std::net::{IpAddr, SocketAddr};
use std::sync::LazyLock;
use std::time::Duration;

use regex::{Captures, Regex};
use reqwest::Url;

const TIMEOUT: Duration = Duration::from_secs(15);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_CHARS: usize = 40_000;
const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = "Mozilla/5.0 (compatible; HangarAssistant/1.0)";

/// A página como texto legível, com o endereço final; o erro sai com o código na frente.
pub(crate) async fn read(raw: &str) -> Result<(String, String), String> {
    let mut url = Url::parse(raw.trim()).map_err(|_| "assistant_web_invalid_url: endereço inválido".to_owned())?;
    for _ in 0..=MAX_REDIRECTS {
        let response = fetch(&url).await?;
        if response.status().is_redirection() {
            url = response.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok())
                .and_then(|location| url.join(location).ok())
                .ok_or_else(|| format!("assistant_web_status: a página respondeu {} sem destino", response.status()))?;
            continue;
        }
        let text = page(response).await?;
        return Ok((url.to_string(), text));
    }
    Err("assistant_web_redirects: redirecionamentos demais".into())
}

/// Um salto, sem seguir redirecionamento: o destino do próximo passa pela mesma conferência.
async fn fetch(url: &Url) -> Result<reqwest::Response, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("assistant_web_invalid_url: só http e https".into());
    }
    let host = url.host_str().ok_or_else(|| "assistant_web_invalid_url: endereço sem host".to_owned())?;
    let port = url.port_or_known_default().ok_or_else(|| "assistant_web_invalid_url: endereço sem porta".to_owned())?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let mut client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT)
        .user_agent(USER_AGENT);
    match bare.parse::<IpAddr>() {
        Ok(ip) => allowed(&[SocketAddr::new(ip, port)])?,
        Err(_) => {
            let addrs: Vec<SocketAddr> = tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((bare, port))).await
                .map_err(|_| format!("assistant_web_unreachable: {bare} não resolveu a tempo"))?
                .map_err(|_| format!("assistant_web_unreachable: {bare} não resolveu"))?
                .collect();
            allowed(&addrs)?;
            // Conecta no endereço conferido: outra resposta do DNS na conexão não leva à rede local.
            client = client.resolve_to_addrs(bare, &addrs);
        }
    }
    let client = client.build().map_err(|_| "assistant_web_unreachable: cliente HTTP indisponível".to_owned())?;
    client.get(url.clone()).send().await.map_err(|e| format!("assistant_web_unreachable: {}", e.without_url()))
}

fn allowed(addrs: &[SocketAddr]) -> Result<(), String> {
    match addrs.iter().find(|a| !public(a.ip())) {
        _ if addrs.is_empty() => Err("assistant_web_unreachable: o nome não tem endereço".into()),
        Some(addr) => Err(format!("assistant_web_private: {} é desta máquina ou da rede local; só página pública", addr.ip())),
        None => Ok(()),
    }
}

/// Endereço da internet: fora loopback, rede privada, enlace, CGNAT (Tailscale) e os demais que `local_or_network` recusa.
fn public(ip: IpAddr) -> bool {
    let open = |ip: IpAddr| !(ip.is_loopback() || ip.is_unspecified() || crate::nav_requests::local_or_network(ip)
        || matches!(crate::nav_requests::unmapped(ip), IpAddr::V4(v4) if v4.is_loopback() || v4.is_unspecified()));
    open(ip) && embedded_v4(ip).is_none_or(|v4| open(IpAddr::V4(v4)))
}

/// O IPv4 que um IPv6 carrega e um gateway entrega: NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`) e o compatível (`::a.b.c.d`).
fn embedded_v4(ip: IpAddr) -> Option<std::net::Ipv4Addr> {
    let IpAddr::V6(v6) = ip else { return None };
    let s = v6.segments();
    let v4 = |hi: u16, lo: u16| std::net::Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    match s {
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => Some(v4(hi, lo)),
        [0x2002, hi, lo, ..] => Some(v4(hi, lo)),
        [0, 0, 0, 0, 0, 0, hi, lo] if hi != 0 => Some(v4(hi, lo)),
        _ => None,
    }
}

async fn page(mut response: reqwest::Response) -> Result<String, String> {
    let status = response.status();
    if !status.is_success() {
        return Err(format!("assistant_web_status: a página respondeu {status}"));
    }
    let kind = response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let html = kind.is_empty() || kind.contains("html");
    if !(html || kind.starts_with("text/") || kind.contains("json") || kind.contains("xml")) {
        return Err(format!("assistant_web_unsupported: a página é {kind}, não texto"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("assistant_web_unreachable: {}", e.without_url()))? {
        body.extend_from_slice(&chunk[..chunk.len().min(MAX_BYTES - body.len())]);
        if body.len() >= MAX_BYTES {
            break;
        }
    }
    let cut = body.len() >= MAX_BYTES;
    let raw = String::from_utf8_lossy(&body);
    let text = if html { html_text(&raw) } else { raw.into_owned() };
    if text.trim().is_empty() {
        return Err("assistant_web_empty: a página não trouxe texto (pode pedir login ou ser montada por JavaScript)".into());
    }
    let cut = cut || text.chars().count() > MAX_CHARS;
    let mut text: String = text.chars().take(MAX_CHARS).collect();
    if cut {
        text.push_str("\n[página cortada: só o começo dela veio]");
    }
    Ok(text)
}

static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static META: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    let names = "og:title|og:description|description|twitter:title|twitter:description";
    [
        Regex::new(&format!(r#"(?is)<meta[^>]+(?:property|name)\s*=\s*["'](?:{names})["'][^>]*content\s*=\s*"([^"]*)""#)).unwrap(),
        Regex::new(&format!(r#"(?is)<meta[^>]+content\s*=\s*"([^"]*)"[^>]*(?:property|name)\s*=\s*["'](?:{names})["']"#)).unwrap(),
    ]
});
static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<!--.*?-->|<script\b.*?</script>|<style\b.*?</style>|<noscript\b.*?</noscript>|<svg\b.*?</svg>|<template\b.*?</template>|<title\b.*?</title>").unwrap()
});
static BREAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</(?:p|div|li|tr|h[1-6]|section|article|header|footer|blockquote|pre|table|ul|ol)\s*>").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#[xX][0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);").unwrap());

/// O título, a descrição que a página dá aos buscadores (o que sobra de página montada por JavaScript) e o texto visível.
fn html_text(html: &str) -> String {
    let mut lines: Vec<String> = TITLE.captures(html).map(|c| decode(&c[1])).into_iter().collect();
    for meta in META.iter() {
        for found in meta.captures_iter(html) {
            let value = decode(&found[1]);
            if !value.trim().is_empty() && !lines.contains(&value) {
                lines.push(value);
            }
        }
    }
    let body = BREAK.replace_all(&HIDDEN.replace_all(html, " "), "\n").into_owned();
    let body = decode(&TAG.replace_all(&body, " "));
    lines.extend(body.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|line| !line.is_empty()));
    lines.iter().map(|line| line.trim()).collect::<Vec<_>>().join("\n")
}

fn decode(text: &str) -> String {
    ENTITY.replace_all(text, |c: &Captures| {
        let name = &c[1];
        let code = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok()
        } else if let Some(dec) = name.strip_prefix('#') {
            dec.parse().ok()
        } else {
            match name { "amp" => Some(38), "lt" => Some(60), "gt" => Some(62), "quot" => Some(34), "apos" => Some(39), "nbsp" => Some(32), _ => None }
        };
        code.and_then(char::from_u32).map_or_else(|| c[0].to_owned(), String::from)
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_are_read() {
        for internal in ["127.0.0.1", "::1", "0.0.0.0", "10.1.2.3", "192.168.0.10", "172.16.5.5", "169.254.169.254", "100.64.0.2",
            "fc00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:192.168.1.1", "64:ff9b::7f00:1", "64:ff9b::a00:1", "2002:c0a8:101::1",
            "::127.0.0.1"] {
            assert!(!public(internal.parse().unwrap()), "{internal}");
        }
        for outside in ["93.184.216.34", "2606:4700::1111", "8.8.8.8", "64:ff9b::808:808"] {
            assert!(public(outside.parse().unwrap()), "{outside}");
        }
    }

    #[tokio::test]
    async fn an_internal_address_is_refused_before_connecting() {
        for url in ["http://127.0.0.1:8765/api/sessions", "http://[::1]/", "http://169.254.169.254/latest/meta-data", "file:///etc/passwd"] {
            let error = read(url).await.unwrap_err();
            assert!(error.starts_with("assistant_web_private") || error.starts_with("assistant_web_invalid_url"), "{url}: {error}");
        }
    }

    #[test]
    fn html_becomes_readable_text() {
        let html = r#"<html><head><title>Post &amp; resposta</title><meta property="og:description" content="Claude Code ganhou X"><script>var x = "<p>não</p>";</script></head><body><p>Primeira&nbsp;linha</p><div>Segunda <b>parte</b></div></body></html>"#;
        assert_eq!(html_text(html), "Post & resposta\nClaude Code ganhou X\nPrimeira linha\nSegunda parte");
    }
}
