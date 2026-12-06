//! Prints de antes e depois da página local aberta no navegador da sessão. O antes sai na primeira edição do
//! turno (hook do plugin do Claude) ou pela tool `visual_check`; o depois, no fim do turno ou pela mesma tool.
//! A diferença e o registro dos pares são do crate `hangar-visual`; aqui ficam o navegador, as rotas e o evento.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hangar_browser_host::Reply;
use hangar_nav_client as nav;
use hangar_visual::{Pair, Rect, Store};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::routes::{AppState, cors};

/// Para animações, transições e o cursor piscando, e devolve a rolagem.
const FREEZE: &str = "(()=>{const id='hangar-visual-freeze';if(!document.getElementById(id)){const s=document.createElement('style');s.id=id;\
s.textContent='*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important;scroll-behavior:auto!important}';\
document.documentElement.appendChild(s)}return JSON.stringify({x:scrollX,y:scrollY})})()";
/// Devolve à página as animações e o cursor depois do print: ela continua sendo a da pessoa.
const UNFREEZE: &str = "document.getElementById('hangar-visual-freeze')?.remove()";
/// Fontes carregadas, dois quadros e um respiro: a página que recarregou assenta antes do print.
const SETTLE: &str = "new Promise(r=>document.fonts.ready.then(()=>requestAnimationFrame(()=>requestAnimationFrame(()=>setTimeout(r,400))))).then(()=>true)";
const VERB_TIMEOUT: Duration = Duration::from_secs(20);
const EVENT: &str = "visual";

#[derive(Clone, Debug)]
struct Pending {
    id: String,
    url: String,
    x: f64,
    y: f64,
    source: &'static str,
    created_at: u64,
}

/// De onde veio o pedido de antes: o automático só vale com o interruptor ligado e página local.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Auto,
    Tool,
}

pub struct Visual {
    pub store: Arc<Store>,
    pending: Mutex<HashMap<String, Vec<Pending>>>,
    seq: AtomicU64,
    http: reqwest::Client,
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

fn home(st: &AppState) -> PathBuf {
    st.list.env().dirs.as_ref().map(|d| d.home.clone()).or_else(std::env::home_dir).unwrap_or_default()
}

/// A fração mudada como o resumo a escreve: "14%", "0,4%", "0%".
pub fn percent(changed: f64) -> String {
    let p = changed.clamp(0.0, 1.0) * 100.0;
    let tenth = (p * 10.0).round() / 10.0;
    if p == 0.0 { "0%".into() } else if tenth < 1.0 { format!("{:.1}%", tenth.max(0.1)).replace('.', ",") } else { format!("{}%", p.round() as u64) }
}

/// A mesma página escrita de outro jeito (barra final, porta padrão) compara igual.
fn normal(url: &str) -> String { reqwest::Url::parse(url).map_or_else(|_| url.to_owned(), |u| u.to_string()) }

/// A porta de uma página http(s) e se o host dela é a própria máquina (loopback, `localhost`, `0.0.0.0`).
fn page_host(url: &str) -> Option<(bool, Option<u16>)> {
    let parsed = reqwest::Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let host = parsed.host_str()?.trim_start_matches('[').trim_end_matches(']');
    let loopback = host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| {
        let ip = match ip { std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, std::net::IpAddr::V4), v4 => v4 };
        ip.is_loopback() || ip.is_unspecified()
    });
    Some((loopback, parsed.port_or_known_default()))
}

/// Endereço de página local: loopback, ou porta em que um processo da sessão escuta.
pub fn local_page(url: &str, session_ports: &[u16]) -> bool {
    page_host(url).is_some_and(|(loopback, port)| loopback || port.is_some_and(|p| session_ports.contains(&p)))
}

