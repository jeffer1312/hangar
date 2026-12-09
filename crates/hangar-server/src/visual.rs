//! Prints de antes e depois da página local aberta no navegador da sessão: o servidor liga o fluxo do crate
//! `hangar-visual` ao navegador da sessão (app desta máquina ou de outra pelo `browser-host`), às rotas e ao evento.
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, PoisonError};
use std::time::Duration;

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hangar_browser_host::Reply;
use hangar_nav_client as nav;
use hangar_visual::capture::Fut;
use hangar_visual::{Rect, Store};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::routes::{AppState, cors};

pub use hangar_visual::{Origin, Visual};

const VERB_TIMEOUT: Duration = Duration::from_secs(20);
const EVENT: &str = "visual";
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

pub(crate) fn home(st: &AppState) -> PathBuf {
    st.list.env().dirs.as_ref().map(|d| d.home.clone()).or_else(std::env::home_dir).unwrap_or_default()
}

/// O navegador da sessão como o fluxo dos prints o vê: o app desta máquina ou o de outra que mostrou a sessão por último.
pub struct ServerBrowser<'a>(pub &'a AppState);

impl ServerBrowser<'_> {
    async fn run(&self, name: &str, verb: &str, args: &[String]) -> Result<String, String> {
        let st = self.0;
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
            nav::verb(&HTTP, &home, name, verb, args, None, VERB_TIMEOUT).await.map_err(|e| e.0)?.text
        };
        if text.starts_with("erro:") { Err(text) } else { Ok(text) }
    }
}

impl hangar_visual::Browser for ServerBrowser<'_> {
    fn verb<'a>(&'a self, name: &'a str, verb: &'a str, args: &'a [String]) -> Fut<'a, Result<String, String>> {
        Box::pin(self.run(name, verb, args))
    }

    fn session_ports<'a>(&'a self, name: &'a str) -> Fut<'a, Vec<u16>> {
        Box::pin(async move {
            self.0.list.snapshot().await.ok()
                .and_then(|s| s.rows.iter().find(|r| r.name == name).map(|r| r.ports.iter().map(|p| p.port).collect()))
                .unwrap_or_default()
        })
    }

    fn announce(&self, name: &str) { announce(self.0, name); }
}

/// Avisa os aparelhos com a conversa aberta; eles releem a lista.
fn announce(st: &AppState, name: &str) {
    st.side.hubs.deliver(name, EVENT, &json!({"at": now_ms()}).to_string());
}

/// A sessão fechou ou o nome foi reaproveitado: os prints dela saem.
pub fn forget(st: &AppState, name: &str) {
    if let Err(error) = st.visual.forget(name) { tracing::warn!(session = %name, %error, "prints da sessão fechada ficaram no disco"); }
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
                Ok(()) => { announce(&st, &name); json_ok(&listing(&store, &name)) }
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
                Ok(Ok(pair)) => { announce(&st, &name); json_ok(&pair) }
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND.into_response(),
                Ok(Err(e)) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_diff_failed", &e.to_string()),
                Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_diff_failed", &e.to_string()),
            }
        }
    };
    finish(&headers, response)
}
