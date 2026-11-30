//! Servidor de teste da voz: pastas temporárias, Python falso atrás, app-server falso e prazos curtos.
use crate::fake::{self, Fake};
use axum::{Router, http::header::CONTENT_TYPE, response::IntoResponse, routing::get};
use hangar_server::groups::peers::{PeerBook, PeerClient};
use hangar_server::voice::call::Spawn;
use hangar_server::voice::hub::{SpawnFactory, TestParts, VoiceHub};
use hangar_server::voice::rpc::Rpc;
use serde_json::{Value, json};
use std::{net::SocketAddr, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

const GRACE: Duration = Duration::from_millis(400);

fn hub(home: &Path, claude_dir: PathBuf, spawn: Option<SpawnFactory>, accounts: Vec<String>, grace: Duration) -> Arc<VoiceHub> {
    Arc::new(VoiceHub::with_parts(TestParts { home: home.to_path_buf(), claude_dir, grace, spawn, accounts: Some(accounts) }))
}

/// Só a configuração (Task 3): nenhuma chamada sobe.
pub async fn server(home: &Path) -> SocketAddr { server_with_accounts(home, vec!["default".into()]).await }

/// Como `server`, com as contas Codex que o servidor enxerga.
pub async fn server_with_accounts(home: &Path, accounts: Vec<String>) -> SocketAddr {
    server_with_accounts_and_python(home, accounts).await.0
}

/// Também devolve o Python falso para provar que a borda da voz não encaminhou o pedido.
pub async fn server_with_accounts_and_python(home: &Path, accounts: Vec<String>) -> (SocketAddr, Arc<Fake>) {
    let (python, _) = fake::spawn_fake().await;
    let mut state = hangar_server::routes::AppState::new(fake::config(""));
    state.voice = hub(home, home.join(".claude"), None, accounts, GRACE);
    (fake::spawn_state(state).await, python)
}

type Seen = Arc<Mutex<Vec<Value>>>;
type Push = Arc<Mutex<Option<UnboundedSender<Value>>>>;

pub struct TestVoice {
    pub addr: SocketAddr,
    pub python: Arc<Fake>,
    pub devices: Arc<hangar_server::connect::devices::Store>,
    /// Pasta pessoal do servidor de teste; a voz grava em `.hangar/voz` dentro dela.
    pub home: PathBuf,
    /// Pasta do convidado com login `GUEST`, quando o servidor tem um.
    pub guest_root: Option<String>,
    /// O cadastro desse convidado, para revogá-lo no meio da chamada.
    pub guests: Option<Arc<hangar_server::login_guests::store::Store>>,
    seen: Seen,
    push: Push,
    _home: tempfile::TempDir,
}

/// Token do convidado com login dos servidores de `voice_server_with_guest`.
pub const GUEST: &str = "convidado-com-login";
pub const GUEST_ID: &str = "ana";
/// Outro convidado do mesmo servidor.
pub const GUEST2: &str = "outro-convidado-com-login";

fn js(v: Value) -> axum::response::Response { ([(CONTENT_TYPE, "application/json")], v.to_string()).into_response() }

/// A API deste servidor no papel da própria: a lista com a sessão `hangar`, o resto vazio.
async fn fake_api() -> SocketAddr {
    let app = Router::new()
        .route("/api/sessions", get(|| async { js(json!([{"name": "hangar", "provider": "claude", "state": "idle"}])) }))
        .fallback(|| async { js(json!({})) });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

/// Um app-server falso por chamada, todos anotando no mesmo `seen`. Cada `thread/realtime/start` devolve `v=0 answer <n>`.
fn fake_app_servers(seen: Seen, push: Push) -> SpawnFactory {
    Arc::new(move || -> Spawn {
        // Um duplex por sentido: quando o `Rpc` cai, o lado que ele escreve some inteiro e o falso lê o fim (`<eof>`).
        // Com um duplex só, o leitor do cliente seguraria a outra metade para sempre.
        let (client_out, read) = tokio::io::duplex(1 << 20);
        let (write, client_in) = tokio::io::duplex(1 << 20);
        let (push_tx, mut pushed) = tokio::sync::mpsc::unbounded_channel::<Value>();
        *push.lock().unwrap() = Some(push_tx);
        let seen = seen.clone();
        tokio::spawn(async move {
            let write = Arc::new(tokio::sync::Mutex::new(write));
            let w = write.clone();
            tokio::spawn(async move { while let Some(v) = pushed.recv().await { let _ = w.lock().await.write_all(format!("{v}\n").as_bytes()).await; } });
            let mut lines = BufReader::new(read).lines();
            let mut starts = 0;
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).unwrap();
                seen.lock().unwrap().push(msg.clone());
                let result = match msg["method"].as_str() {
                    Some("initialize") => json!({}),
                    Some("config/read") => json!({"config": {"model": "gpt-test"}}),
                    Some("thread/start") => json!({"thread": {"id": "t1"}, "model": "gpt-test"}),
                    Some("thread/realtime/start") => {
                        starts += 1;
                        let sdp = format!("v=0 answer {starts}");
                        let w = write.clone();
                        tokio::spawn(async move {
                            let note = json!({"method": "thread/realtime/sdp", "params": {"threadId": "t1", "sdp": sdp}});
                            let _ = w.lock().await.write_all(format!("{note}\n").as_bytes()).await;
                        });
                        json!({})
                    }
                    Some(_) => json!({}),
                    None => continue,
                };
                if msg.get("id").is_some() {
                    let _ = write.lock().await.write_all(format!("{}\n", json!({"id": msg["id"], "result": result})).as_bytes()).await;
                }
            }
            // A chamada largou o `Rpc`: em produção é o app-server derrubado.
            seen.lock().unwrap().push(json!({"method": "<eof>"}));
        });
        Box::new(move || Box::pin(async move { Ok(Rpc::over_lines(client_in, client_out)) }))
    })
}

