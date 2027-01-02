//! Quem é a sessão que chama o MCP e o `GET /api/whoami`, pelo que ela manda no cabeçalho. Ordem:
//!
//! - `X-Hangar-Voice`: a assistente de voz, que não é sessão. Só com a assinatura que este servidor
//!   faz a cada chamada (`<nonce>.<hmac>`); presente e inválida é erro, sem cair nos outros.
//! - `X-Hangar-Key`: sidecar da sessão sem terminal ou `CP_SESSION_KEY` no ambiente da sessão com
//!   terminal. Não muda no rename nem no `/clear`. Presente, vence o pane:
//!   o filho pode ter herdado o `TMUX_PANE` de outra sessão.
//! - `X-Hangar-Pane`: dono da sessão com terminal (o rename não troca o pane id). Id que aparece em
//!   mais de uma sessão (o psmux numera por sessão) não resolve: nome errado é pior que nenhum.
//! - `X-Hangar-Session`: o carimbo do nascimento, só se a sessão ainda se chama assim.
//!
//! O Assistente não é sessão: a rodada dele chama as tools por dentro do processo (`as_assistant`), depois de o
//! token dela valer em `/mcp/assistant/` (`assistant::mcp`).
use std::collections::BTreeSet;
use std::path::Path;

use axum::http::HeaderMap;
use serde_json::Value;
use subtle::ConstantTimeEq;

use crate::list::mux::Mux;
use crate::session_open::open::sidecar_exists;
use hangar_core::agent_headers::header;
pub use hangar_core::agent_headers::presented;

pub const VOICE: &str = "voz";
pub const ASSISTANT: &str = "assistente";

tokio::task_local! {
    /// Marcado só por `as_assistant`, dentro do processo: cabeçalho de fora não chega aqui.
    static ACTING_ASSISTANT: ();
    /// O endereço (`app:muse`) do app de fora que chama, marcado só por `as_app`.
    static ACTING_APP: String;
}

/// Roda `call` como o Assistente: `resolve` responde `(assistente, Origin::Assistant)` lá dentro.
pub async fn as_assistant<F: std::future::Future>(call: F) -> F::Output { ACTING_ASSISTANT.scope((), call).await }

/// Roda `call` como o app de fora: `resolve` responde `(address, Origin::App)` lá dentro.
pub async fn as_app<F: std::future::Future>(address: String, call: F) -> F::Output { ACTING_APP.scope(address, call).await }

/// O mesmo app de quem chama, para uma tarefa nova: o escopo não a acompanha sozinho. Só dentro de `as_app`.
pub fn same_app<F: std::future::Future>(call: F) -> impl std::future::Future<Output = F::Output> { as_app(ACTING_APP.with(Clone::clone), call) }

pub const HINT: &str = "nenhum cabeçalho de identidade resolveu uma sessão viva — mande X-Hangar-Key \
(CP_SESSION_KEY), X-Hangar-Pane (TMUX_PANE) ou X-Hangar-Session (CP_SESSION_NAME)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin { Voice, Key, Pane, Name, Assistant, App }

impl Origin {
    /// A voz, o Assistente e o app de fora não são sessão: agem como o dono e dizem em nome de qual sessão.
    pub fn is_session(self) -> bool { !matches!(self, Origin::Voice | Origin::Assistant | Origin::App) }

    pub fn as_str(self) -> &'static str {
        match self { Origin::Voice => VOICE, Origin::Key => "chave", Origin::Pane => "pane", Origin::Name => "nome", Origin::Assistant => "assistente", Origin::App => "app" }
    }
}

/// Onde as sessões desta máquina estão: os sidecars em `home` e os panes do multiplexador.
pub struct Local<'a> { pub home: &'a Path, pub mux: &'a Mux }

