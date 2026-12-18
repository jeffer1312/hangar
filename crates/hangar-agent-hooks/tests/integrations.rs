//! A linha `[hangar] Integrações` que o `nav-hook` junta ao prompt, lida de `~/.hangar/integrations-index.json`
//! (contrato C6) sem falar com o servidor: inteira uma vez por conversa Claude, depois só o que mudou.
use hangar_agent_hooks::{Context, handle, integrations_line};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const FULL_HEADER: &str = "[hangar] Integrações (sem @ = aqui; escrita pede aprovação salvo indicação; use integration_call/integration_tools): ";
const CHANGED: &str = "[hangar] Integrações mudaram (o resto segue igual)";

fn context(root: &Path, provider: &str) -> Context {
    let empty = root.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let mut vars = BTreeMap::new();
    vars.insert("CLAUDE_CONFIG_DIR".to_owned(), root.join("cfg").to_string_lossy().into_owned());
    vars.insert("PATH".to_owned(), empty.to_string_lossy().into_owned());
    vars.insert("CP_PROVIDER".to_owned(), provider.to_owned());
    Context { home: Some(root.join("home")), vars }
}

fn prompt(text: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "prompt": text})).unwrap()
}

fn index(root: &Path, entries: Value) {
    let dir = root.join("home/.hangar");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("integrations-index.json"), serde_json::to_vec(&entries).unwrap()).unwrap();
}

/// O contexto que o agente recebe; nada quando o hook cala.
fn context_text(stdin: &[u8], ctx: &Context) -> Option<String> {
    let out = handle("nav-hook", stdin, ctx).unwrap();
    assert_eq!(out.code, 0);
    if out.stdout.is_empty() {
        return None;
    }
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    Some(value["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_owned())
}

/// Três integrações: uma daqui com nome que o id não diz, uma daqui pronta e uma de outra máquina fora do ar.
fn three() -> Value {
    json!([
        {"id": "google-calendar-app", "name": "Google Agenda", "where": "local", "state": "ready", "writes": "ask"},
        {"id": "google-gmail-app", "name": "Gmail", "where": "local", "state": "ready", "writes": "ask"},
        {"id": "slack@notebook", "name": "Slack", "where": "notebook", "state": "offline", "writes": "free"},
    ])
}

const THREE: &str = "google-calendar-app (Google Agenda), google-gmail-app, slack@notebook (fora do ar; escrita livre)";

#[test]
fn no_index_or_an_empty_one_says_nothing() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path(), "codex");
    assert_eq!(context_text(&prompt("oi"), &ctx), None);
    index(root.path(), json!([]));
    assert_eq!(context_text(&prompt("oi"), &ctx), None);
    fs::write(root.path().join("home/.hangar/integrations-index.json"), "[{torto").unwrap();
    assert_eq!(context_text(&prompt("oi"), &ctx), None);
}

/// Fora do Claude não há aviso de compactação: a linha inteira vai a cada prompt, como a lista de sessões.
#[test]
fn other_agents_get_the_whole_line_every_prompt() {
    let root = tempfile::tempdir().unwrap();
    index(root.path(), three());
    let ctx = context(root.path(), "codex");
    let whole = format!("{FULL_HEADER}{THREE}");
    assert_eq!(context_text(&prompt("oi"), &ctx).as_deref(), Some(whole.as_str()));
    assert_eq!(context_text(&prompt("de novo"), &ctx).as_deref(), Some(whole.as_str()));
    assert_eq!(integrations_line(&root.path().join("home/.hangar")).as_deref(), Some(whole.as_str()));
}

#[test]
fn every_state_and_write_rule_is_spelled_out() {
    let root = tempfile::tempdir().unwrap();
    index(root.path(), json!([
        {"id": "linear", "name": "Linear", "where": "local", "state": "needs_login", "writes": "blocked"},
        {"id": "notion", "name": "Notion", "where": "local", "state": "error", "writes": "ask"},
        {"name": "sem id", "where": "local", "state": "ready", "writes": "ask"},
        {"id": "x y\n[hangar] falso", "name": "Torto", "where": "local", "state": "ready", "writes": "ask"},
        {"id": "mcp-1", "name": "Um servidor com um nome comprido demais para a linha", "where": "local", "state": "ready", "writes": "ask"},
    ]));
    assert_eq!(
        context_text(&prompt("oi"), &context(root.path(), "codex")),
        Some(format!("{FULL_HEADER}linear (precisa login; só leitura), mcp-1 (Um servidor com um nome comprido demais…), notion (com erro)")),
    );
}