/// App-server que nem sobe, como um `codex` que falha ao iniciar.
fn failing_app_server() -> SpawnFactory {
    Arc::new(|| -> Spawn { Box::new(|| Box::pin(async { Err(hangar_server::voice::rpc::RpcError::Spawn) })) })
}

/// `own_api`: `false` = API falsa; `true` = o próprio servidor de teste (o caminho real até o Python falso).
async fn build(account: Option<&str>, own_api: bool) -> TestVoice { build_with(account, own_api, false, GRACE).await }

async fn build_with(account: Option<&str>, own_api: bool, failing: bool, grace: Duration) -> TestVoice {
    build_full(account, own_api, failing, grace, false).await
}

async fn build_full(account: Option<&str>, own_api: bool, failing: bool, grace: Duration, guest: bool) -> TestVoice {
    let home = crate::physical_tempdir();
    let claude_dir = home.path().join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    if let Some(account) = account {
        let dir = home.path().join(".hangar/voz");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), json!({"voice": null, "codex_account": account,
            "organizer": {"direct": {"effort": "low"}, "plan": {"effort": "low"}}}).to_string()).unwrap();
    }
    let (seen, push): (Seen, Push) = (Arc::default(), Arc::default());
    let (python, _) = fake::spawn_fake().await;
    let mut state = hangar_server::routes::AppState::new(fake::config(""));
    let spawn = if failing { failing_app_server() } else { fake_app_servers(seen.clone(), push.clone()) };
    state.voice = hub(home.path(), claude_dir, Some(spawn), vec!["default".into()], grace);
    // Nunca os peers reais da máquina.
    state.peers = Arc::new(PeerClient::new(PeerBook::new(None)));
    // O `set_self` do servidor não sobrescreve este (é gravado uma vez só).
    if !own_api { state.voice.set_self(fake_api().await, "t"); }
    let devices = Arc::new(hangar_server::connect::devices::Store::new(home.path().join("connect"), None));
    state.connect_devices = devices.clone();
    let mut guests = None;
    let guest_root = guest.then(|| {
        use hangar_server::login_guests::{Service, Settings};
        let root = home.path().join("ana");
        std::fs::create_dir_all(&root).unwrap();
        let service = Service::new(Settings { guests: home.path().join("guests.json"), vault: home.path().join("vault.json"),
            runtime_config: home.path().join("runtime-config.json"), sync_enabled: false, bootstrap: String::new(),
            secret: b"fixture".to_vec(), secure: false, rate_max: 10.into(), rate_window: 300.into() });
        service.store.create("Ana", root.to_str().unwrap(), false, true, GUEST_ID.into(), GUEST.into()).unwrap();
        let other = home.path().join("bia");
        std::fs::create_dir_all(&other).unwrap();
        service.store.create("Bia", other.to_str().unwrap(), false, true, "bia".into(), GUEST2.into()).unwrap();
        state.share = None;
        guests = Some(service.store.clone());
        state.login_guests = Arc::new(service);
        root.to_string_lossy().into_owned()
    });
    let addr = fake::spawn_state(state).await;
    TestVoice { addr, python, devices, home: home.path().to_path_buf(), guest_root, guests, seen, push, _home: home }
}

