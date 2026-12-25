//! A rodada no `agy acp`: o Hangar é o cliente ACP. Libera só a permissão do MCP do Assistente e recusa o resto
//! (comando, outros MCP, arquivo na home); a ferramenta `schedule`, que roda sem pedir e segura o turno, cancela o
//! turno.
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use hangar_api::assistant::RoundCall;
use hangar_claude_p::Output;
use hangar_claude_p::refresh_guard::SettlingChild;
use hangar_core::terminal_process::{self, CommandTree};
use serde_json::{Value, json};

use super::{Classified, Failure};

const SERVER: &str = "assistant";
/// A linha que o cliente acrescenta à saída no fim do turno, com o que a classificação precisa.
const END: &str = "hangar_acp_end";

static LIMITED: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)quota|rate limit|resource.?exhausted|usage limit").unwrap());
static LOGGED_OUT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)not logged in|not authenticated|unauthenticated|log ?in required|please (log ?in|sign ?in|authenticate)|sign in to continue|authentication (required|failed)").unwrap());

#[derive(Clone, Copy)]
enum Step {
    Initialize,
    Authenticate,
    Open,
    SetModel,
    Prompt,
}

impl Step {
    const fn method(self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::Authenticate => "authenticate",
            Self::Open => "session/new",
            Self::SetModel => "session/set_model",
            Self::Prompt => "session/prompt",
        }
    }
}

/// O cliente ACP de uma rodada, sem processo: recebe as linhas do `agy` e devolve as que vão para ele.
pub struct Driver {
    next_id: u64,
    waiting: HashMap<u64, Step>,
    cwd: String,
    url: String,
    token: String,
    model: Option<String>,
    prompt: Vec<Value>,
    session: Option<String>,
    refused: Vec<String>,
    /// O turno andou (texto ou ferramenta) depois da última recusa: a recusa que encerra o turno sem nada depois falhou.
    progressed: bool,
    cancelled: Option<String>,
    end: Option<Value>,
}

impl Driver {
    /// `images`: blocos `image` em base64 no formato do Claude (`source.media_type`, `source.data`).
    pub fn new(cwd: &Path, url: &str, token: &str, model: Option<&str>, text: &str, images: &[Value]) -> Self {
        let mut prompt: Vec<Value> = images
            .iter()
            .filter_map(|block| {
                let source = &block["source"];
                Some(json!({"type": "image", "mimeType": source["media_type"].as_str()?, "data": source["data"].as_str()?}))
            })
            .collect();
        prompt.push(json!({"type": "text", "text": text}));
        Self {
            next_id: 1,
            waiting: HashMap::new(),
            cwd: cwd.to_string_lossy().into_owned(),
            url: url.to_owned(),
            token: token.to_owned(),
            model: model.map(str::to_owned),
            prompt,
            session: None,
            refused: Vec::new(),
            progressed: true,
            cancelled: None,
            end: None,
        }
    }

    pub fn start(&mut self) -> Vec<String> {
        vec![self.request(Step::Initialize, json!({
            "protocolVersion": hangar_antigravity::acp::PROTOCOL_VERSION,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            "clientInfo": {"name": "hangar-assistant", "version": env!("CARGO_PKG_VERSION")},
        }))]
    }

    pub fn finished(&self) -> bool {
        self.end.is_some()
    }

    /// A linha de fim que a classificação lê; `None` enquanto o turno não acabou.
    pub fn summary(&self) -> Option<String> {
        let end = self.end.as_ref()?;
        Some(json!({"type": END, "stopReason": end["stopReason"], "error": end["error"], "prepare": end["prepare"], "refused": self.refused, "progressed": self.progressed, "cancelled": self.cancelled}).to_string())
    }

    pub fn feed(&mut self, line: &str) -> Vec<String> {
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line.trim()) else { return Vec::new() };
        let method = message.get("method").and_then(Value::as_str);
        match (method, message.get("id")) {
            (Some("session/request_permission"), Some(id)) => vec![self.permission(id, message.get("params").unwrap_or(&Value::Null))],
            // Pedido que não sabemos atender responde erro: pendurado, ele prende o turno.
            (Some(method), Some(id)) => vec![json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not supported: {method}")}}).to_string()],
            (Some("session/update"), None) => self.update(message.get("params").map_or(&Value::Null, |p| &p["update"])),
            (Some(_), None) => Vec::new(),
            (None, Some(id)) => match id.as_u64().and_then(|id| self.waiting.remove(&id)) {
                Some(step) => self.answer(step, message.get("result"), message.get("error")),
                None => Vec::new(),
            },
            (None, None) => Vec::new(),
        }
    }

