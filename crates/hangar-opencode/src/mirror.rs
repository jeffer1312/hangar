//! Conversa do OpenCode espelhada num JSONL no formato que o leitor do Claude já entende. O OpenCode guarda a
//! conversa num banco próprio; o chat do Hangar lê arquivo que só cresce.

use crate::client::valid_id;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Os espelhos de todas as conversas. Ficam depois que a sessão fecha: é deles que o Arquivo lê.
pub fn dir(home: &Path) -> PathBuf { home.join(".hangar/opencode-transcripts") }

pub fn file(home: &Path, conversation: &str) -> PathBuf { dir(home).join(format!("{conversation}.jsonl")) }

/// O que a reabertura usa da linha; o resto traz saídas e imagens.
#[derive(serde::Deserialize)]
struct Head {
    uuid: Option<String>, timestamp: Option<String>, anchor: Option<String>,
    #[serde(rename = "toolUseResult")]
    launch: Option<Launch>,
    notice: Option<Notice>,
}

#[derive(serde::Deserialize)]
struct Launch { #[serde(rename = "agentId")] child: String }

/// Subagente que voltou, ou que parou só para esperar o próprio trabalho de fundo.
#[derive(serde::Deserialize, serde::Serialize)]
struct Notice { child: String, waiting: bool, service: u32 }

enum Extra { Launch(String), Notice { child: String, waiting: bool } }

struct Row { uuid: String, ms: i64, role: &'static str, message: Value, mark: Option<&'static str>, extra: Option<Extra> }

pub struct Mirror {
    path: PathBuf,
    session: String,
    cwd: PathBuf,
    seen: HashSet<String>,
    last_ms: i64,
    anchor: Option<String>,
    /// Subagentes que a conversa lançou em segundo plano.
    launched: HashSet<String>,
    /// Os que esperam o próprio trabalho de fundo, com o processo do OpenCode em que ele roda.
    waiting: BTreeMap<String, u32>,
}

impl Mirror {
    /// Relê o que já foi gravado e apara a linha que uma queda deixou pela metade.
    pub fn open(path: &Path, session: &str, cwd: &Path) -> io::Result<Self> {
        let mut mirror = Self { path: path.into(), session: session.into(), cwd: cwd.into(), seen: HashSet::new(), last_ms: 0, anchor: None,
            launched: HashSet::new(), waiting: BTreeMap::new() };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(mirror),
            Err(error) => return Err(error),
        };
        let (mut reader, mut raw, mut whole) = (io::BufReader::new(file), Vec::new(), 0u64);
        loop {
            raw.clear();
            let read = reader.read_until(b'\n', &mut raw)?;
            if read == 0 { break; }
            if raw.last() != Some(&b'\n') {
                OpenOptions::new().write(true).open(path)?.set_len(whole)?;
                break;
            }
            whole += read as u64;
            let Ok(Head { uuid: Some(uuid), timestamp, anchor, launch, notice }) = serde_json::from_slice(&raw) else { continue };
            mirror.anchor = anchor;
            if let Some(launch) = launch { mirror.launched.insert(launch.child); }
            if let Some(notice) = notice { note(&mut mirror.waiting, &notice.child, notice.waiting, notice.service); }
            if let Some(ms) = timestamp.and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok()) {
                mirror.last_ms = mirror.last_ms.max(ms.timestamp_millis());
            }
            mirror.seen.insert(uuid);
        }
        Ok(mirror)
    }

    /// Mensagem a partir da qual a conversa ainda pode mudar: a busca paginada para nela.
    pub fn anchor(&self) -> Option<&str> { self.anchor.as_deref() }

    /// Nada desta conversa foi gravado: ela pode ainda não existir no OpenCode.
    pub fn is_empty(&self) -> bool { self.seen.is_empty() }

    /// Algum subagente ainda espera o próprio trabalho de fundo.
    pub fn waits(&self) -> bool { !self.waiting.is_empty() }

    /// `messages` em ordem de conversa, da que segue a âncora (ou de antes dela) em diante, lidas do processo `service` do
    /// OpenCode. Devolve quantas linhas entraram.
    pub fn append(&mut self, messages: &[Value], service: u32) -> io::Result<usize> {
        let (mut out, mut added, mut settled, mut anchor) = (Vec::new(), HashSet::new(), true, None::<String>);
        let mut last_ms = self.last_ms;
        let (mut launched, mut waiting) = (self.launched.clone(), self.waiting.clone());
        for (at, message) in messages.iter().enumerate() {
            let closed = is_closed(message, &messages[at + 1..]);
            for row in rows(message, closed, &self.cwd, &launched, &self.seen) {
                if self.seen.contains(&row.uuid) || added.contains(&row.uuid) { continue; }
                // Hora sempre crescente: o leitor descarta linha repetida e linha muito mais velha que a última.
                last_ms = row.ms.max(last_ms + 1);
                match &row.extra {
                    Some(Extra::Launch(child)) => { launched.insert(child.clone()); }
                    Some(Extra::Notice { child, waiting: waits }) => note(&mut waiting, child, *waits, service),
                    None => {}
                }
                added.insert(row.uuid.clone());
                // De onde a reabertura busca: a resposta ainda aberta pode não ter linha nenhuma que a denuncie.
                self.line(&mut out, row, last_ms, anchor.as_ref().or(self.anchor.as_ref()), service)?;
            }
            settled &= closed;
            if settled { anchor = message["id"].as_str().map(str::to_owned); }
        }
        // Outra execução do serviço: o trabalho de fundo que o subagente esperava foi com a anterior, e o aviso do fim não vem
        // mais. Se ele voltar a rodar, quem mostra é o estado dele.
        for child in waiting.iter().filter(|(_, of)| **of != service).map(|(child, _)| child) {
            last_ms += 1;
            let row = notice(format!("{child}:lost:{last_ms}"), child, last_ms, "killed", "", false);
            added.insert(row.uuid.clone());
            self.line(&mut out, row, last_ms, anchor.as_ref().or(self.anchor.as_ref()), service)?;
        }
        waiting.retain(|_, of| *of == service);
        self.write(&out)?;
        self.last_ms = last_ms;
        let count = added.len();
        self.seen.extend(added);
        (self.launched, self.waiting) = (launched, waiting);
        if anchor.is_some() { self.anchor = anchor; }
        Ok(count)
    }

    fn line(&self, out: &mut Vec<u8>, row: Row, ms: i64, anchor: Option<&String>, service: u32) -> io::Result<()> {
        let mut line = Map::new();
        line.insert("type".into(), json!(row.role));
        line.insert("uuid".into(), json!(row.uuid));
        line.insert("timestamp".into(), json!(iso(ms)));
        line.insert("sessionId".into(), json!(self.session));
        line.insert("cwd".into(), json!(self.cwd.to_string_lossy()));
        if let Some(mark) = row.mark { line.insert(mark.into(), json!(true)); }
        match row.extra {
            Some(Extra::Launch(child)) => { line.insert("toolUseResult".into(), json!({"status":"async_launched","agentId":child})); }
            Some(Extra::Notice { child, waiting }) => { line.insert("notice".into(), json!(Notice { child, waiting, service })); }
            None => {}
        }
        if let Some(anchor) = anchor { line.insert("anchor".into(), json!(anchor)); }
        line.insert("message".into(), row.message);
        serde_json::to_writer(&mut *out, &line)?;
        out.push(b'\n');
        Ok(())
    }

    fn write(&self, out: &[u8]) -> io::Result<()> {
        if out.is_empty() { return Ok(()); }
        let mut file = self.writer()?;
        let start = file.seek(SeekFrom::End(0))?;
        if let Err(error) = file.write_all(out) {
            // Linha pela metade colaria na próxima: volta ao tamanho de antes.
            let _ = file.set_len(start);
            return Err(error);
        }
        Ok(())
    }

    /// Já no disco antes da primeira leitura: se ela falhar, quem lista a pasta mostra a conversa ilegível em vez de escondê-la.
    pub fn create(&self) -> io::Result<()> { self.writer().map(drop) }

    fn writer(&self) -> io::Result<File> {
        if let Some(parent) = self.path.parent() { std::fs::create_dir_all(parent)?; }
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)] {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&self.path)
    }
}

