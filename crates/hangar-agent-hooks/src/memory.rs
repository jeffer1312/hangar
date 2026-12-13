//! O hook só entrega o índice que o servidor autorizou para a vida da sessão.
use crate::Context;
use hangar_core::pycompat::pyjson;
use serde_json::{Value, json};
use std::time::Duration;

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
    // UserPromptSubmit ficaria no transcript e duplicaria o índice na retomada.
    if event["hook_event_name"] != "SessionStart"
        || !matches!(
            event["source"].as_str()?,
            "startup" | "resume" | "clear" | "compact"
        )
        || !event["agent_id"].is_null()
    {
        return None;
    }
    let sid = event["session_id"].as_str().filter(|s| !s.is_empty())?;
    let text = brief(context, sid, server)?;
    let output =
        json!({"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":text}});
    Some(format!("{}\n", pyjson::dumps(&output, false)).into_bytes())
}

/// A consulta só sai pelo loopback e depende da autorização do servidor para esta conversa.
pub fn brief(
    context: &Context,
    sid: &str,
    server: impl FnOnce() -> Result<(String, String), String>,
) -> Option<String> {
    if context.var("HANGAR_MEMORY_BETA") != Some("1") || sid.is_empty() {
        return None;
    }
    let key = context.var("CP_SESSION_KEY")?;
    let name = context.var("CP_SESSION_NAME")?;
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
    let result = runtime.block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .ok()?;
        let mut request = client
            .post(format!("http://127.0.0.1:{port}/api/memory"))
            .bearer_auth(token)
            .header("x-hangar-key", key)
            .header("x-hangar-session", name)
            .header("x-hangar-conversation", sid)
            .header("content-type", "application/json");
        if let Some(pane) = context.var("TMUX_PANE") {
            request = request.header("x-hangar-pane", pane);
        }
        let mut response = request.body(r#"{"action":"brief"}"#).send().await.ok()?;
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
    })?;
    result["context"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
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
            assert_eq!(
                serde_json::from_str::<Value>(body).unwrap(),
                json!({"action":"brief"})
            );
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