impl Visual {
    pub fn new(root: PathBuf) -> Self {
        Self { store: Arc::new(Store::new(root)), pending: Mutex::default(), seq: AtomicU64::new(0), http: reqwest::Client::new() }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<Pending>>> { self.pending.lock().unwrap_or_else(PoisonError::into_inner) }

    pub fn has_pending(&self, name: &str) -> bool { self.pending().get(name).is_some_and(|p| !p.is_empty()) }

    /// A sessão fechou: o antes pendente e os pares dela saem.
    pub fn forget(&self, name: &str) {
        self.reset(name);
        if let Err(error) = self.store.forget(name) { tracing::warn!(session = %name, %error, "prints da sessão fechada ficaram no disco"); }
    }

    /// A sessão trocou de nome: o antes pendente e os pares vão junto.
    pub fn rename(&self, old: &str, new: &str) -> std::io::Result<bool> {
        let moved = self.store.rename(old, new)?;
        let mut pending = self.pending();
        if let Some(left) = pending.remove(old) { pending.insert(new.to_owned(), left); }
        Ok(moved)
    }

    /// Turno novo: o antes que sobrou de um turno interrompido sai.
    pub fn reset(&self, name: &str) {
        let left = self.pending().remove(name).unwrap_or_default();
        for p in left { let _ = self.store.discard(name, &p.id); }
    }

    async fn verb(&self, st: &AppState, name: &str, verb: &str, args: &[String]) -> Result<String, String> {
        let home = home(st);
        let host = &st.browser_host;
        let remote = nav::browser_is_remote(host.last_seen(name), host.has_host(name), || nav::local_focus(&home, name),
            || nav::local_app(&home), || nav::local_app_dead(&home)).map_err(|e| e.0)?;
        let text = if remote {
            let Value::Object(body) = nav::host_body(verb, args, None, VERB_TIMEOUT) else { return Err("corpo do verbo".into()) };
            match host.command(name, body).await {
                Ok(Reply::Text(text)) => text,
                Ok(Reply::Error(_, text)) => return Err(text),
                Ok(Reply::Png(png)) => {
                    let path = args.first().ok_or("shot sem caminho")?;
                    tokio::fs::write(path, png).await.map_err(|e| format!("erro: shot {path}: {e}"))?;
                    format!("ok: shot {path}")
                }
                Err(refusal) => return Err(refusal.message(verb)),
            }
        } else {
            nav::verb(&self.http, &home, name, verb, args, None, VERB_TIMEOUT).await.map_err(|e| e.0)?.text
        };
        if text.starts_with("erro:") { Err(text) } else { Ok(text) }
    }

    async fn frozen(&self, st: &AppState, name: &str) -> Result<(f64, f64), String> {
        let answer = self.verb(st, name, "eval", &[FREEZE.into()]).await?;
        let raw = nav::ok_value(&answer).unwrap_or_default();
        let v: Value = serde_json::from_str(&raw).unwrap_or_default();
        Ok((v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0)))
    }

    async fn shot(&self, st: &AppState, name: &str, path: &std::path::Path) -> Result<(), String> {
        if let Some(dir) = path.parent() { tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?; }
        self.verb(st, name, "shot", &[path.display().to_string()]).await.map(|_| ())
    }

    async fn session_ports(st: &AppState, name: &str) -> Vec<u16> {
        st.list.snapshot().await.ok()
            .and_then(|s| s.rows.iter().find(|r| r.name == name).map(|r| r.ports.iter().map(|p| p.port).collect()))
            .unwrap_or_default()
    }

    /// Print de antes da página aberta (ou de `url`, que a tool abre antes). `Ok(None)`: nada a capturar agora.
    /// `abandon`: quem pediu já desistiu (prazo do hook); o print sai, a página descongela, mas o par não fica pendente.
    pub async fn before(&self, st: &AppState, name: &str, origin: Origin, url: Option<&str>, abandon: Option<Arc<AtomicBool>>)
        -> Result<Option<String>, String> {
        if origin == Origin::Auto && (!self.store.enabled(name) || self.has_pending(name)) { return Ok(None) }
        if let Some(url) = url { self.verb(st, name, "goto", &[url.to_owned()]).await?; }
        let current = match self.verb(st, name, "url", &[]).await {
            Ok(answer) => normal(&nav::ok_value(&answer).unwrap_or_default()),
            Err(_) if origin == Origin::Auto => return Ok(None),
            Err(e) => return Err(e),
        };
        if origin == Origin::Auto {
            // A lista das portas só é lida quando o host não é a própria máquina.
            let local = match page_host(&current) {
                Some((true, _)) => true,
                Some((false, Some(_))) => local_page(&current, &Self::session_ports(st, name).await),
                _ => false,
            };
            if !local { return Ok(None) }
        }
        if self.pending().get(name).is_some_and(|p| p.iter().any(|p| p.url == current)) { return Ok(Some(current)) }
        let (x, y) = self.frozen(st, name).await?;
        let id = format!("{}-{}", now_ms(), self.seq.fetch_add(1, Ordering::Relaxed));
        let path = self.store.file(name, &id, "before").map_err(|e| e.to_string())?;
        let shot = self.shot(st, name, &path).await;
        let _ = self.verb(st, name, "eval", &[UNFREEZE.into()]).await;
        if let Err(e) = shot { let _ = self.store.discard(name, &id); return Err(e) }
        let source = if origin == Origin::Auto { "auto" } else { "tool" };
        // Desistência e registro sob a mesma trava: quem desistiu depois daqui já tinha o print de antes da edição.
        let mut pending = self.pending();
        if abandon.is_some_and(|a| a.load(Ordering::Acquire)) {
            drop(pending);
            if let Err(error) = self.store.discard(name, &id) { tracing::warn!(session = %name, %error, "print de antes abandonado ficou no disco"); }
            return Ok(None)
        }
        pending.entry(name.to_owned()).or_default().push(Pending { id, url: current.clone(), x, y, source, created_at: now_ms() });
        Ok(Some(current))
    }

