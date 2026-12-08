//! `/input` e `/steer` de sessão Claude servidos pelo Rust: o corpo e o código de cada resposta do ator
//! vêm do golden congelado (sem gerador), e o resto prova a rota inteira com um cano falso.
use crate::fake;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fake::*;
use hangar_server::routes::AppState;
use hangar_server::runtime::gateway::RuntimeRegistry;
use hangar_server::runtime::protocol::{CanoBinding, ClockSample, RuntimeError, RuntimeReply, RuntimeTarget};
use hangar_server::runtime::queue::{Action, State, Store};
use hangar_server::runtime::terminal::TerminalTarget;
use hangar_server::session_write::input::*;
use hangar_server::terminal_input::TerminalBinding;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const OP: &str = "OP";

fn golden(name: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../backend/tests/fixtures/contract/session_write").join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A resposta do ator no golden: `{disposition,payload}`, ou o texto `codigo: mensagem` da falha.
fn reply(v: &Value) -> Result<RuntimeReply, RuntimeError> {
    if let Some(text) = v.as_str() {
        let (code, message) = text.split_once(": ").unwrap();
        return Err(RuntimeError::new(code, message));
    }
    Ok(RuntimeReply { operation_id: OP.into(), disposition: serde_json::from_value(v["disposition"].clone()).unwrap(), payload: v["payload"].clone() })
}

#[test]
fn input_answers_match_the_python_golden() {
    let cases = golden("input.json");
    assert!(cases.len() >= 25, "o golden tem os casos do brief");
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let params = Params { text: case["text"].as_str().unwrap(), steer: case["steer"].as_bool().unwrap(),
            terminal: case["terminal"].as_bool().unwrap(), codex: case["provider"] == "codex", kimi: case["provider"] == "kimi", operation_id: OP };
        let (sent, diary) = classify(&params, &reply(&case["reply"]));
        // O golden antigo não fornece o resultado do controle terminal por entrada.
        let steered = wants_steer_queue(&params, &sent) && !case["queue"].is_null() && was_steered(OP, params.kimi, &reply(&case["queue"]));
        let (status, body) = input_answer(&sent, steered);
        assert_eq!((status.as_u16(), body), (case["expect"]["status"].as_u64().unwrap() as u16, case["expect"]["body"].clone()), "{name}");
        let want: Vec<(&str, Option<&str>)> = case["diary"].as_array().unwrap().iter()
            .map(|d| (d["event"].as_str().unwrap(), d["code"].as_str())).collect();
        match diary {
            None => assert!(want.is_empty(), "{name}: faltou o diário {want:?}"),
            Some((event, code)) => {
                assert_eq!(want.len(), 1, "{name}: diário a mais {event}");
                assert_eq!(event, want[0].0, "{name}");
                // O código do Python para falha é o nome da classe da exceção; só os de aviso são comparáveis.
                if event != "runtime.send_failed" { assert_eq!(Some(code.as_str()), want[0].1, "{name}"); }
            }
        }
    }
}

#[test]
fn codex_slash_command_rides_the_queue_and_a_sibling_message_steers_the_turn() {
    // No Codex a barra entra na fila como qualquer texto (`_send_one_codex_locked`): adiada, ela sai depois
    // sozinha, então "mande de novo" faria a skill rodar duas vezes.
    let codex = |text: &'static str, steer: bool| Params { text, steer, terminal: true, codex: true, kimi: false, operation_id: OP };
    let reply = |disposition: &str| Ok(RuntimeReply { operation_id: OP.into(), disposition: serde_json::from_value(json!(disposition)).unwrap(), payload: json!({}) });
    for disposition in ["deferred", "unknown"] {
        let (sent, _) = classify(&codex("/skill revisar", false), &reply(disposition));
        let (status, body) = input_answer(&sent, false);
        assert_eq!((status.as_u16(), body["ok"].clone(), body["delivered"].clone()), (200, json!(true), json!(false)), "{disposition}");
    }
    // Recado de sessão-irmã (`steer: true`) orienta o turno em curso do Codex com terminal, como o `steer_queue` do Python.
    let (sent, _) = classify(&codex("olha isto", true), &reply("deferred"));
    assert!(wants_steer_queue(&codex("olha isto", true), &sent));
}

#[test]
fn steer_answers_match_the_python_golden() {
    let cases = golden("steer.json");
    assert!(cases.len() >= 19);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let control = reply(&case["reply"]);
        let (status, body) = if case["terminal"].as_bool().unwrap() {
            match steer_terminal_control(&control) {
                Err(refused) => refused,
                Ok(promoted) => steer_terminal_done(promoted, &match &case["confirm"] {
                    Value::Null => Ok(json!({})),
                    text if text.is_string() => reply(text).map(|_| json!({})),
                    done => Ok(done.clone()),
                }),
            }
        } else {
            steer_headless(!case["text"].is_null(), case["provider"] == "codex", &control)
        };
        assert_eq!((status.as_u16(), body), (case["expect"]["status"].as_u64().unwrap() as u16, case["expect"]["body"].clone()), "{name}");
    }
}

