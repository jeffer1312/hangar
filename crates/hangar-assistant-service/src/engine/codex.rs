//! A rodada no `codex exec`: uma execução por rodada, sem o `config.toml` da conta (`--ignore-user-config`),
//! com o MCP do Assistente por `-c` e o token da rodada numa variável de ambiente.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use hangar_api::assistant::RoundCall;
use hangar_claude_p::Output;
use serde_json::{Value, json};

use super::Classified;

/// A variável que o `bearer_token_env_var` do MCP lê: o token fica fora da linha de comando.
pub const TOKEN_ENV: &str = "HANGAR_ASSISTANT_TOKEN";
const SERVER: &str = "assistant";
/// Sem o `config.toml` da conta, sem conversa gravada e sem poder escrever no disco.
const FLAGS: [&str; 7] = ["--ignore-user-config", "--ignore-rules", "--ephemeral", "--skip-git-repo-check", "--sandbox", "read-only", "--json"];

static LIMITED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)usage limit|rate limit|quota exceeded").unwrap());
static LOGGED_OUT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)not logged in|codex login|unauthorized|token (?:has )?expired").unwrap());

/// Converte o esforço da configuração do Assistente para o nome aceito pelo Codex (`model_reasoning_effort`).
fn codex_effort(effort: &str) -> Option<&'static str> {
    match effort {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "max" => Some("xhigh"),
        _ => None,
    }
}

/// Os argumentos do `codex exec` até o login da conta, que vem depois (`harness::codex_account_overrides`), e o `-` do
/// pedido pelo stdin, que fecha a linha. `minimal` é a configuração mínima do ditado (sem shell, pesquisa, imagem, skills,
/// plugins, apps).
pub fn args(minimal: BTreeMap<String, Value>, model: Option<&str>, effort: Option<&str>, url: &str, dir: &Path, images: &[PathBuf]) -> Vec<String> {
    let mut args = vec!["exec".to_owned()];
    // Antes das flags: o `--image` aceita vários valores e engoliria o `-` do fim.
    args.extend(images.iter().map(|image| format!("--image={}", image.to_string_lossy())));
    args.extend(FLAGS.map(String::from));
    if let Some(model) = model {
        args.extend(["--model".to_owned(), model.to_owned()]);
    }
    if let Some(level) = effort.and_then(codex_effort) {
        args.extend(["-c".to_owned(), format!("model_reasoning_effort=\"{level}\"")]);
    }
    // Menos o `mcp_servers = {}` dela, que apagaria o do Assistente.
    let minimal = minimal.into_iter().filter(|(key, _)| key != "mcp_servers");
    let round = [
        (format!("mcp_servers.{SERVER}.url"), json!(url)),
        (format!("mcp_servers.{SERVER}.bearer_token_env_var"), json!(TOKEN_ENV)),
        (format!("mcp_servers.{SERVER}.default_tools_approval_mode"), json!("approve")),
    ];
    args.extend(overrides(minimal.chain(round).chain(traces_in(dir))));
    args
}

/// Como `args`, para o pedido que desenha uma imagem. Fora da configuração mínima: ela desliga a ferramenta de imagem e o que
/// a chama. Sem `--model`: o escolhido para conversar pode não saber desenhar.
pub fn drawing_args(dir: &Path, photo: Option<&Path>) -> Vec<String> {
    let mut args = vec!["exec".to_owned()];
    args.extend(photo.map(|photo| format!("--image={}", photo.to_string_lossy())));
    args.extend(FLAGS.map(String::from));
    // O que levaria o pedido da pessoa a programas e contas de fora.
    let closed = [("web_search", json!("disabled")), ("features.hooks", json!(false)), ("features.apps", json!(false)), ("features.plugins", json!(false))];
    args.extend(overrides(closed.map(|(key, value)| (key.to_owned(), value)).into_iter().chain(traces_in(dir))));
    args
}

/// O log, o banco e o histórico da execução vão para a pasta do pedido, que some com ele.
fn traces_in(dir: &Path) -> [(String, Value); 3] {
    [
        ("log_dir".to_owned(), json!(dir.join("logs").to_string_lossy())),
        ("sqlite_home".to_owned(), json!(dir.join("state").to_string_lossy())),
        ("history.persistence".to_owned(), json!("none")),
    ]
}

fn overrides(config: impl Iterator<Item = (String, Value)>) -> impl Iterator<Item = String> {
    config.flat_map(|(key, value)| ["-c".to_owned(), format!("{key}={value}")])
}

/// O `thread_id` da primeira linha: o nome da pasta em que o `codex` deixa a imagem.
pub fn thread_id(line: &str) -> Option<String> {
    let value: Value = serde_json::from_str(line).ok().filter(|value: &Value| value["type"] == "thread.started")?;
    value["thread_id"].as_str().filter(|id| is_thread_id(id)).map(str::to_owned)
}

