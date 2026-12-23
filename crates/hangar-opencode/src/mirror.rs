//! Conversa do OpenCode espelhada num JSONL no formato que o leitor do Claude já entende. O OpenCode guarda a
//! conversa num banco próprio; o chat do Hangar lê arquivo que só cresce.

use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Os espelhos de todas as conversas. Ficam depois que a sessão fecha: é deles que o Arquivo lê.
pub fn dir(home: &Path) -> PathBuf { home.join(".hangar/opencode-transcripts") }

pub fn file(home: &Path, conversation: &str) -> PathBuf { dir(home).join(format!("{conversation}.jsonl")) }

/// O que a reabertura usa da linha; o resto traz saídas e imagens.
#[derive(serde::Deserialize)]
struct Head { uuid: Option<String>, #[serde(rename = "type")] kind: Option<String>, timestamp: Option<String> }

struct Row { uuid: String, ms: i64, role: &'static str, message: Value, mark: Option<&'static str> }

pub struct Mirror {
    path: PathBuf,
    session: String,
    cwd: PathBuf,
    seen: HashSet<String>,
    last_ms: i64,
    anchor: Option<String>,
}

impl Mirror {
    /// Relê o que já foi gravado e apara a linha que uma queda deixou pela metade.
    pub fn open(path: &Path, session: &str, cwd: &Path) -> io::Result<Self> {
        let mut mirror = Self { path: path.into(), session: session.into(), cwd: cwd.into(), seen: HashSet::new(), last_ms: 0, anchor: None };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(mirror),
            Err(error) => return Err(error),
        };
        let (mut reader, mut raw, mut whole) = (io::BufReader::new(file), Vec::new(), 0u64);
        // Resposta ainda sem fecho e a âncora de antes dela: o que falta dela só vem se a busca voltar até ali.
        let mut open: Vec<(String, Option<String>)> = Vec::new();
        loop {
            raw.clear();
            let read = reader.read_until(b'\n', &mut raw)?;
            if read == 0 { break; }
            if raw.last() != Some(&b'\n') {
                OpenOptions::new().write(true).open(path)?.set_len(whole)?;
                break;
            }
            whole += read as u64;
            let Ok(Head { uuid: Some(uuid), kind, timestamp }) = serde_json::from_slice(&raw) else { continue };
            match (kind.as_deref(), uuid.split_once(':')) {
                (Some("user"), None) => mirror.anchor = Some(uuid.clone()),
                (Some("assistant"), Some((id, "end"))) => open.retain(|(one, _)| one != id),
                (Some("assistant"), Some((id, part))) if part.parse::<usize>().is_ok() && open.iter().all(|(one, _)| one != id) =>
                    open.push((id.to_owned(), mirror.anchor.clone())),
                _ => {}
            }
            if let Some(ms) = timestamp.and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok()) {
                mirror.last_ms = mirror.last_ms.max(ms.timestamp_millis());
            }
            mirror.seen.insert(uuid);
        }
        if let Some((_, before)) = open.into_iter().next() { mirror.anchor = before; }
        Ok(mirror)
    }

    /// Mensagem a partir da qual a conversa ainda pode mudar: a busca paginada para nela.
    pub fn anchor(&self) -> Option<&str> { self.anchor.as_deref() }

    /// `messages` em ordem de conversa, da que segue a âncora (ou de antes dela) em diante. Devolve quantas linhas entraram.
    pub fn append(&mut self, messages: &[Value]) -> io::Result<usize> {
        let (mut out, mut added, mut settled, mut anchor) = (Vec::new(), HashSet::new(), true, None);
        let mut last_ms = self.last_ms;
        for (at, message) in messages.iter().enumerate() {
            let closed = is_closed(message, &messages[at + 1..]);
            for row in rows(message, closed, &self.cwd) {
                if self.seen.contains(&row.uuid) || added.contains(&row.uuid) { continue; }
                // Hora sempre crescente: o leitor descarta linha repetida e linha muito mais velha que a última.
                last_ms = row.ms.max(last_ms + 1);
                let mut line = Map::new();
                line.insert("type".into(), json!(row.role));
                line.insert("uuid".into(), json!(row.uuid));
                line.insert("timestamp".into(), json!(iso(last_ms)));
                line.insert("sessionId".into(), json!(self.session));
                line.insert("cwd".into(), json!(self.cwd.to_string_lossy()));
                if let Some(mark) = row.mark { line.insert(mark.into(), json!(true)); }
                line.insert("message".into(), row.message);
                serde_json::to_writer(&mut out, &line)?;
                out.push(b'\n');
                added.insert(row.uuid);
            }
            settled &= closed;
            if settled { anchor = message["id"].as_str().map(str::to_owned); }
        }
        if !out.is_empty() {
            let mut file = self.writer()?;
            let start = file.seek(SeekFrom::End(0))?;
            if let Err(error) = file.write_all(&out) {
                // Linha pela metade colaria na próxima: volta ao tamanho de antes.
                let _ = file.set_len(start);
                return Err(error);
            }
        }
        self.last_ms = last_ms;
        let count = added.len();
        self.seen.extend(added);
        if anchor.is_some() { self.anchor = anchor; }
        Ok(count)
    }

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

