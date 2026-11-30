//! Política do login próprio: o dono da sessão e a permissão vêm do cadastro local.
const GLOBAL: &[(&str, &str)] = &[
    ("GET", "/api/sessions"),
    ("GET", "/api/sessions/events"),
    ("GET", "/api/model-options"),
    ("GET", "/api/engines"),
    ("GET", "/api/harness/codex/opcoes"),
    ("POST", "/api/dictation/transcribe"),
    ("POST", "/api/ditado/relimpar"),
    ("POST", "/api/pensamento/pt"),
    ("POST", "/api/tts"),
    ("POST", "/api/tts/narrar"),
    ("POST", "/api/sessions"),
    ("GET", "/api/sessions/creation-progress"),
    ("GET", "/api/fs/roots"),
    ("GET", "/api/fs/scan"),
    ("GET", "/api/fs/branches"),
    ("GET", "/api/providers"),
    ("GET", "/api/claude-configs"),
    ("GET", "/api/codex-contas"),
    ("GET", "/api/cotas"),
    ("GET", "/api/me"),
    ("POST", "/api/diag"),
    // A voz do convidado roda com o token dele, numa pasta própria (`voice::hub::Identity`).
    ("GET", "/api/voice"),
    ("GET", "/api/voice/settings"),
    ("PUT", "/api/voice/settings"),
    ("GET", "/api/voice/memory"),
];
const BLOCKED: &[&str] = &[
    "pair",
    "pair-remote",
    "unpair-remote",
    "group-message",
    "then",
    "orq",
    "bastao",
    "open-terminal",
    "open-editor",
    "nav",
    "share",
    "pair-invite",
    "pair-accept",
    "pair-access",
    "nav-remoto",
    "navegador",
    "browser-cmd",
    "ports",
    "engine",
    "work-review",
];
/// Rotas que o próprio handler prende à pasta do convidado.
fn scoped(method: &str, path: &str) -> bool {
    let Ok(method) = axum::http::Method::from_bytes(method.as_bytes()) else { return false };
    matches!((method.as_str(), path), ("GET", "/api/search" | "/api/search/context" | "/api/worktrees" | "/api/worktrees/detail")
        | ("POST", "/api/ask-history" | "/api/worktrees/create" | "/api/worktrees/delete" | "/api/worktrees/delete-merged" | "/api/worktrees/fetch"))
        || crate::archive_list::matches(&method, path) || crate::archive_history::matches(&method, path)
        || (method == axum::http::Method::POST && path.strip_prefix("/api/archive/")
            .is_some_and(|rest| matches!(rest.split('/').collect::<Vec<_>>().as_slice(), [p, s, "resume"] if !p.is_empty() && !s.is_empty())))
}
pub fn allowed(method: &str, path: &str, visible: impl Fn(&str) -> bool) -> bool {
    if GLOBAL.contains(&(method, path)) || (method == "GET" && path.starts_with("/api/tts/audio/"))
        || scoped(method, path)
        || (method == "DELETE" && path.starts_with("/api/voice/memory/"))
    {
        return true;
    }
    let Some(tail) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    let (name, rest) = tail.split_once('/').unwrap_or((tail, ""));
    if let Some(owner) = name.strip_prefix("term-").filter(|_| rest == "term") {
        return visible(owner);
    }
    if BLOCKED.contains(&rest.split('/').next().unwrap_or("")) {
        return false;
    }
    visible(name)
}

use super::store::Guest;
use crate::{
    routes::AppState,
    share::{
        caller::{Caller, GuestGrant, SessionPath},
        life::Lives,
        store::Kind,
    },
};
use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};

