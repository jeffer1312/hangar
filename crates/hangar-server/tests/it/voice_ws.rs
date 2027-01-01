//! A voz pelo WebSocket do dono: um aparelho falso, um app-server falso e a API do servidor atrás.
#![cfg(unix)]
use crate::{fake, voice_support};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open(addr: std::net::SocketAddr, token: &str) -> Result<Ws, String> {
    tokio_tungstenite::connect_async(format!("ws://{addr}/api/voice?token={token}")).await.map(|(ws, _)| ws).map_err(|e| e.to_string())
}

async fn send(ws: &mut Ws, v: Value) { ws.send(Message::Text(v.to_string().into())).await.unwrap(); }

async fn until(ws: &mut Ws, kind: &str) -> Value {
    loop {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(10), ws.next()).await.expect("prazo").expect("fim").unwrap();
        if let Message::Text(t) = msg { let v: Value = serde_json::from_str(&t).unwrap(); if v["type"] == kind { return v; } }
    }
}

async fn hello(ws: &mut Ws, client: &str, caps: Value) {
    send(ws, json!({"type": "hello", "client": client, "screen": {"server": "", "name": "hangar"}, "caps": caps})).await;
    send(ws, json!({"type": "offer", "sdp": format!("v=0 {client}")})).await;
}

#[tokio::test]
async fn owner_opens_call_and_gets_answer() {
    let t = voice_support::voice_server().await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "pwa", json!(["switch_session"])).await;
    assert!(until(&mut a, "answer").await["sdp"].as_str().unwrap().starts_with("v=0 answer"));
    assert!(t.app_server_saw("thread/start"));
    let tools = t.last("thread/start")["params"]["dynamicTools"].clone();
    assert!(!tools.as_array().unwrap().iter().any(|x| x["name"] == "read_screen"));
}

/// O token na query não é credencial ambiente: a Origin do app (Connect, iOS) não é conferida.
#[tokio::test]
async fn owner_token_opens_from_any_origin() {
    let t = voice_support::voice_server().await;
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        format!("ws://{}/api/voice?token={}", t.addr, fake::OWNER)).unwrap();
    req.headers_mut().insert("origin", "https://app.hangar.dev.br".parse().unwrap());
    let (mut a, _) = tokio_tungstenite::connect_async(req).await.expect("Origin estranha com token abre");
    hello(&mut a, "pwa", json!(["switch_session"])).await;
    assert!(until(&mut a, "answer").await["sdp"].is_string());
}

#[tokio::test]
async fn guest_and_wrong_token_never_reach_the_call() {
    let t = voice_support::voice_server().await;
    assert!(open(t.addr, "convidado").await.is_err());
    assert!(!t.app_server_saw("initialize"));
}

#[tokio::test]
async fn second_device_takes_over_and_first_gets_taken() {
    let t = voice_support::voice_server().await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "native", json!(["switch_session", "read_screen"])).await;
    until(&mut a, "answer").await;
    send(&mut a, json!({"type": "live"})).await;
    let mut b = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut b, "pwa", json!(["switch_session"])).await;
    assert_eq!(until(&mut a, "taken").await["type"], "taken");
    assert!(until(&mut b, "answer").await["sdp"].is_string());
    assert_eq!(t.count("thread/start"), 1, "mesma thread do organizador");
    assert_eq!(t.count("thread/realtime/start"), 2);
}

#[tokio::test]
async fn screen_tool_without_capability_is_refused() {
    let t = voice_support::voice_server().await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "native", json!(["switch_session", "read_screen"])).await;
    until(&mut a, "answer").await;
    let mut b = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut b, "pwa", json!(["switch_session"])).await;
    until(&mut b, "answer").await;
    t.spoken_turn("turn-1", "lê a tela");
    t.tool(41, "read_screen", json!({}), "turn-1");
    let reply = t.reply_to(41).await;
    assert_eq!(reply["success"], false);
    assert!(reply["contentItems"][0]["text"].as_str().unwrap().contains("Este aparelho"));
}

