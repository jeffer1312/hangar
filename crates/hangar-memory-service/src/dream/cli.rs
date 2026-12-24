//! O modelo do sonho pelo `claude -p`: só ferramentas de arquivo, presas à pasta de trabalho, sem
//! nada da conta (CLAUDE.md, hooks, MCP) no contexto.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use hangar_dream::run::{Auth, BoxFut, Call, Model, ModelError, Reply};
use serde_json::Value;

pub const CALL_TIMEOUT: Duration = Duration::from_secs(20 * 60);

static NO_CREDIT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)credit balance (?:is )?too low").unwrap());

pub struct ClaudeModel {
    pub hangar_dir: std::path::PathBuf,
    pub generation: u64,
    pub host: std::sync::Arc<dyn crate::host::Host>,
    pub api_key: String,
}

impl Model for ClaudeModel {
    fn call<'a>(&'a self, call: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
        Box::pin(async move {
            let out = match self.run(&call).await {
                Ok(out) => out,
                Err(Failure::Timeout) => return Err(ModelError::Timeout { cost_usd: call.budget_usd }),
                // Sem a linha `result` o custo não é conhecido; o teto inteiro inventaria gasto de quem parou no começo.
                Err(Failure::Stopped) => return Err(ModelError::Stopped { cost_usd: 0.0 }),
                Err(Failure::Start(e)) => return Err(ModelError::Other(e)),
            };
            // A chave só vai no ambiente; se o CLI a ecoar num erro, ela não sai daqui.
            classify(&out).map_err(|e| match e {
                ModelError::Other(text) if !self.api_key.is_empty() => ModelError::Other(text.replace(&self.api_key, "[chave]")),
                other => other,
            })
        })
    }
}

/// Por que a chamada não chegou a ter saída.
pub enum Failure {
    Start(String),
    Timeout,
    Stopped,
}

impl ClaudeModel {
    async fn run(&self, call: &Call<'_>) -> Result<hangar_claude_p::Output, Failure> {
        if super::progress::stopping() || !hangar_memory::settings::read(&self.hangar_dir)
            .is_ok_and(|s| s.generation == self.generation) {
            return Err(Failure::Stopped);
        }
        let login = match &call.auth {
            Auth::Key => Login::Key(&self.api_key),
            Auth::Account(dir) => Login::Account(Some(dir)),
        };
        let mut stop = super::progress::STOP.subscribe();
        let spec = Spec {
            model: call.model,
            effort: call.effort,
            input: Input::Text(&call.prompt),
            workdir: call.workdir,
            budget_usd: Some(call.budget_usd),
            login,
            tools: "Read,Write,Edit,Glob,Grep",
            mcp_config: None,
            allowed_tools: None,
            permission_mode: Some("acceptEdits"),
            timeout: CALL_TIMEOUT,
            env_prefixes: &["ANTHROPIC_", "CLAUDE_"],
            on_line: call.on_line,
        };
        run(self.host.claude_command(), spec, async move {
            let _ = stop.wait_for(|stop| *stop).await;
        })
        .await
    }
}

