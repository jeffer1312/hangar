//! Conversa do Antigravity (`agy`): o `transcript_full.jsonl` que o próprio CLI grava, uma linha por passo.
//! O arquivo só cresce e cada linha entra já concluída; a saída de ferramenta (`GENERIC`) não traz o id da
//! chamada e chega na ordem das chamadas da resposta anterior, então o pareamento guarda estado entre linhas.
use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use hangar_api::chat::{ChatEvent, ChatKind};
use regex::Regex;
use serde_json::{Map, Value};

use crate::{event, finish, py};

mod tools;
pub mod voice;

const REQUEST_OPEN: &str = "<USER_REQUEST>";
const REQUEST_CLOSE: &str = "</USER_REQUEST>";
static EXIT_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Command exited with code (-?\d+)").unwrap());
/// O marcador de anexo que o Hangar escreve na mensagem (`📎 imagem: <caminho>`), também em inglês.
static ATTACHMENT_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"📎\s*(?:imagem|arquivo|image|file):\s*\S").unwrap());
static LAUNCH_UNREAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static EXIT_UNREAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Como aparece, nos recados dentro de um subagente, a conversa que o lançou.
pub const MAIN_SENDER: &str = "principal";
const SUBAGENT_CREATED: &str = "Created the following subagent:";
const BACKGROUND_TASK: &str = "Tool is running as a background task with task id: ";
const SUBAGENTS_KILLED: &str = "Successfully killed ";
const FORCE_CANCELLED: &str = "All your subagents and background tasks have been stopped due to user force cancellation";

/// Recado entre conversas do `agy` (relatório de subagente, pedido do principal, fim de tarefa de fundo), dentro de
/// um `SYSTEM_MESSAGE`.
static SUBAGENT_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^The subagent .* with id "([^"]+)" encountered an error"#).unwrap()
});
static MESSAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)\[Message\] timestamp=\S+ sender=(\S+) priority=\S+ content=(.*)").unwrap()
});

struct PendingCall {
    id: String,
    tool: Option<String>,
    killed: Vec<String>,
    /// Subagente alvo de `send_message`: volta a `active_bg` quando o envio é aceito sem erro.
    resumed: Option<String>,
}

/// Pareia saída de ferramenta com a chamada pela ordem. Leitor que começa no meio do arquivo pode ver uma saída
/// sem chamada: ela sai sem `tool_use_id`, nunca ligada à chamada errada.
pub struct AgyStream {
    /// Chamadas da última resposta ainda sem saída, na ordem em que o `agy` entrega os `GENERIC`.
    pending: VecDeque<PendingCall>,
    /// A pasta `brain` e o id desta conversa: dizem se quem manda um recado é subagente dela ou o principal.
    place: Option<(PathBuf, String)>,
    /// Subagentes e tarefas de fundo abertos nesta conversa: encerrados em bloco se houver cancelamento forçado.
    active_bg: Vec<String>,
    /// Corte inicial quando a leitura começou no meio do arquivo: reconstruído sob demanda num cancelamento forçado.
    deferred_bg: Option<(PathBuf, u64)>,
    /// IDs encerrados depois do corte: não voltam ao materializar `deferred_bg`.
    closed_since_defer: HashSet<String>,
    /// `true` quando a leitura começou do byte 0.
    from_start: bool,
}

impl AgyStream {
    /// O leitor de uma conversa conhecida: o caminho do transcript diz qual é a conversa e onde estão os subagentes.
    pub fn for_transcript(path: Option<&Path>) -> Self {
        Self {
            pending: VecDeque::new(),
            place: path.and_then(hangar_antigravity::paths::place_of_transcript),
            active_bg: Vec::new(),
            deferred_bg: None,
            closed_since_defer: HashSet::new(),
            from_start: false,
        }
    }

    pub(crate) fn file_start(&mut self) {
        self.from_start = true;
        self.deferred_bg = None;
        self.closed_since_defer.clear();
    }

    /// Registra o ponto onde a leitura começou no meio do arquivo para reconstruir `active_bg` sob demanda.
    pub(crate) fn defer_seed_bg(&mut self, path: &Path, before: u64) {
        if !self.from_start && before > 0 && self.deferred_bg.is_none() {
            self.deferred_bg = Some((path.to_path_buf(), before));
        }
    }

    fn is_parent(&self, sender: &str) -> bool {
        use hangar_antigravity::paths::subagent_descriptor;
        let mine = self.place.as_ref().and_then(|(brain, me)| subagent_descriptor(brain, me, sender));
        mine.is_none() && self.place.as_ref().is_some_and(|(brain, me)| subagent_descriptor(brain, sender, me).is_some())
    }

    fn track_bg(&mut self, id: &str) {
        self.closed_since_defer.remove(id);
        if !self.active_bg.iter().any(|known| known == id) {
            self.active_bg.push(id.to_owned());
        }
    }

    fn clear_bg(&mut self, id: &str) {
        self.active_bg.retain(|known| known != id);
        if self.deferred_bg.is_some() {
            self.closed_since_defer.insert(id.to_owned());
        }
    }

    fn drain_force_cancelled(&mut self) -> Vec<String> {
        let mut all = Vec::new();
        if let Some((path, before)) = self.deferred_bg.take() {
            for id in scan_active_bg_before(&path, before, self.place.as_ref()) {
                if !self.closed_since_defer.contains(&id) && !self.active_bg.iter().any(|known| known == &id) {
                    all.push(id);
                }
            }
        }
        self.closed_since_defer.clear();
        all.append(&mut self.active_bg);
        all
    }

    fn push_pending_calls(&mut self, step: u64, value: &Value) {
        self.pending.clear();
        for (n, call) in value["tool_calls"].as_array().into_iter().flatten().enumerate() {
            self.pending.push_back(PendingCall {
                id: format!("agy:{step}:{n}"),
                tool: call["name"].as_str().map(str::to_owned),
                killed: killed_subagents(call),
                resumed: resumed_subagent(call),
            });
        }
    }

    /// Semeia a fila de chamadas pendentes e os IDs de fundo abertos a partir de uma linha anterior ao corte de leitura,
    /// sem emitir eventos: garante pareamento dos `GENERIC` e o encerramento em bloco no cancelamento forçado.
    pub fn seed(&mut self, value: &Value) {
        let Some(step) = value["step_index"].as_u64() else { return };
        let content = value["content"].as_str().unwrap_or("");
        match value["type"].as_str() {
            Some("USER_INPUT" | "CHECKPOINT") => self.pending.clear(),
            Some("PLANNER_RESPONSE") => self.push_pending_calls(step, value),
            Some("GENERIC" | "RUN_COMMAND") => {
                let Some(call) = self.pending.pop_front() else { return };
                let failed = value["status"] == "ERROR" || value["exit_code"].as_i64().is_some_and(|code| code != 0);
                if call.tool.as_deref() == Some("invoke_subagent")
                    && let Some(id) = launched_subagent(content)
                {
                    self.track_bg(&id);
                }
                if !failed && let Some(recipient) = call.resumed.as_deref() && !self.is_parent(recipient) {
                    self.track_bg(recipient);
                }
                let count = content.split(SUBAGENTS_KILLED).nth(1)
                    .and_then(|rest| rest.split_whitespace().next())
                    .and_then(|n| n.parse::<usize>().ok());
                if count == Some(call.killed.len()) {
                    for id in &call.killed { self.clear_bg(id); }
                }
                if call.tool.as_deref() == Some("run_command")
                    && let Some((task, _)) = background_task(content)
                {
                    self.track_bg(&task);
                }
            }
            Some("SYSTEM_MESSAGE") => {
                if is_force_cancellation(content) {
                    self.active_bg.clear();
                    self.deferred_bg = None;
                    self.closed_since_defer.clear();
                    return;
                }
                let Some(found) = MESSAGE.captures(content) else { return };
                let sender = &found[1];
                let text = found[2].trim_end().trim_end_matches("</SYSTEM_MESSAGE>").trim();
                if let Some((_, task)) = sender.rsplit_once('/') {
                    if task.starts_with("task-") { self.clear_bg(task); }
                    return;
                }
                if sender == "system" {
                    if let Some(id) = failed_subagent_in(text) { self.clear_bg(&id); }
                    return;
                }
                if hangar_antigravity::paths::valid_conversation_id(sender) && !self.is_parent(sender) {
                    self.clear_bg(sender);
                }
            }
            _ => {}
        }
    }