/// O servidor de teste usa prazo de 400 ms no lugar dos 2 min (relógio real; `start_paused` com TCP e reqwest estoura prazos à toa).
#[tokio::test]
async fn device_drop_keeps_call_for_grace_and_resumes() {
    let t = voice_support::voice_server().await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "pwa", json!(["switch_session"])).await;
    until(&mut a, "answer").await;
    send(&mut a, json!({"type": "live"})).await;
    drop(a);
    // Como o app-server real: sem o aparelho, a conversa falada fecha.
    t.push(json!({"method": "thread/realtime/closed", "params": {"threadId": "t1", "reason": "peer_gone"}}));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let mut b = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut b, "pwa", json!(["switch_session"])).await;
    // O retrato pode vir antes ou depois da resposta: o painel do aparelho novo não fica vazio.
    let mut missing = vec!["answer", "state"];
    while !missing.is_empty() {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(10), b.next()).await.expect("prazo").expect("fim").unwrap();
        if let Message::Text(text) = msg { let v: Value = serde_json::from_str(&text).unwrap(); missing.retain(|k| v["type"] != *k); }
    }
    assert_eq!(t.count("thread/start"), 1, "voltou na mesma chamada");
    drop(b);
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    // Parar derruba o `Rpc` no meio (sem `realtime/stop`): o app-server falso vê o fim da conexão.
    assert!(t.app_server_sees("<eof>").await, "sem aparelho além do prazo, encerra");
}

#[tokio::test]
async fn call_that_dies_tells_the_device_why() {
    let t = voice_support::voice_server_failing_spawn().await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "pwa", json!(["switch_session"])).await;
    let error = until(&mut a, "error").await;
    assert_eq!(error["code"], "app_server");
    assert!(error["detail"].is_string());
    until(&mut a, "closed").await;
}

#[tokio::test]
async fn missing_account_is_refused_without_falling_back() {
    let t = voice_support::voice_server_with_account("conta-que-sumiu").await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "pwa", json!([])).await;
    assert_eq!(until(&mut a, "error").await["code"], "account_missing");
    assert!(!t.app_server_saw("initialize"));
}

/// Escolhido o Google onde ele não serve, a chamada diz o que falta em vez de cair calada no Codex.
#[tokio::test]
async fn the_google_voice_without_the_agy_is_refused_without_falling_back() {
    let t = voice_support::voice_server().await;
    let dir = t.home.join(".hangar/voz");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), json!({"provider": "google", "codex_account": "default",
        "organizer": {"direct": {"effort": "low"}, "plan": {"effort": "low"}}}).to_string()).unwrap();
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "pwa", json!([])).await;
    assert_eq!(until(&mut a, "error").await["code"], "google_missing");
    assert!(!t.app_server_saw("initialize"));
}

#[tokio::test]
async fn session_tool_goes_through_own_api_to_the_rust_input() {
    // `set_self` aponta para o próprio servidor de teste: o envio passa pela rota `/input` real, que é do Rust.
    let t = voice_support::voice_server_self_api().await;
    let mut a = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut a, "pwa", json!(["switch_session"])).await;
    until(&mut a, "answer").await;
    t.spoken_turn("turn-1", "manda pra hangar: roda os testes");
    t.tool(42, "send_to_session", json!({"request": "roda os testes"}), "turn-1");
    let reply = t.reply_to(42).await;
    assert!(reply["contentItems"][0]["text"].is_string(), "a ferramenta respondeu: {reply}");
}


/// Mensagens até a primeira do tipo `kind`, ela inclusive.
async fn seen_until(ws: &mut Ws, kind: &str) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(10), ws.next()).await.expect("prazo").expect("fim").unwrap();
        if let Message::Text(t) = msg {
            let v: Value = serde_json::from_str(&t).unwrap();
            let last = v["type"] == kind;
            seen.push(v);
            if last { return seen; }
        }
    }
}