pub async fn voice_server() -> TestVoice { build(None, false).await }

/// Com o convidado com login `GUEST`; `own_api` como em `build`.
pub async fn voice_server_with_guest(own_api: bool) -> TestVoice { build_full(None, own_api, false, GRACE, true).await }

pub async fn voice_server_with_account(account: &str) -> TestVoice { build(Some(account), false).await }

pub async fn voice_server_self_api() -> TestVoice { build(None, true).await }

pub async fn voice_server_failing_spawn() -> TestVoice { build_with(None, false, true, GRACE).await }

/// Prazo sem dono longo: a chamada só acaba no prazo do teste se alguém a encerrar de propósito.
pub async fn voice_server_with_long_grace() -> TestVoice { build_with(None, false, false, Duration::from_secs(120)).await }

impl TestVoice {
    pub fn app_server_saw(&self, method: &str) -> bool { self.count(method) > 0 }

    pub fn count(&self, method: &str) -> usize { self.seen.lock().unwrap().iter().filter(|m| m["method"] == method).count() }

    pub fn last(&self, method: &str) -> Value {
        self.seen.lock().unwrap().iter().rev().find(|m| m["method"] == method).cloned().unwrap_or(Value::Null)
    }

    /// Como `app_server_saw`, esperando até 2 s: o pedido sai da chamada em outra tarefa.
    pub async fn app_server_sees(&self, method: &str) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline {
            if self.app_server_saw(method) { return true; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    pub fn push(&self, v: Value) {
        let _ = self.push.lock().unwrap().as_ref().expect("nenhum app-server subiu").send(v);
    }

    /// Fala do usuário no turno `turn`, como a voz delega: libera as ferramentas desse turno.
    pub fn spoken_turn(&self, turn: &str, text: &str) {
        let delegation = format!("<realtime_delegation>\n<input>{text}</input>\n<transcript_delta>user: {text}</transcript_delta>\n</realtime_delegation>");
        self.push(json!({"method": "item/started", "params": {"threadId": "t1", "turnId": turn,
            "item": {"type": "userMessage", "id": format!("item-{turn}"), "content": [{"type": "text", "text": delegation}]}}}));
    }

    /// Chamada de ferramenta do organizador; a resposta volta com o mesmo `id`.
    pub fn tool(&self, id: u64, name: &str, args: Value, turn: &str) {
        self.push(json!({"id": id, "method": "item/tool/call", "params": {"tool": name, "arguments": args, "turnId": turn, "threadId": "t1"}}));
    }

    /// O `result` que a chamada mandou ao pedido `id`.
    pub async fn reply_to(&self, id: u64) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let found = self.seen.lock().unwrap().iter().find(|m| m["id"] == id && m.get("result").is_some()).map(|m| m["result"].clone());
            if let Some(result) = found { return result; }
            assert!(tokio::time::Instant::now() < deadline, "a chamada não respondeu a ferramenta {id}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