/// Cano Claude falso: confirma o que recebe com o `outcome` dado (`written`, `unknown`, `not_written`).
async fn cano(outcome: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let (read, mut write) = tokio::io::split(stream);
                let mut reader = BufReader::new(read);
                let mut header = String::new();
                if reader.read_line(&mut header).await.is_err() || header != "secret-test\n" { return; }
                let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
                    "pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
                write.write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
                loop {
                    let mut raw = String::new();
                    if reader.read_line(&mut raw).await.unwrap_or(0) == 0 { return; }
                    let envelope: Value = serde_json::from_str(&raw).unwrap();
                    let ack = json!({"type":"cano_input_ack","operation_id":envelope["operation_id"],"outcome":outcome});
                    let _ = write.write_all(format!("{ack}\n").as_bytes()).await;
                }
            });
        }
    });
    format!("tcp:{address}")
}

pub(crate) async fn registry() -> Arc<RuntimeRegistry> {
    Arc::new(RuntimeRegistry::new("instance-test".into()).with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1"))))
}

pub(crate) async fn open_headless(registry: &RuntimeRegistry, dir: &Path, name: &str, outcome: &'static str) {
    registry.open(RuntimeTarget { key: format!("k-{name}"), generation: 1, name: name.into(), provider: "claude".into(),
        metadata: json!({"name": name, "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding { pid: 42, escuta: cano(outcome).await, token: "secret-test".into(), versao: 2 },
        lease_path: dir.join(format!("{name}.lock")), state_path: dir.join(format!("{name}.queue-state.json")),
        projection_dir: dir.join(format!("{name}-projection")), transcript: dir.join(format!("{name}.jsonl")), created: 0.0 }).await.unwrap();
}

/// Entrada com terminal e uma linha parada na fila, cujos fatos o Python falso não sabe dar: a
/// manutenção falha e o retrato dela passa a dizer `terminal_facts` (o vínculo não se confirma).
pub(crate) async fn open_sick_terminal(registry: &RuntimeRegistry, dir: &Path, name: &str) {
    let (state_path, projection_dir) = (dir.join(format!("{name}.state")), dir.join(format!("{name}.projection")));
    let mut store = Store::open(&state_path, &projection_dir, State::new(&format!("k-{name}"), 1, name, vec![])).unwrap();
    let clock = ClockSample { monotonic_s: 0.0, epoch_s: 1.0 };
    store.exec(1, "append", clock, Action::Append { text: "parada".into(), delivered: false, ts: None, pre_transcript: false, entry_id: Some("e1".into()) }).unwrap();
    drop(store);
    let binding = TerminalBinding { name: name.into(), pane: "%1".into(), conversation: "sid".into(), generation: 1, created: 1,
        mux_argv: vec!["/does-not-exist/hangar-test-tmux".into()], windows: false, clipboard_lock_path: None };
    let transcript = dir.join(format!("{name}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    let mut events = registry.subscribe();
    registry.open_terminal(TerminalTarget { key: format!("k-{name}"), generation: 1, name: name.into(), binding,
        lease_path: dir.join(format!("{name}.lease")), state_path, projection_dir, transcript, created: 0.0, plugin_key: None,
        metadata: hangar_server::terminal_facts::TerminalMetadata { config_dir:dir.into(),agent_pid:std::process::id(),agent_birth:hangar_server::terminal_facts::agent_birth(std::process::id()).unwrap(),legacy_import_after:None,fingerprint:"fixture".into(),origin:"uds:fixture".into() } }).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while registry.writable(name).await.unwrap().healthy {
            let _ = events.recv().await;
        }
    }).await.expect("a entrada de terminal não ficou doente");
}

async fn serve(registry: Arc<RuntimeRegistry>, wait: Duration) -> (Arc<Fake>, std::net::SocketAddr) {
    let (python, _) = spawn_fake().await;
    let mut state = AppState::new(config("127.0.0.1"));
    state.diag = python.bind_diary(state.diag.clone());
    state.write_gate_wait = wait;
    assert!(state.state.runtime.set(registry).is_ok());
    let addr = spawn_state_for(&python, state).await;
    (python, addr)
}

async fn post(server: std::net::SocketAddr, name: &str, route: &str, body: &str) -> (u16, Value) {
    let response = client().post(format!("http://{server}/api/sessions/{name}/{route}"))
        .header("content-type", "application/json").header("authorization", format!("Bearer {OWNER}"))
        .body(body.to_owned()).send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

async fn diary_of(python: &Fake, event: &str) -> Vec<Value> {
    crate::fake::wait_diary(python.diary_dir(), |row| row["evento"] == event).await.into_iter().filter(|row| row["evento"] == event).collect()
}

#[tokio::test]
async fn headless_input_is_served_in_rust_without_reaching_python() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, body) = post(server, "s", "input", r#"{"text":"oi"}"#).await;
    assert_eq!((status, body), (200, json!({"ok": true, "delivered": true, "steered": false, "native": false})));
}

/// Recado `[de: …]` para sessão sem terminal: o Rust o escreve no socket de mensagens do próprio Claude,
/// achado pelo registro do CLI na pasta da conta, sem passar pelo Python nem pelo cano.
#[cfg(unix)]
#[tokio::test]
async fn headless_native_message_goes_to_the_claude_socket_without_python() {
    use tokio::io::AsyncReadExt;
    // A classe do recado sai da memória de modo: a conversa confirmada em bypass.
    let memory = Arc::new(std::sync::Mutex::new(hangar_server::state::permission::PermissionMemory::default()));
    memory.lock().unwrap().observe("sid-1", "bypassPermissions");
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(RuntimeRegistry::new("instance-test".into())
        .with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1"))).with_permissions(memory)
        .with_native_inbox_dir(dir.path().into()));
    registry.bind_lifecycle();
    let socket = dir.path().join("claude.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let frames = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).await.unwrap();
        serde_json::from_str::<Value>(raw.trim()).unwrap()
    });
    let sessions = dir.path().join("conta/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("1.json"), json!({"pid": std::process::id(), "sessionId": "sid-1", "messagingSocketPath": socket}).to_string()).unwrap();
    registry.open(RuntimeTarget { key: "k-s".into(), generation: 1, name: "s".into(), provider: "claude".into(),
        metadata: json!({"name": "s", "headless": true, "session_id": "sid-1", "initialized": true, "config_dir": dir.path().join("conta")}),
        binding: CanoBinding { pid: 42, escuta: cano("not_written").await, token: "secret-test".into(), versao: 2 },
        lease_path: dir.path().join("s.lock"), state_path: dir.path().join("s.queue-state.json"),
        projection_dir: dir.path().join("s-projection"), transcript: dir.path().join("s.jsonl"), created: 0.0 }).await.unwrap();
    let handle = registry.handle("k-s", 1).await.unwrap();
    let (python, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, body) = post(server, "s", "input", r#"{"text":"[de: par] oi"}"#).await;
    assert_eq!((status, body["native"].as_bool()), (200, Some(true)), "{body}");
    let frame = tokio::time::timeout(Duration::from_secs(5), frames).await.unwrap().unwrap();
    let content = frame["message"]["content"].as_str().unwrap();
    assert!(content.contains("from-name=\"par\"") && content.contains("from-mode=\"bypass\"") && content.contains("[de: par] oi"), "{content}");
    assert!(frame["msg_id"].as_str().is_some_and(|id| id.len() == 36), "{frame}");
    assert!(python.diag().iter().all(|d| d["evento"] != "runtime.send_failed"), "{:?}", python.diag());
    // O receptor recusa: o recibo volta à caixa do Rust (o `from` do recado) e encerra a operação dele.
    let inbox = frame["from"].as_str().and_then(|from| from.strip_prefix("uds:")).expect("from é a caixa do Rust").to_owned();
    assert!(inbox.starts_with(&*dir.path().to_string_lossy()), "{inbox}");
    let receipt = json!({"type": "peer_message_status", "orig_msg_id": frame["msg_id"], "state": "refused"});
    let mut stream = tokio::net::UnixStream::connect(&inbox).await.unwrap();
    stream.write_all(format!("{receipt}\n").as_bytes()).await.unwrap();
    stream.shutdown().await.unwrap();
    let state = dir.path().join("s.queue-state.json");
    let settled = tokio::time::timeout(Duration::from_secs(5), async {
        let mut sync_n = 0u64;
        loop {
            let loaded = hangar_server::runtime::queue::load_state(&state).ok().flatten();
            if loaded.as_ref().is_some_and(|state| state.operations.values()
                .any(|op| op.status == hangar_server::runtime::queue::Status::Rejected && op.result["payload"]["native_status"] == "refused")) { return; }
            sync_n += 1;
            let _ = handle.queue(format!("native-receipt-sync-{sync_n}"), Action::Load).await;
        }
    }).await;
    if settled.is_err() {
        let last = hangar_server::runtime::queue::load_state(&state).ok().flatten()
            .map(|s| serde_json::to_string(&s).unwrap_or_default())
            .unwrap_or_default();
        panic!("o recibo de recusa não encerrou a operação do recado: {last}");
    }
}

/// A classe do recado não se lê (sem memória de modo): nada foi escrito no socket, então o recado sai pelo cano
/// como texto comum, em vez de ficar incerto e preso na fila.
#[tokio::test]
async fn headless_native_message_without_a_readable_class_goes_through_the_cano() {
    let dir = tempfile::tempdir().unwrap();
    let registry = registry().await;
    registry.bind_lifecycle();
    open_headless(&registry, dir.path(), "s", "written").await;
    let (python, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, body) = post(server, "s", "input", r#"{"text":"[de: par] oi"}"#).await;
    assert_eq!((status, body["delivered"].as_bool(), body["native"].as_bool()), (200, Some(true), Some(false)), "{body}");
    assert!(python.diag().iter().all(|d| d["evento"] != "runtime.send_failed"), "{:?}", python.diag());
}

#[tokio::test]
async fn headless_input_the_cano_never_confirmed_reconciles_as_uncertain_without_steer_queue() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "unknown").await;
    open_headless(&registry, dir.path(), "s2", "unknown").await;
    let (python, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, body) = post(server, "s", "input", r#"{"text":"oi"}"#).await;
    assert_eq!((status, body), (200, json!({"ok": true, "delivered": false, "steered": false, "native": false})));
    let diary = diary_of(&python, "runtime.send_uncertain").await;
    assert_eq!(diary.len(), 1, "{:?}", python.diag());
    assert_eq!(diary[0]["sessao"], "s");
    assert_eq!(diary[0]["codigo"], "headless_delivery_unknown");

    // Com `steer: true` e escrita incerta numa sessão livre, a resposta também reconcilia em 200 sem disparar SteerQueue nem 400.
    let (steer_status, steer_body) = post(server, "s2", "input", r#"{"text":"oi-steer","steer":true}"#).await;
    assert_eq!((steer_status, steer_body), (200, json!({"ok": true, "delivered": false, "steered": false, "native": false})));
    let diary = crate::fake::wait_diary(python.diary_dir(), |row| row["evento"] == "runtime.send_uncertain" && row["sessao"] == "s2").await;
    assert!(diary.iter().any(|row| row["sessao"] == "s2" && row["codigo"] == "headless_delivery_unknown"), "{diary:?}");
    assert!(python.diag().iter().all(|d| d["evento"] != "runtime.send_failed"), "{:?}", python.diag());
}

#[tokio::test]
async fn headless_input_the_cano_refused_is_a_400() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "not_written").await;
    let (_python, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, body) = post(server, "s", "input", r#"{"text":"oi"}"#).await;
    assert_eq!((status, body["detail"]["code"].as_str(), body["detail"]["msg"].as_str()),
        (400, Some("erro_envio_falhou"), Some("entrada recusada pelo runtime")));
}

#[tokio::test]
async fn bodies_the_route_refuses_are_a_rust_422_never_python() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    for body in [r#"{"text":"oi","extra":1}"#, r#"{"steer":true}"#, r#"{"text":5}"#, r#"{"text":"oi","steer":"sim"}"#] {
        let (status, reply) = post(server, "s", "input", body).await;
        assert_eq!((status, reply["detail"]["code"].as_str()), (422, Some("erro_corpo_invalido")), "{body}");
    }
    // Sem `application/json` o corpo não é lido como JSON: a recusa também é daqui.
    let response = client().post(format!("http://{server}/api/sessions/s/input")).header("content-type", "text/plain")
        .header("authorization", format!("Bearer {OWNER}")).body(r#"{"text":"oi"}"#).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 422);
}

#[tokio::test]
async fn deferred_submit_with_steer_promotes_that_very_entry() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    // O primeiro envio abre o turno e o cano nunca o termina: o segundo fica adiado na fila.
    assert_eq!(post(server, "s", "input", r#"{"text":"um"}"#).await.1["delivered"], true);
    let (status, body) = post(server, "s", "input", r#"{"text":"dois","steer":true}"#).await;
    assert_eq!((status, &body), (200, &json!({"ok": true, "delivered": true, "steered": true, "native": false})), "{body}");
}

#[tokio::test]
async fn conversation_during_a_turn_enters_it_without_cutting_and_keeps_its_mark() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (python, server) = serve(registry.clone(), Duration::from_secs(5)).await;
    assert_eq!(post(server, "s", "input", r#"{"text":"um"}"#).await.1["delivered"], true);
    let (status, body) = post(server, "s", "input", r#"{"text":"dois","delivery":"conversation"}"#).await;
    assert_eq!((status, &body), (200, &json!({"ok": true, "delivered": true, "steered": true, "native": false, "conversation": true})), "{body}");
    let rows = registry.queue_action("s", "load".into(), Action::Load).await.unwrap();
    let row = rows.as_array().unwrap().iter().find(|row| row["text"] == "dois").cloned().unwrap();
    assert_eq!((row["conversation"].clone(), row["steered"].clone()), (json!(true), json!(true)), "{row}");
    assert_eq!(python.hits_to("/api/sessions/s/input"), 0);
}

#[tokio::test]
async fn conversation_with_steer_or_an_unknown_mode_is_a_rust_422() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (python, server) = serve(registry, Duration::from_secs(5)).await;
    for body in [r#"{"text":"oi","steer":true,"delivery":"conversation"}"#, r#"{"text":"oi","delivery":"agora"}"#] {
        let (status, reply) = post(server, "s", "input", body).await;
        assert_eq!((status, reply["detail"]["code"].as_str()), (422, Some("erro_corpo_invalido")), "{body}");
    }
    assert_eq!(python.hits_to("/api/sessions/s/input"), 0);
}

/// Claude com terminal: a mensagem nasce marcada e é digitada pelo ator, sem o `ctrl+x ctrl+s` do Orientar,
/// que cortaria o turno.
#[tokio::test]
#[cfg(unix)]
async fn conversation_on_a_terminal_session_is_marked_and_never_cuts_the_turn() {
    let (dir, interactions) = (tempfile::tempdir().unwrap(), Arc::new(hangar_server::interactions::InteractionStore::default()));
    let (registry, _plugin) = crate::session_write_control::registry_with_plugin(&interactions).await;
    crate::session_write_control::open_terminal(&registry, dir.path(), "t").await;
    let (python, server) = serve(registry.clone(), Duration::from_secs(5)).await;
    let (status, reply) = post(server, "t", "input", r#"{"text":"oi","delivery":"conversation"}"#).await;
    assert_ne!(status, 422, "{reply}");
    assert_eq!(reply["conversation"], true, "{reply}");
    assert_ne!(reply["steered"], true, "nada de ctrl+x ctrl+s: {reply}");
    let rows = registry.queue_action("t", "load".into(), Action::Load).await.unwrap();
    let row = rows.as_array().unwrap().iter().find(|row| row["text"] == "oi").cloned().unwrap();
    assert_eq!(row["conversation"], true, "{row}");
    assert_eq!(python.hits_to("/api/sessions/t/input"), 0);
}

#[test]
fn steer_without_body_that_steered_an_entry_keeps_the_fields_old_clients_read() {
    use hangar_server::runtime::protocol::Disposition;
    let r = |disposition, payload: Value| Ok(RuntimeReply { operation_id: OP.into(), disposition, payload });
    // Sem `entry_id`: nada esperava no Hangar, e a rota segue o caminho de antes.
    assert!(steer_first_answer(&r(Disposition::Accepted, json!({"promoted": true}))).is_none());
    assert!(steer_first_answer(&Err(RuntimeError::new("terminal_io", "x"))).is_none());
    let (status, body) = steer_first_answer(&r(Disposition::Accepted, json!({"steered": true, "drained": 1, "entry_id": "a"}))).unwrap();
    assert_eq!((status.as_u16(), body),
        (200, json!({"ok": true, "steered": true, "promoted": false, "confirmed": 1, "queued_ids": ["a"]})));
    // Parado e sem entregar agora: ficou na frente, nada confirmado; nunca `promoted: true`.
    let (_, body) = steer_first_answer(&r(Disposition::Accepted, json!({"steered": false, "drained": 0, "entry_id": "a"}))).unwrap();
    assert_eq!((body["promoted"].clone(), body["confirmed"].clone(), body["queued_ids"].clone()), (json!(false), json!(0), json!(["a"])));
    // Parado e entregue na hora: conta como confirmada.
    let (_, body) = steer_first_answer(&r(Disposition::Accepted, json!({"steered": false, "drained": 1, "entry_id": "a"}))).unwrap();
    assert_eq!(body["confirmed"], 1);
    let (status, body) = steer_first_answer(&r(Disposition::Deferred, json!({"code": "queue_steer_not_delivered", "entry_id": "a"}))).unwrap();
    assert_eq!((status.as_u16(), body["detail"]["code"].as_str()), (409, Some("queue_steer_not_delivered")));
}

#[tokio::test]
async fn headless_steer_with_text_is_served_in_rust() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    assert_eq!(post(server, "s", "steer", r#"{"text":"vira"}"#).await, (200, json!({"ok": true, "promoted": false})));
}

#[tokio::test]
async fn headless_steer_of_the_queue_without_a_turn_is_409_erro_sem_turno() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, body) = post(server, "s", "steer", "").await;
    // O ator recusa (sem turno em voo): o Python respondia 500; aqui é o 409 que a rota passou a ter.
    assert_eq!((status, body["detail"]["code"].as_str(), body["detail"]["msg"].as_str()),
        (409, Some("erro_sem_turno"), Some("Não há turno em andamento para orientar")), "{body}");
}

#[tokio::test]
async fn steer_with_a_body_the_route_refuses_is_a_rust_422() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s", "written").await;
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    for body in [r#"{}"#, r#"{"text":"a","x":1}"#] {
        let (status, reply) = post(server, "s", "steer", body).await;
        assert_eq!((status, reply["detail"]["code"].as_str()), (422, Some("erro_corpo_invalido")), "{body}");
    }
}

#[tokio::test]
async fn unhealthy_terminal_entry_is_a_rust_error_never_python() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_sick_terminal(&registry, dir.path(), "t").await;
    let target = registry.writable("t").await.unwrap();
    assert!(target.terminal && !target.healthy, "a entrada com o vínculo trocado está doente");
    let snapshot = registry.snapshots().await.unwrap().into_iter().find(|e| e.key == "k-t").unwrap();
    assert_eq!(snapshot.data["error"], "terminal_facts", "doente pelo motivo do vínculo, não por outro");
    let (_, server) = serve(registry, Duration::from_secs(5)).await;
    let (status, reply) = post(server, "t", "input", r#"{"text":"oi"}"#).await;
    assert_eq!((status, reply["detail"]["code"].as_str()), (503, Some("runtime_unhealthy")));
}

#[tokio::test]
#[cfg(unix)]
async fn clear_on_a_terminal_session_goes_to_the_rust_actor_never_python() {
    let (dir, interactions) = (tempfile::tempdir().unwrap(), Arc::new(hangar_server::interactions::InteractionStore::default()));
    let (registry, _plugin) = crate::session_write_control::registry_with_plugin(&interactions).await;
    let log = crate::session_write_control::open_terminal(&registry, dir.path(), "t").await;
    open_headless(&registry, dir.path(), "h", "written").await;
    for name in ["t", "h"] { registry.ingress().close(name, Duration::from_secs(1)).await.unwrap(); }
    let (_, server) = serve(registry.clone(), Duration::from_millis(100)).await;
    // Porta fechada: o /clear espera como qualquer texto, com e sem terminal.
    for name in ["t", "h"] {
        assert_eq!(post(server, name, "input", r#"{"text":"  /clear tudo"}"#).await.0, 409, "{name}");
    }
    // Porta aberta: o ator do terminal digita o /clear (a barreira e a conversa nova são dele).
    registry.ingress().open("t");
    post(server, "t", "input", r#"{"text":"/clear"}"#).await;
    assert!(std::fs::read_to_string(&log).unwrap_or_default().contains("/clear"), "o /clear chegou ao pane pelo ator");
}

#[test]
fn codex_compact_is_a_control_of_the_engine() {
    // `/compact` do Codex é controle do motor (argumento é recusado com 400); texto nunca vira turno.
    assert!(is_codex_compact("codex", "/compact") && is_codex_compact("codex", "  /compact agora"));
    assert!(!is_codex_compact("claude", "/compact") && !is_codex_compact("codex", "oi /compact"));
}

/// Cano Claude falso com controle de `outcome` por mensagem, captura de frames `user`/`control_request`
/// e canal para injetar eventos (como `result` ou `control_request` de permissão).
async fn controllable_claude_cano(
    outcomes: Arc<std::sync::Mutex<std::collections::VecDeque<&'static str>>>,
) -> (
    String,
    Arc<std::sync::Mutex<Vec<Value>>>,
    tokio::sync::mpsc::UnboundedSender<Value>,
    Arc<tokio::sync::Notify>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let frames = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let captured = frames.clone();
    let frame_notify = Arc::new(tokio::sync::Notify::new());
    let notify_tx = frame_notify.clone();
    let (push_tx, mut push_rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else { return };
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);
        let mut header = String::new();
        if reader.read_line(&mut header).await.is_err() || header != "secret-test\n" { return; }
        let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
            "pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
        write.write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
        loop {
            let mut raw = String::new();
            tokio::select! {
                n = reader.read_line(&mut raw) => {
                    if n.unwrap_or(0) == 0 { return; }
                    let envelope: Value = serde_json::from_str(&raw).unwrap();
                    let frame: Value = serde_json::from_str(envelope["frame"].as_str().unwrap()).unwrap();
                    let outcome = outcomes.lock().unwrap().pop_front().unwrap_or("written");
                    captured.lock().unwrap().push(frame);
                    let ack = json!({"type":"cano_input_ack","operation_id":envelope["operation_id"],"outcome":outcome});
                    if write.write_all(format!("{ack}\n").as_bytes()).await.is_err() { return; }
                    notify_tx.notify_waiters();
                }
                Some(extra) = push_rx.recv() => {
                    let out = json!({"type":"cano_output","frame":extra.to_string()});
                    if write.write_all(format!("{out}\n").as_bytes()).await.is_err() { return; }
                }
            }
        }
    });
    (format!("tcp:{address}"), frames, push_tx, frame_notify)
}

fn sqlite_revision(dir: &Path) -> u64 {
    let conn = rusqlite::Connection::open_with_flags(
        dir.join("queue.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).unwrap();
    conn.query_row("SELECT COALESCE(MAX(revision), 0) FROM queue_sessions", [], |row| row.get::<_, i64>(0))
        .unwrap() as u64
}

/// Mede commits SQLite e ações da fila no caminho `"delivery":"conversation"` e `steer:true`
/// durante turno ativo, garantindo ordem, entrega única, `SteerWritten` e redução de commits.
#[tokio::test]
async fn conversation_and_steer_during_turn_preserve_order_and_cut_sqlite_commits() {
    use std::collections::VecDeque;

    let dir = tempfile::tempdir().unwrap();
    let registry = registry().await;
    let outcomes = Arc::new(std::sync::Mutex::new(VecDeque::new()));
    let (escuta, frames, push_tx, _frame_notify) = controllable_claude_cano(outcomes).await;
    let state_path = dir.path().join("s.queue-state.json");
    registry.open(RuntimeTarget {
        key: "k-s".into(), generation: 1, name: "s".into(), provider: "claude".into(),
        metadata: json!({"name": "s", "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding { pid: 42, escuta, token: "secret-test".into(), versao: 2 },
        lease_path: dir.path().join("s.lock"),
        state_path: state_path.clone(),
        projection_dir: dir.path().join("s-projection"),
        transcript: dir.path().join("s.jsonl"),
        created: 0.0,
    }).await.unwrap();
    let (_, server) = serve(registry.clone(), Duration::from_secs(5)).await;

    // Abre o turno 1 (fica aberto até enviarmos `result`).
    let (st1, b1) = post(server, "s", "input", r#"{"text":"turno-1"}"#).await;
    assert_eq!((st1, b1["delivered"].as_bool()), (200, Some(true)));

    let rev_before = sqlite_revision(dir.path());
    let seq_before = hangar_server::runtime::queue::load_state(&state_path).unwrap().unwrap().next_seq;

    let mut expected_texts = Vec::new();
    for i in 0..5 {
        let text = format!("conversa-{i}");
        let body = json!({"text": text, "delivery": "conversation"}).to_string();
        let (status, reply) = post(server, "s", "input", &body).await;
        assert_eq!(
            (status, &reply),
            (200, &json!({"ok": true, "delivered": true, "steered": true, "native": false, "conversation": true})),
            "conversa-{i}: {reply}"
        );
        expected_texts.push(text);
    }
    for i in 0..5 {
        let text = format!("steer-{i}");
        let body = json!({"text": text, "steer": true}).to_string();
        let (status, reply) = post(server, "s", "input", &body).await;
        assert_eq!(
            (status, &reply),
            (200, &json!({"ok": true, "delivered": true, "steered": true, "native": false})),
            "steer-{i}: {reply}"
        );
        expected_texts.push(text);
    }

    let rev_after = sqlite_revision(dir.path());
    let state_after = hangar_server::runtime::queue::load_state(&state_path).unwrap().unwrap();
    let commits_total = rev_after - rev_before;
    let seq_delta = state_after.next_seq - seq_before;
    eprintln!(
        "[bench:2A] 10 msgs (5 conversation + 5 steer): commits_sqlite={commits_total} ({:.1}/msg), next_seq_delta={seq_delta} ({:.1}/msg)",
        commits_total as f64 / 10.0,
        seq_delta as f64 / 10.0
    );

    // Ordem exata e entrega única no cano (sem `priority: "now"`).
    let user_frames: Vec<Value> = frames.lock().unwrap().iter().filter(|f| f["type"] == "user").cloned().collect();
    let sent_texts: Vec<String> = user_frames.iter().skip(1)
        .map(|f| f["message"]["content"][0]["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sent_texts, expected_texts, "ordem ou contagem de envios ao cano divergiu");
    assert!(user_frames.iter().skip(1).all(|f| f.get("priority").is_none()), "conversation/steer não pode cortar com priority=now");

    // Todas marcadas na fila como `delivered: true, steered: true` (e `conversation: true` nas de conversa).
    for i in 0..5 {
        let text = format!("conversa-{i}");
        let row = state_after.rows.iter().find(|r| r["text"] == text).unwrap();
        assert_eq!((row["delivered"].clone(), row["steered"].clone(), row["conversation"].clone()), (json!(true), json!(true), json!(true)), "{row}");
    }
    for i in 0..5 {
        let text = format!("steer-{i}");
        let row = state_after.rows.iter().find(|r| r["text"] == text).unwrap();
        assert_eq!((row["delivered"].clone(), row["steered"].clone()), (json!(true), json!(true)), "{row}");
    }

    // "Enviar agora" (`SteerWritten`) na primeira mensagem `"Na conversa"` precisa encontrar `self.gentle` no motor!
    let first_conv_id = state_after.rows.iter().find(|r| r["text"] == "conversa-0").unwrap()["id"].as_str().unwrap().to_owned();
    let (sw_status, sw_body) = post(server, "s", &format!("queue/{first_conv_id}/steer"), "{}").await;
    assert_eq!((sw_status, sw_body["ok"].as_bool(), sw_body["steered"].as_bool()), (200, Some(true), Some(true)), "SteerWritten falhou: {sw_body}");
    assert!(
        frames.lock().unwrap().iter().any(|f| f["type"] == "control_request" && f["request"]["subtype"] == "interrupt"),
        "SteerWritten deve enviar control_request interrupt sem reescrever o texto"
    );

    // Encerra o turno cortado pelo `SteerWritten` (`result` do corte + `command_lifecycle: cancelled`)
    // e garante que o drain não reenvia nada.
    let first_conv_uuid = user_frames[1]["uuid"].as_str().unwrap().to_owned();
    push_tx.send(json!({"type": "result", "subtype": "success", "is_error": false})).unwrap();
    push_tx.send(json!({"type": "command_lifecycle", "command_uuid": first_conv_uuid, "state": "cancelled"})).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let snapshots = registry.snapshots().await.unwrap();
            if snapshots.iter().any(|s| s.key == "k-s" && s.data["view"]["public_state"]["state"] == "idle") {
                break;
            }
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    let total_user_frames = frames.lock().unwrap().iter().filter(|f| f["type"] == "user").count();
    assert_eq!(total_user_frames, 11, "1 turno + 10 steers, nenhuma duplicação");

    // Cada mensagem no caminho enxuto deve consumir no máximo 4 commits SQLite (antes eram ~11).
    assert!(
        commits_total <= 45,
        "caminho enxuto deve reduzir drasticamente commits SQLite (<= 45 para 10 msgs; obtido {commits_total})"
    );
}

/// Se o cano recusar (`not_written`) uma mensagem `"Na conversa"` durante turno aberto, ela volta
/// atomicamente para `delivered: false` (sem 400 espúrio) e sai pelo `drain` quando o turno termina.
#[tokio::test]
async fn conversation_not_written_during_turn_unclaims_atomically_and_drains_after_turn() {
    use std::collections::VecDeque;

    let dir = tempfile::tempdir().unwrap();
    let registry = registry().await;
    // 1º envio ("turno-1") = written; 2º envio ("na-conversa" no turno) = not_written; 3º (drain) = written.
    let outcomes = Arc::new(std::sync::Mutex::new(VecDeque::from(["written", "not_written", "written"])));
    let (escuta, frames, push_tx, frame_notify) = controllable_claude_cano(outcomes).await;
    let state_path = dir.path().join("s.queue-state.json");
    registry.open(RuntimeTarget {
        key: "k-s".into(), generation: 1, name: "s".into(), provider: "claude".into(),
        metadata: json!({"name": "s", "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding { pid: 42, escuta, token: "secret-test".into(), versao: 2 },
        lease_path: dir.path().join("s.lock"),
        state_path: state_path.clone(),
        projection_dir: dir.path().join("s-projection"),
        transcript: dir.path().join("s.jsonl"),
        created: 0.0,
    }).await.unwrap();
    let handle = registry.handle("k-s", 1).await.unwrap();
    let (_, server) = serve(registry.clone(), Duration::from_secs(5)).await;

    assert_eq!(post(server, "s", "input", r#"{"text":"turno-1"}"#).await.1["delivered"], true);

    let (status, body) = post(server, "s", "input", r#"{"text":"na-conversa","delivery":"conversation"}"#).await;
    assert_eq!(
        (status, &body),
        (200, &json!({"ok": true, "delivered": false, "steered": false, "native": false, "conversation": true})),
        "not_written no steer inline deve devolver 200 na fila: {body}"
    );

    let state = hangar_server::runtime::queue::load_state(&state_path).unwrap().unwrap();
    let row = state.rows.iter().find(|r| r["text"] == "na-conversa").unwrap();
    let entry_id = row["id"].as_str().unwrap().to_owned();
    assert_eq!(row["delivered"], false, "unclaim atômico precisa devolver delivered=false: {row}");
    assert!(row.get("steered").is_none_or(|v| *v != true), "não pode ficar marcada como steered: {row}");

    // `NotWritten` limpou `self.gentle`: `SteerWritten` direto no motor recusa com `steer_not_pending`
    // (sem emitir `interrupt` fantasma no cano).
    use hangar_server::runtime::protocol::{Disposition, OperationKind, RuntimeCommand};
    let cut = handle.command(RuntimeCommand {
        operation_id: "cut-ghost".into(),
        kind: OperationKind::SteerWritten,
        payload: json!({"entry_id": entry_id}),
    }).await.unwrap();
    assert_eq!(cut.disposition, Disposition::Rejected);
    assert_eq!(cut.payload["code"], "steer_not_pending");
    assert!(
        !frames.lock().unwrap().iter().any(|f| f["type"] == "control_request" && f["request"]["subtype"] == "interrupt"),
        "não pode emitir interrupt fantasma para entrada not_written"
    );

    // Encerra o turno 1: o drain entrega `"na-conversa"` uma única vez e escreve no cano.
    let notified = frame_notify.notified();
    push_tx.send(json!({"type": "result", "subtype": "success", "is_error": false})).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::pin!(notified);
        loop {
            let sent_count = frames.lock().unwrap().iter()
                .filter(|f| f["type"] == "user" && f["message"]["content"][0]["text"] == "na-conversa")
                .count();
            if sent_count == 2 {
                break;
            }
            notified.as_mut().await;
            notified.set(frame_notify.notified());
        }
    }).await.expect("drain deve entregar a mensagem devolvida à fila ao fim do turno");

    let _ = handle.queue("sync-after-drain".into(), Action::Load).await.unwrap();
    let state = hangar_server::runtime::queue::load_state(&state_path).unwrap().unwrap();
    assert!(state.rows.iter().any(|r| r["text"] == "na-conversa" && r["delivered"] == true));
    let sent_count = frames.lock().unwrap().iter()
        .filter(|f| f["type"] == "user" && f["message"]["content"][0]["text"] == "na-conversa")
        .count();
    assert_eq!(sent_count, 2, "1 tentativa not_written + 1 entrega real pelo drain");
}

/// Com permissão/pergunta aberta no Claude, `"delivery": "conversation"` fica na fila (`delivered: false`)
/// já na primeira resposta do ator, sem disparar um segundo round-trip `SteerQueue`.
#[tokio::test]
async fn conversation_with_open_permission_stays_queued_without_second_roundtrip() {
    use std::collections::VecDeque;

    let dir = tempfile::tempdir().unwrap();
    let registry = registry().await;
    let outcomes = Arc::new(std::sync::Mutex::new(VecDeque::from(["written"])));
    let (escuta, frames, push_tx, _frame_notify) = controllable_claude_cano(outcomes).await;
    let state_path = dir.path().join("s.queue-state.json");
    registry.open(RuntimeTarget {
        key: "k-s".into(), generation: 1, name: "s".into(), provider: "claude".into(),
        metadata: json!({"name": "s", "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding { pid: 42, escuta, token: "secret-test".into(), versao: 2 },
        lease_path: dir.path().join("s.lock"),
        state_path: state_path.clone(),
        projection_dir: dir.path().join("s-projection"),
        transcript: dir.path().join("s.jsonl"),
        created: 0.0,
    }).await.unwrap();
    let (_, server) = serve(registry.clone(), Duration::from_secs(5)).await;

    assert_eq!(post(server, "s", "input", r#"{"text":"turno-1"}"#).await.1["delivered"], true);
    let handle = registry.handle("k-s", 1).await.unwrap();
    let mut events = handle.subscribe();
    push_tx.send(json!({
        "type": "control_request",
        "request_id": "perm-1",
        "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}}
    })).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while handle.view().await.unwrap()["pending"].as_array().is_none_or(Vec::is_empty) {
            let _ = events.recv().await;
        }
    }).await.expect("permissão deve ficar aberta na vista");

    let rev_before = sqlite_revision(dir.path());
    let (status, body) = post(server, "s", "input", r#"{"text":"espera-perm","delivery":"conversation"}"#).await;
    let rev_after = sqlite_revision(dir.path());
    assert_eq!(
        (status, &body),
        (200, &json!({"ok": true, "delivered": false, "steered": false, "native": false, "conversation": true})),
        "com permissão aberta, deve ficar na fila sem orientar: {body}"
    );
    assert!(
        rev_after - rev_before <= 2,
        "sem 2º round-trip SteerQueue deve usar <= 2 commits SQLite (usou {})",
        rev_after - rev_before
    );
    assert!(
        !frames.lock().unwrap().iter().any(|f| f["message"]["content"][0]["text"] == "espera-perm"),
        "não pode escrever no cano enquanto há permissão aberta"
    );
}