    pub fn feed(&mut self, value: &Value) -> Vec<ChatEvent> {
        let Some(step) = value["step_index"].as_u64() else { return Vec::new() };
        let ts = value["created_at"].as_str().and_then(|t| py::iso_timestamp(&t.replace('Z', "+00:00")));
        let content = value["content"].as_str().unwrap_or("");
        let mut events = Vec::new();
        match value["type"].as_str() {
            Some("USER_INPUT") => {
                self.pending.clear();
                let mut text = user_request(content);
                if !ATTACHMENT_MARK.is_match(&text) { text = with_media(text, &value["media"], self.place.as_ref()); }
                if !py::strip(&text).is_empty() {
                    events.push(ChatEvent { ts, text: Some(text), ..event(ChatKind::UserMsg, format!("agy:{step}")) });
                }
            }
            Some("PLANNER_RESPONSE") => {
                self.pending.clear();
                if let Some(thinking) = value["thinking"].as_str().map(py::strip).filter(|t| !t.is_empty()) {
                    events.push(ChatEvent { ts, text: Some(thinking.to_owned()),
                        ..event(ChatKind::Thinking, format!("agy:{step}:thinking")) });
                }
                if !py::strip(content).is_empty() {
                    events.push(ChatEvent { ts, text: Some(content.to_owned()), cache_read: value["cache_read_tokens"].as_u64(),
                        ..event(ChatKind::AssistantMsg, format!("agy:{step}")) });
                }
                for (n, call) in value["tool_calls"].as_array().into_iter().flatten().enumerate() {
                    let id = format!("agy:{step}:{n}");
                    self.pending.push_back(PendingCall {
                        id: id.clone(),
                        tool: call["name"].as_str().map(str::to_owned),
                        killed: killed_subagents(call),
                        resumed: resumed_subagent(call),
                    });
                    let (tool_name, tool_input) = match call["name"].as_str() {
                        Some(name) => { let (name, input) = tools::canonical(name, args(&call["args"])); (Some(name), input) }
                        None => (None, args(&call["args"])),
                    };
                    events.push(ChatEvent { ts, tool_name, tool_input: Some(tool_input),
                        tool_use_id: Some(id.clone()), ..event(ChatKind::ToolUse, id) });
                }
            }
            // Versão do agy que grava a saída do comando em passo próprio, com o código de saída.
            Some("GENERIC" | "RUN_COMMAND") => {
                let (call, tool, killed, resumed) = match self.pending.pop_front() {
                    Some(pending) => (Some(pending.id), pending.tool, pending.killed, pending.resumed),
                    None => (None, None, Vec::new(), None),
                };
                let failed = value["status"] == "ERROR" || value["exit_code"].as_i64().is_some_and(|code| code != 0);
                // Só a saída da própria chamada vale: um `cat` de arquivo com o mesmo texto não lança nada.
                let launched = tool.as_deref().filter(|t| *t == "invoke_subagent").and_then(|_| {
                    let launched = launched_subagent(content);
                    // O `agy` mudou o texto da saída: o subagente deixaria de ser acompanhado sem ninguém saber.
                    if launched.is_none() && !content.contains("error") && !LAUNCH_UNREAD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        tracing::warn!(code = "agy_subagent_launch_unread", "saída do invoke_subagent sem o id do subagente");
                    }
                    launched
                });
                if let Some(id) = launched.as_deref() { self.track_bg(id); }
                // SendMessage aceito sem erro reabre o subagente: precisa voltar para o bloco de cancelamento.
                if !failed && let Some(recipient) = resumed.as_deref() && !self.is_parent(recipient) {
                    self.track_bg(recipient);
                }
                let result_text = if tool.as_deref() == Some("call_mcp_tool") {
                    strip_agy_timestamps(content)
                } else {
                    content
                };
                events.push(ChatEvent { ts, tool_use_id: call, result: Some(result_text.to_owned()), is_error: Some(failed),
                    bg_agent_id: launched, ..event(ChatKind::ToolResult, format!("res:agy:{step}")) });
                // Subagente encerrado não manda relatório: o cartão dele fecha aqui.
                // A saída diz quantos saíram, não quais: só fecha quando bate com os pedidos.
                let count = content.split(SUBAGENTS_KILLED).nth(1).and_then(|rest| rest.split_whitespace().next()).and_then(|n| n.parse::<usize>().ok());
                if count == Some(killed.len()) {
                    for (n, id) in killed.iter().enumerate() {
                        self.clear_bg(id);
                        events.push(ChatEvent { ts, ..crate::claude::task_result(format!("agy:{step}:kill:{n}"), id) });
                    }
                }
                // O comando foi para o fundo depois de chamado: os clientes só acompanham um `Bash` de fundo.
                if let Some((task, command)) = tool.as_deref().filter(|t| *t == "run_command").and_then(|_| background_task(content)) {
                    self.track_bg(&task);
                    let id = format!("agy:{step}:bg");
                    let input = Map::from_iter([("command".to_owned(), command.into()), ("run_in_background".to_owned(), true.into())]);
                    events.push(ChatEvent { ts, tool_name: Some("Bash".into()), tool_input: Some(input), tool_use_id: Some(id.clone()),
                        ..event(ChatKind::ToolUse, id.clone()) });
                    events.push(ChatEvent { ts, tool_use_id: Some(id), result: Some(format!("Command running in background with ID: {task}")),
                        is_error: Some(false), ..event(ChatKind::ToolResult, format!("res:agy:{step}:bg")) });
                }
            }
            Some("SYSTEM_MESSAGE") => self.message(step, ts, content, &mut events),
            // O `agy` resumiu a conversa para caber no contexto: o mesmo aviso da compactação do Claude.
            Some("CHECKPOINT") => {
                self.pending.clear();
                events.push(ChatEvent { ts, text: Some("compacted".into()), ..event(ChatKind::Notice, format!("agy:{step}")) });
            }
            _ => {}
        }
        events.iter_mut().for_each(finish);
        events
    }
}

