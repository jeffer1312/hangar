//! O padrão da abertura pertence ao servidor, para desktop e celular escolherem igual.
use axum::{body::to_bytes, extract::{ConnectInfo, Query, Request, State}, http::{Method, StatusCode}, response::Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, net::SocketAddr, path::Path, sync::Arc};
pub use hangar_session_open_policy::{Defaults, SessionOptions};

use hangar_session_open_policy::{AgentProvider, check_effort, valid_model_of};
use crate::{routes::{AppState, gate}, session_open::PermissionMode, session_write::{detail_body, json_response}};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    provider: String,
    #[serde(default)] engine: String,
    #[serde(default)] engine_account: String,
}

impl Scope {
    fn key(&self) -> Option<String> {
        if !["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"].contains(&self.provider.as_str())
            || (self.provider != "claude" && (!self.engine.is_empty() || !self.engine_account.is_empty()))
            || (self.engine.is_empty() && !self.engine_account.is_empty()) { return None; }
        Some(serde_json::to_string(&(&self.provider, &self.engine, &self.engine_account)).expect("strings"))
    }

    fn accepts(&self, value: &Defaults) -> bool {
        let opencode = self.provider == "opencode";
        let agent = if opencode { AgentProvider::OpenCode } else { AgentProvider::Claude };
        (value.model.is_empty() || valid_model_of(agent, &value.model))
            && (["", "off", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"].contains(&value.effort.as_str())
                || (opencode && check_effort(agent, &value.effort).is_ok()))
            && (value.permission.is_empty() || match self.provider.as_str() {
                "claude" => PermissionMode::claude(&value.permission).is_some(),
                "codex" => PermissionMode::codex(&value.permission).is_some(),
                "antigravity" => PermissionMode::antigravity(&value.permission).is_some(),
                "kimi" => PermissionMode::kimi(&value.permission).is_some(),
                "opencode" => PermissionMode::opencode(&value.permission).is_some(),
                _ => false,
            })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    defaults: Option<Defaults>,
    // Importação do arquivo antigo do desktop não pisa numa escolha já publicada ou apagada.
    #[serde(default)] if_absent: bool,
}

#[derive(Serialize)]
struct Selection { configured: bool, defaults: Option<Defaults> }

fn path(home: &Path) -> std::path::PathBuf { home.join(".hangar").join("session-defaults.json") }

/// A chave gravada para provedor, motor e conta do motor; `None` = combinação que não existe.
pub(crate) fn scope_key(provider: &str, engine: &str, engine_account: &str) -> Option<String> {
    Scope { provider: provider.into(), engine: engine.into(), engine_account: engine_account.into() }.key()
}

/// O padrão marcado para o escopo, que o lançador aplica ao que o pedido não disse.
pub(crate) fn saved(home: &Path, provider: &str, engine: &str, engine_account: &str) -> io::Result<Option<Defaults>> {
    let Some(key) = scope_key(provider, engine, engine_account) else { return Ok(None) };
    Ok(read(&path(home))?.remove(&key).flatten())
}

/// O arquivo lido; `None` = nunca gravado.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match crate::runtime::queue::read_replaced(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read(path: &Path) -> io::Result<BTreeMap<String, Option<Defaults>>> { Ok(read_json(path)?.unwrap_or_default()) }

/// A trava de quem grava, para ler e reescrever o arquivo sem outra gravação no meio.
fn write_lock(path: &Path, saving: bool) -> io::Result<Option<std::fs::File>> {
    if !saving { return Ok(None); }
    std::fs::create_dir_all(path.parent().ok_or_else(|| io::Error::other("pasta ausente"))?)?;
    hangar_core::fs::lock_file(&path.with_extension("lock")).map(Some)
}

fn selection(path: &Path, key: &str, save: Option<Save>) -> io::Result<Selection> {
    let _lock = write_lock(path, save.is_some())?;
    let mut entries = read(path)?;
    if let Some(save) = save.filter(|save| !save.if_absent || !entries.contains_key(key)) {
        entries.insert(key.to_owned(), save.defaults);
        crate::runtime::queue::atomic_write(path, &serde_json::to_vec(&entries)?)?;
    }
    Ok(Selection { configured: entries.contains_key(key), defaults: entries.remove(key).flatten() })
}

fn options_path(home: &Path) -> std::path::PathBuf { home.join(".hangar").join("session-options.json") }

/// As opções gravadas; `None` = nunca gravadas.
pub(crate) fn options(home: &Path) -> io::Result<Option<SessionOptions>> { read_json(&options_path(home)) }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveOptions {
    options: SessionOptions,
    // A cópia do `appearance.json` antigo do desktop não pisa numa escolha já gravada.
    #[serde(default)] if_absent: bool,
}

#[derive(Serialize)]
struct OptionsSelection { configured: bool, options: SessionOptions }

fn options_selection(path: &Path, save: Option<SaveOptions>) -> io::Result<OptionsSelection> {
    let _lock = write_lock(path, save.is_some())?;
    // Gravação explícita substitui sem ler: é ela que recupera um arquivo ilegível.
    let current = if save.as_ref().is_some_and(|save| !save.if_absent) { None } else { read_json(path)? };
    if let Some(save) = save.filter(|_| current.is_none()) {
        crate::runtime::queue::atomic_write(path, &serde_json::to_vec(&save.options)?)?;
        return Ok(OptionsSelection { configured: true, options: save.options });
    }
    Ok(OptionsSelection { configured: current.is_some(), options: current.unwrap_or_default() })
}

/// `GET`/`PUT /api/session-options`: gravar é só do dono; o convidado com login lê.
pub async fn handle_options(State(state): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if !(match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) }).1 && !guest_reads(&request) {
        return crate::session_write::not_owner(&state, peer, request).await;
    }
    let save = if request.method() == Method::PUT {
        match to_bytes(request.into_body(), 16 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<SaveOptions>(&raw).ok()) {
            Some(save) => Some(save),
            None => return failure(StatusCode::BAD_REQUEST, "session_options_invalid", "opções da abertura inválidas"),
        }
    } else { None };
    let path = options_path(&state.accounts.env.home);
    match tokio::task::spawn_blocking(move || options_selection(&path, save)).await {
        Ok(Ok(selection)) => json_response(StatusCode::OK, json!(selection)),
        _ => failure(StatusCode::SERVICE_UNAVAILABLE, "session_options_unavailable", "não foi possível ler ou guardar as opções da abertura"),
    }
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, detail_body(code, message, json!({})))
}

