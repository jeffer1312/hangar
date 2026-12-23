//! Gate mecânico de verificação no hook `Stop` para Claude Code, Codex e Antigravity (`agy`).
//! Só dispara quando o Beta "Nova coordenação" está ligado, o último turno reagiu a um retorno
//! `[de: <filha>] [filha]` com afirmação técnica, o assistente encerra sem `[coord-interno]`,
//! sem corrigir/responder a filha, sem perguntar ao dono e sem nenhuma verificação local real.
use crate::{coord_beta, coord_marker};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub const BLOCK_REASON: &str = "Antes de repassar afirmações técnicas da filha ao dono, verifique em fonte real \
(leia o arquivo, rode o comando/teste ou confira o git/contrato). Se ainda estiver conferindo ou aguardando \
outras filhas, comece a resposta com [coord-interno]; se algo na filha estiver errado ou incompleto, corrija-a \
direto por send ou child_answer.";

const TAIL_BYTES: u64 = 512 * 1024;
const ONCE_DIR: &str = ".coord-stop-once";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HarnessTranscript {
    Claude,
    Codex,
    Antigravity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnEvent {
    User(String),
    Assistant(String),
    ToolCall { name: String, command: Option<String> },
}

/// Normaliza nomes de ferramentas MCP/SDK (`mcp__hangar__session_read`, `default_api:read_file`)
/// para o nome curto em minúsculas.
fn normalize_tool_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let after_colon = trimmed.rsplit_once(':').map_or(trimmed, |(_, tail)| tail);
    let after_mcp = after_colon
        .rsplit_once("__")
        .map_or(after_colon, |(_, tail)| tail);
    after_mcp.to_ascii_lowercase()
}

/// Detecta se o comando de shell apenas aciona `hangar-send` (envio/consulta de sessões),
/// que não conta como verificação de código/fonte real (anti-Goodhart).
fn command_is_hangar_send_only(command: &str) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return true;
    }
    let parts: Vec<&str> = trimmed
        .split([';', '\n'])
        .flat_map(|s| s.split("&&"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return true;
    }
    parts.iter().all(|part| {
        let first = part
            .split_whitespace()
            .find(|tok| !tok.contains('=') && !matches!(*tok, "env" | "command" | "nohup"))
            .unwrap_or_default()
            .trim_matches(['"', '\'']);
        let base = first.rsplit(['/', '\\']).next().unwrap_or(first);
        base.eq_ignore_ascii_case("hangar-send") || base.eq_ignore_ascii_case("hangar-send.exe")
    })
}

fn command_sends_to_child(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    lower.contains("hangar-send")
        && !lower.contains("--list")
        && !lower.contains("--status")
        && !lower.contains("--help")
}

fn is_owner_question_tool(norm: &str) -> bool {
    matches!(norm, "askuserquestion" | "ask_question")
}

fn is_codex_exec_feedback(script: &str) -> bool {
    let lower = script.to_ascii_lowercase();
    lower.contains("tools.send")
        || lower.contains("tools.child_answer")
        || lower.contains("tools.new_session")
        || (lower.contains("hangar-send")
            && (lower.contains("--responder") || lower.contains("--new")))
}

fn is_codex_exec_verification(script: &str) -> bool {
    let lower = script.to_ascii_lowercase();
    if lower.trim().is_empty() {
        return false;
    }
    const ANTI_ONLY: &[&str] = &[
        "session_read",
        "child_status",
        "sessions",
        "hangar-send --list",
        "hangar-send --status",
    ];
    const VERIFY_HINTS: &[&str] = &[
        "read",
        "grep",
        "glob",
        "apply_patch",
        "edit",
        "write",
        "shell",
        "exec_command",
        "run_command",
        "fs.",
        "readfile",
        "git ",
        "cargo ",
        "npm ",
        "vitest",
        "pytest",
        "cat ",
        "rg ",
    ];
    let has_verify = VERIFY_HINTS.iter().any(|h| lower.contains(h));
    if !has_verify {
        return false;
    }
    let only_anti = ANTI_ONLY.iter().any(|a| lower.contains(a))
        && !lower.contains("git ")
        && !lower.contains("cargo ")
        && !lower.contains("vitest")
        && !lower.contains("readfile")
        && !lower.contains("apply_patch")
        && !lower.contains("tools.read")
        && !lower.contains("tools.grep")
        && !lower.contains("tools.shell");
    !only_anti
}