fn note(waiting: &mut BTreeMap<String, u32>, child: &str, waits: bool, service: u32) {
    if waits { waiting.insert(child.into(), service); } else { waiting.remove(child); }
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A mensagem não muda mais. A do agente que ficou sem hora de fim fecha quando a conversa seguiu adiante.
fn is_closed(message: &Value, after: &[Value]) -> bool {
    match message["type"].as_str() {
        Some("assistant") => !message["time"]["completed"].is_null()
            || after.iter().any(|next| matches!(next["type"].as_str(), Some("assistant" | "idle"))),
        Some("compaction" | "shell") => message["status"] != "running",
        _ => true,
    }
}

fn rows(message: &Value, closed: bool, cwd: &Path, launched: &HashSet<String>, seen: &HashSet<String>) -> Vec<Row> {
    let Some(id) = message["id"].as_str() else { return Vec::new() };
    let created = message["time"]["created"].as_i64().unwrap_or(0);
    let user = |uuid: String, content: Value, mark| Row { uuid, ms: created, role: "user", message: json!({"role":"user","content":content}), mark, extra: None };
    match message["type"].as_str() {
        Some("user") => vec![user(id.into(), user_content(message), None)],
        Some("skill") => {
            let name = message["name"].as_str().or(message["skill"].as_str()).unwrap_or("");
            vec![user(format!("{id}:0"), json!(format!("/{name}")), None)]
        }
        Some("compaction") if message["status"] == "completed" => {
            let mut row = user(format!("{id}:0"), message["summary"].clone(), Some("isCompactSummary"));
            if message["tokens"].is_object() { spend(&mut row, message); }
            vec![row]
        }
        Some("shell") if closed => {
            let call = tool_id(id, "shell");
            let failed = message["status"] != "exited" || message["exit"].as_i64().is_some_and(|code| code != 0);
            vec![
                assistant(format!("{id}:0"), id, created, json!([{"type":"tool_use","id":call,"name":"Bash","input":{"command":message["command"]}}])),
                tool_result(format!("{id}:0:r"), &call, message["time"]["completed"].as_i64().unwrap_or(created),
                    json!(message["output"]["output"].as_str().unwrap_or("")), failed),
            ]
        }
        Some("idle") if message["outcome"] == "interrupted" => vec![user(format!("{id}:0"), json!("[Request interrupted by user]"), None)],
        Some("idle") if message["outcome"] == "failed" => {
            let text = message["error"]["message"].as_str().unwrap_or("O OpenCode encerrou o turno com erro.");
            let mut row = assistant(format!("{id}:0"), id, created, json!([{"type":"text","text":text}]));
            row.mark = Some("isApiErrorMessage");
            vec![row]
        }
        Some("assistant") => assistant_rows(message, id, created, closed, cwd, launched, seen),
        Some("synthetic") if message["metadata"]["source"] == "subagent" => returned(message, id, created).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// O subagente voltou: vira o aviso que o leitor do Claude já conhece.
fn returned(message: &Value, id: &str, created: i64) -> Option<Row> {
    let child = message["metadata"]["childID"].as_str().filter(|child| valid_id("ses_", child))?;
    let text = message["text"].as_str().unwrap_or("");
    // Com trabalho de fundo dele ainda aberto, só a marca de abertura diz; a descrição é texto livre e fica de fora.
    let opening = text.lines().next().unwrap_or("").split(" description=").next().unwrap_or("");
    let status = match message["metadata"]["state"].as_str() { Some("error") => "failed", Some("cancelled") => "killed", _ => "completed" };
    Some(notice(format!("{id}:0"), child, created, status, unwrapped(text), opening.contains("state=\"running\"")))
}

fn notice(uuid: String, child: &str, ms: i64, status: &str, result: &str, waiting: bool) -> Row {
    let summary = if waiting { "Agent is waiting on its own background work".to_owned() } else { format!("Agent {status}") };
    let text = format!("<task-notification>\n<task-id>{child}</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n\
        <result>{result}</result>\n</task-notification>");
    Row { uuid, ms, role: "user", message: json!({"role":"user","content":text}), mark: None, extra: Some(Extra::Notice { child: child.into(), waiting }) }
}

/// O texto sem a marca que o OpenCode põe em volta da resposta do subagente.
fn unwrapped(text: &str) -> &str {
    if !["<subagent ", "<background-result "].iter().any(|tag| text.starts_with(tag)) { return text; }
    let inner = text.split_once(">\n").map_or(text, |(_, rest)| rest);
    inner.rsplit_once("\n</").map_or(inner, |(body, _)| body)
}

fn assistant(uuid: String, message: &str, ms: i64, content: Value) -> Row {
    Row { uuid, ms, role: "assistant", message: json!({"id":message,"role":"assistant","content":content}), mark: None, extra: None }
}

fn tool_result(uuid: String, call: &str, ms: i64, content: Value, failed: bool) -> Row {
    let mut block = json!({"tool_use_id":call,"type":"tool_result","content":content});
    if failed { block["is_error"] = json!(true); }
    Row { uuid, ms, role: "user", message: json!({"role":"user","content":[block]}), mark: None, extra: None }
}

/// O id da chamada só é único dentro da mensagem: há provedor que recomeça em `call_0` a cada resposta.
pub fn tool_id(message: &str, call: &str) -> String { format!("{message}:{call}") }

fn assistant_rows(message: &Value, id: &str, created: i64, closed: bool, cwd: &Path, launched: &HashSet<String>, seen: &HashSet<String>) -> Vec<Row> {
    let empty = Vec::new();
    let blocks = message["content"].as_array().unwrap_or(&empty);
    let ended = message["time"]["completed"].as_i64().or(message["time"]["streamed"].as_i64()).unwrap_or(created);
    let mut out = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let last = at + 1 == blocks.len();
        let uuid = format!("{id}:{at}");
        match block["type"].as_str() {
            Some(kind @ ("text" | "reasoning")) => {
                if last && !closed { break; }
                let text = block["text"].as_str().unwrap_or("");
                if text.trim().is_empty() { continue; }
                let content = if kind == "text" { json!([{"type":"text","text":text}]) } else { json!([{"type":"thinking","thinking":text}]) };
                out.push(assistant(uuid, id, block["time"]["completed"].as_i64().unwrap_or(created), content));
            }
            Some("tool") => {
                let state = &block["state"];
                if state["status"] == "streaming" && !closed { break; }
                let call = tool_id(id, block["id"].as_str().unwrap_or(&uuid));
                let tool = block["name"].as_str().unwrap_or("tool");
                // Recado só reabre cartão lançado em segundo plano; retomada de outro subagente abre um cartão novo.
                let resumed = state["input"]["sessionID"].as_str().filter(|child| tool == "subagent" && launched.contains(*child));
                let (name, input) = match resumed {
                    Some(child) => ("SendMessage".to_owned(), json!({"to":child,"message":state["input"]["prompt"]})),
                    None => tool_call(tool, &state["input"], cwd),
                };
                out.push(assistant(uuid.clone(), id, block["time"]["created"].as_i64().unwrap_or(created),
                    json!([{"type":"tool_use","id":call,"name":name,"input":input}])));
                let at = block["time"]["completed"].as_i64().unwrap_or(ended);
                let result = format!("{uuid}:r");
                let (content, failed) = match state["status"].as_str() {
                    Some("completed") => (result_content(&state["content"]), false),
                    Some("error") => (state["error"]["message"].as_str().unwrap_or("erro").to_owned(), true),
                    _ if closed => ("Interrompida".to_owned(), true),
                    _ => continue,
                };
                let child = state["metadata"]["sessionID"].as_str().filter(|child| tool == "subagent" && valid_id("ses_", child));
                match child {
                    None => out.push(tool_result(result, &call, at, json!(content), failed)),
                    Some(child) if !failed && state["metadata"]["status"] == "running" => {
                        let mut row = tool_result(result, &call, at, json!(content), false);
                        if resumed.is_none() { row.extra = Some(Extra::Launch(child.into())); }
                        out.push(row);
                    }
                    Some(child) => {
                        // O recado reabriu o cartão e a resposta já veio: sem o aviso de fim ele ficaria rodando.
                        let closes = resumed.is_some() && !failed && !seen.contains(&result);
                        out.push(tool_result(result, &call, at, json!(format!("{}\nagentId: {child}", unwrapped(&content))), failed));
                        if closes { out.push(notice(format!("{uuid}:n"), child, at, "completed", "", false)); }
                    }
                }
            }
            _ => {}
        }
    }
    if closed { out.push(end_row(message, id, ended)); }
    out
}

/// Fecho da mensagem sem texto: leva modelo, consumo e motivo do fim, de onde saem os fatos do turno.
fn end_row(message: &Value, id: &str, ms: i64) -> Row {
    let stop = match message["finish"].as_str() {
        Some("stop") => json!("end_turn"),
        Some("tool-calls") => json!("tool_use"),
        Some("length") => json!("max_tokens"),
        Some("content-filter") => json!("refusal"),
        _ => Value::Null,
    };
    let mut row = assistant(format!("{id}:end"), id, ms, json!([]));
    spend(&mut row, message);
    if let Some(variant) = message["model"]["variant"].as_str() { row.message["effort"] = json!(variant); }
    row.message["stop_reason"] = stop;
    row
}

/// Modelo, tokens e o valor em US$ que o OpenCode calculou: é daqui que a tela Custos soma.
fn spend(row: &mut Row, message: &Value) {
    let tokens = &message["tokens"];
    row.message["model"] = json!(model_id(&message["model"]));
    if tokens.is_object() {
        row.message["usage"] = json!({
            "input_tokens": tokens["input"], "cache_read_input_tokens": tokens["cache"]["read"],
            "cache_creation_input_tokens": tokens["cache"]["write"], "output_tokens": tokens["output"],
            "output_tokens_details": {"thinking_tokens": tokens["reasoning"]},
        });
    }
    if message["cost"].is_number() { row.message["cost"] = message["cost"].clone(); }
}

/// `provedor/modelo`, a forma que a própria CLI aceita em `--model`.
pub fn model_id(model: &Value) -> String {
    match (model["providerID"].as_str(), model["id"].as_str().or(model["modelID"].as_str())) {
        (Some(provider), Some(id)) => format!("{provider}/{id}"),
        (_, id) => id.unwrap_or("").into(),
    }
}

fn user_content(message: &Value) -> Value {
    let text = message["text"].as_str().unwrap_or("");
    // Linha que o OpenCode põe no primeiro pedido do subagente; sem ela, ele é igual ao da chamada.
    let text = text.strip_prefix("You are a subagent spawned by another session.\n").unwrap_or(text);
    let files = message["files"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if files.is_empty() { return json!(text); }
    let mut blocks = vec![json!({"type":"text","text":text})];
    for file in files {
        let mime = file["mime"].as_str().unwrap_or("");
        match file["data"].as_str().filter(|_| mime.starts_with("image/")) {
            Some(data) => blocks.push(json!({"type":"image","source":{"type":"base64","media_type":mime,"data":data}})),
            None => blocks.push(json!({"type":"text","text":format!("[{}]", file["name"].as_str().unwrap_or(mime))})),
        }
    }
    Value::Array(blocks)
}

fn result_content(content: &Value) -> String {
    let texts: Vec<_> = content.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect();
    texts.join("\n")
}

/// Nome e campos da ferramenta como o chat já sabe desenhar; o que não tem par passa como veio.
pub fn tool_call(name: &str, input: &Value, cwd: &Path) -> (String, Value) {
    let path = |value: &Value| value.as_str().map(|raw| json!(cwd.join(raw))).unwrap_or(Value::Null);
    let picked = |fields: &[(&str, Value)]| Value::Object(fields.iter().filter(|(_, value)| !value.is_null())
        .map(|(key, value)| ((*key).to_owned(), value.clone())).collect());
    match name {
        "shell" => ("Bash".into(), picked(&[("command", input["command"].clone()), ("description", input["description"].clone()),
            ("timeout", input["timeout"].clone()), ("run_in_background", input["background"].clone())])),
        "edit" => ("Edit".into(), picked(&[("file_path", path(&input["path"])), ("old_string", input["oldString"].clone()),
            ("new_string", input["newString"].clone()), ("replace_all", input["replaceAll"].clone())])),
        "write" => ("Write".into(), picked(&[("file_path", path(&input["path"])), ("content", input["content"].clone())])),
        "read" => ("Read".into(), picked(&[("file_path", path(&input["path"])), ("offset", input["offset"].clone()), ("limit", input["limit"].clone())])),
        "grep" => ("Grep".into(), picked(&[("pattern", input["pattern"].clone()), ("path", input["path"].clone()), ("glob", input["include"].clone())])),
        "glob" => ("Glob".into(), input.clone()),
        "webfetch" => ("WebFetch".into(), input.clone()),
        "websearch" => ("WebSearch".into(), input.clone()),
        "skill" => ("Skill".into(), picked(&[("skill", input["id"].clone())])),
        "subagent" => ("Agent".into(), picked(&[("description", input["description"].clone()), ("prompt", input["prompt"].clone()),
            ("subagent_type", input["agent"].clone()), ("model", input["model"].as_str().filter(|model| !model.is_empty()).map_or(Value::Null, |model| json!(model))),
            ("run_in_background", json!(true))])),
        "question" => {
            let questions: Vec<_> = input["questions"].as_array().into_iter().flatten().map(|question| json!({
                "question": question["question"], "header": question["header"], "options": question["options"],
                "multiSelect": question["multiple"] == true,
            })).collect();
            ("AskUserQuestion".into(), json!({"questions": questions}))
        }
        _ => (name.into(), input.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = r#"{"id":"roteiro","providerID":"fake","variant":"high"}"#;

    fn user(id: &str, text: &str) -> Value { json!({"id":id,"time":{"created":1_000},"text":text,"type":"user"}) }

    fn reply(id: &str, content: Value, done: bool) -> Value {
        let mut message = json!({"id":id,"time":{"created":2_000},"type":"assistant","agent":"build",
            "model":serde_json::from_str::<Value>(MODEL).unwrap(),"content":content});
        if done {
            message["time"]["completed"] = json!(3_000);
            message["finish"] = json!("stop");
            message["tokens"] = json!({"input":1200,"output":30,"reasoning":4,"cache":{"read":7,"write":8}});
        }
        message
    }

    fn tool(state: Value) -> Value { json!({"type":"tool","id":"call_0","name":"shell","state":state,"time":{"created":2_100}}) }

    fn lines(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("espelho/ses_a.jsonl");
        (dir, path)
    }

    #[test]
    fn text_waits_for_the_end_and_never_repeats() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        let text = json!([{"type":"text","text":"oi"}]);
        assert_eq!(mirror.append(&[user("msg_u", "olá"), reply("msg_a", text.clone(), false)], 7).unwrap(), 1);
        assert_eq!(mirror.anchor(), Some("msg_u"));
        let done = [user("msg_u", "olá"), reply("msg_a", text, true)];
        assert_eq!(mirror.append(&done, 7).unwrap(), 2);
        assert_eq!(mirror.append(&done, 7).unwrap(), 0);
        assert_eq!(mirror.anchor(), Some("msg_a"));
        let rows = lines(&path);
        assert_eq!(rows[0]["uuid"], "msg_u");
        assert_eq!(rows[1]["message"]["content"][0]["text"], "oi");
        assert_eq!(rows[2]["message"]["stop_reason"], "end_turn");
        assert_eq!(rows[2]["message"]["model"], "fake/roteiro");
        assert_eq!(rows[2]["message"]["usage"]["cache_read_input_tokens"], 7);
        assert!(rows.windows(2).all(|pair| pair[0]["timestamp"].as_str() < pair[1]["timestamp"].as_str()));
        // Outra vida do servidor continua de onde parou.
        let mut again = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        assert_eq!(again.anchor(), Some("msg_u"));
        assert_eq!(again.append(&done, 7).unwrap(), 0);
    }

    #[test]
    fn answers_and_compactions_carry_what_opencode_says_they_cost() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        let mut paid = reply("msg_a", json!([]), true);
        paid["cost"] = json!(0.25);
        let mut free = reply("msg_b", json!([]), true);
        free["cost"] = json!(0);
        let compaction = json!({"id":"msg_c","time":{"created":4_000},"type":"compaction","status":"completed","reason":"auto","summary":"resumo",
            "model":serde_json::from_str::<Value>(MODEL).unwrap(),"cost":0.5,"tokens":{"input":10,"output":2,"reasoning":1,"cache":{"read":3,"write":4}}});
        mirror.append(&[paid, free, reply("msg_d", json!([]), true), compaction], 7).unwrap();
        let rows = lines(&path);
        let costs: Vec<_> = rows.iter().map(|row| row["message"]["cost"].as_f64()).collect();
        assert_eq!(costs, [Some(0.25), Some(0.0), None, Some(0.5)], "zero informado é diferente de valor que faltou");
        let compacted = &rows[3];
        assert_eq!((&compacted["type"], &compacted["isCompactSummary"], &compacted["message"]["content"]), (&json!("user"), &json!(true), &json!("resumo")));
        assert_eq!((&compacted["message"]["model"], &compacted["message"]["usage"]["input_tokens"]), (&json!("fake/roteiro"), &json!(10)));
    }

    #[test]
    fn reopening_goes_back_to_the_answer_still_open_before_the_last_message() {
        // Ferramenta rodando já tem linha gravada; o texto só ganha a dele no fim. Os dois ganham duas linhas ao fechar.
        let running = tool(json!({"status":"running","input":{"command":"ls"}}));
        let done = tool(json!({"status":"completed","input":{"command":"ls"},"content":[{"type":"text","text":"a.txt"}]}));
        let text = json!({"type":"text","text":"oi"});
        for (open, closed) in [(running, done), (text.clone(), text)] {
            let (_dir, path) = fixture();
            let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
            assert!(mirror.is_empty());
            mirror.append(&[user("msg_1", "um"), user("msg_2", "dois"), reply("msg_a", json!([open]), false), user("msg_3", "três")], 7).unwrap();
            let mut again = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
            assert_eq!((again.anchor(), again.is_empty()), (Some("msg_2"), false));
            assert_eq!(again.append(&[reply("msg_a", json!([closed]), true), user("msg_3", "três")], 7).unwrap(), 2);
        }
    }

    #[test]
    fn tool_shows_running_then_result_error_or_interruption() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        let input = json!({"command":"ls","description":"lista"});
        assert_eq!(mirror.append(&[reply("msg_a", json!([tool(json!({"status":"streaming","input":{}}))]), false)], 7).unwrap(), 0);
        assert_eq!(mirror.append(&[reply("msg_a", json!([tool(json!({"status":"running","input":input}))]), false)], 7).unwrap(), 1);
        let done = tool(json!({"status":"completed","input":input,"content":[{"type":"text","text":"a.txt"}]}));
        assert_eq!(mirror.append(&[reply("msg_a", json!([done]), false)], 7).unwrap(), 1);
        let failed = tool(json!({"status":"error","input":input,"error":{"type":"permission.rejected","message":"não"}}));
        mirror.append(&[reply("msg_b", json!([failed]), true)], 7).unwrap();
        // Servidor caiu com a ferramenta aberta: a conversa seguiu e ela não fica rodando para sempre.
        let idle = json!({"id":"msg_i","time":{"created":9_000},"type":"idle","outcome":"interrupted"});
        mirror.append(&[reply("msg_c", json!([tool(json!({"status":"running","input":input}))]), false), idle], 7).unwrap();
        let rows = lines(&path);
        let results: Vec<_> = rows.iter().map(|row| &row["message"]["content"][0]).filter(|block| block["type"] == "tool_result").collect();
        assert_eq!(results.iter().map(|block| block["tool_use_id"].as_str().unwrap()).collect::<Vec<_>>(), ["msg_a:call_0", "msg_b:call_0", "msg_c:call_0"]);
        assert_eq!(results[0]["content"], "a.txt");
        assert!(results[0]["is_error"].is_null());
        assert_eq!((&results[1]["is_error"], &results[2]["is_error"]), (&json!(true), &json!(true)));
        assert_eq!(rows.last().unwrap()["message"]["content"], "[Request interrupted by user]");
    }

    #[test]
    fn failed_turn_shows_the_provider_message() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        mirror.append(&[json!({"id":"msg_i","time":{"created":9_000},"type":"idle","outcome":"failed","error":{"type":"provider.free-limit","message":"limite"}})], 7).unwrap();
        let rows = lines(&path);
        assert_eq!(rows[0]["isApiErrorMessage"], true);
        assert_eq!(rows[0]["message"]["content"][0]["text"], "limite");
    }

    #[test]
    fn torn_tail_is_trimmed_and_written_again() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        mirror.append(&[user("msg_1", "um"), user("msg_2", "dois")], 7).unwrap();
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 5]).unwrap();
        let mut again = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        assert_eq!(again.append(&[user("msg_1", "um"), user("msg_2", "dois")], 7).unwrap(), 1);
        assert_eq!(lines(&path).iter().map(|row| row["uuid"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["msg_1", "msg_2"]);
    }

    fn subagent(call: &str, input: Value, state: Value) -> Value {
        let mut state = state;
        state["input"] = input;
        json!({"type":"tool","id":call,"name":"subagent","state":state,"time":{"created":2_100}})
    }

    fn launched(call: &str, input: Value) -> Value {
        subagent(call, input, json!({"status":"completed","metadata":{"sessionID":"ses_c","status":"running"},
            "content":[{"type":"text","text":"rodando"}]}))
    }

    fn back(id: &str, text: &str, state: &str) -> Value {
        json!({"id":id,"time":{"created":5_000},"type":"synthetic","text":text,
            "metadata":{"source":"subagent","childID":"ses_c","agent":"explore","state":state}})
    }

    fn calls(rows: &[Value]) -> Vec<&Value> {
        rows.iter().map(|row| &row["message"]["content"][0]).filter(|block| block["type"] == "tool_use").collect()
    }

    fn notices(rows: &[Value]) -> Vec<&str> {
        rows.iter().filter_map(|row| row["message"]["content"].as_str()).filter(|text| text.starts_with("<task-notification>")).collect()
    }

    #[test]
    fn a_background_subagent_opens_in_the_launch_and_closes_in_its_notice_in_both_versions() {
        for (opening, tag) in [(r#"<background-result kind="subagent" sessionID="ses_c""#, "background-result"), (r#"<subagent sessionID="ses_c""#, "subagent")] {
            let (_dir, path) = fixture();
            let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
            let input = json!({"agent":"explore","description":"Ler","prompt":"leia","model":"fake/roteiro#high","sessionID":""});
            let failed = format!("{opening} state=\"error\" description=\"Ler state=\"running\"\">\nquebrou\n</{tag}>");
            let done = format!("{opening} state=\"completed\" description=\"Ler\">\nachei\nisto\n</{tag}>");
            mirror.append(&[reply("msg_a", json!([launched("call_0", input)]), true), back("msg_s", &failed, "error"), back("msg_t", &done, "completed")], 7).unwrap();
            let rows = lines(&path);
            let calls = calls(&rows);
            assert_eq!((&calls[0]["name"], &calls[0]["input"]), (&json!("Agent"), &json!({"description":"Ler","prompt":"leia",
                "subagent_type":"explore","model":"fake/roteiro#high","run_in_background":true})));
            let launch = rows.iter().find(|row| !row["toolUseResult"].is_null()).unwrap();
            assert_eq!(launch["toolUseResult"], json!({"status":"async_launched","agentId":"ses_c"}));
            let notices = notices(&rows);
            assert!(notices[0].contains("<task-id>ses_c</task-id>\n<status>failed</status>") && notices[0].contains("<result>quebrou</result>"), "{}", notices[0]);
            assert!(notices[1].contains("<status>completed</status>") && notices[1].contains("<result>achei\nisto</result>"), "{}", notices[1]);
            assert!(notices.iter().all(|text| !text.contains("is waiting on its own background work")));
        }
    }

    #[test]
    fn a_subagent_waiting_for_its_own_work_stays_open_until_another_service_answers() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        // Lido já depois de o Hangar voltar: quem respondeu é o processo em que o trabalho roda.
        let waiting = "<background-result kind=\"subagent\" sessionID=\"ses_c\" state=\"running\" description=\"Ler\">\nesperando\n</background-result>";
        mirror.append(&[back("msg_s", waiting, "completed")], 7).unwrap();
        assert!(mirror.waits());
        assert!(notices(&lines(&path))[0].contains("<summary>Agent is waiting on its own background work</summary>"));
        let mut again = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        // Só o Hangar reiniciou: o trabalho segue no mesmo serviço.
        assert_eq!(again.append(&[], 7).unwrap(), 0);
        assert_eq!(again.append(&[], 8).unwrap(), 1);
        assert_eq!(again.append(&[], 9).unwrap(), 0, "o fim perdido se escreve uma vez");
        assert!(!again.waits());
        assert!(notices(&lines(&path))[1].contains("<task-id>ses_c</task-id>\n<status>killed</status>"));
        // Quem já recebeu o aviso do fim não ganha outro.
        let mut third = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        assert_eq!(third.append(&[], 10).unwrap(), 0);
    }

    #[test]
    fn an_end_written_while_nobody_was_reading_is_not_a_lost_one() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        let tagged = |state: &str| format!("<background-result kind=\"subagent\" sessionID=\"ses_c\" state=\"{state}\" description=\"Ler\">\nachei\n</background-result>");
        mirror.append(&[back("msg_s", &tagged("running"), "completed")], 7).unwrap();
        mirror.append(&[back("msg_t", &tagged("completed"), "completed")], 8).unwrap();
        let rows = lines(&path);
        let notices = notices(&rows);
        assert_eq!(notices.len(), 2);
        assert!(notices[1].contains("<status>completed</status>"));
    }

    #[test]
    fn a_follow_up_is_a_message_only_when_the_background_launch_is_known() {
        let (_dir, path) = fixture();
        let again = json!({"agent":"explore","description":"Mais","prompt":"continue","sessionID":"ses_c"});
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        // Lançado antes do espelho existir ou em primeiro plano: cartão novo, que passa a ser o conhecido.
        mirror.append(&[reply("msg_a", json!([launched("call_0", again.clone())]), true)], 7).unwrap();
        let mut reopened = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        reopened.append(&[reply("msg_b", json!([launched("call_0", again.clone())]), true)], 7).unwrap();
        // Retomada em primeiro plano: a resposta vem na própria chamada, e o aviso de fim vai junto.
        let foreground = subagent("call_0", again, json!({"status":"completed","metadata":{"sessionID":"ses_c","status":"completed"},
            "content":[{"type":"text","text":"<subagent sessionID=\"ses_c\" state=\"completed\">\npronto\n</subagent>"}]}));
        let last = [reply("msg_c", json!([foreground]), true)];
        reopened.append(&last, 7).unwrap();
        assert_eq!(reopened.append(&last, 7).unwrap(), 0);
        let rows = lines(&path);
        let calls = calls(&rows);
        assert_eq!(calls.iter().map(|call| call["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Agent", "SendMessage", "SendMessage"]);
        assert_eq!(calls[1]["input"], json!({"to":"ses_c","message":"continue"}));
        assert_eq!(rows.iter().filter(|row| !row["toolUseResult"].is_null()).count(), 1);
        assert_eq!(notices(&rows).len(), 1);
        let result = rows.iter().map(|row| &row["message"]["content"][0]).find(|block| block["tool_use_id"] == "msg_c:call_0").unwrap();
        assert_eq!(result["content"], "pronto\nagentId: ses_c");
    }

    #[test]
    fn a_foreground_subagent_names_itself_in_the_answer_and_in_the_failure() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        let input = json!({"agent":"explore","description":"Ler","prompt":"leia"});
        let failed = subagent("call_0", input.clone(), json!({"status":"error","metadata":{"sessionID":"ses_c","status":"running"},
            "error":{"type":"tool","message":"Subagent cancelled"}}));
        let cut = subagent("call_1", input, json!({"status":"running","metadata":{"sessionID":"ses_d","status":"running"}}));
        mirror.append(&[reply("msg_a", json!([failed, cut]), true)], 7).unwrap();
        let rows = lines(&path);
        let results: Vec<_> = rows.iter().map(|row| &row["message"]["content"][0]).filter(|block| block["type"] == "tool_result").collect();
        assert_eq!(results[0]["content"], "Subagent cancelled\nagentId: ses_c");
        assert_eq!(results[1]["content"], "Interrompida\nagentId: ses_d");
        assert!(results.iter().all(|block| block["is_error"] == true));
        assert!(rows.iter().all(|row| row["toolUseResult"].is_null()));
    }

    #[test]
    fn the_first_request_of_a_subagent_is_the_one_the_conversation_wrote() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_c", Path::new("/w")).unwrap();
        mirror.append(&[user("msg_u", "You are a subagent spawned by another session.\nleia o arquivo")], 7).unwrap();
        assert_eq!(lines(&path)[0]["message"]["content"], "leia o arquivo");
    }

    #[test]
    fn file_tools_use_the_names_and_absolute_paths_of_the_chat() {
        let (name, input) = tool_call("edit", &json!({"path":"a.txt","oldString":"x","newString":"y"}), Path::new("/w"));
        assert_eq!((name.as_str(), input), ("Edit", json!({"file_path":Path::new("/w").join("a.txt"),"old_string":"x","new_string":"y"})));
        let (name, input) = tool_call("question", &json!({"questions":[{"question":"Qual?","header":"H","options":[{"label":"A"}],"multiple":true}]}), Path::new("/w"));
        assert_eq!((name.as_str(), &input["questions"][0]["multiSelect"]), ("AskUserQuestion", &json!(true)));
    }
}
