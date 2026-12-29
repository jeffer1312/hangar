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

/// O navegador da sessão está no app de outra máquina: endereço do loopback deste servidor não abre lá.
pub fn browser_elsewhere(st: &AppState, name: &str) -> Result<bool, String> {
    let (home, host) = (home(st), &st.browser_host);
    nav::browser_is_remote(host.last_seen(name), host.has_host(name), || nav::local_focus(&home, name),
        || nav::local_app(&home), || nav::local_app_dead(&home)).map_err(|e| e.0)
}

impl ServerBrowser<'_> {
    async fn run(&self, name: &str, verb: &str, args: &[String]) -> Result<String, String> {
        let st = self.0;
        let home = home(st);
        let host = &st.browser_host;
        let remote = browser_elsewhere(st, name)?;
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

/// O bilhete do `nav` que abre a comparação deste par no navegador da sessão.
pub fn ticket_id(id: &str) -> String { format!("visual:{id}") }

/// GET a página de comparação em HTML: o dono, ou o navegador da sessão com o bilhete do `nav` (10 min, só este par).
async fn compare_route(st: Arc<AppState>, peer: SocketAddr, name: String, id: String, req: Request) -> Response {
    let headers = req.headers().clone();
    if !crate::pages::routes::ticket_opens(&st, &req, &name, &ticket_id(&id))
        && let Err(r) = owner(&st, peer, &req).await { return finish(&headers, r) }
    let lang = crate::auth::query_param(req.uri().query(), "lang").unwrap_or_default();
    let nonce = hangar_core::ids::random_hex(16);
    let store = st.visual.store.clone();
    let built = tokio::task::spawn_blocking({ let nonce = nonce.clone(); move || hangar_visual::page::compare_page(&store, &name, &id, &lang, &nonce) }).await;
    let response = match built {
        Ok(Ok(Some(page))) => {
            let mut r = page.into_response();
            let h = r.headers_mut();
            h.insert(header::CONTENT_TYPE, "text/html; charset=utf-8".parse().unwrap());
            // O documento copiado não roda script (iframe sem `allow-scripts`); o único script é o da casca.
            if let Ok(csp) = hangar_visual::page::csp(&nonce).parse() { h.insert("content-security-policy", csp); }
            h.insert("referrer-policy", "no-referrer".parse().unwrap());
            h.insert("x-content-type-options", "nosniff".parse().unwrap());
            h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            r
        }
        Ok(Ok(None)) => refuse(StatusCode::NOT_FOUND, "visual_no_html", "este par não tem a cópia em HTML"),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => refuse(StatusCode::NOT_FOUND, "visual_no_html", "este par não tem a cópia em HTML"),
        Ok(Err(e)) => { tracing::warn!(%e, "comparação em HTML não montou"); refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_compare_failed", "não deu para montar a comparação") }
        Err(e) => { tracing::warn!(%e, "comparação em HTML não montou"); refuse(StatusCode::INTERNAL_SERVER_ERROR, "visual_compare_failed", "não deu para montar a comparação") }
    };
    finish(&headers, response)
}

/// GET before.png, after.png ou diff.png de um par, com `?w=` para a miniatura de antes e depois; `compare` é a página
/// de comparação em HTML.
pub async fn image_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((name, id, file)): Path<(String, String, String)>, req: Request) -> Response {
    if file == "compare" { return compare_route(st, peer, name, id, req).await }
    let headers = req.headers().clone();
    if let Err(r) = owner(&st, peer, &req).await { return finish(&headers, r) }
    let side = file.strip_suffix(".png").unwrap_or_default().to_owned();
    // A diferença sai sempre inteira: reduzida, a mudança pequena sumiria.
    let asked = if side == "diff" { None } else { crate::auth::query_param(req.uri().query(), "w") };
    let width = match crate::thumbnail::parse_width(asked.as_ref()) { Ok(w) => w, Err(r) => return finish(&headers, r) };
    let path = st.visual.store.file(&name, &id, &side).ok();
    let png = match path { Some(path) => tokio::fs::read(path).await.ok(), None => None };
    let response = match png {
        // Antes e depois nunca mudam no mesmo id; a diferença muda com as máscaras.
        Some(png) => crate::thumbnail::serve_bytes(png, "image/png", width,
            if side == "diff" { "private, no-cache" } else { "private, max-age=31536000, immutable" }).await,
        None => StatusCode::NOT_FOUND.into_response(),
    };
    finish(&headers, response)
}

#[derive(Deserialize)]
struct Mark {
    moment: String,
}

/// POST {moment: "before"|"after"}: os botões do dono no navegador da sessão tiram o par sem passar pelo agente.
pub async fn mark_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(r) = owner(&st, peer, &req).await { return finish(&headers, r) }
    let response = match body::<Mark>(req).await {
        Err(r) => r,
        Ok(Mark { moment }) => {
            let lock = nav_lock(&st, &name);
            let _held = lock.lock().await;
            let browser = ServerBrowser(&st);
            match moment.as_str() {
                "before" => match st.visual.before(&browser, &name, Origin::Owner, None, None).await {
                    Ok(Some(page)) => json_ok(&json!({"page": page})),
                    Ok(None) => refuse(StatusCode::CONFLICT, "visual_no_page", "nenhuma página aberta no navegador da sessão"),
                    Err(e) => refuse(StatusCode::CONFLICT, "visual_before_failed", &e),
                },
                "after" => {
                    // Só o antes da página aberta: comparar noutra página não leva o navegador de volta à marcada.
                    let current = hangar_visual::Browser::verb(&browser, &name, "url", &[]).await.ok()
                        .and_then(|a| a.strip_prefix("ok:").map(|v| v.trim().to_owned()))
                        .map(|v| serde_json::from_str::<String>(&v).unwrap_or(v));
                    let Some(current) = current else {
                        return finish(&headers, refuse(StatusCode::CONFLICT, "visual_no_page", "não deu para ler a página aberta no navegador da sessão"));
                    };
                    let pairs = st.visual.after(&browser, &name, Origin::Owner, Some(&current)).await;
                    let errors: Vec<&str> = pairs.iter().filter_map(|r| r.as_ref().err().map(String::as_str)).collect();
                    let done: Vec<&hangar_visual::Pair> = pairs.iter().filter_map(|r| r.as_ref().ok()).collect();
                    if pairs.is_empty() {
                        refuse(StatusCode::CONFLICT, "visual_no_before", "marque o antes primeiro")
                    } else if done.is_empty() {
                        refuse(StatusCode::CONFLICT, "visual_after_failed", &errors.join("; "))
                    } else {
                        json_ok(&json!({"pairs": done, "errors": errors}))
                    }
                }
                _ => refuse(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "moment precisa ser before ou after"),
            }
        }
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