fn rows(message: &Value, closed: bool, cwd: &Path) -> Vec<Row> {
    let Some(id) = message["id"].as_str() else { return Vec::new() };
    let created = message["time"]["created"].as_i64().unwrap_or(0);
    let user = |uuid: String, content: Value, mark| Row { uuid, ms: created, role: "user", message: json!({"role":"user","content":content}), mark };
    match message["type"].as_str() {
        Some("user") => vec![user(id.into(), user_content(message), None)],
        Some("skill") => {
            let name = message["name"].as_str().or(message["skill"].as_str()).unwrap_or("");
            vec![user(format!("{id}:0"), json!(format!("/{name}")), None)]
        }
        Some("compaction") if message["status"] == "completed" =>
            vec![user(format!("{id}:0"), message["summary"].clone(), Some("isCompactSummary"))],
        Some("shell") if closed => {
            let call = tool_id(id, "shell");
            let failed = message["status"] != "exited" || message["exit"].as_i64().is_some_and(|code| code != 0);
            vec![
                // Sem número: só a resposta do modelo, que leva `:end`, é numerada.
                assistant(format!("{id}:shell"), id, created, json!([{"type":"tool_use","id":call,"name":"Bash","input":{"command":message["command"]}}])),
                tool_result(format!("{id}:shell:r"), &call, message["time"]["completed"].as_i64().unwrap_or(created),
                    json!(message["output"]["output"].as_str().unwrap_or("")), failed),
            ]
        }
        Some("idle") if message["outcome"] == "interrupted" => vec![user(format!("{id}:0"), json!("[Request interrupted by user]"), None)],
        Some("idle") if message["outcome"] == "failed" => {
            let text = message["error"]["message"].as_str().unwrap_or("O OpenCode encerrou o turno com erro.");
            let mut row = assistant(format!("{id}:failed"), id, created, json!([{"type":"text","text":text}]));
            row.mark = Some("isApiErrorMessage");
            vec![row]
        }
        Some("assistant") => assistant_rows(message, id, created, closed, cwd),
        _ => Vec::new(),
    }
}

fn assistant(uuid: String, message: &str, ms: i64, content: Value) -> Row {
    Row { uuid, ms, role: "assistant", message: json!({"id":message,"role":"assistant","content":content}), mark: None }
}

fn tool_result(uuid: String, call: &str, ms: i64, content: Value, failed: bool) -> Row {
    let mut block = json!({"tool_use_id":call,"type":"tool_result","content":content});
    if failed { block["is_error"] = json!(true); }
    Row { uuid, ms, role: "user", message: json!({"role":"user","content":[block]}), mark: None }
}

/// O id da chamada só é único dentro da mensagem: há provedor que recomeça em `call_0` a cada resposta.
pub fn tool_id(message: &str, call: &str) -> String { format!("{message}:{call}") }

