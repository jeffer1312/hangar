//! Chamada, configurações e memória de voz do dono, atendidas inteiramente no Rust.
use crate::routes::AppState;
use crate::session_write::json_response;
use crate::share::gate::Watcher;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::{extract::{ConnectInfo, FromRequestParts, Request, State}, http::{Method, StatusCode}, response::{IntoResponse, Response}};
use serde_json::json;
use std::{net::{IpAddr, SocketAddr}, path::PathBuf, sync::Arc, time::Duration};
use super::google::Reach;
use super::hub::{Attached, Hello, Identity};
use super::protocol::{ClientMsg, ServerMsg};
use super::settings::{self, Provider, SettingsDto, VoiceSettings};

const HELLO_WITHIN: Duration = Duration::from_secs(10);

/// O dono pelo `?token=` (como o terminal) ou o convidado com login que o porteiro já reconheceu; sem Origin: página estranha
/// não tem o token.
pub async fn ws(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let login = req.extensions().get::<crate::login_guests::gate::Login>().cloned();
    if login.is_none() {
        let (client_ip, https) = st.cfg.trusted.resolve(peer.ip(), req.headers());
        let fwd = crate::proxy::Forward { client_ip, https, guest: None, auth_receipt: None };
        let token = crate::auth::query_param(req.uri().query(), "token").filter(|t| !t.is_empty());
        let decision = match st.auth.evaluate(crate::auth::AuthAttempt {
            profile: crate::auth::Profile::VoiceWebSocket, origin: fwd.client_ip.clone(),
            presented_token: token.map(String::into_bytes), verified_guest: false, login_guest: false,
        }).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
        if decision.status != crate::auth::AuthDecision::OWNER.status {
            return refusal(req.headers(), decision);
        }
    } else {
        // O cookie o navegador manda sozinho, de qualquer página: só vale da origem do próprio Hangar.
        let explicit = req.headers().get(axum::http::header::AUTHORIZATION).is_some_and(|v| v.as_bytes().starts_with(b"Bearer "))
            || crate::auth::query_param(req.uri().query(), "token").is_some_and(|t| !t.is_empty());
        if !explicit && !crate::login_guests::gate::terminal_origin_allowed(&st, req.headers()).await {
            return refuse(StatusCode::FORBIDDEN, "voice_origin_refused");
        }
    }
    if req.method() != Method::GET { return refuse(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"); }
    // Login revogado ou convite encerrado fecham a chamada.
    let ended: futures_util::future::BoxFuture<'static, ()> = match req.extensions().get::<crate::login_guests::gate::Watcher>().cloned() {
        Some(login) => Box::pin(async move { login.until_ended().await }),
        None => { let invite = req.extensions().get::<Watcher>().cloned(); Box::pin(async move { Watcher::ended(invite.as_ref()).await }) }
    };
    let who = Identity::from_login(login.as_ref());
    let address = st.cfg.trusted.resolve(peer.ip(), req.headers()).0.parse().ok();
    let (mut parts, _) = req.into_parts();
    let ws = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(ws) => ws,
        Err(_) => return refuse(StatusCode::BAD_REQUEST, "voice_websocket_required"),
    };
    ws.on_upgrade(move |socket| serve_socket(st, socket, ended, who, address))
}

/// Aparelho que dormiu deixa o socket meio aberto: sem nada dele por este tempo (o cliente pinga a cada 10 s), a conexão
/// cai e o prazo sem dono começa.
const SILENT_FOR: Duration = Duration::from_secs(30);
const SEND_WITHIN: Duration = Duration::from_secs(10);

async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> bool {
    let Ok(text) = serde_json::to_string(msg) else { return false };
    matches!(tokio::time::timeout(SEND_WITHIN, socket.send(Message::Text(text.into()))).await, Ok(Ok(())))
}

async fn refuse_socket(mut socket: WebSocket, code: &str) {
    super::log(format!("voice refused code={code}"));
    let _ = send(&mut socket, &ServerMsg::Error { code: code.to_owned(), detail: None }).await;
    close(&mut socket).await;
}

