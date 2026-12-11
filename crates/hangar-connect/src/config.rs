//! `Caddyfile` e o que o túnel publica. Os valores entram crus no Caddyfile: a validação é o que impede injeção.
use std::path::Path;

use axum::http::StatusCode;

use super::preview::PREVIEW_PORT;
use super::state::Linked;
use super::tunnel::Site;
use super::tunnel::transport::{self, Endpoint};
use super::{CONNECT_PORT, ConnectError, GUEST_PORT, WEBHOOK_PORT};

// Fixas: porta sorteada pode ser tomada antes de o Caddy subir, e `kill_leftover` solta justamente estas.
pub const CADDY_HTTP_PORT: u16 = 18080;
pub const CADDY_HTTPS_PORT: u16 = 18443;

pub fn valid_label(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=63).contains(&bytes.len())
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && bytes[0] != b'-' && bytes[bytes.len() - 1] != b'-'
}

pub fn valid_host(value: &str) -> bool {
    value.len() <= 253 && value.contains('.') && value.split('.').all(valid_label)
}

pub fn valid_secret(value: &str) -> bool {
    (16..=256).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b))
}

/// Só `<máquina>--guest.<conta>.hangar.dev.br`: o par entrega a este host o token desta máquina, e
/// `<máquina>.<conta>` é a porta do dono.
pub fn is_guest_host(host: &str) -> bool {
    let Some((machine, account)) = host.strip_suffix(".hangar.dev.br").and_then(|rest| rest.split_once('.')) else { return false };
    valid_label(machine) && valid_label(account) && machine.strip_suffix("--guest").is_some_and(valid_label)
}

/// `frps_addr` vem como `host:porta`; sem porta vale a 443.
pub fn frps_endpoint(addr: &str) -> Option<(&str, u16)> {
    let (host, port) = match addr.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok().filter(|port| *port != 0)?),
        None => (addr, 443),
    };
    valid_host(host).then_some((host, port))
}

/// Os hosts que o túnel publica: o do dono e os sites já publicados.
pub fn tunnel_sites(linked: &Linked) -> Result<Vec<Site>, ConnectError> {
    linked.validate()?;
    let mut hosts = vec![linked.host.clone()];
    if linked.guest_published {
        hosts.push(linked.guest_host.clone());
    }
    if linked.preview_published {
        hosts.push(linked.preview_host.clone());
    }
    if linked.hook_published && let Some(hook) = linked.resolved_hook_host() {
        hosts.push(hook);
    }
    Ok(hosts.into_iter().map(|host| Site { host }).collect())
}

/// O `frps` da ligação, pelo proxy HTTP ou SOCKS5 do ambiente quando há um. O certificado dele é público.
pub fn frps(linked: &Linked) -> Result<Endpoint, ConnectError> {
    frps_with(linked, |name| std::env::var(name).ok())
}

fn frps_with(linked: &Linked, env: impl Fn(&str) -> Option<String>) -> Result<Endpoint, ConnectError> {
    linked.validate()?;
    let (server, port) = frps_endpoint(&linked.frps_addr).ok_or_else(Linked::invalid)?;
    let (proxy, ignored_proxy) = match transport::env_proxy(env, server) {
        Ok(proxy) => (proxy, None),
        Err(var) => (None, Some(var)),
    };
    Ok(Endpoint { server_addr: server.to_owned(), port, extra_root: None, proxy, ignored_proxy })
}

fn caddy_site(host: &str, port: u16) -> String {
    format!("{host} {{
\tbind 127.0.0.1
\ttls {{
\t\tissuer acme {{
\t\t\tdisable_http_challenge
\t\t}}
\t}}
\theader Alt-Svc clear
\treverse_proxy 127.0.0.1:{port}
}}
")
}

/// Fora do `render_caddyfile`: só entra com a 8766 aberta por este servidor, quem decide é o supervisor.
pub fn render_guest_site(linked: &Linked) -> String {
    caddy_site(&linked.guest_host, GUEST_PORT)
}

/// Sempre a 8769: trocar a porta do projeto não reinicia o Caddy. Como no do convidado, quem decide se entra é o supervisor.
pub fn render_preview_site(linked: &Linked) -> String {
    caddy_site(&linked.preview_host, PREVIEW_PORT)
}

/// Sempre a 8770: criar ou girar pontes de webhook não reinicia o Caddy. Quem decide se entra é o supervisor.
pub fn render_hook_site(linked: &Linked) -> Option<String> {
    linked.resolved_hook_host().map(|host| caddy_site(&host, WEBHOOK_PORT))
}