/// Quem paga a chamada.
pub enum Login<'a> {
    /// Chave de API, com uma pasta de conta vazia: a chamada nunca cai no login de uma conta.
    Key(&'a str),
    /// Pasta de config da conta; `None` é a conta padrão do servidor.
    Account(Option<&'a Path>),
}

/// O pedido no stdin do `claude -p`.
#[derive(Clone, Copy)]
pub enum Input<'a> {
    Text(&'a str),
    /// Vai com `--input-format stream-json`: só assim o pedido leva imagem.
    Turn(&'a Turn),
}

/// Uma linha `stream-json` de turno do usuário. Só [`Turn::new`] a monta: o formato e a flag não se desencontram.
pub struct Turn(String);

impl Turn {
    /// Os blocos (`image` em base64) antes do texto.
    #[must_use]
    pub fn new(mut content: Vec<Value>, text: &str) -> Self {
        content.push(serde_json::json!({"type": "text", "text": text}));
        let turn = serde_json::json!({"type": "user", "session_id": "", "parent_tool_use_id": null,
            "message": {"role": "user", "content": content}});
        Self(format!("{turn}\n"))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// O que muda entre quem usa o `claude -p` enxuto (o Sonho, o Assistente). O ambiente limpo, o prazo, o
/// Parar e a árvore morta no fim são os mesmos.
pub struct Spec<'a> {
    pub model: &'a str,
    /// `--effort`; `None` usa o esforço padrão do modelo no Claude CLI.
    pub effort: Option<&'a str>,
    pub input: Input<'a>,
    pub workdir: &'a Path,
    /// `--max-budget-usd`; `None` roda sem teto em dólar.
    pub budget_usd: Option<f64>,
    pub login: Login<'a>,
    /// `--tools`.
    pub tools: &'a str,
    /// Arquivo de `--mcp-config`. Sem ele não há MCP nenhum, e vai `--safe-mode`, que também tira o MCP.
    pub mcp_config: Option<&'a Path>,
    pub allowed_tools: Option<&'a str>,
    pub permission_mode: Option<&'a str>,
    pub timeout: Duration,
    /// Prefixos das variáveis do servidor que não descem para o CLI, além das privadas.
    pub env_prefixes: &'a [&'a str],
    /// Cada linha do `stream-json`, inteira.
    pub on_line: &'a (dyn Fn(&str) + Sync),
}

/// Roda o `claude` de `command` com `-p`; `stop` pronto mata a árvore e devolve `Stopped`. O stdout devolvido fica sem as
/// mensagens da conversa (ver [`conversation`]).
pub async fn run(
    command: Option<tokio::process::Command>,
    spec: Spec<'_>,
    stop: impl std::future::Future<Output = ()>,
) -> Result<hangar_claude_p::Output, Failure> {
    let Some(mut command) = command else { return Err(Failure::Start("claude CLI não encontrado".into())) };
    // `stream-json` (que exige `--verbose`) solta cada passo na hora; a última linha é a mesma do `json`.
    command
        .args(["-p", "--model", spec.model, "--output-format", "stream-json", "--verbose"]);
    if let Some(effort) = spec.effort {
        command.args(["--effort", effort]);
    }
    if let Some(budget) = spec.budget_usd {
        command.arg("--max-budget-usd").arg(format!("{budget:.4}"));
    }
    match spec.mcp_config {
        None => command.args(["--safe-mode", "--setting-sources", "", "--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#]),
        Some(path) => command.args(["--setting-sources", "", "--strict-mcp-config", "--mcp-config"]).arg(path),
    };
    command.args(["--no-session-persistence", "--tools", spec.tools]);
    let stdin_text = match spec.input {
        Input::Text(text) => text,
        Input::Turn(turn) => {
            command.args(["--input-format", "stream-json"]);
            turn.as_str()
        }
    };
    if let Some(allowed) = spec.allowed_tools {
        command.args(["--allowedTools", allowed]);
    }
    if let Some(mode) = spec.permission_mode {
        command.args(["--permission-mode", mode]);
    }
    command.current_dir(spec.workdir);
    // Nada da autoridade do servidor nem de outra conta: só o que esta chamada escolheu.
    for key in hangar_core::terminal_process::PRIVATE_ENV_KEYS {
        command.env_remove(key);
    }
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy();
        if spec.env_prefixes.iter().any(|p| k.starts_with(p)) {
            command.env_remove(&key);
        }
    }
    let _empty_config;
    match spec.login {
        Login::Key(key) => {
            _empty_config = tempfile::Builder::new().prefix("hangar-dream-cfg-").tempdir().map_err(|e| Failure::Start(e.to_string()))?;
            command.env("ANTHROPIC_API_KEY", key).env("CLAUDE_CONFIG_DIR", _empty_config.path());
        }
        Login::Account(Some(dir)) => {
            command.env("CLAUDE_CONFIG_DIR", dir);
        }
        // A conta padrão é a do servidor: a pasta dele, se ele tiver uma, volta depois da limpeza.
        Login::Account(None) => {
            if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
                command.env("CLAUDE_CONFIG_DIR", dir);
            }
        }
    }
    stream(command, stdin_text, spec.timeout, spec.on_line, &|line| !conversation(line), stop, "claude -p").await
}

/// Roda o comando já montado: escreve `stdin_text`, passa cada linha do stdout a `on_line` e guarda as que `keep`
/// aceita; o prazo e `stop` matam a árvore inteira. `what` nomeia o programa nas falhas.
///
/// # Errors
///
/// `Failure` quando o processo não sobe, passa do prazo, é parado ou a saída não se lê.
pub async fn stream(
    mut command: tokio::process::Command,
    stdin_text: &str,
    timeout: Duration,
    on_line: &(dyn Fn(&str) + Sync),
    keep: &(dyn Fn(&str) -> bool + Sync),
    stop: impl std::future::Future<Output = ()>,
    what: &str,
) -> Result<hangar_claude_p::Output, Failure> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let failed = |e: std::io::Error| Failure::Start(format!("{what} falhou ao iniciar: {}", e.kind()));
    let mut tree = hangar_core::terminal_process::CommandTree::configure(&mut command).map_err(failed)?;
    let mut child = command.spawn().map_err(failed)?;
    if let Err(e) = tree.attach(&child) {
        hangar_core::terminal_process::finish(&mut tree).await;
        let _ = child.wait().await;
        return Err(failed(e));
    }
    let (mut stdin, mut out, mut err) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    // Rodada cancelada no meio não mata o Claude no meio da renovação do token.
    let mut process = hangar_claude_p::refresh_guard::SettlingChild::new(tree, child);
    let work = tokio::time::timeout(timeout, async {
        let write = async {
            let r = stdin.write_all(stdin_text.as_bytes()).await;
            drop(stdin);
            r
        };
        let mut o = Vec::new();
        let read_out = async {
            let mut reader = tokio::io::BufReader::new(&mut out);
            let mut raw = Vec::new();
            // Em bytes: um UTF-8 quebrado no meio de uma conversa lida não derruba a chamada.
            while reader.read_until(b'\n', &mut raw).await? > 0 {
                let line = String::from_utf8_lossy(&raw).trim_end_matches(['\n', '\r']).to_string();
                raw.clear();
                on_line(&line);
                if keep(&line) {
                    o.extend_from_slice(line.as_bytes());
                    o.push(b'\n');
                }
            }
            Ok::<(), std::io::Error>(())
        };
        let mut e = Vec::new();
        let (_, ro, re) = tokio::join!(write, read_out, err.read_to_end(&mut e));
        let status = process.child().wait().await;
        (ro.and(re.map(|_| ())).and(status), o, e)
    });
    let done = tokio::select! {
        done = work => Some(done),
        () = stop => None,
    };
    // Mata a árvore inteira, como no prazo: só o `kill_on_drop` deixaria os filhos do CLI.
    process.stop().await;
    let Some(done) = done else {
        return Err(Failure::Stopped);
    };
    match done {
        Ok((Ok(status), o, e)) => Ok(hangar_claude_p::Output {
            code: status.code().map_or(-1, i64::from),
            stdout: String::from_utf8_lossy(&o).into_owned(),
            stderr: String::from_utf8_lossy(&e).into_owned(),
        }),
        Ok((Err(e), _, _)) => Err(Failure::Start(format!("{what} falhou ao ler a saída: {}", e.kind()))),
        Err(_) => Err(Failure::Timeout),
    }
}

/// As mensagens trazem o texto das conversas e integrações lidas; na classificação ele faria qualquer
/// falha parecer "limite da conta". Fica só o resto, onde está a linha `result`.
fn conversation(line: &str) -> bool {
    ["{\"type\":\"assistant\"", "{\"type\":\"user\"", "{\"type\":\"system\""].iter().any(|p| line.starts_with(p))
}

/// Lê o JSON final do `claude -p --output-format json`. As linhas da conversa não contam, nem quando
/// quem chama devolveu o stdout inteiro.
pub fn classify(out: &hangar_claude_p::Output) -> Result<Reply, ModelError> {
    let kept = hangar_claude_p::Output {
        code: out.code,
        stdout: out.stdout.lines().filter(|l| !conversation(l)).collect::<Vec<_>>().join("\n"),
        stderr: out.stderr.clone(),
    };
    let out = &kept;
    let result: Option<Value> = out.stdout.lines().rev().find_map(|l| serde_json::from_str::<Value>(l.trim()).ok().filter(|v| v["type"] == "result"));
    let cost = result.as_ref().and_then(|r| r["total_cost_usd"].as_f64()).unwrap_or(0.0);
    let text = result.as_ref().and_then(|r| r["result"].as_str()).unwrap_or("").to_string();
    // Sem `errors` na linha, o campo não entra: `Value::Null` viraria o motivo "null".
    let errors = result.as_ref().map(|r| errors_text(&r["errors"])).unwrap_or_default();
    let all = format!("{text}\n{errors}\n{}", out.stderr);
    // Sucesso primeiro: uma resposta boa pode citar "credit balance too low" de uma transcrição.
    match result.as_ref() {
        Some(r) if r["is_error"] == false && out.code == 0 => Ok(Reply { cost_usd: cost, text }),
        Some(r) if r["subtype"] == "error_max_budget_usd" => Err(ModelError::Budget { cost_usd: cost }),
        _ if NO_CREDIT.is_match(&all) => Err(ModelError::NoCredit),
        _ if hangar_claude_p::limited(out) => Err(ModelError::Limited),
        _ if hangar_claude_engine::refuses_login(&all) => Err(ModelError::NotLoggedIn),
        // Sem a linha de resultado não há custo nem motivo confiável; só o código sai daqui.
        None => Err(ModelError::Other("dream_unparsed_output".into())),
        // O `result` de uma resposta com erro é a frase do motivo; `errors` e stderr só quando ele vem vazio.
        _ => Err(ModelError::Other(last_line([&text, &errors, &out.stderr].into_iter().find(|t| !t.trim().is_empty()).map_or("", String::as_str)))),
    }
}

fn errors_text(errors: &Value) -> String {
    match errors {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(|item| item.as_str().map_or_else(|| item.to_string(), str::to_owned)).collect::<Vec<_>>().join("; "),
        _ => String::new(),
    }
}

pub fn last_line(text: &str) -> String {
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("sem saída");
    line.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_is_one_stream_json_line_with_the_images_before_the_text() {
        let image = serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "cG5n"}});
        let turn = Turn::new(vec![image.clone()], "pedido");
        let line = turn.as_str();
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1, "{line}");
        let turn: Value = serde_json::from_str(line).unwrap();
        assert_eq!(turn["type"], "user");
        assert_eq!(turn["message"]["role"], "user");
        assert_eq!(turn["message"]["content"], serde_json::json!([image, {"type": "text", "text": "pedido"}]));
    }

    fn out(code: i64, stdout: &str) -> hangar_claude_p::Output {
        hangar_claude_p::Output { code, stdout: stdout.into(), stderr: String::new() }
    }

    #[test]
    fn reads_the_measured_answers() {
        let ok = out(0, r#"{"type":"result","subtype":"success","is_error":false,"result":"feito","total_cost_usd":0.00286507}"#);
        let reply = classify(&ok).unwrap();
        assert_eq!(reply.text, "feito");
        assert!((reply.cost_usd - 0.00286507).abs() < 1e-12);
        let budget = out(1, r#"{"type":"result","subtype":"error_max_budget_usd","is_error":true,"terminal_reason":"budget_exhausted","total_cost_usd":0.00024536}"#);
        assert_eq!(classify(&budget).err(), Some(ModelError::Budget { cost_usd: 0.00024536 }));
        let credit = out(1, r#"{"type":"result","subtype":"success","is_error":true,"result":"Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits.","total_cost_usd":0}"#);
        assert_eq!(classify(&credit).err(), Some(ModelError::NoCredit));
        assert_eq!(classify(&out(1, "lixo")).err(), Some(ModelError::Other("dream_unparsed_output".into())));
        let logged_out = out(1, r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login","total_cost_usd":0}"#);
        assert_eq!(classify(&logged_out).err(), Some(ModelError::NotLoggedIn));
        let refused = out(1, r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Falhou ao abrir o MCP"}"#);
        assert_eq!(classify(&refused).err(), Some(ModelError::Other("Falhou ao abrir o MCP".into())));
        let listed = out(1, r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["MCP fora do ar"]}"#);
        assert_eq!(classify(&listed).err(), Some(ModelError::Other("MCP fora do ar".into())));
        assert_eq!(
            hangar_dream::run::DreamError::Model(ModelError::Other("dream_unparsed_output".into())).to_string(),
            "dream_unparsed_output"
        );
    }
}