fn tool_names(start: &Value) -> Vec<String> {
    start["dynamicTools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}

const GUEST_REFUSED: [&str; 9] = ["list_machines", "pair_sessions", "unpair_session", "computer", "observe_system", "list_shortcuts",
    "run_shortcut", "recent_conversations", "reopen_conversation"];

#[tokio::test]
async fn login_guest_opens_the_call_with_the_guest_access() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut g = open(t.addr, voice_support::GUEST).await.expect("o convidado com login abre a chamada");
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    assert!(until(&mut g, "answer").await["sdp"].is_string());
    let start = t.last("thread/start")["params"].clone();
    assert_eq!(start["cwd"], json!(t.guest_root.clone().unwrap()), "a pasta dele, nunca a da voz do dono");
    assert_ne!(start["sandbox"], "danger-full-access");
    assert_eq!(start["config"]["features.shell_tool"], false, "sem shell nativo");
    assert_eq!(start["config"]["features.view_image"], false, "sem ler imagem do disco");
    assert_eq!(start["config"]["skills.include_instructions"], false, "sem o catálogo de skills do dono");
    assert!(start["config"]["mcp_servers"].get("hangar").is_none(), "sem MCP hangar");
    let base = start["baseInstructions"].as_str().unwrap();
    for owner_only in ["acesso completo", "acesso total", "/api/config", "/api/peers"] { assert!(!base.contains(owner_only), "{owner_only}"); }
    let names = tool_names(&start);
    for admin in GUEST_REFUSED { assert!(!names.iter().any(|n| n == admin), "{admin}"); }
    assert!(names.iter().any(|n| n == "open_session") && names.iter().any(|n| n == "hangar_api"));
}

#[tokio::test]
async fn a_guest_never_takes_the_call_of_the_owner_or_of_another_guest() {
    for (first, second) in [(fake::OWNER, voice_support::GUEST), (voice_support::GUEST, voice_support::GUEST2)] {
        let t = voice_support::voice_server_with_guest(false).await;
        let mut a = open(t.addr, first).await.unwrap();
        hello(&mut a, "native", json!(["switch_session"])).await;
        until(&mut a, "answer").await;
        let mut b = open(t.addr, second).await.unwrap();
        hello(&mut b, "pwa", json!(["switch_session"])).await;
        assert_eq!(until(&mut b, "error").await["code"], "busy", "{second} recebe ocupado");
        send(&mut a, json!({"type": "ping"})).await;
        let seen = seen_until(&mut a, "pong").await;
        assert!(!seen.iter().any(|m| m["type"] == "taken"), "{first} continua com a chamada");
        assert_eq!(t.count("thread/start"), 1);
        let status = |token: &'static str| { let addr = t.addr; async move {
            let r = fake::client().get(format!("http://{addr}/api/voice/settings")).bearer_auth(token).send().await.unwrap();
            r.json::<Value>().await.unwrap()["call"]["active"].clone()
        } };
        assert_eq!(status(first).await, true);
        assert_eq!(status(second).await, false, "a chamada de outra pessoa não aparece");
    }
}

#[tokio::test]
async fn the_same_guest_on_another_device_takes_the_call() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut a = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut a, "native", json!(["switch_session"])).await;
    until(&mut a, "answer").await;
    let mut b = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut b, "pwa", json!(["switch_session"])).await;
    assert_eq!(until(&mut a, "taken").await["type"], "taken");
    assert!(until(&mut b, "answer").await["sdp"].is_string());
}

#[tokio::test]
async fn guest_hangar_api_is_refused_on_an_owner_route() {
    let t = voice_support::voice_server_with_guest(true).await;
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    t.spoken_turn("v1", "abre a configuração");
    t.tool(41, "hangar_api", json!({"method": "GET", "path": "/api/config"}), "v1");
    let reply = t.reply_to(41).await;
    let text = reply["contentItems"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("HTTP 403") && text.contains("erro_fora_do_convidado"), "{text}");
}

#[tokio::test]
async fn controller_refuses_a_tool_outside_the_guest_catalog() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    t.spoken_turn("v1", "quais máquinas tem");
    t.tool(42, "list_machines", json!({}), "v1");
    assert_eq!(t.reply_to(42).await["success"], false);
}