impl AgyStream {
    /// Relatório de subagente vira recado com o nome dele e encerra o subagente; fim de tarefa de fundo encerra o
    /// comando; o pedido do principal, dentro do subagente, vira recado do principal. Os outros avisos ficam fora.
    fn message(&mut self, step: u64, ts: Option<f64>, content: &str, events: &mut Vec<ChatEvent>) {
        if is_force_cancellation(content) {
            for (n, id) in self.drain_force_cancelled().into_iter().enumerate() {
                events.push(ChatEvent { ts, ..crate::claude::task_result(format!("agy:{step}:cancel:{n}"), &id) });
            }
            return;
        }
        let Some(found) = MESSAGE.captures(content) else { return };
        let sender = &found[1];
        let text = found[2].trim_end().trim_end_matches("</SYSTEM_MESSAGE>").trim().to_owned();
        let finish = |id: &str| ChatEvent { ts, ..crate::claude::task_result(format!("agy:{step}:end"), id) };
        if let Some((_, task)) = sender.rsplit_once('/') {
            // O fim traz o código de saída do comando: diferente de zero é falha, sem código fica como antes.
            let code = EXIT_CODE.captures(&text).and_then(|found| found[1].parse::<i64>().ok());
            if code.is_none() && task.starts_with("task-") && !EXIT_UNREAD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!(code = "agy_task_exit_unread", "fim de tarefa de fundo sem o código de saída");
            }
            if task.starts_with("task-") {
                self.clear_bg(task);
                events.push(ChatEvent { is_error: code.map(|code| code != 0), ..finish(task) });
            }
            return;
        }
        // Subagente que morreu (cota, rede) não manda relatório: só o sistema avisa o principal.
        if sender == "system" {
            if let Some(id) = failed_subagent_in(&text) {
                self.clear_bg(&id);
                events.push(ChatEvent { is_error: Some(true), ..finish(&id) });
            }
            return;
        }
        if !hangar_antigravity::paths::valid_conversation_id(sender) { return; }
        use hangar_antigravity::paths::{subagent_descriptor, subagent_name};
        let mine = self.place.as_ref().and_then(|(brain, me)| subagent_descriptor(brain, me, sender));
        // Um subagente meu nunca é meu pai: o segundo arquivo só é lido quando o primeiro não existe.
        let parent = mine.is_none() && self.place.as_ref().is_some_and(|(brain, me)| subagent_descriptor(brain, sender, me).is_some());
        let name = match &mine {
            Some(descriptor) => subagent_name(descriptor).unwrap_or_else(|| "subagente".to_owned()),
            None if parent => MAIN_SENDER.to_owned(),
            None => "subagente".to_owned(),
        };
        if !text.is_empty() {
            // O pedido do principal, dentro do subagente, não é relato.
            let head = if parent { format!("[de: {name}]") } else { format!("[de: {name}] [{}]", hangar_delegation::coord_marker::SUBAGENT_CHANNEL) };
            events.push(ChatEvent { ts, text: Some(format!("{head} {text}")), ..event(ChatKind::UserMsg, format!("agy:{step}")) });
        }
        if !parent {
            self.clear_bg(sender);
            events.push(finish(sender));
        }
    }
}

fn failed_subagent_in(text: &str) -> Option<String> {
    SUBAGENT_FAILED.captures(text).map(|found| found[1].to_owned()).filter(|id| hangar_antigravity::paths::valid_conversation_id(id))
}

/// O subagente que o sistema avisa ter morrido, no `content` de um `SYSTEM_MESSAGE` do principal.
pub fn failed_subagent(content: &str) -> Option<String> {
    let found = MESSAGE.captures(content)?;
    if &found[1] != "system" { return None; }
    failed_subagent_in(found[2].trim())
}

/// Confere o aviso de controle real do `agy` sobre cancelamento forçado, sem confundir com recados
/// de subagentes que apenas citem a frase no corpo.
pub fn is_force_cancellation(content: &str) -> bool {
    if let Some(found) = MESSAGE.captures(content) {
        return &found[1] == "system"
            && found[2].trim().trim_end_matches("</SYSTEM_MESSAGE>").trim().starts_with(FORCE_CANCELLED);
    }
    let trimmed = content.trim();
    let inner = trimmed.strip_prefix("<SYSTEM_MESSAGE>").unwrap_or(trimmed).trim();
    let inner = inner.strip_suffix("</SYSTEM_MESSAGE>").unwrap_or(inner).trim();
    inner.starts_with(FORCE_CANCELLED)
}

/// Reconstrói os IDs de fundo ainda abertos antes de `before` sem republicar eventos antigos.
fn scan_active_bg_before(path: &Path, before: u64, place: Option<&(PathBuf, String)>) -> Vec<String> {
    let Ok(file) = File::open(path) else { return Vec::new() };
    let mut rd = BufReader::new(file);
    let mut prior = AgyStream {
        pending: VecDeque::new(),
        place: place.cloned(),
        active_bg: Vec::new(),
        deferred_bg: None,
        closed_since_defer: HashSet::new(),
        from_start: true,
    };
    let mut at = 0u64;
    let mut raw = Vec::new();
    while at < before {
        raw.clear();
        let n = match rd.read_until(b'\n', &mut raw) {
            Ok(n) if n > 0 && raw.last() == Some(&b'\n') => n as u64,
            _ => break,
        };
        at += n;
        let line = String::from_utf8_lossy(&raw);
        let relevant = !prior.pending.is_empty()
            || line.contains("\"SYSTEM_MESSAGE\"")
            || (line.contains("\"PLANNER_RESPONSE\"")
                && (line.contains("invoke_subagent")
                    || line.contains("run_command")
                    || line.contains("send_message")
                    || line.contains("manage_subagents")));
        if !relevant { continue; }
        if let Some(value) = crate::pyjson::loads_lossless(py::strip(&line)) {
            prior.seed(&value);
        }
    }
    prior.active_bg
}

/// O subagente que uma chamada `send_message` retoma, quando o destinatário é um id de conversa válido.
fn resumed_subagent(call: &Value) -> Option<String> {
    if call["name"] != "send_message" { return None; }
    call["args"]["Recipient"].as_str()
        .filter(|id| hangar_antigravity::paths::valid_conversation_id(id))
        .map(str::to_owned)
}

/// Os subagentes que uma chamada `manage_subagents` com `kill` encerra.
fn killed_subagents(call: &Value) -> Vec<String> {
    let args = &call["args"];
    if call["name"] != "manage_subagents" || args["Action"] != "kill" { return Vec::new(); }
    args["ConversationIds"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .filter(|id| hangar_antigravity::paths::valid_conversation_id(id)).map(str::to_owned).collect()
}

/// A conversa do subagente que a saída do `invoke_subagent` informa (`Created the following subagent: {…}`).
fn launched_subagent(content: &str) -> Option<String> {
    let rest = &content[content.find(SUBAGENT_CREATED)? + SUBAGENT_CREATED.len()..];
    let json = &rest[rest.find('{')?..];
    let value = serde_json::Deserializer::from_str(json).into_iter::<Value>().next()?.ok()?;
    value["conversationId"].as_str().filter(|id| hangar_antigravity::paths::valid_conversation_id(id)).map(str::to_owned)
}

/// `(task-N, comando)` quando o comando foi para o fundo; o id sem a conversa, que os clientes aceitam.
fn background_task(content: &str) -> Option<(String, String)> {
    let rest = &content[content.find(BACKGROUND_TASK)? + BACKGROUND_TASK.len()..];
    let full = rest.split_whitespace().next()?;
    let task = full.rsplit('/').next().filter(|t| t.strip_prefix("task-").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())))?;
    let command = content.lines().find_map(|line| line.strip_prefix("Task Description: ")).unwrap_or(full).trim().to_owned();
    Some((task.to_owned(), command))
}

