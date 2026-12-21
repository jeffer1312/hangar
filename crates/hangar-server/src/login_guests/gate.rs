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
    ("POST", "/api/fs/mkdir"),
    ("GET", "/api/fs/git"),
    ("POST", "/api/fs/git/fetch"),
    ("POST", "/api/fs/git/pull"),
    ("POST", "/api/fs/git/switch"),
    ("POST", "/api/fs/git/branch"),
    ("GET", "/api/providers"),
    ("GET", "/api/session-defaults"),
    ("GET", "/api/session-options"),
    ("GET", "/api/coordination/beta"),
    ("GET", "/api/news"),
    ("GET", "/api/manual"),
    ("GET", "/api/update/notes"),
    ("GET", "/api/update/arrived"),
    ("POST", "/api/update/arrived/seen"),
    ("POST", "/api/mermaid"),
    ("GET", "/api/tts/voices"),
    ("GET", "/api/jev/delivery"),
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
    "pair-access-decline",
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
    // A rota recorta as tarefas pelo dono de cada uma.
    if path == "/api/scheduled-tasks" || path.starts_with("/api/scheduled-tasks/") {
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

/// O convidado com login que este porteiro admitiu no pedido.
pub(crate) fn login(req: &Request) -> Option<&Login> { req.extensions().get::<Login>() }

/// Convidado com login que vê a sessão da rota: o porteiro já conferiu e a pôs no `Caller`.
pub(crate) fn sees(req: &Request, name: &str) -> bool {
    login(req).is_some() && crate::share::caller::caller(req).is_some_and(|caller| caller.can(name, req.method()))
}

/// A sessão é deste convidado, não só visível a ele: reabrir, trocar de modo e retomar mexem nela.
pub(crate) async fn owns(st: &AppState, guest: Option<&Guest>, name: &str) -> bool {
    let Some(guest) = guest else { return false };
    let life = session_life(st, name).await;
    let (service, id, name) = (st.login_guests.clone(), guest.id.clone(), name.to_owned());
    tokio::task::spawn_blocking(move || service.store.owner(&name, life.as_deref(), true).is_some_and(|owner| owner.id == id))
        .await
        .unwrap_or(false)
}
const KEEP_TRIES: u32 = 5;
const KEEP_WAIT: Duration = Duration::from_millis(200);

/// A vida nova da sessão reaberta continua do convidado; sem gravar, ela passaria ao dono. Logo
/// depois de abrir, o multiplexador pode ainda não responder a vida: algumas tentativas curtas.
pub(crate) async fn keep_guest_owner(st: &AppState, guest: &Guest, name: &str) -> Result<(), &'static str> {
    let mut code = "guest_life_unknown";
    for attempt in 0..KEEP_TRIES {
        if attempt > 0 { tokio::time::sleep(KEEP_WAIT).await; }
        let Some(life) = fresh_session_life(st, name).await else { code = "guest_life_unknown"; continue };
        let (service, owned, id) = (st.login_guests.clone(), name.to_owned(), guest.id.clone());
        let saved = tokio::task::spawn_blocking(move || {
            // `claim` refaz o registro que tenha sumido do arquivo.
            service.store.claim(&owned, &id, Some(&life))?;
            Ok::<_, super::store::Failure>(service.store.owner(&owned, Some(&life), false).is_some_and(|owner| owner.id == id))
        }).await;
        match saved {
            Ok(Ok(true)) => return Ok(()),
            Ok(Ok(false)) => code = "guest_owner_missing",
            Ok(Err(failure)) => {
                code = "guest_life_unsaved";
                tracing::warn!(session = %name, status = failure.status, os_error = ?failure.os_error, detail = %failure.body, "vida nova do convidado não gravada");
            }
            Err(error) => {
                code = "guest_life_unsaved";
                tracing::warn!(session = %name, %error, "gravação da vida nova do convidado caiu");
            }
        }
    }
    tracing::warn!(code, session = %name, "a sessão reaberta não ficou com o convidado");
    Err(code)
}