/// `(nome, origem)`; o erro é a frase de por que nada resolveu. Nunca um chamador padrão.
pub async fn resolve(headers: &HeaderMap, local: &Local<'_>, secret: &str) -> Result<(String, Origin), String> {
    if ACTING_ASSISTANT.try_with(|()| ()).is_ok() { return Ok((ASSISTANT.to_owned(), Origin::Assistant)); }
    if let Ok(address) = ACTING_APP.try_with(Clone::clone) { return Ok((address, Origin::App)); }
    if let Some(value) = header(headers, "x-hangar-voice") {
        if voice_signature_valid(value, secret) { return Ok((VOICE.to_owned(), Origin::Voice)); }
        return Err("assinatura da voz inválida (o hangar-server reiniciou ou não é a voz)".into());
    }
    let text = |name| header(headers, name).map(|v| String::from_utf8_lossy(v).into_owned());
    let mut terminal_key = None;
    if let Some(key) = text("x-hangar-key") {
        let found = { let (home, key) = (local.home.to_path_buf(), key.clone()); tokio::task::spawn_blocking(move || by_key(&home, &key)).await.ok().flatten() };
        if let Some(name) = found { return Ok((name, Origin::Key)); }
        // Sessão com terminal aberta pelo Rust: a chave mora no registro dela, sem sidecar, e quem
        // diz o nome atual é o ambiente da sessão ou o pane.
        if !record_exists(local.home, &key) {
            return Err("chave de sessão sem terminal não corresponde a nenhum sidecar".into());
        }
        terminal_key = Some(key);
    }
    let (pane, name) = (text("x-hangar-pane"), text("x-hangar-session"));
    // ponytail: multiplexador que não responde vale como "nenhum pane", como o `list_panes_all`.
    let panes = if pane.is_some() || name.is_some() || terminal_key.is_some() { local.mux.list_panes().await.unwrap_or_default() } else { Vec::new() };
    if let Some(key) = terminal_key {
        // O psmux repete o id do pane entre sessões e o rename envelhece CP_SESSION_NAME; a chave no
        // ambiente não muda. As sessões do pane são perguntadas primeiro; sem dona entre elas (pane
        // herdado de outra sessão), as demais. Chave em mais de uma sessão (ambiente herdado) não
        // resolve, como o pane repetido.
        let (near, far): (BTreeSet<&str>, BTreeSet<&str>) = {
            let all: BTreeSet<&str> = panes.iter().map(|p| p.session.as_str()).collect();
            let near: BTreeSet<&str> = panes.iter().filter(|p| pane.as_ref().is_none_or(|id| &p.pane_id == id)).map(|p| p.session.as_str()).collect();
            let far = all.difference(&near).copied().collect();
            (near, far)
        };
        let mut owners = owners_of(local.mux, near, &key).await;
        if owners.is_empty() { owners = owners_of(local.mux, far, &key).await; }
        if let [owner] = owners[..] { return Ok((owner.to_owned(), Origin::Key)); }
    }
    if let Some(pane) = pane {
        let owners: BTreeSet<&str> = panes.iter().filter(|p| p.pane_id == pane).map(|p| p.session.as_str()).collect();
        if let [owner] = owners.into_iter().collect::<Vec<_>>()[..] { return Ok((owner.to_owned(), Origin::Pane)); }
    }
    if let Some(name) = name && (panes.iter().any(|p| p.session == name) || sidecar_exists(local.home, &name)) {
        return Ok((name, Origin::Name));
    }
    Err(HINT.into())
}

async fn owners_of<'a>(mux: &Mux, sessions: BTreeSet<&'a str>, key: &str) -> Vec<&'a str> {
    let keys = futures_util::future::join_all(sessions.iter().map(|s| mux.session_env(s, "CP_SESSION_KEY"))).await;
    sessions.into_iter().zip(keys).filter(|(_, k)| k.as_deref() == Some(key)).map(|(s, _)| s).collect()
}

