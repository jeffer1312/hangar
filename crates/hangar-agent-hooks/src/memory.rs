//! Contexto da conversa principal autorizado pelo servidor na abertura ou durante o turno.
mod recall;

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use hangar_core::pycompat::pyjson;

use crate::Context;

pub use recall::{drop_previous, recall};

const RECALL_TIMEOUT: Duration = Duration::from_millis(150);
const BRIEF_TIMEOUT: Duration = Duration::from_secs(3);
/// Cabe a escolha das notas no servidor, que tem 4 s para a rede.
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(6);
/// Existe só com a busca a cada mensagem ligada (`hangar_memory::settings::EACH_MESSAGE_FILE`).
const EACH_MESSAGE_FILE: &str = "each-message.json";
/// Mensagem maior que isto vai sem busca: um pedaço esconderia do servidor o que ficou de fora.
const PROMPT_BYTES: usize = 64 * 1024;

pub(super) fn output(
    stdin: &[u8],
    context: &Context,
    server: impl FnOnce() -> Result<(String, String), String>,
) -> Option<Vec<u8>> {
    if context.var("CP_PROVIDER") != Some("claude")
        || context.var("HANGAR_MEMORY_BETA") != Some("1")
    {
        return None;
    }
    let event: Value = serde_json::from_slice(stdin).ok()?;
    if !event["agent_id"].is_null() {
        return None;
    }
    let sid = event["session_id"].as_str().filter(|s| !s.is_empty())?;
    let name = event["hook_event_name"].as_str()?;
    let text = match name {
        "SessionStart"
            if matches!(
                event["source"].as_str()?,
                "startup" | "resume" | "clear" | "compact"
            ) =>
        {
            opening(context, sid, event["source"] == "clear", server)?
        }
        "UserPromptSubmit" | "PostToolUse" | "Stop" => {
            let session = Session::managed(context, sid)?;
            // Só quem vai consultar paga a procura pelo servidor: a maioria das ferramentas não consulta.
            let server = std::cell::LazyCell::new(server);
            let ask = |body| request(session, || (*server).clone(), body);
            let markers = context.config_base()?.join(".hangar-recall");
            let prompt = event["prompt"].as_str().filter(|_| name == "UserPromptSubmit");
            if let Some(answer) = prompt.zip(context.home.as_deref()).and_then(|(prompt, home)| message(home, prompt, ask)) {
                drop_previous(&markers, sid, ask);
                return hook_output(name, &answer?);
            }
            recall(
                &markers,
                sid,
                name,
                event["prompt_id"].as_str(),
                event["prompt"].as_str(),
                ask,
            )?
        }
        _ => return None,
    };
    hook_output(name, &text)
}

fn hook_output(event: &str, text: &str) -> Option<Vec<u8>> {
    let output = json!({"hookSpecificOutput":{"hookEventName":event,"additionalContext":text}});
    Some(format!("{}\n", pyjson::dumps(&output, false)).into_bytes())
}

/// As notas que servem à mensagem que o dono acabou de mandar. `None` quando a busca a cada mensagem não vale aqui
/// (desligada, sem chave ou num servidor anterior a ela): segue a do primeiro pedido. Desligada, nem consulta o servidor.
pub fn message(home: &Path, prompt: &str, request: impl FnOnce(Value) -> Option<Value>) -> Option<Option<String>> {
    let on = home.join(".hangar/memory").join(EACH_MESSAGE_FILE).exists();
    if !on || prompt.len() > PROMPT_BYTES || prompt.trim().is_empty() {
        return None;
    }
    let reply = request(json!({"action":"recall_message", "query":prompt}))?;
    (reply["active"] == true).then(|| context_text(&reply))
}