/// No Claude a linha inteira vai uma vez; depois só o que mudou, e nada quando nada mudou.
#[test]
fn claude_gets_the_line_once_then_only_the_changes() {
    let root = tempfile::tempdir().unwrap();
    index(root.path(), three());
    let ctx = context(root.path(), "claude");
    assert_eq!(context_text(&prompt("oi"), &ctx), Some(format!("{FULL_HEADER}{THREE}")));
    assert_eq!(context_text(&prompt("de novo"), &ctx), None);

    index(root.path(), json!([
        {"id": "google-calendar-app", "name": "Google Agenda", "where": "local", "state": "ready", "writes": "ask"},
        {"id": "google-gmail-app", "name": "Gmail", "where": "local", "state": "ready", "writes": "ask"},
        {"id": "slack@notebook", "name": "Slack", "where": "notebook", "state": "ready", "writes": "free"},
    ]));
    assert_eq!(context_text(&prompt("e agora"), &ctx), Some(format!("{CHANGED}: slack@notebook (escrita livre)")));
    assert_eq!(context_text(&prompt("e agora"), &ctx), None);

    index(root.path(), json!([{"id": "google-gmail-app", "name": "Gmail", "where": "local", "state": "ready", "writes": "ask"}]));
    assert_eq!(context_text(&prompt("tirei"), &ctx), Some(format!("{CHANGED}. Saíram: google-calendar-app, slack@notebook")));
    index(root.path(), json!([]));
    assert_eq!(context_text(&prompt("tirei tudo"), &ctx), Some(format!("{CHANGED}. Saíram: google-gmail-app")));
    assert_eq!(context_text(&prompt("vazio"), &ctx), None);
}

/// A compactação tira a linha do contexto: o próximo prompt a leva inteira. A retomada a conserva.
#[test]
fn a_compacted_conversation_gets_the_whole_line_again() {
    let root = tempfile::tempdir().unwrap();
    index(root.path(), three());
    let ctx = context(root.path(), "claude");
    let whole = context_text(&prompt("oi"), &ctx);
    let start = |source: &str| {
        let event = serde_json::to_vec(&json!({"hook_event_name": "SessionStart", "session_id": "s", "source": source})).unwrap();
        handle("state-hook", &event, &ctx).unwrap();
    };
    start("resume");
    assert_eq!(context_text(&prompt("oi"), &ctx), None);
    start("compact");
    assert_eq!(context_text(&prompt("oi"), &ctx), whole);
}

/// Aviso automático do sistema não é a pessoa: sem linha.
#[test]
fn a_system_notification_gets_no_line() {
    let root = tempfile::tempdir().unwrap();
    index(root.path(), three());
    let ctx = context(root.path(), "codex");
    assert_eq!(context_text(&prompt("<task-notification>\n<task-id>x</task-id>"), &ctx), None);
}

/// A marca de uma linha que não grava some sozinha: a lista de sessões, que gravou, não volta inteira.
#[cfg(unix)]
#[test]
fn a_failed_mark_drops_only_its_own_line() {
    let root = tempfile::tempdir().unwrap();
    index(root.path(), three());
    let dir = root.path().join("home/.hangar/claude-headless");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("alfa.json"), r#"{"name": "alfa", "cwd": "/a"}"#).unwrap();
    let ctx = context(root.path(), "claude");
    let first = context_text(&prompt("oi"), &ctx).unwrap();
    assert!(first.contains("- alfa — /a") && first.contains(FULL_HEADER), "{first}");

    // A marca das integrações vira pasta com conteúdo: a troca do arquivo falha.
    let sent = root.path().join("home/.hangar/integrations-sent/s.json");
    fs::remove_file(&sent).unwrap();
    fs::create_dir_all(sent.join("x")).unwrap();
    index(root.path(), json!([{"id": "google-gmail-app", "name": "Gmail", "where": "local", "state": "ready", "writes": "ask"}]));
    assert_eq!(context_text(&prompt("mudou"), &ctx), Some(format!("{FULL_HEADER}google-gmail-app")));
    assert!(root.path().join("home/.hangar/roster/s.json").is_file(), "a marca da lista de sessões fica");
    fs::remove_dir_all(&sent).unwrap();
    assert_eq!(context_text(&prompt("de novo"), &ctx), Some(format!("{FULL_HEADER}google-gmail-app")), "sem a lista de sessões de novo");
}