/// `disable_http_challenge`: a porta 80 da VPS nunca chega aqui, e cada HTTP-01 sorteado gasta o limite de falhas.
pub fn render_caddyfile(linked: &Linked, dir: &Path) -> Result<String, ConnectError> {
    linked.validate()?;
    let storage = dir.join("caddy").to_string_lossy().replace('\\', "/");
    // `{` abre placeholder do Caddyfile mesmo entre aspas.
    if storage.contains(['"', '\n', '\r', '{', '}']) {
        return Err(ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_path_invalid",
            format!("a pasta do Connect não cabe no Caddyfile: {storage}")));
    }
    let site = caddy_site(&linked.host, CONNECT_PORT);
    // Sem HTTP/3: a VPS só repassa TCP, e o anúncio do Caddy apontava a porta UDP local, que de fora não responde
    // (o iPhone esperava nela até o prazo). O `Alt-Svc: clear` apaga o anúncio que os aparelhos guardaram.
    // Conexão presa no cabeçalho ou no corpo não pode ficar para sempre: a 18443 é da internet. `read_body` conta
    // o envio inteiro, por isso folga para o maior anexo em rede ruim. `write` e `idle` cortariam SSE e WebSocket.
    Ok(format!("{{
\tadmin off
\thttp_port {CADDY_HTTP_PORT}
\thttps_port {CADDY_HTTPS_PORT}
\tauto_https disable_redirects
\tstorage file_system \"{storage}\"
\tservers {{
\t\tlistener_wrappers {{
\t\t\tproxy_protocol {{
\t\t\t\tallow 127.0.0.1/32
\t\t\t\tfallback_policy ignore
\t\t\t}}
\t\t\ttls
\t\t}}
\t\tprotocols h1 h2
\t\ttimeouts {{
\t\t\tread_header 10s
\t\t\tread_body 1h
\t\t}}
\t}}
\tlog {{
\t\tlevel WARN
\t}}
}}

{site}"))
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    use super::*;

    fn linked() -> Linked {
        Linked {
            service_url: "https://connect.hangar.dev.br".into(),
            account: "acme".into(),
            machine_id: "pc-a".into(),
            machine_key: "chave-da-maquina-0123".into(),
            host: "pc-a.acme.hangar.dev.br".into(),
            guest_host: "pc-a--guest.acme.hangar.dev.br".into(),
            preview_host: "pc-a--preview.acme.hangar.dev.br".into(),
            hook_host: None,
            frps_addr: "connect.hangar.dev.br:443".into(),
            frps_token: "token-do-frps-0123456".into(),
            service_public_key: base64::engine::general_purpose::STANDARD.encode([7u8; 32]),
            guest_published: false,
            preview_published: false,
            hook_published: false,
        }
    }

    fn env(vars: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
        move |name| vars.iter().find(|(var, _)| *var == name).map(|(_, value)| value.clone())
    }

    /// A 18443 só existe no loopback: o HTTP/3 anunciado mandava o iPhone a uma porta UDP que ninguém atende.
    #[test]
    fn caddy_never_offers_http3_and_clears_the_old_offer() {
        let caddyfile = render_caddyfile(&linked(), Path::new("/tmp/connect")).unwrap();
        assert!(caddyfile.contains("\t\tprotocols h1 h2\n"), "{caddyfile}");
        for site in [caddyfile.as_str(), &render_guest_site(&linked()), &render_preview_site(&linked())] {
            assert!(site.contains("\theader Alt-Svc clear\n"), "{site}");
        }
    }

    /// Proxy sem suporte no túnel não impede a subida: o `frpc` nem lia `HTTPS_PROXY`.
    #[test]
    fn proxy_https_no_ambiente_sobe_direto() {
        let endpoint = frps_with(&linked(), env(vec![("HTTPS_PROXY", "https://proxy.local:3129".into())]))
            .expect("proxy sem suporte impediu a subida");
        assert_eq!((endpoint.server_addr.as_str(), endpoint.port), ("connect.hangar.dev.br", 443));
        assert!(endpoint.proxy.is_none(), "{:?}", endpoint.proxy);
        assert_eq!(endpoint.ignored_proxy, Some("HTTPS_PROXY"), "a falha da conexão direta não diria que o proxy ficou de fora");
    }

    #[test]
    fn no_proxy_cobrindo_o_servidor_vai_direto() {
        let endpoint = frps_with(
            &linked(),
            env(vec![("HTTPS_PROXY", "http://corp.local:3128".into()), ("NO_PROXY", "localhost, .hangar.dev.br".into())]),
        )
        .unwrap();
        assert!(endpoint.proxy.is_none(), "{:?}", endpoint.proxy);
    }

    #[test]
    fn proxy_http_do_ambiente_continua_valendo() {
        let endpoint = frps_with(&linked(), env(vec![("https_proxy", "http://corp.local:3128".into())])).unwrap();
        let proxy = endpoint.proxy.expect("o proxy http sumiu");
        assert_eq!((proxy.host.as_str(), proxy.port), ("corp.local", 3128));
    }
}
