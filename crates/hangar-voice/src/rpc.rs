//! O `codex app-server` (e o MCP do computer) por JSON-RPC em linhas, sobre o cliente do `hangar-codex`.
use hangar_codex::client::{Client, ClientError, Incoming as CodexIncoming};
use serde_json::{Value, json};
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum RpcError { Spawn, Closed, Timeout, Server(String) }

pub enum Incoming { Notification { method: String, params: Value }, Request { id: Value, method: String, params: Value }, Exited }

/// Dono do filho: largar o `Rpc` derruba o processo e o grupo dele (o agente do computer é neto).
pub struct Rpc { client: Client, _child: Option<ChildGuard> }

struct ChildGuard(tokio::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(pid) = self.0.id() {
            let mut kill = std::process::Command::new("taskkill");
            kill.args(["/T", "/F", "/PID", &pid.to_string()]);
            { use std::os::windows::process::CommandExt; kill.creation_flags(0x0800_0000); }
            let _ = kill.output();
        }
        // SIGTERM ao grupo e, após uma folga, SIGKILL em quem ficou; a espera não pode travar quem largou o Rpc.
        #[cfg(unix)]
        if let Some(pgid) = self.0.id().filter(|&p| p > 1 && p <= i32::MAX as u32) {
            unsafe { libc::kill(-(pgid as i32), libc::SIGTERM); }
            std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(500)); unsafe { libc::kill(-(pgid as i32), libc::SIGKILL); } });
        }
    }
}

fn error(e: ClientError) -> RpcError {
    match e { ClientError::Timeout => RpcError::Timeout, ClientError::Rpc { message, .. } => RpcError::Server(message), _ => RpcError::Closed }
}

fn pump(mut from: tokio::sync::mpsc::Receiver<CodexIncoming>) -> async_channel::Receiver<Incoming> {
    let (tx, rx) = async_channel::unbounded();
    tokio::spawn(async move {
        while let Some(item) = from.recv().await {
            let item = match item {
                CodexIncoming::Notification { method, params } => Incoming::Notification { method, params },
                CodexIncoming::Request { id, method, params } =>
                    Incoming::Request { id: serde_json::to_value(id).unwrap_or(Value::Null), method, params },
            };
            if tx.send(item).await.is_err() { return; }
        }
        let _ = tx.send(Incoming::Exited).await;
    });
    rx
}

impl Rpc {
    pub async fn spawn(mut command: tokio::process::Command) -> Result<(Rpc, async_channel::Receiver<Incoming>), RpcError> {
        command.stderr(std::process::Stdio::null()).kill_on_drop(true);
        // CREATE_NO_WINDOW: sem console piscando ao ligar a voz.
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        // Grupo próprio: o Drop derruba os netos (o agente do HCC) junto, não só o filho direto.
        #[cfg(unix)]
        command.process_group(0);
        let (client, incoming, child) = Client::spawn_stdio(command).map_err(|_| RpcError::Spawn)?;
        Ok((Rpc { client, _child: Some(ChildGuard(child)) }, pump(incoming)))
    }