    /// Print de depois de cada antes da sessão (só o de `url`, quando dado): mesma página, mesma rolagem.
    pub async fn after(&self, st: &AppState, name: &str, url: Option<&str>) -> Vec<Result<Pair, String>> {
        let taken: Vec<Pending> = {
            let mut all = self.pending();
            let list = all.entry(name.to_owned()).or_default();
            let (now, keep): (Vec<_>, Vec<_>) = list.drain(..).partition(|p| url.is_none_or(|u| p.url == normal(u)));
            *list = keep;
            now
        };
        let mut out = Vec::new();
        for p in taken {
            let done = self.finish(st, name, &p).await;
            if done.is_err() { let _ = self.store.discard(name, &p.id); }
            out.push(done);
        }
        if out.iter().any(Result::is_ok) { self.announce(st, name); }
        out
    }

    async fn finish(&self, st: &AppState, name: &str, p: &Pending) -> Result<Pair, String> {
        let current = self.verb(st, name, "url", &[]).await.ok().and_then(|a| nav::ok_value(&a)).map(|u| normal(&u)).unwrap_or_default();
        if current == p.url { self.verb(st, name, "reload", &[]).await?; } else { self.verb(st, name, "goto", &[p.url.clone()]).await?; }
        self.verb(st, name, "eval", &[SETTLE.into()]).await?;
        self.verb(st, name, "eval", &[format!("scrollTo({},{})", p.x, p.y)]).await?;
        self.frozen(st, name).await?;
        let shot = self.shot(st, name, &self.store.file(name, &p.id, "after").map_err(|e| e.to_string())?).await;
        let _ = self.verb(st, name, "eval", &[UNFREEZE.into()]).await;
        shot?;
        let (store, name, p) = (self.store.clone(), name.to_owned(), p.clone());
        tokio::task::spawn_blocking(move || store.complete(&name, &p.id, &p.url, p.source, p.created_at))
            .await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
    }

    /// Avisa os aparelhos com a conversa aberta; eles releem a lista.
    fn announce(&self, st: &AppState, name: &str) {
        st.side.hubs.deliver(name, EVENT, &json!({"at": now_ms()}).to_string());
    }

    /// O texto que volta ao agente: quanto mudou e onde está a imagem da diferença.
    pub fn report(&self, name: &str, pairs: &[Result<Pair, String>]) -> Option<String> {
        let mut lines = Vec::new();
        for pair in pairs {
            match pair {
                Ok(pair) => {
                    let diff = self.store.file(name, &pair.id, "diff").map(|p| p.display().to_string()).unwrap_or_default();
                    lines.push(format!("- {}: {} da tela mudou em {} região(ões). Diferença: {diff}", pair.url, percent(pair.changed), pair.regions.len()));
                }
                Err(e) => lines.push(format!("- o print de depois falhou: {e}")),
            }
        }
        if lines.is_empty() { return None }
        Some(format!("[hangar] Prints de antes e depois da página aberta no navegador desta sessão:\n{}\nNa imagem da diferença, rosa são os pixels \
que mudaram e as caixas vermelhas, as regiões. Confira com Read se a tela mudou só onde devia; se sim, encerre sem repetir este aviso.",
            lines.join("\n")))
    }
}

/// A trava dos verbos do navegador da sessão, a mesma do MCP.
pub fn nav_lock(st: &AppState, name: &str) -> Arc<tokio::sync::Mutex<()>> {
    st.nav_locks.lock().unwrap_or_else(PoisonError::into_inner).entry(name.to_owned()).or_default().clone()
}

fn refuse(status: StatusCode, code: &str, msg: &str) -> Response { hangar_core::http::detail(status, code, msg, json!({})) }

fn json_ok<T: serde::Serialize>(value: &T) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], serde_json::to_string(value).unwrap_or_default()).into_response()
}

fn listing(store: &Store, name: &str) -> Value {
    let session = store.session_choice(name);
    json!({"enabled": session.unwrap_or(true), "session": session, "pairs": store.list(name)})
}