/// A sessão que nasce para o convidado: o MCP dela age como ele até o dono ser gravado. Solta ao sair,
/// também em pânico ou cancelamento.
pub(crate) struct Opening(Arc<super::Service>, String);

impl Opening {
    pub(crate) fn hold(service: Arc<super::Service>, name: &str, guest: &str) -> Self {
        service.hold_opening(name, guest);
        Self(service, name.to_owned())
    }
}

impl Drop for Opening {
    fn drop(&mut self) { self.0.release_opening(&self.1); }
}

/// O convidado que fica com a vida nova de uma sessão que já existia (restauração, reabertura da caída):
/// o de `id`, ainda cadastrado e com a pasta dentro da raiz dele. Removido ou pasta fora, a sessão não abre:
/// abrir como dono entregaria a conversa dele ao dono sem ninguém decidir.
pub(crate) async fn heir(st: &AppState, name: &str, id: Option<&str>, cwd: Option<&str>) -> Result<Option<Guest>, &'static str> {
    let Some(id) = id else { return Ok(None) };
    let (service, owned) = (st.login_guests.clone(), id.to_owned());
    let code = match tokio::task::spawn_blocking(move || service.store.by_id(&owned)).await {
        Ok(Ok(Some(guest))) if inside_root(cwd, &guest.root) => return Ok(Some(guest)),
        Ok(Ok(Some(_))) => "restore_guest_outside_root",
        Ok(Ok(None)) => "restore_guest_removed",
        Ok(Err(failure)) => {
            tracing::warn!(session = %name, guest = %id, status = failure.status, os_error = ?failure.os_error, "cadastro de convidados ilegível na restauração");
            "restore_guests_unreadable"
        }
        Err(error) => {
            tracing::warn!(session = %name, guest = %id, %error, "leitura do cadastro de convidados caiu na restauração");
            "restore_guests_unreadable"
        }
    };
    tracing::warn!(code, session = %name, guest = %id, "a sessão do convidado não volta");
    Err(code)
}

/// Abre a vida nova da sessão `name` que era do convidado `id` (do dono, sem `id`): `open` recebe o convidado,
/// a sessão age como ele enquanto nasce e a vida nova fica gravada nele.
/// Sem o dono gravado, `close` fecha a sessão recém-aberta (`true` = fechou): ela nunca fica viva com o dono.
pub(crate) async fn reborn<T, Fut, Closed>(st: &AppState, name: &str, id: Option<&str>, cwd: Option<&str>,
    open: impl FnOnce(Option<Guest>) -> Fut, close: impl FnOnce() -> Closed) -> Result<T, String>
where Fut: std::future::Future<Output = Result<T, String>>, Closed: std::future::Future<Output = bool> {
    let guest = heir(st, name, id, cwd).await.map_err(str::to_owned)?;
    let _opening = guest.as_ref().map(|guest| Opening::hold(st.login_guests.clone(), name, &guest.id));
    let opened = open(guest.clone()).await?;
    let Some(guest) = &guest else { return Ok(opened) };
    let Err(code) = keep_guest_owner(st, guest, name).await else { return Ok(opened) };
    let closed = close().await;
    tracing::error!(code, session = %name, guest = %guest.id, closed, "sessão do convidado aberta sem o dono gravado");
    let event = if closed { "a sessão do convidado reabriu sem o dono gravado e foi fechada" }
        else { "a sessão do convidado reabriu sem o dono gravado e não fechou" };
    st.diag.report("rust.restore_guest_unkept", name, &format!("{code}:{}", if closed { "closed" } else { "open" }), event);
    Err(code.to_owned())
}

