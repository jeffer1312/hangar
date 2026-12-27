//! A ferramenta em uso na linha da lista: fonte por agente e a regra das duas rodadas inteiras.
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use hangar_api::session::{CurrentTool, SessionRow, ToolFamily};
use hangar_runtime::list::current_tool::ToolSource;
use serde_json::{json, Value};

fn row(name: &str, provider: &str, headless: bool, state: &str, jsonl: Option<&Path>) -> SessionRow {
    serde_json::from_value(json!({"name": name, "provider": provider, "headless": headless, "state": state,
        "jsonl": jsonl.map(|p| p.to_str().unwrap())})).unwrap()
}

fn append(path: &Path, lines: &[Value]) {
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    for line in lines { writeln!(file, "{line}").unwrap(); }
}

fn claude_call(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "assistant", "uuid": format!("u-{id}"), "timestamp": "2026-11-30T10:00:00Z",
        "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
}

fn claude_result(id: &str) -> Value {
    json!({"type": "user", "uuid": format!("r-{id}"), "timestamp": "2026-11-30T10:00:01Z",
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}})
}

fn tool(family: ToolFamily, name: &str, target: Option<&str>) -> Option<CurrentTool> {
    Some(CurrentTool { family, name: name.into(), target: target.map(str::to_owned) })
}

fn round(source: &mut ToolSource, rows: &mut [SessionRow], views: Option<&BTreeMap<String, Value>>, whole: bool) -> Vec<Option<CurrentTool>> {
    source.fill(rows, views, whole);
    rows.iter().map(|r| r.current_tool.clone()).collect()
}

#[test]
fn current_tool_enters_the_row_after_two_whole_rounds() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("s.jsonl");
    append(&jsonl, &[claude_call("t1", "Bash", json!({"command": "TOKEN=x cargo build --release"}))]);
    let mut source = ToolSource::default();
    let mut rows = vec![row("s", "claude", false, "working", Some(&jsonl))];
    assert_eq!(round(&mut source, &mut rows, None, true), vec![None], "primeira volta só anota");
    let bash = tool(ToolFamily::Run, "Bash", Some("cargo build"));
    assert_eq!(round(&mut source, &mut rows, None, true), vec![bash.clone()]);
    // Ferramenta nova: a rodada parcial não conta como volta, e a nova espera a segunda rodada inteira.
    append(&jsonl, &[claude_result("t1"), claude_call("t2", "Read", json!({"file_path": "/x/app.rs"}))]);
    assert_eq!(round(&mut source, &mut rows, None, false), vec![None]);
    assert_eq!(round(&mut source, &mut rows, None, true), vec![None]);
    assert_eq!(round(&mut source, &mut rows, None, true), vec![tool(ToolFamily::Read, "Read", Some("app.rs"))]);
    assert_eq!(round(&mut source, &mut rows, None, false), vec![tool(ToolFamily::Read, "Read", Some("app.rs"))], "parcial repete o que já entrou");
    rows[0].state = "idle".into();
    assert_eq!(round(&mut source, &mut rows, None, true), vec![None], "só com working");
}

#[test]
fn current_tool_reads_each_agent_from_its_own_source() {
    let dir = tempfile::tempdir().unwrap();
    let pi = dir.path().join("pi.jsonl");
    append(&pi, &[json!({"type": "message", "id": "m1", "message": {"role": "assistant", "timestamp": 1_800_000_000_000u64,
        "content": [{"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls -la"}}]}})]);
    let answered = dir.path().join("done.jsonl");
    append(&answered, &[claude_call("t1", "Grep", json!({"pattern": "x"})), claude_result("t1")]);
    let mut terminal_agy = row("agy", "antigravity", false, "working", None);
    terminal_agy.current_tool = tool(ToolFamily::Edit, "Edit", Some("main.rs"));
    let mut rows = vec![
        row("pi", "pi", false, "working", Some(&pi)),
        row("done", "claude", false, "working", Some(&answered)),
        row("hl", "claude", true, "working", None),
        row("cx", "codex", false, "working", None),
        row("broken", "codex", true, "working", None),
        terminal_agy,
    ];
    let views: BTreeMap<String, Value> = [
        ("hl".to_owned(), json!({"error": null, "view": {"alive": true, "current_tool": {"family": "agent", "name": "Agent", "target": "Explore"}}})),
        ("cx".to_owned(), json!({"error": null, "view": {"alive": true, "current_tool": {"family": "run", "name": "Bash", "target": "npm test"}}})),
        ("broken".to_owned(), json!({"error": "runtime_falhou", "view": {"alive": true, "current_tool": {"family": "run", "name": "Bash", "target": "x"}}})),
    ].into_iter().collect();
    let mut source = ToolSource::default();
    round(&mut source, &mut rows, Some(&views), true);
    rows[5].current_tool = tool(ToolFamily::Edit, "Edit", Some("main.rs"));
    assert_eq!(round(&mut source, &mut rows, Some(&views), true), vec![
        tool(ToolFamily::Run, "bash", Some("ls")),
        None,
        tool(ToolFamily::Agent, "Agent", Some("Explore")),
        tool(ToolFamily::Run, "Bash", Some("npm test")),
        None,
        tool(ToolFamily::Edit, "Edit", Some("main.rs")),
    ]);
}

#[test]
fn current_tool_call_before_the_tail_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("long.jsonl");
    append(&jsonl, &[claude_call("t1", "Bash", json!({"command": "sleep 999"}))]);
    let filler: Vec<Value> = (0..400).map(|i| json!({"type": "user", "uuid": format!("f{i}"), "timestamp": "2026-11-30T10:00:02Z",
        "message": {"role": "user", "content": "x".repeat(1024)}})).collect();
    append(&jsonl, &filler);
    let mut source = ToolSource::default();
    let mut rows = vec![row("s", "claude", false, "working", Some(&jsonl))];
    round(&mut source, &mut rows, None, true);
    assert_eq!(round(&mut source, &mut rows, None, true), vec![None]);
}