    fn request(&mut self, step: Step, params: Value) -> String {
        let id = self.next_id;
        self.next_id += 1;
        self.waiting.insert(id, step);
        json!({"jsonrpc": "2.0", "id": id, "method": step.method(), "params": params}).to_string()
    }

    fn permission(&mut self, id: &Value, params: &Value) -> String {
        let call = &params["toolCall"];
        let ours = call["rawInput"]["ServerName"] == SERVER;
        let kind = if ours { "allow_once" } else { "reject_once" };
        if !ours {
            self.progressed = false;
            self.refused.push(call["title"].as_str().unwrap_or("ferramenta").chars().take(120).collect());
        }
        let option = params["options"].as_array().into_iter().flatten().find(|o| o["kind"] == kind).and_then(|o| o["optionId"].as_str());
        let outcome = option.map_or_else(|| json!({"outcome": "cancelled"}), |id| json!({"outcome": "selected", "optionId": id}));
        json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}).to_string()
    }

    fn update(&mut self, update: &Value) -> Vec<String> {
        if matches!(update["sessionUpdate"].as_str(), Some("agent_message_chunk" | "tool_call")) {
            self.progressed = true;
        }
        // Só a ferramenta `schedule` (título "Run schedule", com `DurationSeconds`): ler o esquema da tool `scheduled_tasks`
        // do MCP também tem "schedule" no título.
        let schedule = update["sessionUpdate"] == "tool_call"
            && (update["rawInput"].get("DurationSeconds").is_some() || update["title"] == "Run schedule");
        if schedule && self.cancelled.is_none() && let Some(session) = &self.session {
            self.cancelled = Some(update["title"].as_str().unwrap_or("schedule").to_owned());
            return vec![json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}).to_string()];
        }
        Vec::new()
    }

    fn answer(&mut self, step: Step, result: Option<&Value>, error: Option<&Value>) -> Vec<String> {
        if let Some(error) = error.filter(|e| !e.is_null()) {
            // Antes do pedido o turno nem começou: outro motor pode rodar no lugar.
            let prepare = !matches!(step, Step::Prompt);
            self.end = Some(json!({"error": format!("{}: {}", step.method(), error["message"].as_str().unwrap_or("sem resultado")), "prepare": prepare}));
            return Vec::new();
        }
        let result = result.unwrap_or(&Value::Null);
        match step {
            Step::Initialize => vec![self.request(Step::Authenticate, json!({"methodId": hangar_antigravity::acp::AUTH_PERSONAL}))],
            Step::Authenticate => {
                let server = json!({"type": "http", "name": SERVER, "url": self.url, "headers": [{"name": "Authorization", "value": format!("Bearer {}", self.token)}]});
                vec![self.request(Step::Open, json!({"cwd": self.cwd, "mcpServers": [server]}))]
            }
            Step::Open => {
                let Some(session) = result["sessionId"].as_str().map(str::to_owned) else {
                    self.end = Some(json!({"error": "session/new: sem sessionId", "prepare": true}));
                    return Vec::new();
                };
                self.session = Some(session.clone());
                match self.model.clone() {
                    Some(model) => vec![self.request(Step::SetModel, json!({"sessionId": session, "modelId": model}))],
                    None => vec![self.prompt()],
                }
            }
            Step::SetModel => vec![self.prompt()],
            Step::Prompt => {
                self.end = Some(json!({"stopReason": result["stopReason"]}));
                Vec::new()
            }
        }
    }

    fn prompt(&mut self) -> String {
        let session = self.session.clone().unwrap_or_default();
        let prompt = std::mem::take(&mut self.prompt);
        self.request(Step::Prompt, json!({"sessionId": session, "prompt": prompt}))
    }
}