/// O convidado dono da sessão viva `name` agora, para a fotografia do restore; o multiplexador só é
/// consultado para nome que algum convidado registrou. `Err`: cadastro ilegível sem leitura boa.
pub(crate) async fn current_guest(st: &AppState, name: &str) -> Result<Option<Guest>, &'static str> {
    let unknown = |cause: &str| {
        tracing::warn!(code = GUESTS_UNREADABLE, session = %name, cause, "não se sabe de quem é a sessão");
        GUESTS_UNREADABLE
    };
    let service = st.login_guests.clone();
    let doc = match tokio::task::spawn_blocking(move || service.store.snapshot(true)).await {
        Ok(Some(doc)) => doc,
        Ok(None) => return Err(unknown("guests_unreadable")),
        Err(_) => return Err(unknown("guests_read_job")),
    };
    if doc["sessions"].get(name).is_none() { return Ok(None); }
    // Vida desconhecida não cai no registro: `owner` sem vida aceitaria um registro velho do mesmo nome.
    let Some(life) = fresh_session_life(st, name).await else { return Err(unknown("life_unknown")) };
    let (service, owned) = (st.login_guests.clone(), name.to_owned());
    tokio::task::spawn_blocking(move || service.store.owner(&owned, Some(&life), true)).await.map_err(|_| unknown("owner_job"))
}

/// Não se sabe de quem é a sessão: o cadastro está ilegível ou a vida dela não respondeu.
pub(crate) const GUESTS_UNREADABLE: &str = "guest_owner_unreadable";

/// A pasta fica dentro da raiz do convidado; sem pasta conhecida, não.
pub(crate) fn inside_root(cwd: Option<&str>, root: &std::path::Path) -> bool {
    let real = |path: &std::path::Path| std::fs::canonicalize(path).ok();
    cwd.and_then(|cwd| real(std::path::Path::new(cwd))).zip(real(root)).is_some_and(|(cwd, root)| cwd.starts_with(root))
}

/// O 403 do convidado quando a pasta da sessão está fora da raiz dele.
pub(crate) fn outside_root() -> (StatusCode, serde_json::Value) {
    (StatusCode::FORBIDDEN, serde_json::json!({"detail":{"code":"erro_fora_da_pasta","params":{},"msg":"o convidado só abre sessão dentro da pasta dele"}}))
}

/// Depois de reabrir a sessão do convidado (troca de modo, retomada): sucesso só com o cadastro na
/// vida nova; senão 500 com o código, porque a sessão passaria ao dono.
pub(crate) async fn kept_answer(st: &AppState, guest: Option<&Guest>, name: &str, answer: (StatusCode, serde_json::Value))
    -> (StatusCode, serde_json::Value) {
    let Some(guest) = guest.filter(|_| answer.0.is_success()) else { return answer };
    match keep_guest_owner(st, guest, name).await {
        Ok(()) => answer,
        Err(code) => (StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({"detail":{"code":code,"params":{},"msg":"a sessão reabriu, mas não ficou com o convidado"}})),
    }
}

