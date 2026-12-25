//! Pedido do agente para abrir o navegador embutido da própria sessão (`hangar-preview open`, tool
//! `browser_open`): `POST`/`DELETE /api/sessions/{name}/nav`. O app desktop cria o view ao receber o
//! evento `nav` (pela lista, que ele mantém aberta, ou pela conversa) e confirma com o `DELETE`.
//! Um marcador por sessão, só a última url; vence em 10 min e sobrevive ao reinício em
//! `~/.hangar/nav/_pendentes.json`, que o Python lê para o que ele ainda serve (8768, modo `python`).
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, LazyLock};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::json;

use crate::routes::AppState;
use crate::session_write::json_response;

pub use hangar_runtime::nav_requests::store;
pub use store::{Marker, NavStore, PageTickets, TTL_SECS, now};

const BODY_LIMIT: usize = 64 * 1024;
/// O parâmetro do link de `PageTickets`: fora de `token`, senão cada abertura contaria como senha errada.
pub const TICKET_PARAM: &str = "page_ticket";

static PAGE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^/api/sessions/([^/?#]+)/pages/([A-Za-z0-9_-]{1,128})$").unwrap());
/// A comparação em HTML de um par de prints da própria sessão (`visual.rs`).
static VISUAL_COMPARE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^/api/sessions/([^/?#]+)/visual/([0-9-]{1,40})/compare(?:\?lang=(pt|en))?$").unwrap());
static SCHEME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)^https?://").unwrap());

/// O `str.strip()` do Python também tira os separadores `\x1c`–`\x1f`.
fn py_space(c: char) -> bool { c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c) }

/// A url que o app abre, ou `(status, detalhe)` da recusa. Página de rascunho da própria sessão vem
/// como caminho sem token e é completada com o endereço local do servidor e o bilhete só dela.
pub fn resolve_url(name: &str, raw: &str, listen: SocketAddr, tickets: &PageTickets, at: u64) -> Result<String, (StatusCode, &'static str)> {
    let u = raw.trim_matches(py_space);
    if u.is_empty() { return Err((StatusCode::BAD_REQUEST, "url vazia")); }
    if u.starts_with('/') {
        // Bind em toda interface inclui o loopback; IP de LAN só escuta nele.
        let host = if listen.ip().is_unspecified() { std::net::IpAddr::from([127, 0, 0, 1]) } else { listen.ip() };
        let addr = SocketAddr::new(host, listen.port());
        let own = |c: &regex::Captures| percent_decode_str(&c[1]).decode_utf8_lossy() == name;
        if let Some(cmp) = VISUAL_COMPARE.captures(u).filter(own) {
            let path = u.split('?').next().unwrap_or(u);
            let lang = cmp.get(3).map_or(String::new(), |l| format!("&lang={}", l.as_str()));
            return Ok(format!("http://{addr}{path}?{TICKET_PARAM}={}{lang}", tickets.issue(name, &crate::visual::ticket_id(&cmp[2]), at)));
        }
        let Some(page) = PAGE.captures(u).filter(own) else {
            return Err((StatusCode::BAD_REQUEST, "caminho relativo só vale para página desta sessão"));
        };
        return Ok(format!("http://{addr}{u}?{TICKET_PARAM}={}", tickets.issue(name, &page[2], at)));
    }
    Ok(if SCHEME.is_match(u) { u.to_owned() } else { format!("http://{u}") })
}

/// Por que o navegador da sessão no app de outra máquina não alcança `raw`, no lugar do erro de proxy cru. Esse app
/// chega aqui só pelo túnel de portas: loopback desta máquina pelo número, menos as portas do próprio servidor
/// (`reserved`); nome que resolve para esta máquina ou para a rede o proxy dele recusa.
pub async fn unreachable_elsewhere(raw: &str, reserved: impl Fn(u16) -> bool) -> Option<String> {
    const HOW: &str = "sirva o conteúdo em 127.0.0.1 por um processo da sessão e abra http://127.0.0.1:<porta>; \
        o rascunho do html_render abre pela url relativa dele";
    let u = raw.trim_matches(py_space);
    if u.starts_with('/') {
        return (!PAGE.is_match(u)).then(|| format!("no app de outra máquina, caminho relativo só abre a página de rascunho do html_render; {HOW}"));
    }
    let with_scheme = if SCHEME.is_match(u) { u.to_owned() } else { format!("http://{u}") };
    let url = reqwest::Url::parse(&with_scheme).ok()?;
    let (host, port) = (url.host_str()?, url.port_or_known_default()?);
    let network = || Some(format!("{host} é endereço desta máquina ou da rede, e o app de outra máquina só chega a esta pelo endereço local; {HOW}"));
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let ip = match bare.parse::<IpAddr>() {
        Ok(ip) => ip,
        Err(_) => {
            let name = bare.trim_end_matches('.').to_ascii_lowercase();
            if name == "localhost" || name.ends_with(".localhost") { IpAddr::from([127, 0, 0, 1]) }
            else if name == "local" || name.ends_with(".local") { return network(); }
            else {
                // O app resolve o nome do lado de lá: daqui só vale o que dá igual nas duas pontas, esta máquina e o
                // Tailscale; rede local com DNS próprio e falta de resposta ficam com o app.
                let found = tokio::time::timeout(std::time::Duration::from_secs(2), tokio::net::lookup_host((name.as_str(), port))).await.ok()?.ok()?;
                return found.map(|a| unmapped(a.ip())).any(|ip| ip.is_loopback() || tailnet(ip)).then(network).flatten();
            }
        }
    };
    let ip = unmapped(ip);
    if ip.is_loopback() || ip.is_unspecified() {
        return reserved(port).then(|| format!("a porta {port} é do servidor do Hangar e o túnel até o app de outra máquina a recusa; {HOW}"));
    }
    if local_or_network(ip) { return network(); }
    None
}

fn tailnet(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
}

/// O IPv4 que um IPv6 mapeado leva dentro, que é o destino de fato.
pub(crate) fn unmapped(ip: IpAddr) -> IpAddr {
    match ip { IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4), _ => ip }
}

/// Os endereços que o proxy do app recusa além do loopback: rede privada, de enlace, CGNAT (a do Tailscale),
/// `198.18.0.0/15`, `0.0.0.0/8`, multicast, broadcast, ULA e site-local.
pub(crate) fn local_or_network(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private() || v4.is_link_local() || v4.is_broadcast() || v4.is_multicast() || a == 0
                || (a == 100 && (64..128).contains(&b)) || (a == 198 && (b & 0xfe) == 18)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            v6.is_multicast() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80 || (s & 0xffc0) == 0xfec0
        }
    }
}

