//! Hooks pessoais do Claude que a pessoa ligou no Codex, um a um. A escolha vale só nesta máquina, porque o
//! comando leva caminho local; por isso fica fora da configuração compartilhada.
use super::{files, stage_sources};
use crate::{orchestration::codec, routes::AppState};
use axum::{extract::Request, http::{Method, StatusCode}, response::Response};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, path::{Path, PathBuf}, sync::{Arc, Mutex}};

/// Tabela de eventos de `developers.openai.com/codex/hooks`.
const EVENTS: &[&str] = &["PreToolUse", "PermissionRequest", "PostToolUse", "PreCompact", "PostCompact", "UserPromptSubmit",
    "SubagentStart", "SubagentStop", "Stop", "PreModelRequest", "PostModelRequest", "Interrupt", "SessionStart", "SessionEnd"];
const TOOL_EVENTS: &[&str] = &["PreToolUse", "PermissionRequest", "PostToolUse"];
/// Ferramentas do Claude sem correspondente que o `matcher` do Codex alcance; `Edit` e `Write` casam com `apply_patch`.
const CLAUDE_ONLY: &[&str] = &["Read", "Glob", "Grep", "LS", "MultiEdit", "NotebookEdit", "NotebookRead", "WebFetch", "WebSearch", "TodoWrite", "Task", "ExitPlanMode", "AskUserQuestion"];

pub fn path(home: &Path) -> PathBuf { home.join(".hangar/codex-personal-hooks.json") }

pub fn id(event: &str, group: &Value, hook: &Value) -> String {
    let text = |value: &Value| value.as_str().unwrap_or("").to_owned();
    files::hash([event.to_owned(), text(&group["matcher"]), text(&hook["type"]), text(&hook["command"])].join("\n").as_bytes())
}

/// Por que o Codex nunca dispararia este hook; `None` = dispara.
fn reason(event: &str, group: &Value, hook: &Value) -> Option<&'static str> {
    let matcher = group["matcher"].as_str().unwrap_or("");
    let tool = TOOL_EVENTS.contains(&event) && !matcher.is_empty()
        && matcher.split('|').all(|name| CLAUDE_ONLY.contains(&name.trim_matches(['^', '$', '(', ')', ' '])));
    if !EVENTS.contains(&event) { Some("event") } else if tool { Some("tool") } else if hook["type"] != "command" { Some("type") } else { None }
}

/// Nome curto para a lista: o arquivo do script, ou o começo do comando.
fn name(command: &str) -> String {
    let script = command.split_whitespace().map(|token| token.trim_matches(['"', '\''])).take(2)
        .filter_map(|token| token.rsplit(['/', '\\']).next().filter(|last| last.len() < token.len() || last.ends_with(".py") || last.ends_with(".sh")))
        .last();
    match script {
        Some(script) if !script.is_empty() => script.to_owned(),
        _ => command.chars().take(60).collect(),
    }
}

/// Arquivo ausente = nenhum; ilegível é erro, para não desligar em silêncio o que a pessoa ligou.
pub fn enabled(home: &Path) -> Result<BTreeSet<String>, files::Error> {
    let value = files::object(&path(home))?;
    let ids = value.get("enabled").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    codec::discard(value);
    Ok(ids)
}

fn each<'a>(hooks: &'a Value) -> impl Iterator<Item = (&'a str, &'a Value, &'a Value)> {
    hooks.as_object().into_iter().flatten().flat_map(|(event, groups)| groups.as_array().into_iter().flatten()
        .flat_map(move |group| group["hooks"].as_array().into_iter().flatten().map(move |hook| (event.as_str(), group, hook))))
}

/// Só os ligados; grupo e evento vazios saem.
pub fn filter(hooks: &Value, enabled: &BTreeSet<String>) -> Value {
    let mut out = Map::new();
    for (event, groups) in hooks.as_object().into_iter().flatten() {
        let mut kept = Vec::new();
        for group in groups.as_array().into_iter().flatten() {
            let own: Vec<Value> = group["hooks"].as_array().into_iter().flatten()
                .filter(|hook| enabled.contains(&id(event, group, hook))).map(codec::clone_value).collect();
            if own.is_empty() { continue; }
            let mut next = codec::clone_value(group);
            next["hooks"] = Value::Array(own);
            kept.push(next);
        }
        if !kept.is_empty() { out.insert(event.clone(), Value::Array(kept)); }
    }
    Value::Object(out)
}

/// Os hooks do `settings.json` do Claude, sem os do Hangar.
pub fn list(home: &Path) -> Result<Vec<Value>, files::Error> {
    let settings = files::object(&home.join(".claude/settings.json"))?;
    let hooks = stage_sources::without_app_hooks(settings.get("hooks").unwrap_or(&Value::Null));
    codec::discard(settings);
    let on = enabled(home)?;
    let mut seen = BTreeSet::new();
    Ok(each(&hooks).filter_map(|(event, group, hook)| {
        let id = id(event, group, hook);
        seen.insert(id.clone()).then(|| json!({"id": id, "event": event, "matcher": group["matcher"], "command": hook["command"],
            "name": name(hook["command"].as_str().unwrap_or("")), "enabled": on.contains(&id), "reason": reason(event, group, hook)}))
    }).collect())
}