/// `GET /api/whoami`: dono e convidado perguntam quem é a sessão pelos cabeçalhos do MCP; nada
/// resolvido é 404, nunca um chamador padrão. Sessão fora do alcance do convidado leva o mesmo 404
/// de nada resolvido: a resposta não pode dizer que ela existe.
pub async fn route(axum::extract::State(st): axum::extract::State<std::sync::Arc<crate::routes::AppState>>,
                   axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
                   req: axum::extract::Request) -> axum::response::Response {
    use axum::http::{Method, StatusCode};
    use hangar_core::http::{detail, json_response};
    let (forward, caller) = match crate::routes::who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let Some(caller) = caller else { return crate::session_write::stranger(&st, peer, req, None).await };
    let home = st.list.env().dirs.as_ref().map(|d| d.home.clone()).or_else(std::env::home_dir).unwrap_or_default();
    let local = Local { home: &home, mux: &st.list.env().mux };
    let headers = req.headers();
    // A CLI consulta só esta máquina. A resposta comum não revela se há compartilhamento.
    if header(headers, "x-hangar-message-proof") == Some(b"1") {
        let local_owner = caller.grant().is_none() && peer.ip().is_loopback() && !crate::routes::on_connect_port(&req)
            && forward.client_ip.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
            && crate::telemetry_hooks::eligible_request(&req);
        let eligible = local_owner && Box::pin(message_eligible(&st, &local, headers)).await;
        let mut response = json_response(StatusCode::OK, serde_json::json!({"eligible":eligible}));
        response.headers_mut().insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"));
        return response;
    }
    let mut response = match resolve(headers, &local, &st.cfg.internal_secret).await {
        Ok((name, origin)) if caller.can(&name, &Method::GET) =>
            json_response(StatusCode::OK, serde_json::json!({"name": name, "origem": origin.as_str()})),
        Ok(_) => detail(StatusCode::NOT_FOUND, "erro_sessao_desconhecida", HINT, serde_json::json!({})),
        Err(reason) => detail(StatusCode::NOT_FOUND, "erro_sessao_desconhecida", &reason, serde_json::json!({})),
    };
    crate::routes::cors(headers, response.headers_mut());
    response
}

async fn message_eligible(st: &crate::routes::AppState, local: &Local<'_>, headers: &HeaderMap) -> bool {
    let Some(epoch) = crate::telemetry_hooks::message_epoch(st.counting()) else { return false };
    let Ok(resolved) = resolve(headers, local, &st.cfg.internal_secret).await else { return false };
    header(headers, "x-hangar-session") == Some(resolved.0.as_bytes())
        && super::tools::Tools::verified_owner(st, None, headers, resolved).await.is_some()
        && crate::telemetry_hooks::message_epoch(st.counting()) == Some(epoch)
}

/// A sessão existe nesta máquina: pane no multiplexador ou sidecar.
pub async fn exists(local: &Local<'_>, name: &str) -> bool {
    sidecar_exists(local.home, name) || local.mux.list_panes().await.unwrap_or_default().iter().any(|p| p.session == name)
}

/// `<nonce>.<hmac>` com HMAC-SHA256(segredo interno, "hangar-voice:" + nonce), a conta de
/// `voice::machines::voice_signature`. Sem segredo nada vale.
pub fn voice_signature_valid(value: &[u8], secret: &str) -> bool {
    let Some(dot) = value.iter().position(|b| *b == b'.') else { return false };
    let (nonce, signature) = (&value[..dot], &value[dot + 1..]);
    if secret.is_empty() || nonce.is_empty() || signature.is_empty() { return false; }
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    let mut message = b"hangar-voice:".to_vec();
    message.extend_from_slice(nonce);
    let expected: String = ring::hmac::sign(&key, &message).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    bool::from(expected.as_bytes().ct_eq(signature))
}

/// A chave no sidecar do Claude sem terminal (com `name` e `session_id`, como o `list_all` de lá) ou
/// no do Codex.
// ponytail: o Codex em preparação de transferência também conta; ele não chama o MCP antes de nascer.
fn by_key(home: &Path, key: &str) -> Option<String> {
    use crate::list::discover_other::sidecars;
    let (hangar, mut problems) = (home.join(".hangar"), crate::list::discover::Problems::default());
    let text = |m: &serde_json::Map<String, Value>, field: &str| m.get(field).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    let claude = sidecars(&hangar.join("claude-headless"), "claude", &mut problems);
    let codex = sidecars(&hangar.join("codex-sessions"), "codex", &mut problems);
    let agy = sidecars(&hangar.join("antigravity-sessions"), "antigravity", &mut problems);
    let opencode = sidecars(&hangar.join("opencode-sessions"), "opencode", &mut problems);
    claude.iter().filter(|(_, m)| text(m, "session_id").is_some()).chain(codex.iter()).chain(agy.iter()).chain(opencode.iter())
        .find(|(_, m)| m.get("key").and_then(Value::as_str) == Some(key) && text(m, "name").is_some())
        .and_then(|(_, m)| text(m, "name"))
}