/// O texto da pessoa vem dentro de `<USER_REQUEST>`, seguido de metadados que o CLI acrescenta (hora, troca de
/// modelo). Sem a marca, o conteúdo inteiro é o pedido.
/// Imagem colada no próprio `agy` só existe no `media` do passo: vira o marcador de anexo que os apps já desenham,
/// com o arquivo da pasta da conversa, que a rota de anexos serve pelo nome. Arquivo de fora dela fica de fora.
fn with_media(text: String, media: &Value, place: Option<&(PathBuf, String)>) -> String {
    let Some(dir) = place.and_then(|(brain, conversation)| hangar_antigravity::paths::uploaded_media_dir(brain, conversation)) else { return text };
    let marks: Vec<String> = media.as_array().into_iter().flatten().filter_map(|item| {
        let path = Path::new(item["uri"].as_str()?);
        let name = path.file_name()?.to_str()?;
        if path.parent() != Some(dir.as_path()) || hangar_antigravity::paths::uploaded_media(&dir, name).is_none() { return None }
        let kind = if item["mime_type"].as_str().is_some_and(|m| m.starts_with("image/")) { "imagem" } else { "arquivo" };
        Some(format!("📎 {kind}: {}", path.display()))
    }).collect();
    match (marks.is_empty(), text.trim_end()) {
        (true, _) => text,
        (false, "") => marks.join(" "),
        (false, caption) => format!("{caption} — {}", marks.join(" ")),
    }
}

fn user_request(content: &str) -> String {
    let Some(start) = content.find(REQUEST_OPEN) else { return content.to_owned() };
    let rest = &content[start + REQUEST_OPEN.len()..];
    let end = rest.find(REQUEST_CLOSE).unwrap_or(rest.len());
    py::strip(&rest[..end]).to_owned()
}

/// O wrapper do `agy` prefixa `Created At: …` e `Completed At: …` antes do JSON devolvido por uma tool MCP.
/// Retirar essas linhas iniciais deixa o JSON puro para o cartão de página (`html_render`) e os demais clientes.
fn strip_agy_timestamps(content: &str) -> &str {
    let mut rest = content;
    loop {
        let Some((line, after)) = rest.split_once('\n') else { break };
        let trimmed = line.trim_end_matches('\r');
        if trimmed.starts_with("Created At: ") || trimmed.starts_with("Completed At: ") {
            rest = after;
        } else {
            break;
        }
    }
    rest
}

/// Mesmo nome e entrada do transcript, para o cliente casar o bloco ao vivo com o definitivo.
pub fn live_tool(name: &str, input: &Value) -> (String, Map<String, Value>) { tools::canonical(name, args(input)) }

/// A ferramenta em curso no rabo de um transcript: a primeira chamada da última resposta que ainda não tem saída, com
/// o nome e a entrada da faixa ao vivo (`live_tool`). As saídas chegam na ordem das chamadas. Só encerra a chamada o
/// passo que a encerra: resposta nova, erro da API ou resumo da conversa; a mensagem que a pessoa manda no meio do turno
/// (a fila da TUI) e o recado do sistema não. `cut`: o rabo começa no meio de uma linha.
pub fn pending_tool(bytes: &[u8], cut: bool) -> Option<(String, Map<String, Value>)> {
    let (mut calls, mut outputs) = (Vec::new(), 0usize);
    for value in tail_steps(bytes, cut) {
        match value["type"].as_str() {
            Some("PLANNER_RESPONSE") => { calls = value["tool_calls"].as_array().cloned().unwrap_or_default(); outputs = 0; }
            Some("GENERIC" | "RUN_COMMAND") => outputs += 1,
            Some("ERROR_MESSAGE" | "CHECKPOINT") => { calls.clear(); outputs = 0; }
            _ => {}
        }
    }
    let call = calls.get(outputs)?;
    Some(live_tool(call["name"].as_str()?, &call["args"]))
}

/// A falha que encerrou o último turno, com o texto do modo sem terminal (`acp::failure_text`): o último `ERROR_MESSAGE`
/// depois do pedido, sem resposta do modelo depois dele. O `agy` grava cada tentativa; a que ele recupera (vem uma
/// resposta depois) não é falha. Quem chama só olha com o turno parado.
pub fn turn_failure(bytes: &[u8], cut: bool) -> Option<String> {
    let mut failure = None;
    for value in tail_steps(bytes, cut) {
        match value["type"].as_str() {
            Some("USER_INPUT" | "PLANNER_RESPONSE") => failure = None,
            Some("ERROR_MESSAGE") => {
                let error = value["error"].as_str().or_else(|| value["content"].as_str()).unwrap_or("").trim();
                // `API error (attempt N): …`: a tentativa não muda o que a pessoa lê.
                let message = error.strip_prefix("API error (attempt ").and_then(|rest| rest.split_once("):")).map_or(error, |(_, m)| m.trim());
                failure = Some(hangar_antigravity::acp::failure_text(message)).filter(|text| !text.is_empty());
            }
            _ => {}
        }
    }
    failure
}

fn tail_steps(bytes: &[u8], cut: bool) -> impl Iterator<Item = Value> + '_ {
    bytes.split(|b| *b == b'\n').enumerate().filter(move |(index, _)| !(cut && *index == 0))
        .filter_map(|(_, line)| serde_json::from_slice::<Value>(line).ok())
}