#[derive(Deserialize)]
struct Choice {
    enabled: Option<bool>,
}

#[derive(Deserialize)]
struct Masks {
    masks: Vec<Rect>,
}

fn owner(st: &AppState, peer: SocketAddr, req: &Request) -> impl std::future::Future<Output = Result<(), Response>> + Send + use<> {
    st.edge().owner_only(peer, req, ("visual_owner_only", "só o dono vê os prints de antes e depois"))
}

async fn body<T: for<'de> Deserialize<'de>>(req: Request) -> Result<T, Response> {
    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024).await
        .map_err(|_| refuse(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo invalido"))?;
    serde_json::from_slice(&bytes).map_err(|_| refuse(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo invalido"))
}

fn finish(headers: &header::HeaderMap, mut response: Response) -> Response { cors(headers, response.headers_mut()); response }

/// GET a lista e o interruptor da conversa; PUT {enabled: true|false|null} (null volta ao padrão, ligado).
pub async fn session_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(r) = owner(&st, peer, &req).await { return finish(&headers, r) }
    let store = st.visual.store.clone();
    let response = if req.method() == Method::PUT {
        match body::<Choice>(req).await {
            Err(r) => r,
            Ok(choice) => match store.set_session_enabled(&name, choice.enabled) {
                Ok(()) => { st.visual.announce(&st, &name); json_ok(&listing(&store, &name)) }
                Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_write_failed", &e.to_string()),
            },
        }
    } else {
        json_ok(&listing(&store, &name))
    };
    finish(&headers, response)
}

/// GET before.png, after.png ou diff.png de um par.
pub async fn image_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((name, id, file)): Path<(String, String, String)>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(r) = owner(&st, peer, &req).await { return finish(&headers, r) }
    let side = file.strip_suffix(".png").unwrap_or_default().to_owned();
    let path = st.visual.store.file(&name, &id, &side).ok();
    let png = match path { Some(path) => tokio::fs::read(path).await.ok(), None => None };
    let response = match png {
        // Antes e depois nunca mudam no mesmo id; a diferença muda com as máscaras.
        Some(png) => ([(header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, if side == "diff" { "private, no-cache" } else { "private, max-age=31536000, immutable" })], png).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    };
    finish(&headers, response)
}

/// PUT {masks: [{x,y,w,h}]}: refaz a diferença ignorando essas áreas.
pub async fn masks_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path((name, id)): Path<(String, String)>,
    req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(r) = owner(&st, peer, &req).await { return finish(&headers, r) }
    let response = match body::<Masks>(req).await {
        Err(r) => r,
        Ok(Masks { masks }) if masks.len() > 32 => refuse(StatusCode::UNPROCESSABLE_ENTITY, "visual_too_many_masks", "no máximo 32 máscaras"),
        Ok(Masks { masks }) => {
            let (store, at, pair) = (st.visual.store.clone(), name.clone(), id.clone());
            match tokio::task::spawn_blocking(move || store.set_masks(&at, &pair, masks)).await {
                Ok(Ok(pair)) => { st.visual.announce(&st, &name); json_ok(&pair) }
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND.into_response(),
                Ok(Err(e)) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_diff_failed", &e.to_string()),
                Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_diff_failed", &e.to_string()),
            }
        }
    };
    finish(&headers, response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_pages_are_captured_automatically() {
        assert!(local_page("http://localhost:5173/pedidos", &[]));
        assert!(local_page("http://127.0.0.1:3000/", &[]));
        assert!(local_page("http://app.localhost/", &[]));
        assert!(local_page("http://[::1]:8080/", &[]));
        assert!(local_page("http://192.168.0.10:5173/", &[5173]));
        assert!(!local_page("http://192.168.0.10:5173/", &[3000]));
        assert!(!local_page("https://github.com/", &[]));
        assert!(!local_page("file:///tmp/x.html", &[]));
        assert!(!local_page("about:blank", &[]));
        assert!(local_page("http://[::ffff:127.0.0.1]:3000/", &[]));
    }

    #[test]
    fn the_same_page_written_differently_matches() {
        assert_eq!(normal("http://localhost:5173"), normal("http://localhost:5173/"));
        assert_eq!(normal("http://localhost:80/a"), normal("http://localhost/a"));
    }

    #[test]
    fn the_share_reads_like_the_mock() {
        assert_eq!(percent(0.142), "14%");
        assert_eq!(percent(0.004), "0,4%");
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.0099), "1%");
        assert_eq!(percent(0.000_1), "0,1%");
    }
}