static TICKET_IN_TEXT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(&format!(r"([?&]){TICKET_PARAM}=[^&#\s]*(&?)")).unwrap());

/// A resposta do navegador sem o bilhete da página: ela vai ao transcript, que convidado e par leem.
pub fn without_ticket(text: &str) -> std::borrow::Cow<'_, str> {
    // `?bilhete&lang` vira `?lang`; o bilhete no fim leva o separador junto.
    TICKET_IN_TEXT.replace_all(text, |c: &regex::Captures| if &c[2] == "&" { c[1].to_owned() } else { String::new() })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenBody { url: String }

fn detail(status: StatusCode, msg: &str) -> Response { json_response(status, json!({"detail": msg})) }

pub async fn open(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    owner_route(st, peer, req).await
}

pub async fn confirm(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    owner_route(st, peer, req).await
}

/// Só o dono; a recusa sai daqui (o convidado nunca pede navegador).
async fn owner_route(st: Arc<AppState>, peer: SocketAddr, req: Request) -> Response {
    let owner = match crate::routes::gate(&st, peer, &req).await { Ok((_, owner)) => owner, Err(e) => return crate::auth::unavailable(e) };
    if !owner { return crate::routes::refuse_without_python(&st, peer, req, None).await; }
    let headers = req.headers().clone();
    let mut r = serve(&st, req).await;
    crate::routes::cors(&headers, r.headers_mut());
    r
}

/// As duas rotas no caminho que a ponte do Python repassa (segmentos escapados).
pub(crate) fn matches(method: &Method, path: &str) -> bool {
    matches!(*method, Method::POST | Method::DELETE) && session_of(path).is_some()
}

fn session_of(path: &str) -> Option<String> {
    let seg = path.strip_prefix("/api/sessions/")?.strip_suffix("/nav")?;
    if seg.is_empty() || seg.contains('/') { return None; }
    percent_decode_str(seg).decode_utf8().ok().map(|n| n.into_owned())
}