/// O convidado com login abre sessão pelos mesmos padrões; gravá-los continua do dono.
fn guest_reads(request: &Request) -> bool {
    request.method() == Method::GET && crate::login_guests::gate::login(request).is_some()
}

pub async fn handle(State(state): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if !(match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) }).1 && !guest_reads(&request) {
        // A recusa uniforme: convidado leva o 403 sem perder o login, o resto o 401 contado.
        return crate::session_write::not_owner(&state, peer, request).await;
    }
    serve(&state, request).await
}

pub(crate) async fn serve(state: &Arc<AppState>, request: Request) -> Response {
    let Ok(Query(scope)) = Query::<Scope>::try_from_uri(request.uri()) else {
        return failure(StatusCode::BAD_REQUEST, "session_defaults_invalid", "provedor, motor ou conta do motor inválidos");
    };
    let Some(key) = scope.key() else {
        return failure(StatusCode::BAD_REQUEST, "session_defaults_invalid", "provedor, motor ou conta do motor inválidos");
    };
    let save = if request.method() == Method::PUT {
        let body = to_bytes(request.into_body(), 16 * 1024).await.ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
        let parsed = body.filter(|body| body.get("defaults").is_some())
            .and_then(|body| serde_json::from_value::<Save>(body).ok());
        let Some(save) = parsed.filter(|save| save.defaults.as_ref().is_none_or(|value| scope.accepts(value))) else {
            return failure(StatusCode::BAD_REQUEST, "session_defaults_invalid", "modelo, esforço ou permissão inválidos");
        };
        Some(save)
    } else { None };
    let path = path(&state.accounts.env.home);
    let claude_base = (scope.provider == "antigravity").then(|| state.accounts.env.claude_base.clone());
    match tokio::task::spawn_blocking(move || selection(&path, &key, save)
        .map(|selection| with_account_permission(json!(selection), claude_base.as_deref()))).await {
        Ok(Ok(body)) => json_response(StatusCode::OK, body),
        _ => failure(StatusCode::SERVICE_UNAVAILABLE, "session_defaults_unavailable", "não foi possível ler ou guardar o padrão da abertura"),
    }
}