fn is_child_feedback_tool(norm: &str, command: Option<&str>) -> bool {
    if matches!(
        norm,
        "send" | "child_answer" | "new_session" | "interrupt" | "send_message"
    ) {
        return true;
    }
    if norm == "exec" {
        return command.is_some_and(is_codex_exec_feedback);
    }
    if is_shell_tool(norm) {
        return command.is_some_and(command_sends_to_child);
    }
    false
}

fn is_shell_tool(norm: &str) -> bool {
    matches!(
        norm,
        "bash" | "powershell" | "shell" | "exec_command" | "run_command" | "shell_command"
    )
}

/// Ferramentas de verificação local real em Claude Code, Codex e Antigravity.
/// Exclui explicitamente `session_read`, `child_status`, `sessions`, `who_am_i`, `group`, etc.
fn is_real_verification_tool(norm: &str, command: Option<&str>) -> bool {
    if matches!(
        norm,
        "session_read"
            | "sessions"
            | "child_status"
            | "who_am_i"
            | "group"
            | "pair"
            | "unpair"
            | "contract"
            | "accounts"
            | "machines"
            | "remote_list"
            | "remote_status"
            | "remote_read"
            | "update_steps"
            | "todowrite"
            | "manage_subagents"
    ) {
        return false;
    }
    if norm == "exec" {
        return command.is_some_and(is_codex_exec_verification);
    }
    if is_shell_tool(norm) {
        return command.is_some_and(|cmd| !command_is_hangar_send_only(cmd));
    }
    matches!(
        norm,
        "read"
            | "grep"
            | "glob"
            | "read_file"
            | "view_file"
            | "view_file_outline"
            | "view_code_item"
            | "grep_search"
            | "find_by_name"
            | "list_dir"
            | "find_symbol"
            | "find_referencing_symbols"
            | "get_symbols_overview"
            | "search_for_pattern"
            | "find_declaration"
            | "find_implementations"
            | "get_diagnostics_for_file"
            | "read_resource"
            | "read_url_content"
            | "web_search"
            | "search_web"
            | "webfetch"
            | "edit"
            | "write"
            | "multiedit"
            | "notebookedit"
            | "edit_file"
            | "write_file"
            | "write_to_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "apply_patch"
    )
}

/// Avisos de controle gerados pelo próprio `link_return` (não são entrega técnica verificável).
fn is_control_notice(body: &str) -> bool {
    let lower = body.trim_start().to_ascii_lowercase();
    lower.starts_with("pedido esperando o dono:")
        || lower.starts_with("a pergunta (interaction_id ")
        || lower.starts_with("(a resposta não voltou sozinha:")
        || lower.contains("não pôde ser conferida:")
}