#[derive(Clone)]
pub struct Login {
    pub guest: Guest,
    pub token: String,
}
#[derive(Clone)]
pub struct Watcher {
    st: Arc<AppState>,
    token: String,
    method: String,
    path: String,
}
impl Watcher {
    pub async fn ended(watcher: Option<&Self>) {
        match watcher {
            Some(watcher) => watcher.until_ended().await,
            None => std::future::pending().await,
        }
    }
    /// Confere antes da primeira espera: login revogado entre o porteiro e a abertura fecha na hora.
    pub async fn until_ended(&self) {
        let mut first = true;
        loop {
            if !std::mem::take(&mut first) {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            let service = self.st.login_guests.clone();
            let token = self.token.clone();
            let guest = tokio::task::spawn_blocking(move || service.store.lookup(token.as_bytes()))
                .await
                .ok()
                .flatten();
            let Some(guest) = guest else { return };
            if !check(&self.st, &guest, &self.method, &self.path).await {
                return;
            }
        }
    }
}
pub(crate) async fn session_life(st: &AppState, name: &str) -> Option<String> { session_lives(st).life(name, false).await }

pub(crate) async fn fresh_session_life(st: &AppState, name: &str) -> Option<String> {
    let lives = session_lives(st);
    if lives.facts().changing_mode(name) { return None; }
    let life = lives.life(name, true).await?;
    (!lives.facts().changing_mode(name)).then_some(life)
}

fn session_lives(st: &AppState) -> &Lives {
    if let Some(share) = &st.share { return &share.lives; }
    st.login_guests.lives.get_or_init(|| Arc::new(Lives::new(
        Arc::new(crate::share::life::MuxProbe::new(st.list.env().capture_program.clone(), st.accounts.env.home.clone())),
        Arc::default(),
    )))
}
async fn check(st: &AppState, guest: &Guest, method: &str, path: &str) -> bool {
    if !allowed(method, path, |_| true) {
        return false;
    }
    let session = std::cell::RefCell::new(None);
    let global = allowed(method, path, |name| {
        *session.borrow_mut() = Some(name.to_owned());
        false
    });
    if global {
        return true;
    }
    let Some(name) = session.into_inner() else {
        return false;
    };
    let life = session_life(st, &name).await;
    let service = st.login_guests.clone();
    let guest = guest.clone();
    // Ver a sessão do dono não dá o poder de fechá-la: fechar só a dele.
    let closing = method == "DELETE" && path.strip_prefix("/api/sessions/").is_some_and(|tail| !tail.contains('/'));
    tokio::task::spawn_blocking(move || match closing {
        true => service.store.owner(&name, life.as_deref(), true).is_some_and(|owner| owner.id == guest.id),
        false => service.store.visible(Some(&guest), &name, life.as_deref()),
    })
        .await
        .unwrap_or(false)
}
/// O 403 do convidado com login fora do que ele alcança (sem CORS).
pub(crate) fn refused() -> Response {
    (StatusCode::FORBIDDEN,[(header::CONTENT_TYPE,"application/json")],serde_json::json!({"detail":{"code":"erro_fora_do_convidado","params":{},"msg":"fora do acesso do convidado"}}).to_string()).into_response()
}
fn deny(headers: &axum::http::HeaderMap) -> Response {
    let mut response=refused();
    crate::routes::cors(headers, response.headers_mut());
    response
}
fn login_session_path(path:&str)->Option<SessionPath> {
    let tail=path.strip_prefix("/api/sessions/")?;
    let (name,tail)=tail.split_once('/').unwrap_or((tail,""));
    if name=="events" {return None;}
    let session=name.strip_prefix("term-").filter(|_|tail=="term").unwrap_or(name);
    Some(SessionPath {name:name.into(),session:session.into(),rest:if tail.is_empty(){vec![]}else{tail.split('/').map(str::to_owned).collect()}})
}

pub async fn guard(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let path = percent_encoding::percent_decode_str(request.uri().path())
        .decode_utf8_lossy()
        .into_owned();
    if !path.starts_with("/api/")
        || path.starts_with("/api/sync/")
        || crate::routes::on_guest_port(&request)
    {
        return next.run(request).await;
    }
    if let Some(response) = crate::share::gate::preflight(&request) {
        return response;
    }
    // O navegador já recusa login em seu porteiro nativo; sondar dono aqui alteraria
    // a precedência de credenciais e zeraria o contador próprio do WebSocket.
    let browser_ws = crate::share::gate::is_websocket(&request)
        && path.strip_prefix("/api/sessions/").and_then(|tail| tail.split_once('/'))
            .is_some_and(|(name, rest)| !name.is_empty() && rest == "nav-remoto");
    if crate::remote_browser::url::matches(request.method(), &path) || browser_ws {
        return next.run(request).await;
    }
    let https = if crate::share::gate::is_websocket(&request) {
        // Classificar login não é autenticar o upgrade. O verificador do destino decide
        // bloqueio e contagem; a sondagem HTTP zeraria falhas no acerto do WebSocket.
        let (_, https) = st.cfg.trusted.resolve(peer.ip(), request.headers());
        let token = crate::auth::presented_token(request.headers(), request.uri().query(), request.method(), https);
        if st.auth.token_matches(token.as_deref()) {
            return next.run(request).await;
        }
        https
    } else {
        // Sem a marca de "não é o dono": aqui só se classifica; quem recusa é o handler.
        let (forward, owner) = match hangar_core::edge::gate(&st.cfg.trusted, &st.auth, peer, &request).await {
            Ok(value)=>value, Err(error)=>return crate::auth::unavailable(error)
        };
        if owner { return next.run(request).await; }
        forward.https
    };
    let Some(token) = crate::auth::presented_token(
        request.headers(),
        request.uri().query(),
        request.method(),
        https,
    ) else {
        return next.run(request).await;
    };
    let service = st.login_guests.clone();
    let lookup = token.clone();
    let guest = tokio::task::spawn_blocking(move || service.store.lookup(&lookup))
        .await
        .ok()
        .flatten();
    let Some(guest) = guest else {
        return next.run(request).await;
    };
    let request = match admit(&st, guest, String::from_utf8_lossy(&token).into_owned(), request).await {
        Ok(request) => request,
        Err(response) => return response,
    };
    let watcher = request.extensions().get::<Watcher>().cloned();
    let response = next.run(request).await;
    if path.ends_with("/events") && let Some(watcher) = watcher {
        let (parts, body) = response.into_parts();
        let stream = body
            .into_data_stream()
            .take_until(async move { watcher.until_ended().await });
        Response::from_parts(parts, Body::from_stream(stream))
    } else {
        response
    }
}

/// O pedido de `guest` como o porteiro o deixa seguir: fora do alcance dele é a recusa; dentro, leva as marcas
/// do convidado. `token` vazio é o MCP agindo pela sessão dele, sem o token: não sustenta fluxo ao vivo.
pub(crate) async fn admit(st: &Arc<AppState>, guest: Guest, token: String, mut request: Request) -> Result<Request, Response> {
    let path = percent_encoding::percent_decode_str(request.uri().path()).decode_utf8_lossy().into_owned();
    let method = request.method().to_string();
    if !check(st, &guest, &method, &path).await {
        return Err(deny(request.headers()));
    }
    let headers=request.headers().clone();
    request=match crate::shortcuts::guest::intercept(st,&guest,&path,request).await {
        Ok(request)=>request,
        Err(mut response)=>{crate::routes::cors(&headers,response.headers_mut());return Err(response);}
    };
    let watcher = Watcher {
        st: st.clone(),
        token: token.clone(),
        method,
        path: path.clone(),
    };
    let mut sessions = HashMap::new();
    if let Some(session) = login_session_path(&path) {
        sessions.insert(session.session.clone(), Kind::Share);
        request.extensions_mut().insert(session);
    }
    request
        .extensions_mut()
        .insert(Caller::Guest(Arc::new(GuestGrant {
            token: token.clone(),
            token_hash: super::store::hash(token.as_bytes()),
            sessions,
            pair_roots: vec![],
            invite: true,
        })));
    request.extensions_mut().insert(Login { guest, token });
    request.extensions_mut().insert(watcher);
    Ok(request)
}

/// Só o login próprio usa credencial ambiente; convites e token explícito do dono têm outro porteiro.
pub(crate) async fn terminal_origin_allowed(st: &Arc<AppState>, headers: &axum::http::HeaderMap) -> bool {
    let Some(origin) = headers.get("origin") else { return true };
    let Ok(origin) = origin.to_str() else { return false };
    let origin = origin.to_owned();
    let host = headers.get("host").and_then(|v|v.to_str().ok()).map(str::to_owned);
    let home = st.accounts.env.home.clone();
    let Ok(snapshot) = st.settings_snapshot() else { return false };
    let Ok(runtime) = crate::config_sync::runtime::RuntimeConfig::from_state(st) else { return false };
    tokio::task::spawn_blocking(move || {
        let backend = crate::session_open::cli::backend_dir_for_home(&home);
        let Ok(public) = snapshot.value("CP_PUBLIC_URL") else { return false };
        let Ok(configured) = snapshot.value("CP_TERM_ORIGINS") else { return false };
        let public = public.unwrap_or_default();
        let configured = configured.unwrap_or_default();
        let value = runtime.get("term_origins");
        let saved = if crate::orchestration::truthy(&value) {
            crate::orchestration::codec::python_string(&value)
        } else { String::new() };
        crate::orchestration::codec::discard(value);
        let extras:Vec<String> = configured.split(',').chain(saved.split(',')).map(str::trim).filter(|v|!v.is_empty()).map(str::to_owned).collect();
        crate::machine_peers::origin_allowed(&home, backend.as_deref(), &origin, host.as_deref(), &public, &extras)
    }).await.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Login que já não existe quando o vigia nasce fecha na hora, sem esperar os 5 s.
    #[tokio::test]
    async fn a_watcher_born_after_the_revocation_ends_at_once() {
        let home = tempfile::tempdir().unwrap();
        let cfg = crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(), auth_token: "dono".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") };
        let mut state = AppState::new(cfg);
        state.login_guests = Arc::new(crate::login_guests::Service::new(crate::login_guests::Settings {
            guests: home.path().join("guests.json"), vault: home.path().join("vault.json"),
            runtime_config: home.path().join("config.json"), sync_enabled: false, bootstrap: String::new(),
            secret: b"fixture".to_vec(), secure: false, rate_max: 10.into(), rate_window: 300.into() }));
        let watcher = Watcher { st: Arc::new(state), token: "login-revogado".into(), method: "GET".into(),
            path: "/api/sessions/s0/term".into() };
        tokio::time::timeout(Duration::from_secs(1), watcher.until_ended()).await
            .expect("o vigia confere antes da primeira espera");
    }
}