/// A sessão do Hangar dona de uma conversa do OpenCode: pelo `conversation_id` do sidecar ou, num
/// subagente, pela cópia dele na pasta do espelho da conversa que o abriu. O OpenCode manda o id em
/// `_meta["ai.opencode/sessionID"]` porque o serviço dele é um só para todas as sessões.
#[derive(Clone, Debug, PartialEq)]
pub struct OpencodeSession { pub name: String, pub key: String, pub jev: bool }

pub fn by_opencode(home: &Path, session: &str) -> Option<OpencodeSession> {
    if !hangar_opencode::client::valid_id("ses_", session) { return None; }
    let directory = home.join(".hangar/opencode-sessions");
    let find = |conversation: &str| {
        std::fs::read_dir(&directory).ok()?.flatten()
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json"))
            .find_map(|entry| {
                let raw = std::fs::read_to_string(entry.path()).ok()?;
                let value: Value = serde_json::from_str(&raw).ok()?;
                (value["conversation_id"].as_str() == Some(conversation)).then_some(())?;
                let name = value["name"].as_str().filter(|text| !text.is_empty())?.to_owned();
                let key = value["key"].as_str().filter(|text| !text.is_empty())?.to_owned();
                Some(OpencodeSession { name, key, jev: value["jev"].as_bool() == Some(true) })
            })
    };
    if let Some(found) = find(session) { return Some(found); }
    let transcripts = home.join(".hangar/opencode-transcripts");
    std::fs::read_dir(&transcripts).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if !path.is_dir() || !path.join("subagents").join(format!("agent-{session}.jsonl")).is_file() { return None; }
        find(entry.file_name().to_str()?)
    })
}