/// Só o que serve de nome de pasta: ele vira caminho de algo que se apaga.
pub fn is_thread_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn mcp_item(line: &str, kind: &str) -> Option<Value> {
    if !line.starts_with("{\"type\":\"item.") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    let item = &value["item"];
    (value["type"] == kind && item["type"] == "mcp_tool_call" && item["server"] == SERVER).then(|| item.clone())
}

/// A chamada que começa (`item.started` de `mcp_tool_call` do servidor do Assistente).
pub(super) fn tool_calls(line: &str) -> Vec<(String, RoundCall)> {
    let Some(item) = mcp_item(line, "item.started") else { return Vec::new() };
    let (Some(id), Some(tool)) = (item["id"].as_str(), item["tool"].as_str()) else { return Vec::new() };
    vec![(id.to_owned(), super::started_call(tool, item["arguments"].clone()))]
}

/// A chamada que terminou; com `status: failed` ou `error`, o código que abre a mensagem.
pub(super) fn tool_results(line: &str) -> Vec<(String, Option<String>)> {
    let Some(item) = mcp_item(line, "item.completed") else { return Vec::new() };
    let Some(id) = item["id"].as_str() else { return Vec::new() };
    let failed = item["status"] == "failed" || !item["error"].is_null();
    let message = item["error"]["message"].as_str().or_else(|| item["result"]["content"][0]["text"].as_str()).unwrap_or_default();
    vec![(id.to_owned(), failed.then(|| super::error_code(message)))]
}