/// O dono, pela 8765 ou pela ponte do Connect.
pub(crate) async fn serve(st: &Arc<AppState>, req: Request) -> Response {
    let Some(name) = session_of(req.uri().path()) else { return detail(StatusCode::NOT_FOUND, "Not Found") };
    // A trava vem antes do corpo, como a dependência `_transfer_guard` antes da validação.
    let _pass = match crate::plans::routes::enter(st, &name).await { Ok(p) => p, Err(r) => return r };
    if req.method() == Method::DELETE {
        st.list.nav.confirm(&name);
        return json_response(StatusCode::OK, json!({"ok": true}));
    }
    let Ok(bytes) = to_bytes(req.into_body(), BODY_LIMIT).await else { return hangar_core::http::unprocessable_body("corpo grande demais") };
    let mut body = match serde_json::from_slice::<OpenBody>(&bytes) {
        Ok(b) if !b.url.is_empty() => b,
        Ok(_) => return hangar_core::http::unprocessable_body("url vazia"),
        Err(e) => return hangar_core::http::unprocessable_body(&e.to_string()),
    };
    let home = st.list.env().dirs.as_ref().map(|d| d.home.clone()).or_else(std::env::home_dir).unwrap_or_default();
    let local = crate::mcp::identity::Local { home: &home, mux: &st.list.env().mux };
    if !crate::mcp::identity::exists(&local, &name).await {
        return detail(StatusCode::NOT_FOUND, "sessão não encontrada");
    }
    // A comparação de prints aponta para o loopback deste servidor: no app de outra máquina ela não abre.
    if VISUAL_COMPARE.is_match(body.url.trim()) && !matches!(crate::visual::browser_elsewhere(st, &name), Ok(false)) {
        return detail(StatusCode::CONFLICT, "o navegador desta sessão está no app de outra máquina: abra a comparação pelo cartão nela");
    }
    let file = match crate::pages::routes::html_file(&body.url) {
        Ok(file) => file,
        Err(msg) => return detail(StatusCode::UNPROCESSABLE_ENTITY, msg),
    };
    if let Some(file) = file {
        body.url = match crate::pages::routes::save_html_file(st, &name, file).await {
            Ok(page) => page,
            Err((status, msg)) => return detail(status, &msg),
        };
    }
    let url = match resolve_url(&name, &body.url, st.cfg.listen, &st.list.nav.tickets, now() as u64) {
        Ok(u) => u,
        Err((status, msg)) => return detail(status, msg),
    };
    st.list.nav.put(&name, url.clone(), now());
    // Conversa aberta: o dono recebe já (convidado nunca, `side::owner_only`).
    st.side.hubs.deliver(&name, "nav", &json!({"url": url}).to_string());
    json_response(StatusCode::OK, json!({"ok": true}))
}

/// O pedido vivo da sessão para quem abre a conversa agora; só o dono.
pub(crate) fn chat_frame(st: &AppState, name: &str) -> Option<bytes::Bytes> {
    let m = st.list.nav.get(name, now())?;
    Some(crate::tail::sse_frame("nav", &json!({"url": m.url}).to_string(), None))
}

#[cfg(test)]
mod tests {
    use super::store::{SIGNED_PAGE, parse};
    use super::*;

    fn listen(s: &str) -> SocketAddr { s.parse().unwrap() }

    /// O app de outra máquina só chega aqui pelo loopback, menos a porta do servidor; o resto volta com o motivo.
    #[tokio::test]
    async fn elsewhere_refuses_what_the_tunnel_cannot_reach() {
        let reserved = |port: u16| port == 8765;
        for open in ["/api/sessions/s/pages/abc", "http://127.0.0.1:8799/index.html", "localhost:5173", "http://[::1]:3000"] {
            assert_eq!(unreachable_elsewhere(open, reserved).await, None, "{open}");
        }
        for (closed, says) in [("http://127.0.0.1:8765/api/sessions/s/pages/abc", "porta 8765"), ("http://100.64.0.2:8800/", "100.64.0.2"),
            ("192.168.0.5:3000", "192.168.0.5"), ("http://pc.local/", "pc.local"), ("/api/sessions/s/visual/1-2/compare", "caminho relativo"),
            ("http://[::ffff:127.0.0.1]:8765/", "porta 8765")] {
            let why = unreachable_elsewhere(closed, reserved).await.unwrap_or_default();
            assert!(why.contains(says) && why.contains("127.0.0.1"), "{closed}: {why}");
        }
        assert_eq!(without_ticket(&format!("ok: aba 2 http://127.0.0.1:4/api/sessions/s/pages/a?{TICKET_PARAM}=x.y#top")), "ok: aba 2 http://127.0.0.1:4/api/sessions/s/pages/a#top");
        assert_eq!(without_ticket(&format!("http://h/c?{TICKET_PARAM}=x&lang=en")), "http://h/c?lang=en");
    }

    /// B10: a transferência gravada em curso (a que a lista lê do disco) recusa como a `main`.
    #[test]
    fn recorded_transfer_in_progress_refuses() {
        let facts = crate::list::facts::ListFacts { frozen: ["s".to_owned()].into(), unknown: false, ..Default::default() };
        assert!(crate::plans::routes::transfer_busy(&facts, "s"));
        assert!(!crate::plans::routes::transfer_busy(&facts, "outra"));
    }