/// A pasta da sessão viva, pela linha da lista, dentro da raiz do convidado.
pub(crate) async fn session_inside_root(st: &AppState, guest: &Guest, name: &str) -> bool {
    let cwd = st.list.find_row(name).await.ok().flatten().and_then(|row| row.cwd);
    inside_root(cwd.as_deref(), &guest.root)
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
    if life.is_none() && st.hangar_dir.join("memory/disclosed").exists() { return false; }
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
    if matches!(path.as_str(), "/api/fs/read" | "/api/fs/list" | "/api/fs/status") {
        let mut response = (
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({
                "detail": {
                    "code": "erro_so_dono",
                    "params": {},
                    "msg": "só o dono pode usar a leitura remota"
                }
            })
            .to_string(),
        )
            .into_response();
        crate::routes::cors(request.headers(), response.headers_mut());
        return Err(response);
    }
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
    use futures_util::future::BoxFuture;

    /// A vida que o sidecar da sessão diria: `None` = a sessão ainda não tem vida conhecida.
    struct Probe(Option<&'static str>);
    impl crate::share::life::LifeProbe for Probe {
        fn birth<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<u64>> { Box::pin(async { None }) }
        fn has_session<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<bool>> { Box::pin(async { Some(true) }) }
        fn sidecar(&self, _: &str) -> Option<(String, bool)> { self.0.map(|key| (key.to_owned(), false)) }
        fn sidecar_exists(&self, _: &str) -> bool { self.0.is_some() }
    }

    fn guest_state(home: &std::path::Path, life: Option<&'static str>) -> AppState {
        let cfg = crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(), auth_token: "dono".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") };
        let mut state = AppState::new(cfg);
        state.share = None;
        let service = crate::login_guests::Service::new(crate::login_guests::Settings {
            guests: home.join("guests.json"), vault: home.join("vault.json"),
            runtime_config: home.join("config.json"), sync_enabled: false, bootstrap: String::new(),
            secret: b"fixture".to_vec(), secure: false, rate_max: 10.into(), rate_window: 300.into() });
        service.store.create("Ana", home.to_str().unwrap(), false, true, "ana".into(), "guest".into()).unwrap();
        service.store.claim("dela", "ana", Some("velha")).unwrap();
        let _ = service.lives.set(Arc::new(Lives::new(Arc::new(Probe(life)), Arc::default())));
        state.login_guests = Arc::new(service);
        state
    }

    /// Reabrir só vale quando a vida nova ficou gravada para o convidado: sem vida ou sem o registro
    /// dele, é erro, nunca a sessão passando calada ao dono.
    #[tokio::test]
    async fn a_reopened_session_stays_with_the_guest_only_when_its_new_life_is_saved() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("nova"));
        let guest = st.login_guests.store.lookup(b"guest").unwrap();
        keep_guest_owner(&st, &guest, "dela").await.expect("vida nova gravada");
        let life = fresh_session_life(&st, "dela").await;
        assert!(life.as_deref().is_some_and(|life| life != "velha"));
        assert_eq!(st.login_guests.store.owner("dela", life.as_deref(), false).map(|g| g.id).as_deref(), Some("ana"));
        keep_guest_owner(&st, &guest, "sem-registro").await.expect("o registro sumido é refeito");
        assert_eq!(st.login_guests.store.owner("sem-registro", life.as_deref(), false).map(|g| g.id).as_deref(), Some("ana"));

        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), None);
        let guest = st.login_guests.store.lookup(b"guest").unwrap();
        assert!(keep_guest_owner(&st, &guest, "dela").await.is_err(), "sem vida conhecida");
    }

    /// A sessão do convidado restaurada depois do reboot continua dele na vida nova, e age como ele enquanto nasce.
    #[tokio::test]
    async fn a_restored_guest_session_stays_with_the_guest() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("nova"));
        let cwd = home.path().to_str();
        let opened = reborn(&st, "dela", Some("ana"), cwd, |guest| {
            let during = st.login_guests.opening_owner("dela");
            async move { Ok((guest.map(|g| g.id), during)) }
        }, || async { panic!("não fecha") }).await;
        assert_eq!(opened, Ok((Some("ana".to_owned()), Some("ana".to_owned()))), "abre como o convidado, marcada como dele");
        assert_eq!(st.login_guests.opening_owner("dela"), None, "a marca sai depois");
        let life = fresh_session_life(&st, "dela").await;
        let ana = st.login_guests.store.lookup(b"guest").unwrap();
        assert!(st.login_guests.store.visible(Some(&ana), "dela", life.as_deref()), "o convidado vê a sessão na vida nova");
        assert_eq!(st.login_guests.store.owner("dela", life.as_deref(), false).map(|g| g.id).as_deref(), Some("ana"));
    }

    /// Convidado removido ou pasta fora da raiz: a sessão não abre, nem como dono.
    #[tokio::test]
    async fn a_guest_session_without_its_guest_is_not_restored() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("nova"));
        let opened: Result<(), String> = reborn(&st, "dela", Some("removida"), home.path().to_str(), |_| async { panic!("não abre") }, || async { true }).await;
        assert_eq!(opened, Err("restore_guest_removed".to_owned()));
        let elsewhere = tempfile::tempdir().unwrap();
        let opened: Result<(), String> = reborn(&st, "dela", Some("ana"), elsewhere.path().to_str(), |_| async { panic!("não abre") }, || async { true }).await;
        assert_eq!(opened, Err("restore_guest_outside_root".to_owned()));
        assert_eq!(st.login_guests.opening_owner("dela"), None);
    }

    /// A sessão do dono volta como antes: sem convidado, sem marca e sem registro.
    #[tokio::test]
    async fn an_owner_session_restores_as_before() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("nova"));
        let opened = reborn(&st, "do-dono", None, Some("/fora/da/raiz"), |guest| {
            let during = st.login_guests.opening_owner("do-dono");
            async move { Ok((guest.is_none(), during)) }
        }, || async { panic!("não fecha") }).await;
        assert_eq!(opened, Ok((true, None)));
        assert!(st.login_guests.store.owner("do-dono", Some("nova"), false).is_none());
    }

    /// A fotografia guarda o convidado só da sessão que é dele na vida de agora.
    #[tokio::test]
    async fn the_snapshot_names_the_guest_of_the_current_life() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("velha"));
        let life = fresh_session_life(&st, "dela").await;
        st.login_guests.store.claim("dela", "ana", life.as_deref()).unwrap();
        let id = |found: Result<Option<Guest>, &'static str>| found.map(|guest| guest.map(|g| g.id));
        assert_eq!(id(current_guest(&st, "dela").await), Ok(Some("ana".to_owned())));
        assert_eq!(id(current_guest(&st, "do-dono").await), Ok(None));
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("outra"));
        assert_eq!(id(current_guest(&st, "dela").await), Ok(None), "o registro é de outra vida");
        // Sem a vida de agora não se sabe se o registro é desta sessão: nunca cai nele.
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), None);
        assert_eq!(id(current_guest(&st, "dela").await), Err(GUESTS_UNREADABLE));
    }

    /// O registro da sessão sumido do `guests.json`: a restauração o refaz e a sessão continua do convidado.
    #[tokio::test]
    async fn a_restored_guest_session_whose_entry_vanished_stays_with_the_guest() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), Some("nova"));
        st.login_guests.store.mutate(|doc| { doc["sessions"].as_object_mut().unwrap().remove("dela"); Ok(()) }).unwrap();
        let opened = reborn(&st, "dela", Some("ana"), home.path().to_str(), |_| async { Ok(()) }, || async { panic!("não fecha") }).await;
        assert_eq!(opened, Ok(()));
        let life = fresh_session_life(&st, "dela").await;
        assert_eq!(st.login_guests.store.owner("dela", life.as_deref(), false).map(|g| g.id).as_deref(), Some("ana"));
    }

    /// Aberta como convidado e sem o dono gravado: a sessão fecha, nunca fica viva com o dono.
    #[tokio::test]
    async fn a_restored_guest_session_that_could_not_be_kept_is_closed() {
        let home = tempfile::tempdir().unwrap();
        let st = guest_state(home.path(), None);
        let closed = std::sync::atomic::AtomicBool::new(false);
        let opened = reborn(&st, "dela", Some("ana"), home.path().to_str(), |_| async { Ok(()) },
            || async { closed.store(true, std::sync::atomic::Ordering::SeqCst); true }).await;
        assert_eq!(opened, Err("guest_life_unknown".to_owned()));
        assert!(closed.load(std::sync::atomic::Ordering::SeqCst), "a sessão sem dono fecha");
        assert_eq!(st.login_guests.opening_owner("dela"), None);
    }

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