/// Roda o `agy acp` já montado (programa, conta, ambiente) com o `Driver` até o fim do turno; o prazo e `stop` matam a
/// árvore. O stdout devolvido traz cada linha e, no fim, a linha `hangar_acp_end`.
///
/// # Errors
///
/// `Failure` quando o processo não sobe, passa do prazo, é parado ou a saída não se lê.
pub async fn run(
    mut command: tokio::process::Command,
    mut driver: Driver,
    timeout: Duration,
    on_line: &(dyn Fn(&str) + Sync),
    stop: impl std::future::Future<Output = ()>,
) -> Result<Output, Failure> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let failed = |e: std::io::Error| Failure::Start(format!("agy acp falhou ao iniciar: {}", e.kind()));
    let mut tree = CommandTree::configure(&mut command).map_err(failed)?;
    let mut child = command.spawn().map_err(failed)?;
    if let Err(e) = tree.attach(&child) {
        terminal_process::finish(&mut tree).await;
        let _ = child.wait().await;
        return Err(failed(e));
    }
    let (mut stdin, out, mut err) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let stderr = tokio::spawn(async move {
        let mut bytes = Vec::new();
        let _ = err.read_to_end(&mut bytes).await;
        bytes
    });
    let process = SettlingChild::new(tree, child);
    let mut kept = Vec::new();
    let work = tokio::time::timeout(timeout, async {
        for message in driver.start() {
            stdin.write_all(format!("{message}\n").as_bytes()).await?;
        }
        let mut reader = tokio::io::BufReader::new(out);
        let mut raw = Vec::new();
        while !driver.finished() && reader.read_until(b'\n', &mut raw).await? > 0 {
            let line = String::from_utf8_lossy(&raw).trim_end_matches(['\n', '\r']).to_string();
            raw.clear();
            on_line(&line);
            for message in driver.feed(&line) {
                stdin.write_all(format!("{message}\n").as_bytes()).await?;
            }
            kept.push(line);
        }
        Ok::<(), std::io::Error>(())
    });
    let done = tokio::select! {
        done = work => Some(done),
        () = stop => None,
    };
    process.stop().await;
    let stderr = String::from_utf8_lossy(&stderr.await.unwrap_or_default()).into_owned();
    match done {
        None => Err(Failure::Stopped),
        Some(Err(_)) => Err(Failure::Timeout),
        Some(Ok(Err(e))) => Err(Failure::Start(format!("agy acp falhou ao ler a saída: {}", e.kind()))),
        Some(Ok(Ok(()))) => {
            kept.extend(driver.summary());
            Ok(Output { code: i64::from(!driver.finished()), stdout: kept.join("\n"), stderr })
        }
    }
}

/// A linha mostra o turno andando: pedido de permissão, ferramenta ou texto do modelo.
pub fn turn_started(line: &str) -> bool {
    line.contains("\"session/request_permission\"")
        || (line.contains("\"session/update\"") && (line.contains("\"tool_call\"") || line.contains("\"agent_message_chunk\"")))
}

fn assistant_update(line: &str) -> Option<Value> {
    if !line.contains("\"session/update\"") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    let update = &value["params"]["update"];
    (update["rawInput"]["ServerName"] == SERVER).then(|| update.clone())
}

/// A chamada que começa (`tool_call` do MCP do Assistente).
pub(super) fn tool_calls(line: &str) -> Vec<(String, RoundCall)> {
    let Some(update) = assistant_update(line).filter(|u| u["sessionUpdate"] == "tool_call") else { return Vec::new() };
    let (Some(id), Some(tool)) = (update["toolCallId"].as_str(), update["rawInput"]["ToolName"].as_str()) else { return Vec::new() };
    vec![(id.to_owned(), super::started_call(tool, update["rawInput"]["Arguments"].clone()))]
}

/// A chamada que terminou (`tool_call_update` com `completed` ou `failed`).
pub(super) fn tool_results(line: &str) -> Vec<(String, Option<String>)> {
    let Some(update) = assistant_update(line).filter(|u| u["sessionUpdate"] == "tool_call_update") else { return Vec::new() };
    let Some(id) = update["toolCallId"].as_str() else { return Vec::new() };
    match update["status"].as_str() {
        Some("completed") => vec![(id.to_owned(), None)],
        Some("failed") => vec![(id.to_owned(), Some(String::new()))],
        _ => Vec::new(),
    }
}