    /// Cada url em cada endereço de escuta; `{host}` é o host que a página da sessão usa nele.
    #[test]
    fn urls_resolve_for_every_listen_address() {
        const BINDS: [(&str, &str); 5] = [("0.0.0.0", "127.0.0.1"), ("::", "127.0.0.1"), ("192.168.1.5", "192.168.1.5"),
            ("127.0.0.1", "127.0.0.1"), ("fe80::1", "[fe80::1]")];
        const AT: u64 = 1_000;
        let tickets = PageTickets::random();
        let query = |name: &str, id: &str| format!("?{TICKET_PARAM}={}", tickets.issue(name, id, AT));
        const RELATIVE: Result<&str, (StatusCode, &str)> =
            Err((StatusCode::BAD_REQUEST, "caminho relativo só vale para página desta sessão"));
        let long_page = format!("/api/sessions/s/pages/{}", "a".repeat(129));
        let cases: [(&str, &str, Result<String, (StatusCode, &str)>); 19] = [
            ("s", "http://x", Ok("http://x".into())),
            ("s", "https://x/a?b=1", Ok("https://x/a?b=1".into())),
            ("s", "HTTP://X", Ok("HTTP://X".into())),
            ("s", "HtTpS://x", Ok("HtTpS://x".into())),
            ("s", "x.com", Ok("http://x.com".into())),
            ("s", "localhost:5173/#/a", Ok("http://localhost:5173/#/a".into())),
            ("s", "  http://x  ", Ok("http://x".into())),
            ("s", "\u{1c}http://x\u{1f}", Ok("http://x".into())),
            ("s", "ftp://x", Ok("http://ftp://x".into())),
            ("s", "//x", RELATIVE.map(str::to_owned)),
            ("s", "   ", Err((StatusCode::BAD_REQUEST, "url vazia"))),
            ("s", "/api/sessions/s/pages/abc_DEF-1", Ok(format!("http://{{host}}:8765/api/sessions/s/pages/abc_DEF-1{}", query("s", "abc_DEF-1")))),
            ("s t", "/api/sessions/s%20t/pages/a", Ok(format!("http://{{host}}:8765/api/sessions/s%20t/pages/a{}", query("s t", "a")))),
            ("s", "/api/sessions/s/pages/a", Ok(format!("http://{{host}}:8765/api/sessions/s/pages/a{}", query("s", "a")))),
            ("s", "/api/sessions/outra/pages/a", RELATIVE.map(str::to_owned)),
            ("s", &long_page, RELATIVE.map(str::to_owned)),
            ("s", "/api/sessions/s/pages/a b", RELATIVE.map(str::to_owned)),
            ("s", "/x", RELATIVE.map(str::to_owned)),
            ("s", "/api/sessions/s/pages/a?x=1", RELATIVE.map(str::to_owned)),
        ];
        for (name, input, expected) in &cases {
            for (bind, host) in BINDS {
                let ip: std::net::IpAddr = bind.parse().unwrap();
                let got = resolve_url(name, input, SocketAddr::new(ip, 8765), &tickets, AT);
                let expected = expected.clone().map(|out| out.replace("{host}", host));
                assert_eq!(got, expected, "{name} {input:?} em {bind}");
            }
        }
    }

    #[test]
    fn the_visual_comparison_of_this_session_opens_with_its_own_ticket() {
        let tickets = PageTickets::random();
        let url = resolve_url("s", "/api/sessions/s/visual/17-2/compare?lang=en", listen("0.0.0.0:8765"), &tickets, 5).unwrap();
        let (path, query) = url.split_once('?').unwrap();
        assert_eq!(path, "http://127.0.0.1:8765/api/sessions/s/visual/17-2/compare");
        let ticket = query.split('&').find_map(|kv| kv.strip_prefix(&format!("{TICKET_PARAM}="))).unwrap();
        assert!(tickets.opens(ticket, "s", "visual:17-2", 5));
        assert!(!tickets.opens(ticket, "s", "visual:18-2", 5), "só este par");
        assert!(query.contains("lang=en"));
        assert!(SIGNED_PAGE.is_match(&url), "não volta ao arquivo depois de reiniciar");
        assert!(resolve_url("s", "/api/sessions/outra/visual/17-2/compare", listen("0.0.0.0:8765"), &tickets, 5).is_err());
    }

    #[test]
    fn blank_url_is_refused_instead_of_becoming_http() {
        assert_eq!(resolve_url("s", "   ", listen("0.0.0.0:8765"), &PageTickets::random(), 0), Err((StatusCode::BAD_REQUEST, "url vazia")));
    }

    proptest::proptest! {
        #[test]
        fn parse_and_resolve_never_panic(raw in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..256), url in ".{0,64}") {
            let _ = parse(&raw);
            let _ = resolve_url("s", &url, listen("[::1]:8765"), &PageTickets::random(), 0);
        }
    }
}