/// Heurística conservadora para identificar afirmações técnicas verificáveis no retorno da filha.
pub fn has_technical_claim(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    const CODE_EXTS: &[&str] = &[
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".svelte", ".py", ".go", ".cs", ".pas", ".json",
        ".toml", ".yaml", ".yml", ".sql", ".sh", ".ps1",
    ];
    if CODE_EXTS.iter().any(|ext| lower.contains(ext)) {
        return true;
    }
    const PATH_HINTS: &[&str] = &[
        "crates/", "src/", "packages/", "mobile/", "desktop-native/", "frontend/", "scripts/",
    ];
    if PATH_HINTS.iter().any(|p| lower.contains(p)) {
        return true;
    }
    const KEYWORDS: &[&str] = &[
        "teste", "testes", "test ", "tests ", "passou", "passaram", "falhou", "falharam",
        "compil", "build", "commit", "branch", "diff", "endpoint", "rota ", "/api/",
        "corrigi", "implementei", "alterei", "criei", "removi", "fixed", "passing",
        "cargo ", "vitest", "npm ", "erro ", "error ", "status 200", "status 404", "status 500",
        "função", "metodo", "método", "arquivo", "linha ", "schema", "query",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// Decide sobre os eventos já extraídos se o turno deve ser bloqueado no `Stop`.
/// Retorna `Some(BLOCK_REASON)` para bloquear ou `None` para deixar passar.
pub fn decide_turn(events: &[TurnEvent]) -> Option<&'static str> {
    let last_user_idx = events
        .iter()
        .rposition(|ev| matches!(ev, TurnEvent::User(text) if !text.trim().is_empty()))?;
    let TurnEvent::User(user_text) = &events[last_user_idx] else {
        return None;
    };
    let Some(raw_body) = coord_marker::child_peer_body(user_text) else {
        return None;
    };
    let body = coord_marker::strip_coord_metadata(raw_body);
    if is_control_notice(body) || !has_technical_claim(body) {
        return None;
    }

    let turn = &events[last_user_idx + 1..];
    let last_assistant = turn.iter().rev().find_map(|ev| match ev {
        TurnEvent::Assistant(text) if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    });
    let Some(last_assistant) = last_assistant else {
        return None;
    };
    // A filha abriu este turno: o marcador no fim vale como no começo.
    let settled = coord_marker::settle_trailing_marker(last_assistant, || false);
    if coord_marker::is_internal_reply(settled.as_deref().unwrap_or(last_assistant)) {
        return None;
    }

    for ev in turn {
        if let TurnEvent::ToolCall { name, command } = ev {
            let norm = normalize_tool_name(name);
            if is_owner_question_tool(&norm)
                || is_child_feedback_tool(&norm, command.as_deref())
                || is_real_verification_tool(&norm, command.as_deref())
            {
                return None;
            }
        }
    }

    Some(BLOCK_REASON)
}

fn read_tail_lines(path: &Path) -> Vec<(u64, String)> {
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(size) = file.seek(SeekFrom::End(0)) else {
        return Vec::new();
    };
    let start = size.saturating_sub(TAIL_BYTES);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut raw = Vec::new();
    if file.read_to_end(&mut raw).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut first = true;
    while pos < raw.len() {
        let line_start = pos;
        let line_end = raw[pos..].iter().position(|&b| b == b'\n').map_or(raw.len(), |i| pos + i);
        pos = (line_end + 1).min(raw.len());
        if first && start > 0 {
            first = false;
            continue;
        }
        first = false;
        let slice = raw[line_start..line_end].strip_suffix(b"\r").unwrap_or(&raw[line_start..line_end]);
        out.push((start + line_start as u64, String::from_utf8_lossy(slice).into_owned()));
    }
    out
}

fn extract_command_arg(input: &Value) -> Option<String> {
    for key in ["command", "CommandLine", "cmd", "script"] {
        match input.get(key) {
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.clone()),
            Some(Value::Array(items)) => {
                let parts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                if !parts.is_empty() {
                    return Some(parts.join(" "));
                }
            }
            _ => {}
        }
    }
    None
}

fn is_codex_context_wrapper(text: &str) -> bool {
    let trimmed = text.trim_start();
    const WRAPPERS: &[&str] = &[
        "<environment_context>",
        "<skill>",
        "<hook_prompt>",
        "<turn_aborted>",
        "<INSTRUCTIONS>",
        "<permissions instructions>",
        "<collaboration_mode>",
        "<app-context>",
    ];
    WRAPPERS.iter().any(|w| trimmed.starts_with(w))
}