#[tokio::test]
async fn guest_voice_memory_and_settings_live_apart_from_the_owner() {
    let t = voice_support::voice_server_with_guest(false).await;
    let owner_dir = t.home.join(".hangar/voz");
    let guest_dir = owner_dir.join("convidados").join(voice_support::GUEST_ID);
    std::fs::create_dir_all(&owner_dir).unwrap();
    std::fs::write(owner_dir.join("memoria.json"),
        r#"{"next":1,"entries":[{"id":"m1","kind":"pessoa","text":"Dono","learned":"2026-10-01","confirmed":"2026-10-01"}]}"#).unwrap();
    let memory = |token: &'static str| { let addr = t.addr; async move {
        fake::client().get(format!("http://{addr}/api/voice/memory")).bearer_auth(token).send().await.unwrap().json::<Value>().await.unwrap()
    } };
    assert_eq!(memory(voice_support::GUEST).await["entries"], json!([]), "o convidado não lê a memória do dono");
    let gone = fake::client().delete(format!("http://{}/api/voice/memory/m1", t.addr)).bearer_auth(voice_support::GUEST).send().await.unwrap();
    assert_eq!(gone.status().as_u16(), 404, "nem apaga");
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    t.spoken_turn("v1", "lembra que eu sou a Ana");
    t.tool(43, "remember", json!({"kind": "pessoa", "text": "Ana"}), "v1");
    assert_eq!(t.reply_to(43).await["success"], true);
    assert_eq!(memory(voice_support::GUEST).await["entries"][0]["text"], "Ana");
    assert_eq!(memory(fake::OWNER).await["entries"].as_array().unwrap().len(), 1, "a do dono fica só com a dele");
    assert!(guest_dir.join("memoria.json").exists());
    let put = fake::client().put(format!("http://{}/api/voice/settings", t.addr)).bearer_auth(voice_support::GUEST)
        .header("content-type", "application/json").body(json!({"voice": "sol", "codex_account": "outra",
            "organizer": {"direct": {"effort": "low"}, "plan": {"effort": "high"}}}).to_string()).send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let settings = |token: &'static str| { let addr = t.addr; async move {
        fake::client().get(format!("http://{addr}/api/voice/settings")).bearer_auth(token).send().await.unwrap().json::<Value>().await.unwrap()
    } };
    let guest = settings(voice_support::GUEST).await;
    assert_eq!(guest["settings"]["voice"], "sol");
    assert!(guest["settings"].get("codex_account").is_none(), "a conta do dono não vai ao convidado: {guest}");
    assert_eq!(guest["jev"], false);
    assert_ne!(settings(fake::OWNER).await["settings"]["voice"], "sol");
}

#[tokio::test]
async fn revoking_the_guest_ends_the_guest_call() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    send(&mut g, json!({"type": "live"})).await;
    t.guests.as_ref().unwrap().delete(voice_support::GUEST_ID).unwrap();
    // O vigia do login confere a cada 5 s.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    while !t.app_server_saw("<eof>") {
        assert!(tokio::time::Instant::now() < deadline, "a chamada do convidado revogado continuou");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn guest_cookie_from_a_foreign_origin_never_opens_the_call() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!("ws://{}/api/voice", t.addr)).unwrap();
    req.headers_mut().insert("cookie", format!("cp_token={}", voice_support::GUEST).parse().unwrap());
    req.headers_mut().insert("origin", "https://pagina-estranha.example".parse().unwrap());
    if let Ok((mut ws, _)) = tokio_tungstenite::connect_async(req).await {
        hello(&mut ws, "pwa", json!(["switch_session"])).await;
        assert!(tokio::time::timeout(std::time::Duration::from_secs(2), until(&mut ws, "answer")).await.is_err(), "cookie de outra origem abriu a chamada");
    }
    assert!(!t.app_server_saw("initialize"));
}

/// `Authorization` que não é `Bearer` não é credencial: o cookie que veio junto continua preso à origem.
#[tokio::test]
async fn a_non_bearer_authorization_does_not_skip_the_cookie_origin_check() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!("ws://{}/api/voice", t.addr)).unwrap();
    req.headers_mut().insert("cookie", format!("cp_token={}", voice_support::GUEST).parse().unwrap());
    req.headers_mut().insert("authorization", "Basic eDp5".parse().unwrap());
    req.headers_mut().insert("origin", "https://pagina-estranha.example".parse().unwrap());
    if let Ok((mut ws, _)) = tokio_tungstenite::connect_async(req).await {
        hello(&mut ws, "pwa", json!(["switch_session"])).await;
        assert!(tokio::time::timeout(std::time::Duration::from_secs(2), until(&mut ws, "answer")).await.is_err(), "Authorization sem Bearer pulou a origem");
    }
    assert!(!t.app_server_saw("initialize"));
}