    pub fn over_lines(reader: impl tokio::io::AsyncRead + Unpin + Send + 'static, writer: impl tokio::io::AsyncWrite + Unpin + Send + 'static)
        -> (Rpc, async_channel::Receiver<Incoming>) {
        let (client, incoming) = Client::over_lines(reader, writer);
        (Rpc { client, _child: None }, pump(incoming))
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> { self.request_within(method, params, DEADLINE).await }

    pub async fn request_within(&self, method: &str, params: Value, deadline: Duration) -> Result<Value, RpcError> {
        self.client.request_method::<Value>(method, params, deadline).await.map_err(error)
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> { self.client.notify(method, params).await.map_err(error) }

    pub async fn respond(&self, id: Value, result: Value) -> Result<(), RpcError> {
        let id = serde_json::from_value(id).map_err(|_| RpcError::Closed)?;
        self.client.respond(id, Ok(result)).await.map_err(error)
    }
}

pub async fn handshake(rpc: &Rpc) -> Result<Value, RpcError> {
    rpc.request("initialize", json!({"clientInfo": {"name": "hangar_voice", "version": "1"}, "capabilities": {"experimentalApi": true}})).await?;
    rpc.notify("initialized", json!({})).await?;
    Ok(rpc.request("config/read", json!({"includeLayers": false})).await?["config"].clone())
}

/// As vozes da v3 que este Codex aceita; Codex anterior ao campo `v3` valida a v3 pela lista `v1`.
pub fn voices_from(listed: &Value) -> Option<Vec<String>> {
    let names = |key: &str| listed[key].as_array().map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect::<Vec<_>>())
        .filter(|list| !list.is_empty());
    if listed.get("v3").is_some() { names("v3") } else { names("v1") }
}

/// A lista do próprio Codex, com aperto de mão; `None` em qualquer falha.
/// `limit` vale para tudo (subida, aperto de mão e lista): Codex travado não prende a tela de configurações.
pub async fn fetch_voices(spawn: super::call::Spawn, limit: Duration) -> Option<Vec<String>> {
    tokio::time::timeout(limit, async {
        let (rpc, _incoming) = spawn().await.ok()?;
        handshake(&rpc).await.ok()?;
        let listed = rpc.request("thread/realtime/listVoices", json!({})).await.ok()?;
        voices_from(&listed["voices"])
    }).await.ok().flatten()
}

/// Sem a lista do Codex, a voz salva segue: quem a valida é o próprio Codex na abertura, com erro visível.
pub fn voice_allowed(codex: Option<&[String]>, voice: &str) -> bool { codex.is_none_or(|list| list.iter().any(|v| v == voice)) }

/// Modelos que a conta oferece (`id` e `model` de cada item, ocultos incluídos); `None` quando a lista não veio inteira.
pub async fn account_models(rpc: &Rpc) -> Option<Vec<String>> {
    let (mut names, mut cursor) = (Vec::new(), Value::Null);
    for _ in 0..32 {
        let page = rpc.request("model/list", json!({"cursor": cursor, "limit": 100, "includeHidden": true})).await.ok()?;
        for item in page["data"].as_array()? {
            names.extend(["id", "model"].iter().filter_map(|k| item[*k].as_str().map(str::to_owned)));
        }
        cursor = page["nextCursor"].clone();
        if cursor.is_null() { return Some(names); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn request_reply_server_request_and_exit() {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (read, mut write) = tokio::io::split(theirs);
        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            let req: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req["method"], "thread/start");
            write.write_all(format!("{}\n", json!({"id": req["id"], "result": {"thread": {"id": "t1"}}})).as_bytes()).await.unwrap();
            write.write_all(format!("{}\n", json!({"id": 7, "method": "item/tool/call", "params": {"tool": "list_sessions"}})).as_bytes()).await.unwrap();
            let reply: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(reply["id"], 7);
            assert_eq!(reply["result"]["success"], true);
        });
        let (r, w) = tokio::io::split(ours);
        let (rpc, incoming) = Rpc::over_lines(r, w);
        let started = rpc.request("thread/start", json!({})).await.unwrap();
        assert_eq!(started["thread"]["id"], "t1");
        let Ok(Incoming::Request { id, method, .. }) = incoming.recv().await else { panic!("pedido do servidor") };
        assert_eq!(method, "item/tool/call");
        rpc.respond(id, json!({"success": true})).await.unwrap();
        server.await.unwrap();
        assert!(matches!(incoming.recv().await, Ok(Incoming::Exited)), "fim do outro lado vira Exited");
    }

    #[tokio::test]
    async fn server_error_carries_message() {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (read, mut write) = tokio::io::split(theirs);
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            let req: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            write.write_all(format!("{}\n", json!({"id": req["id"], "error": {"code": -1, "message": "conversation is not running"}})).as_bytes()).await.unwrap();
        });
        let (r, w) = tokio::io::split(ours);
        let (rpc, _incoming) = Rpc::over_lines(r, w);
        assert!(matches!(rpc.request("x", json!({})).await, Err(RpcError::Server(m)) if m == "conversation is not running"));
    }
}

#[cfg(test)]
mod voice_list_tests {
    use super::*;

    #[test]
    fn the_v3_list_wins_and_an_older_codex_falls_back_to_v1() {
        let both = json!({"v1": ["cove"], "v2": ["marin"], "v3": ["cove", "aube"], "defaultV1": "cove", "defaultV2": "marin"});
        assert_eq!(voices_from(&both), Some(vec!["cove".to_owned(), "aube".to_owned()]));
        let old = json!({"v1": ["cove", "sol"], "v2": ["marin"], "defaultV1": "cove", "defaultV2": "marin"});
        assert_eq!(voices_from(&old), Some(vec!["cove".to_owned(), "sol".to_owned()]), "sem v3, a v3 valida pela v1");
        assert_eq!(voices_from(&json!({"v3": []})), None, "lista vazia não substitui nada");
        assert_eq!(voices_from(&json!({})), None);
    }

    #[tokio::test]
    async fn a_codex_that_never_answers_gives_up_within_the_limit() {
        let (ours, _theirs) = tokio::io::duplex(1 << 10);
        let (r, w) = tokio::io::split(ours);
        let silent: super::super::call::Spawn = Box::new(move || Box::pin(async move { Ok(Rpc::over_lines(r, w)) }));
        let started = std::time::Instant::now();
        assert!(fetch_voices(silent, Duration::from_millis(200)).await.is_none());
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn a_saved_voice_passes_unless_the_codex_list_says_otherwise() {
        let list = vec!["sol".to_owned(), "aube".to_owned()];
        assert!(voice_allowed(Some(&list), "aube"));
        assert!(!voice_allowed(Some(&list), "verse"), "a lista do Codex manda");
        assert!(voice_allowed(None, "aube"), "sem a lista, quem valida é o próprio Codex na abertura");
    }

    #[tokio::test]
    async fn the_list_comes_from_the_codex_itself() {
        let (spawn, _seen, _push) = crate::test_support::fake_app_server();
        let voices = fetch_voices(spawn, Duration::from_secs(5)).await.expect("o Codex respondeu");
        assert!(voices.contains(&"viola".to_owned()) && voices.contains(&"sol".to_owned()), "{voices:?}");
    }
}