/// A primeira mensagem de texto; controle do WebSocket não conta.
async fn first_text(socket: &mut WebSocket) -> Option<ClientMsg> {
    loop {
        match socket.recv().await? {
            Ok(Message::Text(text)) => return serde_json::from_str(text.as_str()).ok(),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

async fn serve_socket(st: Arc<AppState>, mut socket: WebSocket, ended: futures_util::future::BoxFuture<'static, ()>, who: Identity,
    address: Option<IpAddr>) {
    let hello = match tokio::time::timeout(HELLO_WITHIN, first_text(&mut socket)).await {
        Ok(Some(ClientMsg::Hello { client, screen, caps, actions })) => Hello { client, screen, caps, actions, address },
        _ => return refuse_socket(socket, "bad_hello").await,
    };
    let Attached { epoch, mut from_call } = match st.voice.attach(&st, hello, who).await {
        Ok(attached) => attached,
        Err(code) => return refuse_socket(socket, code).await,
    };
    let mut heard = tokio::time::Instant::now();
    // Fora do laço: recriado a cada mensagem, o relógio do vigia nunca chegaria ao fim.
    let mut ended = ended;
    loop {
        tokio::select! {
            _ = &mut ended => {
                super::log("voice device revoked: closing");
                // Só soltar o aparelho deixaria a chamada viva pelo prazo de quem assume.
                st.voice.forward(epoch, ClientMsg::Stop);
                break;
            }
            _ = tokio::time::sleep_until(heard + SILENT_FOR) => { super::log("voice device silent: closing"); break; }
            incoming = socket.recv() => match { heard = tokio::time::Instant::now(); incoming } {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ClientMsg>(text.as_str()) {
                    Ok(ClientMsg::Ping) => if !send(&mut socket, &ServerMsg::Pong).await { break },
                    // Capacidades e tela do dono só mudam por nova conexão.
                    Ok(ClientMsg::Hello { .. }) => super::log("voice repeated hello ignored"),
                    Ok(msg) => if !st.voice.forward(epoch, msg) { break },
                    Err(_) => super::log("voice device message unreadable"),
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => {}
                _ => break,
            },
            out = from_call.recv() => match out {
                Some(msg) => {
                    let last = matches!(msg, ServerMsg::Taken | ServerMsg::Closed);
                    if !send(&mut socket, &msg).await || last { break; }
                }
                None => break,
            },
        }
    }
    // Antes do Close: num socket meio aberto o envio pode demorar, e o prazo sem dono já tem de estar correndo.
    st.voice.detach(epoch);
    close(&mut socket).await;
}

async fn close(socket: &mut WebSocket) { let _ = tokio::time::timeout(SEND_WITHIN, socket.send(Message::Close(None))).await; }

/// O dono ou o convidado com login que o porteiro reconheceu; `None` é recusa.
fn caller(owner: bool, req: &Request) -> Option<Identity> {
    if owner { return Some(Identity::Owner); }
    req.extensions().get::<crate::login_guests::gate::Login>().map(|login| Identity::from_login(Some(login)))
}

pub async fn settings_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let Some(who) = caller(owner, &req) else { return unauthorized(&st, req.headers().clone(), &fwd, req.method().clone(), req.uri().query().map(str::to_owned)).await };
    let (home, claude_dir) = (st.voice.home().to_path_buf(), st.voice.claude_dir().to_path_buf());
    let headers = req.headers().clone();
    let mut resp = settings_reply(&st, req, home, claude_dir, who).await;
    // Mesmo CORS das outras rotas do dono: PWA servido por outro servidor lê a resposta.
    crate::routes::cors(&headers, resp.headers_mut());
    resp
}

pub async fn memory_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let Some(who) = caller(owner, &req) else { return unauthorized(&st, req.headers().clone(), &fwd, req.method().clone(), req.uri().query().map(str::to_owned)).await };
    let headers = req.headers().clone();
    let mut resp = memory_reply(&st, req, "/api/voice/memory", &who).await;
    crate::routes::cors(&headers, resp.headers_mut());
    resp
}

async fn memory_reply(st: &AppState, req: Request, base: &str, who: &Identity) -> Response {
    let file = super::memory::memory_path(&who.voice_dir(st.voice.home()));
    let id = req.uri().path().strip_prefix(base).and_then(|rest| rest.strip_prefix('/')).filter(|s| !s.is_empty()).map(str::to_owned);
    match (req.method().clone(), id) {
        (Method::GET, None) => match tokio::task::spawn_blocking(move || super::memory::load(&file)).await {
            Ok(Some(entries)) => json_response(StatusCode::OK, json!({"entries": entries})),
            Ok(None) => { super::log("voice memory read failed code=memory_unreadable"); refuse(StatusCode::INTERNAL_SERVER_ERROR, "memory_unreadable") }
            Err(_) => { super::log("voice memory read task failed code=memory_task_failed"); refuse(StatusCode::INTERNAL_SERVER_ERROR, "memory_task_failed") }
        },
        (Method::DELETE, Some(id)) => match tokio::task::spawn_blocking(move || super::memory::forget(&file, &id)).await {
            Ok(Ok(true)) => json_response(StatusCode::OK, json!({"ok": true})),
            Ok(Ok(false)) => refuse(StatusCode::NOT_FOUND, "memory_unknown"),
            Ok(Err(why)) => { super::log(format!("voice memory delete failed code=memory_io kind={}", refusal_kind(&why))); refuse(StatusCode::INTERNAL_SERVER_ERROR, "memory_io") }
            Err(_) => { super::log("voice memory delete task failed code=memory_task_failed"); refuse(StatusCode::INTERNAL_SERVER_ERROR, "memory_task_failed") }
        },
        _ => refuse(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"),
    }
}

fn refusal_kind(why: &super::memory::Refusal) -> &str { if let super::memory::Refusal::Io(k) = why { k } else { "other" } }

fn refuse(status: StatusCode, code: &str) -> Response { json_response(status, json!({"error_code": code})) }

async fn unauthorized(st: &AppState, headers: axum::http::HeaderMap, fwd: &crate::proxy::Forward, method: Method, query: Option<String>) -> Response {
    let decision = match st.auth.evaluate(crate::auth::AuthAttempt {
        profile: crate::auth::Profile::RequireAuthHttp, origin: fwd.client_ip.clone(),
        presented_token: crate::auth::presented_token(&headers, query.as_deref(), &method, fwd.https),
        verified_guest: false, login_guest: false,
    }).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    refusal(&headers, decision)
}

fn refusal(headers: &axum::http::HeaderMap, decision: crate::auth::AuthDecision) -> Response {
    let blocked = decision.status == crate::auth::AuthDecision::BLOCKED.status;
    let mut response = refuse(if blocked { StatusCode::TOO_MANY_REQUESTS } else { StatusCode::UNAUTHORIZED }, "voice_owner_only");
    crate::routes::cors(headers, response.headers_mut());
    response
}

pub async fn preflight(req: Request) -> Response {
    crate::share::gate::preflight(&req)
        .unwrap_or_else(|| refuse(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"))
}

/// O convidado não vê a conta Codex do dono nem o fornecedor, que para ele é sempre o Codex.
fn settings_for_caller(who: &Identity, chosen: &VoiceSettings) -> serde_json::Value {
    let mut value = json!(SettingsDto::from(chosen));
    if !who.is_owner() && let Some(fields) = value.as_object_mut() {
        fields.remove("codex_account");
        fields.remove("provider");
    }
    value
}

/// Quanto o `GET` das configurações espera pela lista de vozes do Codex e pelo login do `agy`.
const PROBE_IN_GET: std::time::Duration = std::time::Duration::from_millis(1500);

/// Os fornecedores da voz do dono, se cada um serve nesta máquina e o código do motivo de não servir. O Google não tem lista de
/// vozes: a da chamada é a que a pessoa escolheu no `agy`.
fn providers(codex: bool, account: bool, google: Option<Reach>) -> serde_json::Value {
    let codex = if !codex { Some("codex_missing") } else if !account { Some("no_account") } else { None };
    let google = match google { Some(reach) => reach.refusal(), None => Some("google_checking") };
    let row = |id: Provider, reason: Option<&str>| json!({"id": id, "available": reason.is_none(), "reason": reason});
    json!([row(Provider::Codex, codex), row(Provider::Google, google)])
}

async fn settings_reply(st: &Arc<AppState>, req: Request, home: PathBuf, claude_dir: PathBuf, who: Identity) -> Response {
    let dir = who.voice_dir(&home);
    match *req.method() {
        Method::GET => {
            let (env_key, hub, reader) = (st.voice.env_jev_key(), st.voice.clone(), who.clone());
            let read = tokio::task::spawn_blocking(move || (settings::read_gate(&home, &claude_dir, env_key), hub.settings_for(&reader))).await;
            let Ok((gate, current)) = read else { return refuse(StatusCode::INTERNAL_SERVER_ERROR, "settings_read_failed") };
            let (active, client) = st.voice.call_status(&who);
            let codex = st.accounts.codex_command().is_some();
            // A voz aparece com o Codex instalado e ao menos uma conta Codex; o microfone só abre quando a pessoa liga a chamada.
            // Catálogo ilegível não esconde a voz como "sem conta": a abertura da chamada mostra o erro de verdade.
            let account = st.voice.account_ids(&st.accounts).await.is_none_or(|ids| !ids.is_empty());
            // A leitura do login segue numa tarefa própria e fica guardada para o próximo pedido. O Google escolhido e ainda sem
            // resposta conta como pronto: a abertura da chamada confere de novo.
            let google = async {
                if !who.is_owner() { return None; }
                let read = { let st = st.clone(); tokio::spawn(async move { st.voice.google_reach(&st).await }) };
                tokio::time::timeout(PROBE_IN_GET, read).await.ok().and_then(Result::ok)
            };
            // O botão da voz depende desta resposta, e o aparelho espera pouco: a lista do Codex tem prazo curto e, sem
            // ela, vai a fixa. A leitura segue numa tarefa própria e guarda o resultado para o próximo pedido; cortá-la no
            // prazo a recomeçaria do zero a cada vez.
            let fixed = || settings::VOICES.map(str::to_owned).to_vec();
            let voices = async { if !(codex && account) { fixed() } else {
                let read = { let (st, account) = (st.clone(), current.codex_account.clone()); tokio::spawn(async move { st.voice.voices(&st, &account).await }) };
                match tokio::time::timeout(PROBE_IN_GET, read).await {
                    Ok(Ok((list, _))) => list,
                    _ => { super::log("voice list slow in settings read: fixed list"); fixed() }
                }
            } };
            let (voices, google) = tokio::join!(voices, google);
            let enabled = if who.is_owner() && current.provider == Provider::Google { google.is_none_or(|reach| reach == Reach::Ready) } else { codex && account };
            let providers = who.is_owner().then(|| providers(codex, account, google));
            json_response(StatusCode::OK, json!({"enabled": enabled, "codex": codex, "jev": who.is_owner() && gate.jev.is_some(),
                "voices": voices, "providers": providers, "settings": settings_for_caller(&who, &current), "call": {"active": active, "client": client}}))
        }
        Method::PUT => {
            let Ok(bytes) = axum::body::to_bytes(req.into_body(), 64 * 1024).await else { return refuse(StatusCode::BAD_REQUEST, "invalid_body") };
            let Ok(mut dto) = serde_json::from_slice::<SettingsDto>(&bytes) else { return refuse(StatusCode::BAD_REQUEST, "invalid_body") };
            // O convidado não escolhe conta: fala sempre pela da voz do dono, e nada sobe com a que ele nomear.
            if !who.is_owner() {
                let owner_dir = settings::voice_dir(&home);
                match tokio::task::spawn_blocking(move || settings::read_settings(&owner_dir).codex_account).await {
                    Ok(account) => dto.codex_account = account,
                    Err(_) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, "settings_read_failed"),
                }
            }
            let stored = { let (hub, reader) = (st.voice.clone(), who.clone()); tokio::task::spawn_blocking(move || hub.settings_for(&reader)).await };
            let Ok(stored) = stored else { return refuse(StatusCode::INTERNAL_SERVER_ERROR, "settings_read_failed") };
            if !who.is_owner() { dto.provider = None; }
            // Na voz do Google a conta e a voz do Codex não são usadas: quem só tem o Google tem de conseguir gravar.
            let codex = !who.is_owner() || dto.provider.unwrap_or(stored.provider) == Provider::Codex;
            let owned = codex && who.is_owner();
            let ids = if owned { st.voice.account_ids(&st.accounts).await.unwrap_or_default() } else { Vec::new() };
            // A conta guardada saiu enquanto a voz era a do Google: a volta ao Codex não pode depender dela.
            if owned && stored.provider == Provider::Google && dto.codex_account == stored.codex_account && !ids.contains(&dto.codex_account) {
                let default = VoiceSettings::default().codex_account;
                if let Some(id) = ids.iter().find(|id| **id == default).or(ids.first()) { dto.codex_account = id.clone(); }
            }
            if codex && let Some(voice) = dto.voice.as_deref()
                && let (list, read) = st.voice.voices(st, &dto.codex_account).await
                && settings::voice_refused(read.then_some(list.as_slice()), voice) {
                return refuse(StatusCode::BAD_REQUEST, "invalid_voice");
            }
            if owned && !ids.contains(&dto.codex_account) { return refuse(StatusCode::BAD_REQUEST, "unknown_account"); }
            let (keep_style, keep_provider) = (dto.style.is_none(), dto.provider.is_none());
            let mut chosen: VoiceSettings = dto.into();
            let saved = tokio::task::spawn_blocking({ let mut chosen = chosen.clone(); move || {
                // Cliente que não conhece o estilo ou o fornecedor não pode apagar o escolhido em outro.
                if keep_style || keep_provider {
                    let stored = settings::read_settings(&dir);
                    if keep_style { chosen.style = stored.style; }
                    if keep_provider { chosen.provider = stored.provider; }
                }
                settings::write_settings(&dir, &chosen).map(|()| (chosen.style, chosen.provider))
            } }).await;
            if let Ok(Ok(kept)) = &saved { (chosen.style, chosen.provider) = *kept; }
            if let Ok(Err(e)) = &saved { super::log(format!("voice settings write failed kind={:?}", e.kind())); }
            if !matches!(saved, Ok(Ok(_))) { return refuse(StatusCode::INTERNAL_SERVER_ERROR, "settings_write_failed"); }
            st.voice.apply_settings(&who, &chosen);
            json_response(StatusCode::OK, json!({"settings": settings_for_caller(&who, &chosen)}))
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}