#[tokio::test]
async fn the_owner_takes_over_a_guest_call_and_the_guest_is_told() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    let mut o = open(t.addr, fake::OWNER).await.unwrap();
    hello(&mut o, "native", json!(["switch_session"])).await;
    assert_eq!(until(&mut g, "error").await["code"], "owner_took_call");
    assert!(until(&mut o, "answer").await["sdp"].is_string());
    assert_eq!(t.count("thread/start"), 2, "a chamada do dono é nova, nunca a do convidado");
    assert!(t.app_server_sees("<eof>").await, "a chamada do convidado acabou");
    assert_ne!(t.last("thread/start")["params"]["sandbox"], "read-only");
}

#[tokio::test]
async fn a_guest_whose_folder_changed_reopens_with_the_new_access() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut a = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut a, "native", json!(["switch_session"])).await;
    until(&mut a, "answer").await;
    let moved = t.home.join("ana-nova");
    std::fs::create_dir_all(&moved).unwrap();
    t.guests.as_ref().unwrap().update(voice_support::GUEST_ID, moved.to_str().unwrap(), false, true).unwrap();
    let mut b = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut b, "pwa", json!(["switch_session"])).await;
    assert_eq!(until(&mut a, "taken").await["type"], "taken");
    assert!(until(&mut b, "answer").await["sdp"].is_string());
    assert_eq!(t.count("thread/start"), 2, "nunca segue com o acesso velho");
    assert_eq!(t.last("thread/start")["params"]["cwd"], json!(moved.to_string_lossy()));
}

#[tokio::test]
async fn guest_screen_change_note_never_promises_the_owner_files() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    send(&mut g, json!({"type": "screen", "screen": {"server": "", "name": "outra"}})).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    t.spoken_turn("v1", "o que tem aqui");
    assert!(t.app_server_sees("turn/steer").await);
    let note = t.last("turn/steer")["params"]["input"][0]["text"].as_str().unwrap().to_owned();
    assert!(note.contains("outra") && !note.contains("acesso aos arquivos") && !note.contains("leia e edite"), "{note}");
}

#[tokio::test]
async fn guest_call_never_reads_the_owner_account_limits() {
    let t = voice_support::voice_server_with_guest(false).await;
    let mut g = open(t.addr, voice_support::GUEST).await.unwrap();
    hello(&mut g, "pwa", json!(["switch_session"])).await;
    until(&mut g, "answer").await;
    t.push(json!({"method": "account/rateLimits/updated", "params": {"rateLimits": {"primary": {"usedPercent": 42, "windowDurationMins": 300}}}}));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!t.app_server_saw("account/rateLimits/read"));
    send(&mut g, json!({"type": "ping"})).await;
    for msg in seen_until(&mut g, "pong").await {
        assert!(msg["state"]["limits"]["five_hour"].is_null(), "{msg}");
    }
}

#[tokio::test]
async fn guest_settings_save_reads_voices_with_the_owner_account_not_the_named_one() {
    let t = voice_support::voice_server_with_guest(false).await;
    let put = fake::client().put(format!("http://{}/api/voice/settings", t.addr)).bearer_auth(voice_support::GUEST)
        .header("content-type", "application/json").body(json!({"voice": "sol", "codex_account": "conta-que-ele-nomeou",
            "organizer": {"direct": {"effort": "low"}, "plan": {"effort": "high"}}}).to_string()).send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let body: Value = put.json().await.unwrap();
    assert!(body["settings"].get("codex_account").is_none(), "{body}");
    assert!(t.app_server_saw("initialize"), "a lista de vozes sai da conta do dono (default), nunca da nomeada");
}