/// `Ok(false)` = não existe hook com esse id.
pub fn set(home: &Path, id: &str, on: bool) -> Result<bool, files::Error> {
    static WRITES: Mutex<()> = Mutex::new(());
    let _guard = WRITES.lock().unwrap_or_else(|error| error.into_inner());
    if !list(home)?.iter().any(|hook| hook["id"] == id) { return Ok(false); }
    let mut ids = enabled(home)?;
    if on { ids.insert(id.to_owned()); } else { ids.remove(id); }
    let file = path(home);
    let previous = files::read(&file)?;
    files::write(&file, &files::bytes(&json!({"enabled": ids}))?, previous.as_deref(), None)?;
    Ok(true)
}

fn refused(status: StatusCode, code: &str, message: &str) -> Response {
    crate::provider_models::ModelError::coded(status.as_u16(), code, message, json!({})).response()
}

/// A porta do dono já passou em `routing`.
pub async fn handle(state: Arc<AppState>, mut request: Request) -> Response {
    let home = state.accounts.env.home.clone();
    if request.method() == Method::POST {
        let body = std::mem::replace(request.body_mut(), axum::body::Body::empty());
        let bytes = match crate::http_body_limit::read(body).await {
            Ok(bytes) => bytes,
            Err(error) if crate::http_body_limit::is_limit(&error) => return crate::http_body_limit::rejected(),
            Err(_) => return crate::http_cors::internal_error(),
        };
        let value = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        let (Some(id), Some(on)) = (value["id"].as_str().map(str::to_owned), value["enabled"].as_bool()) else {
            return refused(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo inválido");
        };
        let directory = home.clone();
        match tokio::task::spawn_blocking(move || set(&directory, &id, on)).await {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => return refused(StatusCode::UNPROCESSABLE_ENTITY, "erro_codex_hook_unknown", "o hook não existe mais no Claude"),
            failed => {
                tracing::warn!(code = "codex_personal_hooks_write", ?failed, "a escolha do hook não foi gravada");
                return crate::http_cors::internal_error();
            }
        }
        match state.codex_setup_service() {
            // A rodada em curso pode ter lido a escolha anterior, e as adicionais são da manutenção.
            Ok(service) => {
                service.wake.notify_one();
                if let Err(error) = service.start("personal_hooks", false).await {
                    tracing::warn!(code = "codex_personal_hooks_round", %error, "a escolha foi gravada, mas a integração não começou");
                }
            }
            // A escolha já está gravada: a próxima rodada a aplica.
            Err(error) => tracing::warn!(code = "codex_personal_hooks_round", %error, "a escolha foi gravada, mas a integração não começou"),
        }
    }
    match tokio::task::spawn_blocking(move || list(&home)).await {
        Ok(Ok(hooks)) => crate::session_write::json_response(StatusCode::OK, json!({"hooks": hooks})),
        failed => {
            tracing::warn!(code = "codex_personal_hooks_read", failed = ?failed.map(|read| read.map(|hooks| hooks.len())), "hooks pessoais ilegíveis");
            crate::http_cors::internal_error()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(home: &Path) {
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join(".hangar")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"},
                {"type": "command", "command": "\"/h/.hangar/bin/hangar-hooks\" guard-tmux"}]},
                {"matcher": "Read", "hooks": [{"type": "command", "command": "python3 read.py"}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "bip"}]}],
            "PostToolUse": [{"matcher": "Write|Edit", "hooks": [{"type": "command", "command": "nag"}]}],
        }}).to_string()).unwrap();
    }

    #[test]
    fn nothing_goes_until_it_is_turned_on_and_the_hangar_hooks_never_appear() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        settings(home);
        let hooks = list(home).unwrap();
        let by = |command: &str| hooks.iter().find(|hook| hook["command"] == command).unwrap();
        assert_eq!(hooks.len(), 4);
        assert!(hooks.iter().all(|hook| hook["enabled"] == false));
        assert_eq!((by("rtk hook claude")["reason"].clone(), by("nag")["reason"].clone()), (Value::Null, Value::Null));
        assert_eq!((by("python3 read.py")["reason"].clone(), by("bip")["reason"].clone()), (json!("tool"), json!("event")));
        assert_eq!(name("python3 ~/.claude/hooks/resposta-pt.py || exit 0"), "resposta-pt.py");
        assert_eq!((name("rtk hook claude"), name("\"/h/bash-gate\"")), ("rtk hook claude".into(), "bash-gate".into()));
        let source: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude/settings.json")).unwrap()).unwrap();
        assert_eq!(filter(&source["hooks"], &enabled(home).unwrap()), json!({}));

        let rtk = by("rtk hook claude")["id"].as_str().unwrap().to_owned();
        assert!(set(home, &rtk, true).unwrap());
        assert_eq!(filter(&source["hooks"], &enabled(home).unwrap()),
            json!({"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"}]}]}));
        assert!(!set(home, "desconhecido", true).unwrap());
        assert!(set(home, &rtk, false).unwrap());
        assert!(enabled(home).unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_choice_is_an_error_not_an_empty_list() {
        let root = tempfile::tempdir().unwrap();
        settings(root.path());
        std::fs::write(path(root.path()), "{").unwrap();
        assert!(enabled(root.path()).is_err());
    }
}