/// `turn.completed` sem `turn.failed` e saída 0 é feito, mesmo com um `error` no caminho (reconexão); o resto se lê pela mensagem da falha e pelo
/// stderr (onde o `codex` sem login escreve "Not logged in").
pub fn classify(out: &Output) -> Classified {
    let mut completed = false;
    let mut turn_failed = false;
    let mut failure: Option<String> = None;
    for line in out.stdout.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else { continue };
        match value["type"].as_str() {
            Some("turn.completed") => completed = true,
            Some("turn.failed") => {
                turn_failed = true;
                failure = value["error"]["message"].as_str().map(str::to_owned).or(failure);
            }
            Some("error") => failure = value["message"].as_str().map(str::to_owned).or(failure),
            _ => {}
        }
    }
    if completed && !turn_failed && out.code == 0 {
        return Classified::Done;
    }
    let text = format!("{}\n{}", failure.as_deref().unwrap_or_default(), out.stderr);
    if LIMITED.is_match(&text) {
        return Classified::Limited;
    }
    if LOGGED_OUT.is_match(&text) {
        return Classified::NotLoggedIn;
    }
    let stderr = out.stderr.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("WARNING") && !l.starts_with("- "));
    Classified::Failed(match (failure, stderr) {
        (Some(failure), _) => failure,
        (None, Some(line)) => line.chars().take(300).collect(),
        (None, None) => format!("o codex exec saiu sem resultado (código {}).", out.code),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linhas medidas do `codex exec --json` 0.177.4 com o MCP do Assistente.
    const STARTED: &str = r#"{"type":"item.started","item":{"id":"item_1","type":"mcp_tool_call","server":"assistant","tool":"spike_ping","arguments":{},"result":null,"error":null,"status":"in_progress"}}"#;
    const COMPLETED: &str = r#"{"type":"item.completed","item":{"id":"item_1","type":"mcp_tool_call","server":"assistant","tool":"spike_ping","arguments":{},"result":{"content":[{"type":"text","text":"pong-1"}],"structured_content":null},"error":null,"status":"completed"}}"#;
    const DONE: &str = r#"{"type":"turn.completed","usage":{"input_tokens":67622,"cached_input_tokens":44988,"cache_write_input_tokens":0,"output_tokens":81,"reasoning_output_tokens":0}}"#;

    fn minimal() -> BTreeMap<String, Value> {
        serde_json::from_str(include_str!("../../../../resources/dictation-codex-config.json")).unwrap()
    }

    fn out(code: i64, stdout: &[&str], stderr: &str) -> Output {
        Output { code, stdout: stdout.join("\n"), stderr: stderr.to_owned() }
    }

    #[test]
    fn reads_the_assistant_calls_and_their_end() {
        let calls = tool_calls(STARTED);
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].0.as_str(), calls[0].1.tool.as_str(), calls[0].1.failed), ("item_1", "spike_ping", true));
        assert_eq!(tool_results(COMPLETED), [("item_1".to_owned(), None)]);
        let other = STARTED.replace(r#""server":"assistant""#, r#""server":"codex""#);
        assert!(tool_calls(&other).is_empty(), "só o servidor do Assistente conta");
        let failed = COMPLETED.replace(r#""error":null,"status":"completed""#, r#""error":{"message":"assistant_denied: recusada"},"status":"failed""#);
        assert_eq!(tool_results(&failed), [("item_1".to_owned(), Some("assistant_denied".to_owned()))]);
    }

    #[test]
    fn classifies_the_measured_ends() {
        assert_eq!(classify(&out(0, &[STARTED, COMPLETED, DONE], "WARNING: This thread is configured to ask a human for approval.")), Classified::Done);
        assert_eq!(classify(&out(1, &[], "Error: Not logged in. Run `codex login` or set CODEX_API_KEY.")), Classified::NotLoggedIn);
        let limit = r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit. Try again at 3:05 PM."}}"#;
        assert_eq!(classify(&out(1, &[limit], "")), Classified::Limited);
        let broken = r#"{"type":"turn.failed","error":{"message":"stream disconnected before completion"}}"#;
        assert_eq!(classify(&out(1, &[broken], "")), Classified::Failed("stream disconnected before completion".into()));
        assert_eq!(classify(&out(2, &[], "WARNING: x\nerro de verdade\n")), Classified::Failed("erro de verdade".into()));
        let reconnect = r#"{"type":"error","message":"Reconnecting... 1/5"}"#;
        assert_eq!(classify(&out(0, &[reconnect, DONE], "")), Classified::Done, "o turno terminou: a reconexão não é falha");
    }

    #[test]
    fn the_drawing_keeps_the_image_tool_and_the_photo_before_the_flags() {
        let dir = Path::new("/tmp/desenho");
        let args = drawing_args(dir, Some(Path::new("/tmp/desenho/photo.jpg")));
        assert_eq!(args[..3], ["exec".to_owned(), "--image=/tmp/desenho/photo.jpg".to_owned(), "--ignore-user-config".to_owned()]);
        for wanted in ["--ephemeral", "read-only", "--json", "features.hooks=false", "history.persistence=\"none\""] {
            assert!(args.iter().any(|arg| arg == wanted), "falta {wanted}: {args:?}");
        }
        assert!(!args.iter().any(|arg| arg.starts_with("features.image_generation") || arg.starts_with("features.shell") || arg == "--model"), "{args:?}");
        assert!(!drawing_args(dir, None).iter().any(|arg| arg.starts_with("--image")));
    }

    #[test]
    fn the_thread_id_is_only_what_serves_as_a_folder_name() {
        let started = r#"{"type":"thread.started","thread_id":"01a2d2d4-7709-7be2-8b9d-259004ceb17c"}"#;
        assert_eq!(thread_id(started).as_deref(), Some("01a2d2d4-7709-7be2-8b9d-259004ceb17c"));
        assert_eq!(thread_id(&started.replace("01a2d2d4", "../01a2d2d4")), None);
        assert_eq!(thread_id(r#"{"type":"turn.started"}"#), None);
    }

    #[test]
    fn the_token_stays_out_of_the_arguments_and_the_shell_off() {
        let dir = Path::new("/tmp/rodada");
        let args = args(minimal(), Some("gpt-6"), None, "http://127.0.0.1:8765/mcp/assistant/", dir, &[PathBuf::from("/tmp/rodada/a.png")]);
        assert_eq!(args[..2], ["exec".to_owned(), "--image=/tmp/rodada/a.png".to_owned()]);
        for wanted in ["--ignore-user-config", "features.shell_tool=false", "web_search=\"disabled\"", "mcp_servers.assistant.bearer_token_env_var=\"HANGAR_ASSISTANT_TOKEN\""] {
            assert!(args.iter().any(|a| a == wanted), "falta {wanted}: {args:?}");
        }
        assert!(!args.iter().any(|a| a.starts_with("mcp_servers={")), "o mínimo do ditado não apaga o MCP do Assistente");
        assert!(!args.iter().any(|a| a.starts_with("model_reasoning_effort=")), "sem esforço configurado não fixa o campo");

        let with_high = super::args(minimal(), Some("gpt-6"), Some("high"), "http://127.0.0.1:8765/mcp/assistant/", dir, &[]);
        assert!(with_high.iter().any(|a| a == "model_reasoning_effort=\"high\""), "{with_high:?}");
        let with_max = super::args(minimal(), Some("gpt-6"), Some("max"), "http://127.0.0.1:8765/mcp/assistant/", dir, &[]);
        assert!(with_max.iter().any(|a| a == "model_reasoning_effort=\"xhigh\""), "{with_max:?}");
    }
}