pub(super) fn classify(out: &Output) -> Classified {
    let end = out.stdout.lines().rev().find_map(|line| serde_json::from_str::<Value>(line).ok().filter(|v| v["type"] == END));
    let Some(end) = end else {
        // Saiu antes do fim do turno: o motivo, quando há, está no stderr.
        if LIMITED.is_match(&out.stderr) {
            return Classified::Limited;
        }
        if LOGGED_OUT.is_match(&out.stderr) {
            return Classified::NotLoggedIn;
        }
        let line = out.stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("sem saída");
        return Classified::Failed(format!("o agy acp saiu sem resultado: {}", line.chars().take(300).collect::<String>()));
    };
    if let Some(error) = end["error"].as_str() {
        let text = format!("{error}\n{}", out.stderr);
        if LIMITED.is_match(&text) {
            return Classified::Limited;
        }
        if LOGGED_OUT.is_match(&text) {
            return Classified::NotLoggedIn;
        }
        if end["prepare"] == true {
            return Classified::Unavailable(error.to_owned());
        }
        return Classified::Failed(error.to_owned());
    }
    if let Some(title) = end["cancelled"].as_str() {
        return Classified::Failed(format!("o Antigravity tentou agendar ({title}) e o turno foi cancelado."));
    }
    let refused: Vec<&str> = end["refused"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    match end["stopReason"].as_str() {
        // Depois da recusa o turno andou: o que ele fez vale, e a recusa fica no log.
        Some("end_turn") if refused.is_empty() || end["progressed"] != false => {
            if !refused.is_empty() {
                tracing::info!(code = "assistant_agy_refused", refused = %refused.join(", "), "o agy pediu ferramenta recusada e terminou o turno");
            }
            Classified::Done
        }
        Some(_) if !refused.is_empty() => Classified::Failed(format!("o Antigravity tentou usar {} e foi recusado.", refused.join(", "))),
        Some(reason) => Classified::Failed(format!("o turno do Antigravity parou: {reason}.")),
        None => Classified::Failed("o turno do Antigravity terminou sem motivo.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver() -> Driver {
        Driver::new(Path::new("/tmp/rodada"), "http://127.0.0.1:8765/mcp/assistant/", "tok", Some("gemini-4"), "pedido", &[])
    }

    fn parse(line: &str) -> Value {
        serde_json::from_str(line).unwrap()
    }

    /// Abre a sessão como o `agy` responde.
    fn opened(driver: &mut Driver) {
        driver.start();
        let auth = driver.feed(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":2,"agentCapabilities":{"mcpCapabilities":{"http":true}}}}"#);
        assert_eq!(parse(&auth[0])["method"], "authenticate");
        let open = driver.feed(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#);
        let open = parse(&open[0]);
        assert_eq!(open["method"], "session/new");
        assert_eq!(open["params"]["mcpServers"][0]["headers"][0], json!({"name": "Authorization", "value": "Bearer tok"}));
        let model = driver.feed(r#"{"jsonrpc":"2.0","id":3,"result":{"sessionId":"s1"}}"#);
        assert_eq!(parse(&model[0])["params"], json!({"sessionId": "s1", "modelId": "gemini-4"}));
        let prompt = driver.feed(r#"{"jsonrpc":"2.0","id":4,"result":{}}"#);
        assert_eq!(parse(&prompt[0])["params"]["prompt"], json!([{"type": "text", "text": "pedido"}]));
    }

    #[test]
    fn only_the_assistant_mcp_is_allowed() {
        let mut driver = driver();
        opened(&mut driver);
        let ours = driver.feed(r#"{"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"toolCall":{"title":"MCP Tool spike_ping","kind":"execute","rawInput":{"Arguments":{},"ServerName":"assistant","ToolName":"spike_ping"}},"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#);
        assert_eq!(parse(&ours[0])["result"]["outcome"], json!({"outcome": "selected", "optionId": "allow"}));
        let shell = driver.feed(r#"{"jsonrpc":"2.0","id":10,"method":"session/request_permission","params":{"toolCall":{"title":"echo oi && ls /","kind":"execute","rawInput":{"CommandLine":"echo oi && ls /"}},"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#);
        assert_eq!(parse(&shell[0])["result"]["outcome"], json!({"outcome": "selected", "optionId": "deny"}));
        let hangar = driver.feed(r#"{"jsonrpc":"2.0","id":11,"method":"session/request_permission","params":{"toolCall":{"title":"MCP Tool who_am_i","rawInput":{"ServerName":"hangar","ToolName":"who_am_i"}},"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#);
        assert_eq!(parse(&hangar[0])["result"]["outcome"]["optionId"], "deny");
        driver.feed(r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}"#);
        let refused = Classified::Failed("o Antigravity tentou usar echo oi && ls /, MCP Tool who_am_i e foi recusado.".into());
        let out = Output { code: 0, stdout: driver.summary().unwrap(), stderr: String::new() };
        assert_eq!(classify(&out), refused, "a recusa encerrou o turno sem nada depois");
        let stuck = driver.summary().unwrap().replace("end_turn", "refusal");
        assert_eq!(classify(&Output { code: 0, stdout: stuck, stderr: String::new() }),
            Classified::Failed("o Antigravity tentou usar echo oi && ls /, MCP Tool who_am_i e foi recusado.".into()));
        let early = Output { code: 1, stdout: String::new(), stderr: "Error: Not logged in\n".into() };
        assert_eq!(classify(&early), Classified::NotLoggedIn, "saiu antes do fim: o stderr diz o motivo");
    }

    #[test]
    fn a_turn_that_goes_on_after_a_refusal_is_done() {
        let mut driver = driver();
        opened(&mut driver);
        driver.feed(r#"{"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"toolCall":{"title":"ls /","rawInput":{"CommandLine":"ls /"}},"options":[{"optionId":"deny","kind":"reject_once"}]}}"#);
        driver.feed(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}"#);
        driver.feed(r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}"#);
        assert_eq!(classify(&Output { code: 0, stdout: driver.summary().unwrap(), stderr: String::new() }), Classified::Done);
    }

    #[test]
    fn a_refused_model_lets_the_next_engine_run() {
        let mut driver = driver();
        driver.start();
        driver.feed(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        driver.feed(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#);
        driver.feed(r#"{"jsonrpc":"2.0","id":3,"result":{"sessionId":"s1"}}"#);
        driver.feed(r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32602,"message":"unknown model"}}"#);
        assert!(driver.finished(), "sem modelo o turno nem começa");
        let out = Output { code: 0, stdout: driver.summary().unwrap(), stderr: String::new() };
        assert_eq!(classify(&out), Classified::Unavailable("session/set_model: unknown model".into()));
        let mut refused = self::driver();
        refused.start();
        refused.feed(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        refused.feed(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"network down"}}"#);
        let out = Output { code: 0, stdout: refused.summary().unwrap(), stderr: "Authenticated as dono@x\n".into() };
        assert_eq!(classify(&out), Classified::Unavailable("authenticate: network down".into()), "\"Authenticated as\" não é falta de login");
        let out = Output { code: 0, stdout: out.stdout.replace("network down", "Please sign in to continue"), stderr: String::new() };
        assert_eq!(classify(&out), Classified::NotLoggedIn);
        assert!(!turn_started(r#"{"jsonrpc":"2.0","id":3,"result":{"sessionId":"s1"}}"#), "abrir a sessão não é o turno");
    }

    #[test]
    fn schedule_cancels_the_turn() {
        let mut driver = driver();
        opened(&mut driver);
        let cancel = driver.feed(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"Run schedule","kind":"other","status":"in_progress","rawInput":{"DurationSeconds":7200,"Prompt":"x"}}}}"#);
        assert_eq!(parse(&cancel[0])["method"], "session/cancel");
        driver.feed(r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"cancelled"}}"#);
        let out = Output { code: 0, stdout: driver.summary().unwrap(), stderr: String::new() };
        assert!(matches!(classify(&out), Classified::Failed(reason) if reason.contains("agendar")));
    }

    #[test]
    fn reading_the_scheduled_tasks_schema_is_not_the_schedule_tool() {
        let mut driver = driver();
        opened(&mut driver);
        let read = driver.feed(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":"c3","title":"File ../hangar/.gemini/antigravity-cli/mcp/assistant/scheduled_tasks.json","kind":"read","status":"in_progress","rawInput":{"Path":"/h/.gemini/antigravity-cli/mcp/assistant/scheduled_tasks.json"}}}}"#);
        assert!(read.is_empty(), "ler o esquema não cancela o turno");
    }

    #[test]
    fn reads_the_calls_and_the_ends() {
        let start = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":"c2","title":"MCP Tool spike_ping","kind":"execute","status":"in_progress","rawInput":{"Arguments":{"q":1},"ServerName":"assistant","ToolName":"spike_ping"}}}}"#;
        let calls = tool_calls(start);
        assert_eq!((calls[0].0.as_str(), calls[0].1.tool.as_str(), calls[0].1.arguments.clone()), ("c2", "spike_ping", json!({"q": 1})));
        let done = start.replace(r#""sessionUpdate":"tool_call""#, r#""sessionUpdate":"tool_call_update""#).replace("in_progress", "completed");
        assert_eq!(tool_results(&done), [("c2".to_owned(), None)]);
        let mut driver = driver();
        opened(&mut driver);
        driver.feed(r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}"#);
        assert_eq!(classify(&Output { code: 0, stdout: driver.summary().unwrap(), stderr: String::new() }), Classified::Done);
        let mut logged_out = Driver::new(Path::new("/tmp"), "u", "t", None, "p", &[]);
        logged_out.start();
        logged_out.feed(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        logged_out.feed(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}"#);
        assert_eq!(classify(&Output { code: 0, stdout: logged_out.summary().unwrap(), stderr: String::new() }), Classified::NotLoggedIn);
    }
}