/// Os argumentos às vezes chegam com o valor em texto JSON (`"\"ls -la\""`): desembrulha só quando o texto
/// inteiro é uma string JSON, senão fica como veio.
fn args(value: &Value) -> Map<String, Value> {
    let Some(map) = value.as_object() else { return Map::new() };
    map.iter().map(|(k, v)| {
        let v = match v.as_str().map(|s| serde_json::from_str::<Value>(s)) {
            Some(Ok(inner @ Value::String(_))) => inner,
            _ => v.clone(),
        };
        (k.clone(), v)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PARENT: &str = "d4260961-71cd-4a60-9ae1-410cae6b046d";
    const SUB: &str = "d5194f5d-0b70-49c7-9c27-566b54db74d5";

    fn real(conversation: &str, from_step: u64) -> Vec<ChatEvent> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-subagent").join(conversation)
            .join(".system_generated/logs/transcript_full.jsonl");
        let mut stream = AgyStream::for_transcript(Some(&path));
        std::fs::read_to_string(&path).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["step_index"].as_u64().is_some_and(|s| s >= from_step))
            .flat_map(|l| stream.feed(&l)).collect()
    }

    /// Imagem colada no próprio `agy`: o `media` do passo vira o marcador de anexo, só com arquivo da pasta da
    /// conversa; a mensagem do Hangar, que já leva o marcador do upload, fica como está.
    #[test]
    fn the_media_of_an_agy_message_becomes_the_attachment_marker() {
        let conversation = "766d6ca7-2496-4abf-9033-ed6799cc5f51";
        let transcript = PathBuf::from(format!("/g/antigravity-cli/brain/{conversation}/.system_generated/logs/transcript_full.jsonl"));
        let mut stream = AgyStream::for_transcript(Some(&transcript));
        let own = format!("/g/antigravity-cli/brain/{conversation}/.user_uploaded/uploaded_media_0_1795949695146.jpg");
        let step = |n: u64, text: &str, media: Value| json!({"step_index": n, "type": "USER_INPUT", "status": "DONE",
            "created_at": "2026-11-29T10:54:55Z", "media": media,
            "content": format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe user has uploaded 1 image(s):\n- {own}\n</ADDITIONAL_METADATA>")});
        let text = |events: Vec<ChatEvent>| events.into_iter().find(|e| e.kind == ChatKind::UserMsg).and_then(|e| e.text);
        let pasted = stream.feed(&step(0, "olha isso", json!([{"mime_type": "image/jpeg", "uri": own},
            {"mime_type": "image/png", "uri": "/etc/outra.png"}])));
        assert_eq!(text(pasted), Some(format!("olha isso — 📎 imagem: {own}")));
        let alone = stream.feed(&step(1, "", json!([{"mime_type": "image/jpeg", "uri": own}])));
        assert_eq!(text(alone), Some(format!("📎 imagem: {own}")));
        let clip = stream.feed(&step(3, "o 📎 da tela", json!([{"mime_type": "image/jpeg", "uri": own}])));
        assert_eq!(text(clip), Some(format!("o 📎 da tela — 📎 imagem: {own}")), "um 📎 solto no texto não é marcador");
        let from_hangar = "legenda — 📎 imagem: /h/.hangar/uploads/p/hangar/1795949692-2a9949.png";
        let sent = stream.feed(&step(2, from_hangar, json!([{"mime_type": "image/jpeg", "uri": own}])));
        assert_eq!(text(sent).as_deref(), Some(from_hangar));
    }

    fn task_end(events: &[ChatEvent], id: &str) -> bool {
        events.iter().any(|e| e.kind == ChatKind::ToolResult && e.tool_use_id.as_deref() == Some(&format!("task:{id}")) && e.result.as_deref() == Some("task-notification"))
    }

    /// Conversa real do `agy`: tarefa de fundo e subagente lançados juntos, relatório e fim da tarefa depois.
    #[test]
    fn a_real_subagent_and_background_task_launch_report_and_finish() {
        let events = real(PARENT, 0);
        let launch = events.iter().find(|e| e.kind == ChatKind::ToolResult && e.bg_agent_id.as_deref() == Some(SUB)).expect("lançamento do subagente");
        let agent = events.iter().find(|e| e.kind == ChatKind::ToolUse && e.tool_use_id == launch.tool_use_id).unwrap();
        assert_eq!((agent.tool_name.as_deref(), agent.tool_input.as_ref().unwrap()["run_in_background"].as_bool()), (Some("Agent"), Some(true)));
        let shell = events.iter().find(|e| e.kind == ChatKind::ToolUse && e.tool_name.as_deref() == Some("Bash")
            && e.tool_input.as_ref().is_some_and(|i| i.get("run_in_background") == Some(&Value::Bool(true)))).expect("comando de fundo");
        assert_eq!(shell.tool_input.as_ref().unwrap()["command"], "sleep 20; echo pronto");
        assert!(events.iter().any(|e| e.kind == ChatKind::ToolResult && e.tool_use_id == shell.tool_use_id
            && e.result.as_deref() == Some("Command running in background with ID: task-5")));
        let report = events.iter().find(|e| e.kind == ChatKind::UserMsg && e.text.as_deref().is_some_and(|t| t.starts_with("[de: Directory Lister] [subagente] "))).expect("relatório");
        assert!(!report.text.as_deref().unwrap().contains("SYSTEM_MESSAGE"));
        assert!(task_end(&events, SUB) && task_end(&events, "task-5"));
        let ids: std::collections::HashSet<_> = events.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids.len(), events.len(), "ids repetidos");
    }

    /// Subagente encerrado pelo principal (`manage_subagents` com `kill`) fecha o cartão dele, sem relatório.
    #[test]
    fn a_subagent_killed_by_the_main_agent_finishes_its_card() {
        let call = json!({"step_index": 10, "type": "PLANNER_RESPONSE", "content": "",
            "tool_calls": [{"name": "manage_subagents", "args": {"Action": "kill", "ConversationIds": [SUB]}}]});
        let done = json!({"step_index": 11, "type": "GENERIC", "content": "Successfully killed 1 subagent(s) and their descendants. Killed roles: Revisor"});
        assert!(task_end(&feed_all(&[call.clone(), done]), SUB));
        let two = json!({"step_index": 10, "type": "PLANNER_RESPONSE", "content": "",
            "tool_calls": [{"name": "manage_subagents", "args": {"Action": "kill", "ConversationIds": [SUB, PARENT]}}]});
        let one = json!({"step_index": 11, "type": "GENERIC", "content": "Successfully killed 1 subagent(s) and their descendants. Killed roles: Revisor"});
        assert!(!task_end(&feed_all(&[two, one]), SUB), "parte encerrada não diz qual: nenhum cartão fecha");
        let refused = json!({"step_index": 11, "type": "GENERIC", "content": "Error: no subagent with that id"});
        assert!(!task_end(&feed_all(&[call, refused]), SUB));
    }

    /// Subagente que morreu (cota, rede) não manda relatório: o aviso do sistema ao principal fecha o cartão como falha.
    #[test]
    fn a_subagent_the_system_reports_as_failed_finishes_its_card_as_an_error() {
        let line = json!({"step_index": 1552, "type": "SYSTEM_MESSAGE", "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-11-26T14:07:22Z sender=system priority=MESSAGE_PRIORITY_HIGH content=The subagent Desktop Native Implementer C (self) with id \"{SUB}\" encountered an error and has either stopped or failed to start execution: RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 37m33s.\n</SYSTEM_MESSAGE>")});
        let events = feed_all(&[line]);
        assert!(task_end(&events, SUB));
        assert!(events.iter().any(|e| e.tool_use_id.as_deref() == Some(&format!("task:{SUB}")) && e.is_error == Some(true)));
    }

    /// Tarefa de fundo que acaba com código diferente de zero fecha como falha.
    #[test]
    fn a_background_task_that_exits_non_zero_finishes_as_an_error() {
        let message = |step: u64, code: i64| json!({"step_index": step, "type": "SYSTEM_MESSAGE",
            "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-11-25T12:22:24Z sender={PARENT}/task-{step} priority=MESSAGE_PRIORITY_HIGH content=Task id \"{PARENT}/task-{step}\" finished with result:\nCommand exited with code {code}.\n</SYSTEM_MESSAGE>")});
        let events = feed_all(&[message(63, 101), message(64, 0)]);
        let end = |task: &str| events.iter().find(|e| e.tool_use_id.as_deref() == Some(&format!("task:{task}"))).map(|e| e.is_error).unwrap();
        assert_eq!((end("task-63"), end("task-64")), (Some(true), Some(false)));
    }

    /// A compactação sai como o aviso do Claude; os avisos do modo planejador/executor continuam fora.
    #[test]
    fn a_checkpoint_is_the_compaction_notice_and_plan_reviews_stay_out() {
        let events = feed_all(&[
            json!({"step_index": 322, "type": "CHECKPOINT", "content": "# Resuming from a compaction\n\nYou are continuing work…"}),
            json!({"step_index": 323, "type": "SYSTEM_MESSAGE", "content": "The following is a <SYSTEM_MESSAGE> not actually sent by the user.\n\n<SYSTEM_MESSAGE>\n[plan review due] 30 invocations of the execution model have run since the plan was handed off.\n</SYSTEM_MESSAGE>"}),
        ]);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!((&events[0].kind, events[0].id.as_str(), events[0].text.as_deref()), (&ChatKind::Notice, "agy:322", Some("compacted")));
    }

    /// Saída de outra ferramenta com o mesmo texto (ler um arquivo de prova) não lança subagente nem comando de fundo.
    #[test]
    fn launch_markers_only_count_in_the_output_of_their_own_call() {
        let content = format!("Created the following subagent:\n{{\"conversationId\": \"{SUB}\"}}\nTool is running as a background task with task id: {PARENT}/task-5\nTask Description: sleep 20");
        let events = feed_all(&[
            json!({"step_index": 1, "type": "PLANNER_RESPONSE", "content": "", "tool_calls": [{"name": "read_file", "args": {"Path": "/w/prova.txt"}}]}),
            json!({"step_index": 2, "type": "GENERIC", "content": content}),
        ]);
        assert!(events.iter().all(|e| e.bg_agent_id.is_none()));
        assert!(!events.iter().any(|e| e.id.ends_with(":bg")));
    }

    /// O histórico paginado começa no meio do arquivo: o relatório ainda sai com o nome do subagente.
    #[test]
    fn a_report_read_from_the_middle_keeps_the_subagent_name() {
        let events = real(PARENT, 8);
        assert!(events.iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("[de: Directory Lister] "))));
        assert!(task_end(&events, SUB));
    }

    /// Na conversa do subagente, o pedido chega do principal e não encerra nada.
    #[test]
    fn inside_the_subagent_the_request_comes_from_the_main_agent() {
        let events = real(SUB, 0);
        let first = events.iter().find(|e| e.kind == ChatKind::UserMsg).expect("pedido");
        assert!(first.text.as_deref().unwrap().starts_with("[de: principal] Liste os arquivos"), "{:?}", first.text);
        assert!(!events.iter().any(|e| e.tool_use_id.as_deref().is_some_and(|t| t.starts_with("task:"))));
    }

    fn feed_all(lines: &[Value]) -> Vec<ChatEvent> {
        let mut stream = AgyStream::for_transcript(None);
        lines.iter().flat_map(|l| stream.feed(l)).collect()
    }

    #[test]
    fn a_user_line_keeps_only_the_request() {
        let line = json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","created_at":"2026-11-23T11:59:12Z",
            "content":"<USER_REQUEST>\nResponda só: ok prova 1\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: x.\n</ADDITIONAL_METADATA>"});
        let events = feed_all(&[line]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, ChatKind::UserMsg);
        assert_eq!(events[0].text.as_deref(), Some("Responda só: ok prova 1"));
        assert_eq!(events[0].id, "agy:0");
    }

    #[test]
    fn two_calls_in_one_response_pair_with_the_outputs_in_call_order() {
        let events = feed_all(&[
            json!({"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[
                {"name":"run_command","args":{"CommandLine":"echo primeiro; sleep 3"}},
                {"name":"run_command","args":{"CommandLine":"echo segundo"}}]}),
            json!({"step_index":2,"type":"GENERIC","status":"DONE","content":"Command output:\nprimeiro\r\n"}),
            json!({"step_index":3,"type":"GENERIC","status":"DONE","content":"Command output:\nsegundo\r\n"}),
        ]);
        let calls: Vec<_> = events.iter().filter(|e| e.kind == ChatKind::ToolUse).map(|e| e.tool_use_id.clone().unwrap()).collect();
        let results: Vec<_> = events.iter().filter(|e| e.kind == ChatKind::ToolResult).map(|e| (e.tool_use_id.clone(), e.result.clone().unwrap())).collect();
        assert_eq!(calls, ["agy:1:0", "agy:1:1"]);
        assert_eq!(results[0].0.as_deref(), Some("agy:1:0"));
        assert!(results[0].1.contains("primeiro"));
        assert_eq!(results[1].0.as_deref(), Some("agy:1:1"));
        assert!(results[1].1.contains("segundo"));
    }

    #[test]
    fn the_pending_tool_is_the_first_call_of_the_last_response_without_output() {
        let lines = |values: &[Value]| values.iter().map(|v| format!("{v}\n")).collect::<String>();
        let call = |name: &str, command: &str| json!({"name": name, "args": {"CommandLine": format!("\"{command}\""), "Cwd": "/w"}});
        let response = json!({"type": "PLANNER_RESPONSE", "tool_calls": [call("run_command", "ls"), call("run_command", "sleep 8")]});
        let running = lines(&[json!({"type": "USER_INPUT", "content": "x"}), response.clone(), json!({"type": "GENERIC", "content": "a b"})]);
        let (name, input) = pending_tool(running.as_bytes(), false).expect("a segunda chamada ainda roda");
        assert_eq!(name, "Bash");
        assert_eq!(input["command"], "sleep 8");
        let done = format!("{running}{}", lines(&[json!({"type": "GENERIC", "content": "fim"})]));
        assert_eq!(pending_tool(done.as_bytes(), false), None, "toda chamada já tem saída");
        let answered = format!("{running}{}", lines(&[json!({"type": "PLANNER_RESPONSE", "content": "pronto"})]));
        assert_eq!(pending_tool(answered.as_bytes(), false), None, "resposta sem chamada encerra a faixa");
        assert_eq!(pending_tool(b"", false), None);
        let failed = format!("{running}{}", lines(&[json!({"type": "ERROR_MESSAGE", "error": "API error (attempt 1): x"})]));
        assert_eq!(pending_tool(failed.as_bytes(), false), None, "o erro da API encerra a chamada em curso");
        // A mensagem que a pessoa manda no meio do turno e o recado do sistema não encerram a chamada.
        let steered = format!("{running}{}", lines(&[json!({"type": "USER_INPUT", "content": "<USER_REQUEST>e ok</USER_REQUEST>"}),
            json!({"type": "SYSTEM_MESSAGE", "content": "lembrete"})]));
        assert_eq!(pending_tool(steered.as_bytes(), false).map(|(_, input)| input["command"].clone()), Some(json!("sleep 8")));
    }

    #[test]
    fn the_turn_failure_is_the_last_api_error_without_an_answer_after_it() {
        let lines = |values: &[Value]| values.iter().map(|v| format!("{v}\n")).collect::<String>();
        let net = |n: u64| json!({"type": "ERROR_MESSAGE", "error": format!("API error (attempt {n}): request failed: Post \"https://x\": dial tcp: lookup x: Temporary failure in name resolution")});
        let failed = lines(&[json!({"type": "USER_INPUT", "content": "x"}), net(1), net(2), net(3)]);
        assert_eq!(turn_failure(failed.as_bytes(), false).as_deref(), Some("O Antigravity não alcançou o Google: Temporary failure in name resolution"));
        let recovered = lines(&[json!({"type": "USER_INPUT", "content": "x"}), net(1), json!({"type": "PLANNER_RESPONSE", "content": "pronto"})]);
        assert_eq!(turn_failure(recovered.as_bytes(), false), None, "tentativa que o agy recupera não é falha");
        let next = format!("{failed}{}", lines(&[json!({"type": "USER_INPUT", "content": "de novo"})]));
        assert_eq!(turn_failure(next.as_bytes(), false), None, "o pedido seguinte começa outro turno");
        let quota = lines(&[json!({"type": "ERROR_MESSAGE", "error": "RESOURCE_EXHAUSTED: quota. Resets in 2h10m."})]);
        assert_eq!(turn_failure(quota.as_bytes(), false).as_deref(), Some("Cota do Antigravity esgotada; volta em 2h10m"));
    }

    #[test]
    fn a_failed_tool_is_an_error_and_an_output_without_call_has_no_link() {
        let events = feed_all(&[json!({"step_index":2,"type":"GENERIC","status":"ERROR","content":"tool call denied by pre-tool hook"})]);
        assert_eq!(events[0].kind, ChatKind::ToolResult);
        assert_eq!(events[0].is_error, Some(true));
        assert_eq!(events[0].tool_use_id, None);
    }

    #[test]
    fn a_command_output_step_closes_the_call_and_a_nonzero_exit_is_an_error() {
        let events = feed_all(&[
            json!({"step_index":7,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"run_command","args":{"CommandLine":"false"}}]}),
            json!({"step_index":8,"type":"RUN_COMMAND","status":"DONE","exit_code":1,"content":"Command output:\n"}),
        ]);
        assert_eq!(events[1].kind, ChatKind::ToolResult);
        assert_eq!(events[1].tool_use_id.as_deref(), Some("agy:7:0"));
        assert_eq!(events[1].is_error, Some(true));
    }

    #[test]
    fn system_messages_stay_out_and_quoted_args_are_unwrapped() {
        let events = feed_all(&[
            json!({"step_index":3,"type":"SYSTEM_MESSAGE","status":"DONE","content":"<SYSTEM_MESSAGE>x</SYSTEM_MESSAGE>"}),
            json!({"step_index":7,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"run_command","args":{"CommandLine":"\"ls -la\"","WaitMsBeforeAsync":"5000"}},
                {"name":"command_status","args":{"CommandId":"\"c1\"","WaitDurationSeconds":"5000"}}]}),
        ]);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].tool_name.as_deref(), Some("Bash"));
        assert_eq!(events[0].tool_input.as_ref().unwrap()["command"], "ls -la");
        let raw = events[1].tool_input.as_ref().unwrap();
        assert_eq!(events[1].tool_name.as_deref(), Some("command_status"));
        assert_eq!(raw["CommandId"], "c1");
        assert_eq!(raw["WaitDurationSeconds"], "5000");
    }

    #[test]
    fn a_response_with_text_carries_the_cache_read() {
        let events = feed_all(&[json!({"step_index":4,"type":"PLANNER_RESPONSE","status":"DONE","cache_read_tokens":12,"content":"ok prova 1"})]);
        assert_eq!(events[0].kind, ChatKind::AssistantMsg);
        assert_eq!(events[0].text.as_deref(), Some("ok prova 1"));
        assert_eq!(events[0].cache_read, Some(12));
    }

    #[test]
    fn planner_thinking_becomes_a_thinking_event_before_content_and_tools() {
        let events = feed_all(&[json!({
            "step_index": 9,
            "type": "PLANNER_RESPONSE",
            "status": "DONE",
            "thinking": "Analisando o parser.\n\n",
            "content": "Encontrei a causa.",
            "tool_calls": [{"name": "read_file", "args": {"Path": "/w/a.rs"}}]
        })]);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].kind, ChatKind::Thinking);
        assert_eq!(events[0].id, "agy:9:thinking");
        assert_eq!(events[0].text.as_deref(), Some("Analisando o parser."));
        assert_eq!(events[1].kind, ChatKind::AssistantMsg);
        assert_eq!(events[2].kind, ChatKind::ToolUse);
    }

    #[test]
    fn seeded_stream_pairs_parallel_generic_outputs_without_orphans() {
        let planner = json!({
            "step_index": 40,
            "type": "PLANNER_RESPONSE",
            "status": "DONE",
            "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "echo 1"}},
                {"name": "run_command", "args": {"CommandLine": "echo 2"}},
                {"name": "run_command", "args": {"CommandLine": "echo 3"}}
            ]
        });
        let g1 = json!({"step_index": 41, "type": "GENERIC", "status": "DONE", "content": "1"});
        let g2 = json!({"step_index": 42, "type": "GENERIC", "status": "DONE", "content": "2"});
        let g3 = json!({"step_index": 43, "type": "GENERIC", "status": "DONE", "content": "3"});

        let mut stream = AgyStream::for_transcript(None);
        stream.seed(&planner);
        stream.seed(&g1);
        let ev2 = stream.feed(&g2);
        let ev3 = stream.feed(&g3);
        assert_eq!(ev2[0].tool_use_id.as_deref(), Some("agy:40:1"));
        assert_eq!(ev3[0].tool_use_id.as_deref(), Some("agy:40:2"));
    }

    #[test]
    fn call_mcp_tool_html_render_unwraps_name_and_strips_timestamp_header() {
        let call = json!({
            "step_index": 75,
            "type": "PLANNER_RESPONSE",
            "status": "DONE",
            "tool_calls": [{
                "name": "call_mcp_tool",
                "args": {
                    "ServerName": "hangar",
                    "ToolName": "html_render",
                    "Arguments": {"draft": false, "title": "Mock", "html": "<p>ok</p>"}
                }
            }]
        });
        let result = json!({
            "step_index": 76,
            "type": "GENERIC",
            "status": "DONE",
            "content": "Created At: 2026-12-02T20:59:22-03:00\nCompleted At: 2026-12-02T20:59:24-03:00\n{\"hangar_page\":{\"id\":\"abc\",\"title\":\"Mock\"}}"
        });
        let events = feed_all(&[call, result]);
        assert_eq!(events[0].tool_name.as_deref(), Some("mcp__hangar__html_render"));
        assert_eq!(events[0].tool_input.as_ref().unwrap()["title"], "Mock");
        assert_eq!(events[1].tool_use_id.as_deref(), Some("agy:75:0"));
        assert_eq!(events[1].result.as_deref(), Some("{\"hangar_page\":{\"id\":\"abc\",\"title\":\"Mock\"}}"));
    }

    #[test]
    fn force_cancellation_closes_open_subagents_and_background_tasks() {
        let sub_id = "d5194f5d-0b70-49c7-9c27-566b54db74d5";
        let events = feed_all(&[
            json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [
                    {"name": "invoke_subagent", "args": {"Role": "Worker", "TypeName": "self", "Prompt": "x"}},
                    {"name": "run_command", "args": {"CommandLine": "sleep 60"}}
                ]
            }),
            json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_id}\"}}")
            }),
            json!({
                "step_index": 3,
                "type": "GENERIC",
                "status": "DONE",
                "content": "Tool is running as a background task with task id: parent/task-9\nTask Description: sleep 60"
            }),
            json!({
                "step_index": 4,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "created_at": "2026-12-10T10:00:00Z",
                "content": "<SYSTEM_MESSAGE>\nAll your subagents and background tasks have been stopped due to user force cancellation.\n</SYSTEM_MESSAGE>"
            }),
        ]);
        assert!(task_end(&events, sub_id), "cancelamento forçado fecha subagente aberto");
        assert!(task_end(&events, "task-9"), "cancelamento forçado fecha tarefa de fundo aberta");
    }

    #[test]
    fn subagent_message_quoting_force_cancellation_publishes_report_and_keeps_siblings_open() {
        let sub_a = "d5194f5d-0b70-49c7-9c27-566b54db74d5";
        let sub_b = "e6205f6e-1c81-50d8-ad38-677c65ec85e6";
        let events = feed_all(&[
            json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [
                    {"name": "invoke_subagent", "args": {"Role": "A", "TypeName": "self", "Prompt": "a"}},
                    {"name": "invoke_subagent", "args": {"Role": "B", "TypeName": "self", "Prompt": "b"}}
                ]
            }),
            json!({"step_index": 2, "type": "GENERIC", "status": "DONE", "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_a}\"}}")}),
            json!({"step_index": 3, "type": "GENERIC", "status": "DONE", "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_b}\"}}")}),
            json!({
                "step_index": 4,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-10T10:00:00Z sender={sub_a} priority=NORMAL content=Texto citado: All your subagents and background tasks have been stopped due to user force cancellation.\n</SYSTEM_MESSAGE>")
            }),
        ]);
        assert!(events.iter().any(|ev| ev.kind == ChatKind::UserMsg && ev.text.as_deref().is_some_and(|t| t.contains("Texto citado:"))),
            "recado citando a frase continua sendo publicado");
        assert!(task_end(&events, sub_a), "relatório fecha apenas o remetente");
        assert!(!task_end(&events, sub_b), "citação em recado não encerra os demais subagentes");
    }

    #[test]
    fn send_message_retracks_resumed_subagent_only_when_accepted() {
        let sub_ok = "d5194f5d-0b70-49c7-9c27-566b54db74d5";
        let sub_err = "e6205f6e-1c81-50d8-ad38-677c65ec85e6";
        let events = feed_all(&[
            json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [
                    {"name": "invoke_subagent", "args": {"Role": "Ok", "TypeName": "self", "Prompt": "a"}},
                    {"name": "invoke_subagent", "args": {"Role": "Err", "TypeName": "self", "Prompt": "b"}}
                ]
            }),
            json!({"step_index": 2, "type": "GENERIC", "status": "DONE", "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_ok}\"}}")}),
            json!({"step_index": 3, "type": "GENERIC", "status": "DONE", "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_err}\"}}")}),
            json!({"step_index": 4, "type": "SYSTEM_MESSAGE", "status": "DONE", "content": format!("[Message] timestamp=2026-12-10T10:00:00Z sender={sub_ok} priority=NORMAL content=pronto")}),
            json!({"step_index": 5, "type": "SYSTEM_MESSAGE", "status": "DONE", "content": format!("[Message] timestamp=2026-12-10T10:00:01Z sender={sub_err} priority=NORMAL content=pronto")}),
            json!({
                "step_index": 6,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [
                    {"name": "send_message", "args": {"Recipient": sub_ok, "Message": "continua"}},
                    {"name": "send_message", "args": {"Recipient": sub_err, "Message": "continua"}}
                ]
            }),
            json!({"step_index": 7, "type": "GENERIC", "status": "DONE", "content": "Message sent."}),
            json!({"step_index": 8, "type": "GENERIC", "status": "ERROR", "content": "subagent not found"}),
            json!({
                "step_index": 9,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "content": "<SYSTEM_MESSAGE>\nAll your subagents and background tasks have been stopped due to user force cancellation.\n</SYSTEM_MESSAGE>"
            }),
        ]);
        let cancel_ends: Vec<&str> = events.iter()
            .filter(|ev| ev.id.starts_with("agy:9:cancel:"))
            .filter_map(|ev| ev.tool_use_id.as_deref())
            .collect();
        assert!(cancel_ends.contains(&format!("task:{sub_ok}").as_str()), "send_message aceito reinsere o subagente");
        assert!(!cancel_ends.contains(&format!("task:{sub_err}").as_str()), "send_message recusado não reinsere o subagente");
    }

    #[test]
    fn incremental_seed_reconstructs_active_bg_across_prior_planner_turns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript_full.jsonl");
        let sub_open = "d5194f5d-0b70-49c7-9c27-566b54db74d5";
        let sub_closed = "e6205f6e-1c81-50d8-ad38-677c65ec85e6";
        let lines = [
            json!({"step_index": 1, "type": "PLANNER_RESPONSE", "status": "DONE", "tool_calls": [
                {"name": "invoke_subagent", "args": {"Role": "Open", "TypeName": "self", "Prompt": "a"}},
                {"name": "invoke_subagent", "args": {"Role": "Closed", "TypeName": "self", "Prompt": "b"}}
            ]}),
            json!({"step_index": 2, "type": "GENERIC", "status": "DONE", "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_open}\"}}")}),
            json!({"step_index": 3, "type": "GENERIC", "status": "DONE", "content": format!("Created the following subagent: {{\"conversationId\":\"{sub_closed}\"}}")}),
            // Novo turno intermediário antes do corte: agy_seed_start vai apontar para o passo 4, não para o passo 1.
            json!({"step_index": 4, "type": "PLANNER_RESPONSE", "status": "DONE", "content": "Aguardando subagentes."}),
            json!({"step_index": 5, "type": "SYSTEM_MESSAGE", "status": "DONE", "content": format!("[Message] timestamp=2026-12-10T10:00:01Z sender={sub_closed} priority=NORMAL content=concluido")}),
        ];
        let mut raw = String::new();
        let mut offsets = Vec::new();
        for l in &lines {
            offsets.push(raw.len() as u64);
            raw.push_str(&format!("{l}\n"));
        }
        let cut = raw.len() as u64;
        let cancel_line = format!("{}\n", json!({
            "step_index": 6,
            "type": "SYSTEM_MESSAGE",
            "status": "DONE",
            "content": "<SYSTEM_MESSAGE>\nAll your subagents and background tasks have been stopped due to user force cancellation.\n</SYSTEM_MESSAGE>"
        }));
        raw.push_str(&cancel_line);
        std::fs::write(&path, &raw).unwrap();

        let mut parser = crate::LineParser::new(crate::Provider::Antigravity).with_path(&path);
        let from = crate::agy_seed_start(&path, cut);
        assert_eq!(from, offsets[3], "semeadura começa no último PLANNER_RESPONSE");
        for i in 3..lines.len() {
            let line_raw = format!("{}\n", lines[i]);
            parser.seed(line_raw.as_bytes(), offsets[i]);
        }
        let events = parser.feed(cancel_line.as_bytes(), cut);
        assert!(task_end(&events, sub_open), "subagente lançado antes do corte fecha no cancelamento");
        assert!(!task_end(&events, sub_closed), "subagente encerrado antes do cancelamento não reemite fim");
    }
}