/// O mesmo, para o agente cujo hook só tem o ambiente do pane.
pub fn message_for(
    context: &Context,
    sid: &str,
    prompt: &str,
    server: impl FnOnce() -> Result<(String, String), String>,
) -> Option<String> {
    if context.var("HANGAR_MEMORY_BETA") != Some("1") || sid.is_empty() {
        return None;
    }
    let session = Session::managed(context, sid)?;
    message(context.home.as_deref()?, prompt, |body| request(session, server, body))?
}

/// A consulta só sai pelo loopback e depende da autorização do servidor para esta conversa.
pub fn brief(
    context: &Context,
    sid: &str,
    server: impl FnOnce() -> Result<(String, String), String>,
) -> Option<String> {
    opening(context, sid, false, server)
}

/// `cleared` diz ao servidor que a conversa acabou de ser trocada e que ele pode ainda não saber.
fn opening(
    context: &Context,
    sid: &str,
    cleared: bool,
    server: impl FnOnce() -> Result<(String, String), String>,
) -> Option<String> {
    if context.var("HANGAR_MEMORY_BETA") != Some("1") || sid.is_empty() {
        return None;
    }
    let response = request(
        Session { cleared, ..Session::managed(context, sid)? },
        server,
        json!({"action":"brief"}),
    )?;
    context_text(&response)
}