/// No Antigravity, o modo que a abertura sem escolha vai usar, com terminal (`account_permission`) e sem
/// (`account_permission_headless`), para as telas o mostrarem no lugar de "padrão"; `null` = o padrão do próprio `agy`.
/// A ordem é a do `resolve_open`: o padrão salvo, que no `manual` só vale sem terminal, e depois o modo do Claude.
fn with_account_permission(mut body: Value, claude_base: Option<&Path>) -> Value {
    if let Some(dir) = claude_base {
        let claude = hangar_session_open_policy::antigravity_default(&crate::session_open::facts::claude_default_mode(dir));
        let saved = body["defaults"]["permission"].as_str().and_then(PermissionMode::antigravity);
        let terminal = saved.filter(|mode| *mode != PermissionMode::Manual).or(claude);
        body["account_permission"] = json!(terminal.map(|mode| mode.name()));
        body["account_permission_headless"] = json!(saved.or(claude).map(|mode| mode.name()));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_says_the_mode_its_default_will_use() {
        let dir = tempfile::tempdir().unwrap();
        let body = || json!({"configured": false, "defaults": null});
        assert!(with_account_permission(body(), None).get("account_permission").is_none(), "só o Antigravity leva o campo");
        assert_eq!(with_account_permission(body(), Some(dir.path()))["account_permission"], "bypassPermissions", "sem settings, como o Claude");
        std::fs::write(dir.path().join("settings.json"), r#"{"permissions":{"defaultMode":"plan"}}"#).unwrap();
        assert_eq!(with_account_permission(body(), Some(dir.path()))["account_permission"], "plan");
        std::fs::write(dir.path().join("settings.json"), r#"{"permissions":{"defaultMode":"default"}}"#).unwrap();
        assert_eq!(with_account_permission(body(), Some(dir.path()))["account_permission"], Value::Null);
        std::fs::write(dir.path().join("settings.json"), b"{quebrado").unwrap();
        assert_eq!(with_account_permission(body(), Some(dir.path()))["account_permission"], Value::Null);
    }

    #[test]
    fn antigravity_default_says_the_saved_mode_before_the_claude_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"permissions":{"defaultMode":"plan"}}"#).unwrap();
        let saved = |permission: &str| json!({"configured": true, "defaults": {"model": "", "effort": "", "permission": permission}});
        let bypass = with_account_permission(saved("bypassPermissions"), Some(dir.path()));
        assert_eq!((&bypass["account_permission"], &bypass["account_permission_headless"]), (&json!("bypassPermissions"), &json!("bypassPermissions")));
        let manual = with_account_permission(saved("manual"), Some(dir.path()));
        assert_eq!((&manual["account_permission"], &manual["account_permission_headless"]), (&json!("plan"), &json!("manual")), "manual só sem terminal");
        let none = with_account_permission(saved(""), Some(dir.path()));
        assert_eq!((&none["account_permission"], &none["account_permission_headless"]), (&json!("plan"), &json!("plan")));
    }

    #[test]
    fn an_explicit_save_replaces_an_unreadable_options_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-options.json");
        std::fs::write(&path, b"{not json").unwrap();
        let chosen = SessionOptions { conversation_beta: true, code_mode: true };
        assert!(options_selection(&path, Some(SaveOptions { options: chosen, if_absent: true })).is_err());
        let saved = options_selection(&path, Some(SaveOptions { options: chosen, if_absent: false })).unwrap();
        assert!(saved.configured);
        assert_eq!(saved.options, chosen);
        assert_eq!(read_json::<SessionOptions>(&path).unwrap(), Some(chosen));
    }
}