fn parse_claude_line(val: &Value, out: &mut Vec<TurnEvent>) {
    if val.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let Some(kind) = val.get("type").and_then(Value::as_str) else {
        return;
    };
    let content = &val["message"]["content"];
    match kind {
        "user" => {
            if val.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
                return;
            }
            let is_peer_origin = val["origin"]["kind"].as_str() == Some("peer");
            if val.get("isMeta").and_then(Value::as_bool) == Some(true) && !is_peer_origin {
                return;
            }
            if let Some(text) = content.as_str() {
                if !text.trim().is_empty() {
                    out.push(TurnEvent::User(text.to_owned()));
                }
            } else if let Some(blocks) = content.as_array() {
                if blocks
                    .iter()
                    .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                {
                    return;
                }
                let mut texts = Vec::new();
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(t) = block.get("text").and_then(Value::as_str)
                    {
                        texts.push(t);
                    }
                }
                let joined = texts.join("\n");
                if !joined.trim().is_empty() {
                    out.push(TurnEvent::User(joined));
                }
            } else if is_peer_origin
                && let Some(body) = val["origin"]["body"].as_str()
                && !body.trim().is_empty()
            {
                out.push(TurnEvent::User(body.to_owned()));
            }
        }
        "assistant" => {
            if let Some(blocks) = content.as_array() {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(t) = block.get("text").and_then(Value::as_str)
                                && !t.trim().is_empty()
                            {
                                out.push(TurnEvent::Assistant(t.to_owned()));
                            }
                        }
                        Some("tool_use") => {
                            if let Some(name) = block.get("name").and_then(Value::as_str) {
                                let command = extract_command_arg(&block["input"]);
                                out.push(TurnEvent::ToolCall {
                                    name: name.to_owned(),
                                    command,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

fn parse_codex_line(val: &Value, out: &mut Vec<TurnEvent>) {
    if val.get("type").and_then(Value::as_str) != Some("response_item") {
        return;
    }
    let payload = &val["payload"];
    match payload.get("type").and_then(Value::as_str) {
        Some("message") => {
            let role = payload.get("role").and_then(Value::as_str).unwrap_or_default();
            let mut texts = Vec::new();
            if let Some(items) = payload.get("content").and_then(Value::as_array) {
                for item in items {
                    if let Some(t) = item.get("text").and_then(Value::as_str) {
                        texts.push(t);
                    }
                }
            }
            let joined = texts.join("\n");
            if joined.trim().is_empty() {
                return;
            }
            match role {
                "user" if !is_codex_context_wrapper(&joined) => out.push(TurnEvent::User(joined)),
                "assistant" => out.push(TurnEvent::Assistant(joined)),
                _ => {}
            }
        }
        Some("function_call") => {
            if let Some(name) = payload.get("name").and_then(Value::as_str) {
                let parsed_args = payload
                    .get("arguments")
                    .and_then(Value::as_str)
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .unwrap_or(Value::Null);
                let command = extract_command_arg(&parsed_args);
                out.push(TurnEvent::ToolCall {
                    name: name.to_owned(),
                    command,
                });
            }
        }
        Some("custom_tool_call") => {
            if let Some(name) = payload.get("name").and_then(Value::as_str) {
                let command = payload
                    .get("input")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                out.push(TurnEvent::ToolCall {
                    name: name.to_owned(),
                    command,
                });
            }
        }
        _ => {}
    }
}

fn strip_user_request_wrapper(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some(start) = trimmed.find("<USER_REQUEST>") {
        let after = &trimmed[start + "<USER_REQUEST>".len()..];
        if let Some(end) = after.find("</USER_REQUEST>") {
            return after[..end].trim();
        }
    }
    trimmed
}

fn parse_antigravity_line(val: &Value, out: &mut Vec<TurnEvent>) {
    match val.get("type").and_then(Value::as_str) {
        Some("USER_INPUT") => {
            if let Some(content) = val.get("content").and_then(Value::as_str) {
                let text = strip_user_request_wrapper(content);
                if !text.is_empty() {
                    out.push(TurnEvent::User(text.to_owned()));
                }
            }
        }
        Some("PLANNER_RESPONSE") => {
            if let Some(calls) = val.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    if let Some(raw_name) = call.get("name").and_then(Value::as_str) {
                        let args = &call["args"];
                        let (name, cmd_args) = if raw_name == "call_mcp_tool"
                            && let Some(tool) = args.get("ToolName").and_then(Value::as_str)
                        {
                            (tool.to_owned(), &args["Arguments"])
                        } else {
                            (raw_name.to_owned(), args)
                        };
                        let command = extract_command_arg(cmd_args);
                        out.push(TurnEvent::ToolCall { name, command });
                    }
                }
            }
            if let Some(content) = val.get("content").and_then(Value::as_str)
                && !content.trim().is_empty()
            {
                out.push(TurnEvent::Assistant(content.to_owned()));
            }
        }
        _ => {}
    }
}

fn parse_tail_with_offsets(harness: HarnessTranscript, path: &Path) -> Vec<(u64, TurnEvent)> {
    let mut out = Vec::new();
    for (offset, line) in read_tail_lines(path) {
        let Ok(val) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let mut parsed = Vec::new();
        match harness {
            HarnessTranscript::Claude => parse_claude_line(&val, &mut parsed),
            HarnessTranscript::Codex => parse_codex_line(&val, &mut parsed),
            HarnessTranscript::Antigravity => parse_antigravity_line(&val, &mut parsed),
        }
        for ev in parsed {
            out.push((offset, ev));
        }
    }
    out
}

/// Lê a cauda do transcript do harness e extrai os eventos mínimos para o gate de verificação.
pub fn parse_tail(harness: HarnessTranscript, path: &Path) -> Vec<TurnEvent> {
    parse_tail_with_offsets(harness, path)
        .into_iter()
        .map(|(_, ev)| ev)
        .collect()
}

fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn sanitize_key(key: &str) -> String {
    let clean: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
        .take(96)
        .collect();
    if clean.is_empty() { "unknown".to_owned() } else { clean }
}

fn already_blocked_once(home: &Path, session_key: &str, fingerprint: &str) -> std::io::Result<bool> {
    let path = home
        .join(".hangar")
        .join(ONCE_DIR)
        .join(format!("{}.txt", sanitize_key(session_key)));
    match hangar_core::fs::read_replaced_to_string(&path) {
        Ok(content) => Ok(content.trim() == fingerprint),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn record_blocked_once(home: &Path, session_key: &str, fingerprint: &str) -> std::io::Result<()> {
    let dir = home.join(".hangar").join(ONCE_DIR);
    fs::create_dir_all(&dir)?;
    hangar_core::fs::atomic_write(
        &dir.join(format!("{}.txt", sanitize_key(session_key))),
        fingerprint.as_bytes(),
    )
}

/// Ponto de entrada único dos hooks `Stop` (Claude, Codex e Antigravity).
/// Garante: Beta ligado, sem loop (`stop_hook_active` + trava por turno), fail-open em qualquer erro de E/S.
pub fn check_stop(
    home: &Path,
    harness: HarnessTranscript,
    session_key: &str,
    transcript_path: Option<&Path>,
    stop_hook_active: bool,
) -> Option<&'static str> {
    if stop_hook_active || !coord_beta::is_enabled(home) {
        return None;
    }
    let transcript = transcript_path?;
    let located = parse_tail_with_offsets(harness, transcript);
    let events: Vec<TurnEvent> = located.iter().map(|(_, ev)| ev.clone()).collect();
    let reason = decide_turn(&events)?;
    let (line_offset, last_user) = located.iter().rev().find_map(|(offset, ev)| match ev {
        TurnEvent::User(text) if !text.trim().is_empty() => Some((*offset, text.as_str())),
        _ => None,
    })?;
    let fingerprint = fnv1a_hex(&format!("{line_offset}:{last_user}"));
    match already_blocked_once(home, session_key, &fingerprint) {
        Ok(true) | Err(_) => return None,
        Ok(false) => {}
    }
    if record_blocked_once(home, session_key, &fingerprint).is_err() {
        return None;
    }
    Some(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn blocks_unverified_technical_echo_and_ignores_anti_goodhart_tools() {
        let events = vec![
            TurnEvent::User("[de: dev-api] [filha] Alterei src/routes.rs e todos os testes passaram.".into()),
            TurnEvent::ToolCall { name: "mcp__hangar__session_read".into(), command: None },
            TurnEvent::ToolCall { name: "child_status".into(), command: None },
            TurnEvent::ToolCall { name: "Bash".into(), command: Some("hangar-send --list".into()) },
            TurnEvent::Assistant("Pronto, a filha alterou src/routes.rs e passou tudo!".into()),
        ];
        assert_eq!(decide_turn(&events), Some(BLOCK_REASON));
    }

    #[test]
    fn allows_when_verified_or_internal_or_correcting_child_or_asking_owner() {
        let child_msg = TurnEvent::User("[de: dev-api] [filha] Corrigi crates/server/src/lib.rs e o build passou.".into());

        // Verificou com Read
        assert_eq!(
            decide_turn(&[
                child_msg.clone(),
                TurnEvent::ToolCall { name: "Read".into(), command: None },
                TurnEvent::Assistant("Conferi o arquivo, tudo certo.".into()),
            ]),
            None
        );
        // Verificou com run_command (agy)
        assert_eq!(
            decide_turn(&[
                child_msg.clone(),
                TurnEvent::ToolCall { name: "run_command".into(), command: Some("git diff --stat".into()) },
                TurnEvent::Assistant("Conferi o diff.".into()),
            ]),
            None
        );
        // Respondeu com [coord-interno]
        assert_eq!(
            decide_turn(&[
                child_msg.clone(),
                TurnEvent::Assistant("[coord-interno] aguardando irmã".into()),
            ]),
            None
        );
        // Corrigiu a filha via send
        assert_eq!(
            decide_turn(&[
                child_msg.clone(),
                TurnEvent::ToolCall { name: "mcp__hangar__send".into(), command: None },
                TurnEvent::Assistant("Pedi para a filha ajustar.".into()),
            ]),
            None
        );
        // Perguntou ao dono
        assert_eq!(
            decide_turn(&[
                child_msg,
                TurnEvent::ToolCall { name: "AskUserQuestion".into(), command: None },
                TurnEvent::Assistant("Qual opção prefere?".into()),
            ]),
            None
        );
    }

    #[test]
    fn allows_owner_turns_and_non_technical_child_turns() {
        assert_eq!(
            decide_turn(&[
                TurnEvent::User("Me explica como funciona crates/server/src/lib.rs".into()),
                TurnEvent::Assistant("Funciona assim.".into()),
            ]),
            None
        );
        assert_eq!(
            decide_turn(&[
                TurnEvent::User("[de: dev-api] [filha] Entendido, obrigado!".into()),
                TurnEvent::Assistant("Combinado.".into()),
            ]),
            None
        );
    }

    #[test]
    fn check_stop_works_across_claude_codex_and_antigravity_and_never_loops() {
        let home = tempfile::tempdir().unwrap();
        coord_beta::write(home.path(), true).unwrap();

        // 1. Claude JSONL
        let claude = home.path().join("claude.jsonl");
        fs::write(
            &claude,
            format!(
                "{}\n{}\n",
                json!({"type":"user","message":{"content":"[de: f1] [filha] Corrigi src/a.rs e cargo test passou"}}),
                json!({"type":"assistant","message":{"content":[{"type":"text","text":"Pronto, tudo corrigido!"}]}}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Claude, "s-claude", Some(&claude), false).is_some());
        // Segunda tentativa no mesmo turno nunca entra em loop mesmo se stop_hook_active vier false.
        assert!(check_stop(home.path(), HarnessTranscript::Claude, "s-claude", Some(&claude), false).is_none());

        // 2. Codex rollout JSONL
        let codex = home.path().join("codex.jsonl");
        fs::write(
            &codex,
            format!(
                "{}\n{}\n",
                json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"[de: f2] [filha] Atualizei packages/core/src/api.ts e vitest passou"}]}}),
                json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Feito pela filha!"}]}}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Codex, "s-codex", Some(&codex), false).is_some());
        assert!(check_stop(home.path(), HarnessTranscript::Codex, "s-codex", Some(&codex), true).is_none());

        // 3. Antigravity transcript.jsonl
        let agy = home.path().join("agy.jsonl");
        fs::write(
            &agy,
            format!(
                "{}\n{}\n",
                json!({"type":"USER_INPUT","content":"<USER_REQUEST>\n[de: f3] [filha] Rota /api/foo implementada em crates/a.rs\n</USER_REQUEST>"}),
                json!({"type":"PLANNER_RESPONSE","content":"A rota foi implementada!"}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Antigravity, "s-agy", Some(&agy), false).is_some());
        assert!(check_stop(home.path(), HarnessTranscript::Antigravity, "s-agy", Some(&agy), false).is_none());

        // Beta desligado nunca bloqueia.
        coord_beta::write(home.path(), false).unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Antigravity, "s-agy-2", Some(&agy), false).is_none());
    }

    #[test]
    fn handles_real_agy_metadata_mcp_codex_array_claude_tool_result_and_control_notices() {
        let home = tempfile::tempdir().unwrap();
        coord_beta::write(home.path(), true).unwrap();

        // 1. Antigravity real com <ADDITIONAL_METADATA> após </USER_REQUEST> dispara o gate.
        let agy_meta = home.path().join("agy-meta.jsonl");
        fs::write(
            &agy_meta,
            format!(
                "{}\n{}\n",
                json!({"type":"USER_INPUT","content":"<USER_REQUEST>\n[de: f1] [filha] Editei src/a.rs e passou\n</USER_REQUEST>\n<ADDITIONAL_METADATA>ok</ADDITIONAL_METADATA>"}),
                json!({"type":"PLANNER_RESPONSE","content":"Tudo pronto!"}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Antigravity, "s-agy-meta", Some(&agy_meta), false).is_some());

        // 2. Antigravity com call_mcp_tool(send) libera sem falso bloqueio.
        let agy_mcp = home.path().join("agy-mcp.jsonl");
        fs::write(
            &agy_mcp,
            format!(
                "{}\n{}\n",
                json!({"type":"USER_INPUT","content":"<USER_REQUEST>\n[de: f1] [filha] Editei src/a.rs\n</USER_REQUEST>\n<ADDITIONAL_METADATA>ok</ADDITIONAL_METADATA>"}),
                json!({"type":"PLANNER_RESPONSE","tool_calls":[{"name":"call_mcp_tool","args":{"ToolName":"send","Arguments":{"session":"f1","message":"ajusta"}}}],"content":"Pedi ajuste."}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Antigravity, "s-agy-mcp", Some(&agy_mcp), false).is_none());

        // 3. Codex com <environment_context> após [filha] não burla o gate; shell com array libera.
        let codex_wrap = home.path().join("codex-wrap.jsonl");
        fs::write(
            &codex_wrap,
            format!(
                "{}\n{}\n{}\n",
                json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"[de: f1] [filha] Editei src/a.rs"}]}}),
                json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>cwd=/tmp</environment_context>"}]}}),
                json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Feito!"}]}}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Codex, "s-codex-wrap", Some(&codex_wrap), false).is_some());

        let codex_arr = home.path().join("codex-arr.jsonl");
        fs::write(
            &codex_arr,
            format!(
                "{}\n{}\n{}\n",
                json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"[de: f1] [filha] Editei src/a.rs"}]}}),
                json!({"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"git diff\"]}"}}),
                json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Conferido!"}]}}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Codex, "s-codex-arr", Some(&codex_arr), false).is_none());

        // 4. Claude com tool_result + text (<system-reminder>) não burla o gate.
        let claude_tr = home.path().join("claude-tr.jsonl");
        fs::write(
            &claude_tr,
            format!(
                "{}\n{}\n{}\n{}\n",
                json!({"type":"user","message":{"content":"[de: f1] [filha] Corrigi src/a.rs"}}),
                json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__hangar__session_read","input":{}}]}}),
                json!({"type":"user","message":{"content":[{"type":"tool_result","content":"ok"},{"type":"text","text":"<system-reminder>lembrete</system-reminder>"}]}}),
                json!({"type":"assistant","message":{"content":[{"type":"text","text":"Tudo pronto!"}]}}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Claude, "s-claude-tr", Some(&claude_tr), false).is_some());

        // 5. Avisos de controle de link_return não sofrem falso bloqueio.
        assert_eq!(
            decide_turn(&[
                TurnEvent::User("[de: f1] [filha] pedido esperando o dono: editar src/a.rs".into()),
                TurnEvent::Assistant("Aprove a permissão na filha f1.".into()),
            ]),
            None
        );
        assert_eq!(
            decide_turn(&[
                TurnEvent::User("[de: f1] [filha] a pergunta (interaction_id q1) foi respondida pelo dono na filha: use src/b.rs. Não responda nem repita.".into()),
                TurnEvent::Assistant("Ok.".into()),
            ]),
            None
        );

        // 6. Bloco injetado [regras de coordenação] não dispara falso positivo em retorno não técnico.
        assert_eq!(
            decide_turn(&[
                TurnEvent::User(format!(
                    "[de: f1] [filha] Entendido, vou começar.\n\n{}\n[coord: nenhuma outra filha ativa aqui]",
                    coord_marker::coordinator_rules_text()
                )),
                TurnEvent::Assistant("Combinado.".into()),
            ]),
            None
        );

        // 7. Claude isMeta / isSidechain após [filha] não burlam o gate.
        let claude_meta = home.path().join("claude-meta.jsonl");
        fs::write(
            &claude_meta,
            format!(
                "{}\n{}\n{}\n{}\n",
                json!({"type":"user","message":{"content":"[de: f1] [filha] Corrigi src/a.rs"}}),
                json!({"type":"user","isMeta":true,"message":{"content":"<local-command-caveat>x</local-command-caveat>"}}),
                json!({"type":"user","isSidechain":true,"message":{"content":"subagente"}}),
                json!({"type":"assistant","message":{"content":[{"type":"text","text":"Tudo pronto!"}]}}),
            ),
        )
        .unwrap();
        assert!(check_stop(home.path(), HarnessTranscript::Claude, "s-claude-meta", Some(&claude_meta), false).is_some());

        // 8. Recado direto [filha-recado] com afirmação técnica também exige verificação real.
        assert!(decide_turn(&[
            TurnEvent::User("[de: PM-21228-web] [filha-recado] ANDAMENTO W1 entregue no commit 6057c794e".into()),
            TurnEvent::Assistant("O web entregou a W1, tudo conferido.".into()),
        ])
        .is_some());
    }
}