fn assistant_rows(message: &Value, id: &str, created: i64, closed: bool, cwd: &Path) -> Vec<Row> {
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
                let (name, input) = tool_call(block["name"].as_str().unwrap_or("tool"), &state["input"], cwd);
                out.push(assistant(uuid.clone(), id, block["time"]["created"].as_i64().unwrap_or(created),
                    json!([{"type":"tool_use","id":call,"name":name,"input":input}])));
                let at = block["time"]["completed"].as_i64().unwrap_or(ended);
                let result = format!("{uuid}:r");
                match state["status"].as_str() {
                    Some("completed") => out.push(tool_result(result, &call, at, result_content(&state["content"]), false)),
                    Some("error") => out.push(tool_result(result, &call, at, json!(state["error"]["message"].as_str().unwrap_or("erro")), true)),
                    _ if closed => out.push(tool_result(result, &call, at, json!("Interrompida"), true)),
                    _ => {}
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
    let tokens = &message["tokens"];
    let stop = match message["finish"].as_str() {
        Some("stop") => json!("end_turn"),
        Some("tool-calls") => json!("tool_use"),
        Some("length") => json!("max_tokens"),
        Some("content-filter") => json!("refusal"),
        _ => Value::Null,
    };
    let mut row = assistant(format!("{id}:end"), id, ms, json!([]));
    row.message["model"] = json!(model_id(&message["model"]));
    if let Some(variant) = message["model"]["variant"].as_str() { row.message["effort"] = json!(variant); }
    row.message["stop_reason"] = stop;
    if tokens.is_object() {
        row.message["usage"] = json!({
            "input_tokens": tokens["input"], "cache_read_input_tokens": tokens["cache"]["read"],
            "cache_creation_input_tokens": tokens["cache"]["write"], "output_tokens": tokens["output"],
            "output_tokens_details": {"thinking_tokens": tokens["reasoning"]},
        });
    }
    row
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

fn result_content(content: &Value) -> Value {
    let texts: Vec<_> = content.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect();
    json!(texts.join("\n"))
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
            ("subagent_type", input["agent"].clone())])),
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
        assert_eq!(mirror.append(&[user("msg_u", "olá"), reply("msg_a", text.clone(), false)]).unwrap(), 1);
        assert_eq!(mirror.anchor(), Some("msg_u"));
        let done = [user("msg_u", "olá"), reply("msg_a", text, true)];
        assert_eq!(mirror.append(&done).unwrap(), 2);
        assert_eq!(mirror.append(&done).unwrap(), 0);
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
        assert_eq!(again.append(&done).unwrap(), 0);
    }

    #[test]
    fn reopening_goes_back_to_the_answer_still_open_before_the_last_message() {
        let (_dir, path) = fixture();
        let running = tool(json!({"status":"running","input":{"command":"ls"}}));
        let done = tool(json!({"status":"completed","input":{"command":"ls"},"content":[{"type":"text","text":"a.txt"}]}));
        let failed = json!({"id":"msg_i","time":{"created":1_500},"type":"idle","outcome":"failed","error":{"message":"limite"}});
        let before = [user("msg_1", "um"), failed, user("msg_2", "dois")];
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        mirror.append(&[&before[..], &[reply("msg_a", json!([running]), false), user("msg_3", "três")]].concat()).unwrap();
        let mut again = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        assert_eq!(again.anchor(), Some("msg_2"));
        // Resultado e fecho da resposta que o arquivo tinha pela metade.
        assert_eq!(again.append(&[reply("msg_a", json!([done]), true), user("msg_3", "três")]).unwrap(), 2);
        assert_eq!(Mirror::open(&path, "ses_a", Path::new("/w")).unwrap().anchor(), Some("msg_3"));
    }

    #[test]
    fn tool_shows_running_then_result_error_or_interruption() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        let input = json!({"command":"ls","description":"lista"});
        assert_eq!(mirror.append(&[reply("msg_a", json!([tool(json!({"status":"streaming","input":{}}))]), false)]).unwrap(), 0);
        assert_eq!(mirror.append(&[reply("msg_a", json!([tool(json!({"status":"running","input":input}))]), false)]).unwrap(), 1);
        let done = tool(json!({"status":"completed","input":input,"content":[{"type":"text","text":"a.txt"}]}));
        assert_eq!(mirror.append(&[reply("msg_a", json!([done]), false)]).unwrap(), 1);
        let failed = tool(json!({"status":"error","input":input,"error":{"type":"permission.rejected","message":"não"}}));
        mirror.append(&[reply("msg_b", json!([failed]), true)]).unwrap();
        // Servidor caiu com a ferramenta aberta: a conversa seguiu e ela não fica rodando para sempre.
        let idle = json!({"id":"msg_i","time":{"created":9_000},"type":"idle","outcome":"interrupted"});
        mirror.append(&[reply("msg_c", json!([tool(json!({"status":"running","input":input}))]), false), idle]).unwrap();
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
        mirror.append(&[json!({"id":"msg_i","time":{"created":9_000},"type":"idle","outcome":"failed","error":{"type":"provider.free-limit","message":"limite"}})]).unwrap();
        let rows = lines(&path);
        assert_eq!(rows[0]["isApiErrorMessage"], true);
        assert_eq!(rows[0]["message"]["content"][0]["text"], "limite");
    }

    #[test]
    fn torn_tail_is_trimmed_and_written_again() {
        let (_dir, path) = fixture();
        let mut mirror = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        mirror.append(&[user("msg_1", "um"), user("msg_2", "dois")]).unwrap();
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 5]).unwrap();
        let mut again = Mirror::open(&path, "ses_a", Path::new("/w")).unwrap();
        assert_eq!(again.append(&[user("msg_1", "um"), user("msg_2", "dois")]).unwrap(), 1);
        assert_eq!(lines(&path).iter().map(|row| row["uuid"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["msg_1", "msg_2"]);
    }

    #[test]
    fn file_tools_use_the_names_and_absolute_paths_of_the_chat() {
        let (name, input) = tool_call("edit", &json!({"path":"a.txt","oldString":"x","newString":"y"}), Path::new("/w"));
        assert_eq!((name.as_str(), input), ("Edit", json!({"file_path":Path::new("/w").join("a.txt"),"old_string":"x","new_string":"y"})));
        let (name, input) = tool_call("question", &json!({"questions":[{"question":"Qual?","header":"H","options":[{"label":"A"}],"multiple":true}]}), Path::new("/w"));
        assert_eq!((name.as_str(), &input["questions"][0]["multiSelect"]), ("AskUserQuestion", &json!(true)));
    }
}