/// O texto de contexto da resposta do servidor (abertura ou recall); vazio é ausência.
pub fn context_text(result: &Value) -> Option<String> {
    result["context"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// O pool do Codex fornece a chave por conversa e não herda a identidade do pane.
pub fn recall_request(
    key: &str,
    sid: &str,
    name: Option<&str>,
    server: impl FnOnce() -> Result<(String, String), String>,
    body: Value,
) -> Option<Value> {
    request(
        Session {
            key,
            sid,
            name,
            pane: None,
            cleared: false,
        },
        server,
        body,
    )
}

#[derive(Clone, Copy)]
struct Session<'a> {
    key: &'a str,
    sid: &'a str,
    name: Option<&'a str>,
    pane: Option<&'a str>,
    cleared: bool,
}

impl<'a> Session<'a> {
    fn managed(context: &'a Context, sid: &'a str) -> Option<Self> {
        Some(Self {
            key: context.var("CP_SESSION_KEY")?,
            sid,
            name: Some(context.var("CP_SESSION_NAME")?),
            pane: context.var("TMUX_PANE"),
            cleared: false,
        })
    }
}

fn request(
    session: Session<'_>,
    server: impl FnOnce() -> Result<(String, String), String>,
    body: Value,
) -> Option<Value> {
    let timeout = match body["action"].as_str() {
        Some("brief") => BRIEF_TIMEOUT,
        Some("recall_message") => MESSAGE_TIMEOUT,
        _ => RECALL_TIMEOUT,
    };
    if session.key.is_empty() || session.sid.is_empty() {
        return None;
    }
    let (base, token) = server().ok()?;
    let port = base
        .strip_prefix("http://127.0.0.1:")?
        .parse::<u16>()
        .ok()?;
    if token.is_empty() {
        return None;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            // Só há HTTP no loopback. Carregar as raízes TLS da máquina atrasaria cada hook.
            .tls_certs_only([])
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()
            .ok()?;
        let mut request = client
            .post(format!("http://127.0.0.1:{port}/api/memory"))
            .bearer_auth(token)
            .header("x-hangar-key", session.key)
            .header("x-hangar-conversation", session.sid)
            .header("content-type", "application/json");
        if let Some(name) = session.name {
            request = request.header("x-hangar-session", name);
        }
        if let Some(pane) = session.pane {
            request = request.header("x-hangar-pane", pane);
        }
        // Vai no cabeçalho porque o corpo recusa campo desconhecido num servidor de versão anterior.
        if session.cleared {
            request = request.header("x-hangar-cleared", "1");
        }
        let mut response = request.body(body.to_string()).send().await.ok()?;
        if response.status() == reqwest::StatusCode::FORBIDDEN && body["action"] == "recall_take" {
            return Some(json!({"finished_without_match":true}));
        }
        if response.status() != reqwest::StatusCode::OK {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 32 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice::<Value>(&bytes).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn context() -> Context {
        let vars = [
            ("CP_PROVIDER", "claude"),
            ("HANGAR_MEMORY_BETA", "1"),
            ("CP_SESSION_KEY", "1234567890abcdef1234567890abcdef"),
            ("CP_SESSION_NAME", "proj"),
            ("TMUX_PANE", "%4"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into();
        Context { home: None, vars }
    }

    fn event(source: &str) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"hook_event_name":"SessionStart", "source":source, "session_id":"sid"}),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn memory_hook_only_delivers_the_authorized_session_start_context() {
        for (source, status) in [
            ("startup", 200),
            ("resume", 200),
            ("compact", 200),
            ("clear", 403),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"}") {
                    assert!(socket.read_buf(&mut request).await.unwrap() > 0);
                }
                let body = r#"{"context":"Decisão fixada"}"#;
                let response = format!(
                    "HTTP/1.1 {status} Response\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                String::from_utf8(request).unwrap()
            });
            let result = tokio::task::spawn_blocking(move || {
                output(&event(source), &context(), || {
                    Ok((format!("http://{address}"), "teste".into()))
                })
            })
            .await
            .unwrap();
            if status == 200 {
                let raw: Value =
                    serde_json::from_slice(&result.expect("faltou o índice autorizado")).unwrap();
                let hook = &raw["hookSpecificOutput"];
                assert_eq!(hook["hookEventName"], "SessionStart");
                assert_eq!(hook["additionalContext"], "Decisão fixada");
            } else {
                assert!(result.is_none());
            }
            let request = server.await.unwrap();
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("POST /api/memory "));
            assert!(headers.contains("x-hangar-key: 1234567890abcdef1234567890abcdef"));
            assert!(headers.contains("x-hangar-session: proj"));
            assert!(headers.contains("x-hangar-conversation: sid"));
            assert_eq!(headers.contains("x-hangar-cleared: 1"), source == "clear");
            assert_eq!(
                serde_json::from_str::<Value>(body).unwrap(),
                json!({"action":"brief"})
            );
        }
    }

    #[test]
    fn memory_hook_ignores_subagents_and_unmanaged_prompts() {
        let temp = tempfile::tempdir().unwrap();
        let reject = || panic!("não deveria consultar a memória privada");
        let mut ctx = context();
        ctx.home = Some(temp.path().into());
        let mut event = json!({
            "hook_event_name":"UserPromptSubmit", "session_id":"sid",
            "prompt_id":"turn-1", "prompt":"Qual é a regra?", "agent_id":"child"
        });
        assert!(output(event.to_string().as_bytes(), &ctx, reject).is_none());
        event["agent_id"] = Value::Null;
        for field in [
            "HANGAR_MEMORY_BETA",
            "CP_PROVIDER",
            "CP_SESSION_KEY",
            "CP_SESSION_NAME",
        ] {
            let mut missing = ctx.clone();
            missing.vars.remove(field);
            assert!(output(event.to_string().as_bytes(), &missing, reject).is_none());
        }
    }

    #[test]
    fn memory_hook_does_not_consult_the_server_outside_a_managed_open() {
        let reject = || panic!("não deveria consultar a memória privada");
        for field in [
            "HANGAR_MEMORY_BETA",
            "CP_PROVIDER",
            "CP_SESSION_KEY",
            "CP_SESSION_NAME",
        ] {
            let mut ctx = context();
            ctx.vars.remove(field);
            assert!(output(&event("startup"), &ctx, reject).is_none());
        }
        let submit = br#"{"hook_event_name":"UserPromptSubmit","session_id":"sid"}"#;
        assert!(output(submit, &context(), reject).is_none());
        assert!(
            output(&event("startup"), &context(), || Ok((
                "https://example.org".into(),
                "teste".into()
            )))
            .is_none()
        );
    }
}