/// `~/.hangar/session-specs/<chave>.json`, que o Rust grava ao abrir (32 hex).
fn record_exists(home: &Path, key: &str) -> bool {
    crate::session_open::record::path(home, key).is_ok_and(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn message_source_agent_whoami_checks_the_exact_private_owner_life() {
        use std::sync::Arc;

        use axum::body::{Body, to_bytes};
        use axum::extract::{ConnectInfo, State};
        use serde_json::json;

        use crate::list::bridge::{ListBridge, ListEnv};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mut st = Arc::try_unwrap(crate::telemetry_hooks::test_state(home, true)).ok().unwrap();
        st.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home.to_string_lossy().into_owned()), ("USERPROFILE", home.to_string_lossy().into_owned()),
        ]));
        st.login_guests = Arc::new(crate::login_guests::Service::uninitialized(home, &st.accounts.env.claude_base));
        st.groups = None;
        st.peers = Arc::new(crate::groups::peers::PeerClient::new(crate::groups::peers::PeerBook::new(None)));
        let mut env = ListEnv::from_env();
        env.dirs = Some(crate::list::discover_other::Dirs::resolve(&st.accounts.env, None).unwrap());
        st.share = crate::share::from_env(Some(home.join("shares.json")), env.dirs.as_ref(), "missing-test-mux".into(), None);
        st.list = Arc::new(ListBridge::new(env, crate::list::facts::FactsClient::new()));
        let st = Arc::new(st);
        let sidecar = crate::state::parked::sidecar_path("pai", home);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(sidecar, json!({"key":"k1","name":"pai","session_id":"s1"}).to_string()).unwrap();

        let ask = |probe: bool, name: &str, key: &str, guest: bool| {
            let mut req = axum::http::Request::get("/api/whoami").header("authorization", "Bearer owner")
                .header("x-hangar-session", name).header("x-hangar-key", key);
            if probe { req = req.header("x-hangar-message-proof", "1"); }
            if guest { req = req.header("x-hangar-guest", "1"); }
            let st = st.clone();
            async move {
                let response = route(State(st), ConnectInfo("127.0.0.1:1234".parse().unwrap()), req.body(Body::empty()).unwrap()).await;
                let body = to_bytes(response.into_body(), 4096).await.unwrap();
                serde_json::from_slice::<Value>(&body).unwrap()
            }
        };
        let denied = json!({"eligible":false});
        assert_eq!(ask(false, "pai", "k1", false).await, json!({"name":"pai","origem":"chave"}));
        assert_eq!(ask(true, "pai", "k1", false).await, json!({"eligible":true}));
        assert_eq!(ask(true, "outra", "k1", false).await, denied);
        assert_eq!(ask(true, "pai", "antiga", false).await, denied);
        assert_eq!(ask(true, "pai", "k1", true).await, denied);
        let store = &st.login_guests.store;
        store.create("Ana", home.to_str().unwrap(), false, true, "ana".into(), "guest".into()).unwrap();
        store.claim("pai", "ana", Some("k:k1")).unwrap();
        assert_eq!(ask(true, "pai", "k1", false).await, denied);
        store.claim("pai", "ana", Some("k:velha")).unwrap();
        assert_eq!(ask(true, "pai", "k1", false).await, json!({"eligible":true}));
        st.share.as_ref().unwrap().store.create("pai", None, crate::share::store::Kind::Share, false).unwrap();
        assert_eq!(ask(true, "pai", "k1", false).await, denied);
        assert_eq!(ask(false, "pai", "k1", false).await, json!({"name":"pai","origem":"chave"}));
    }

    fn sign(secret: &str, nonce: &str) -> String {
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
        let tag = ring::hmac::sign(&key, format!("hangar-voice:{nonce}").as_bytes());
        format!("{nonce}.{}", tag.as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    #[test]
    fn voice_signature_matches_the_python_check() {
        assert!(voice_signature_valid(sign("s3", "0a1b").as_bytes(), "s3"));
        for bad in [sign("outro", "0a1b"), "sem-ponto".into(), "0a1b.".into(), ".abc".into(), format!("0a1b.é{}", "0".repeat(63))] {
            assert!(!voice_signature_valid(bad.as_bytes(), "s3"), "{bad}");
        }
        assert!(!voice_signature_valid(sign("", "0a1b").as_bytes(), ""), "sem segredo nenhuma assinatura vale");
        assert!(!voice_signature_valid(b"\xf1.\xff", "s3"));
    }

    #[test]
    fn opencode_session_meta_resolves_the_root_and_its_subagent() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let sessions = home.join(".hangar/opencode-sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join("k1.json"), r#"{"name":"minha","key":"k1","conversation_id":"ses_raiz","jev":true}"#).unwrap();
        std::fs::write(sessions.join("outra.json"), r#"{"name":"outra","key":"k2","conversation_id":"ses_outra"}"#).unwrap();
        assert_eq!(by_opencode(home, "ses_raiz"), Some(OpencodeSession { name: "minha".into(), key: "k1".into(), jev: true }));
        assert_eq!(by_opencode(home, "ses_outra"), Some(OpencodeSession { name: "outra".into(), key: "k2".into(), jev: false }));
        assert_eq!(by_opencode(home, "ses_nao_existe"), None);
        assert_eq!(by_opencode(home, "../k1"), None);
        let child = home.join(".hangar/opencode-transcripts/ses_raiz/subagents/agent-ses_filha.jsonl");
        std::fs::create_dir_all(child.parent().unwrap()).unwrap();
        std::fs::write(&child, "{}\n").unwrap();
        assert_eq!(by_opencode(home, "ses_filha"), Some(OpencodeSession { name: "minha".into(), key: "k1".into(), jev: true }));
    }

    proptest::proptest! {
        // Cabeçalho vem de fora: qualquer byte que o HTTP aceite resolve ou recusa, sem pânico.
        #[test]
        fn any_identity_header_resolves_or_refuses(field in 0usize..4, value in proptest::collection::vec(proptest::num::u8::ANY, 0..80)) {
            let Ok(value) = axum::http::HeaderValue::from_bytes(&value) else { return Ok(()) };
            let name = ["x-hangar-voice", "x-hangar-key", "x-hangar-pane", "x-hangar-session"][field];
            let mut headers = HeaderMap::new();
            headers.insert(name, value);
            let home = tempfile::tempdir().unwrap();
            let mux = Mux::with_program("/nonexistent/hangar-test-mux", std::time::Duration::from_secs(1));
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let outcome = runtime.block_on(resolve(&headers, &Local { home: home.path(), mux: &mux }, "s3"));
            proptest::prop_assert!(outcome.map_or(true, |(name, _)| !name.is_empty()), "nunca um nome vazio");
        }
    }
}
