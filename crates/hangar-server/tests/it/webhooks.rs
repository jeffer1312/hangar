//! Fluxo ponta a ponta de Webhooks pelo Hangar Connect:
//! publicação `--hook` em `frpc.toml` + `Caddyfile`, listener `8770` fora de `hangar_auth`,
//! corpo cru intacto, filtro de portas reservadas, pausa (`503`), rotação, inspetor, SSE e reenvio.
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::{get, post};
use futures_util::StreamExt;
use hangar_server::connect::state;
use hangar_server::routes::AppState;
use hangar_server::share::owner_routes::Reach;
use hangar_server::share_reach::Probe;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::connect_port::free_port;
use crate::connect_supervisor::{alone, gate, linked, read_pid, until};
use crate::fake::{OWNER, client, config, spawn_fake, spawn_state_for};

const HOST: &str = "pc1--hook.acme.hangar.dev.br";

async fn reach(port: u16) -> Reach {
    let answer = r#"{"Status":0,"Answer":[{"name":"x.","type":1,"TTL":60,"data":"127.0.0.1"}]}"#;
    let app = Router::new().route("/resolve", get(move || async move { ([(header::CONTENT_TYPE, "application/dns-json")], answer) }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let doh = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Reach {
        probe: Probe {
            doh: vec![format!("http://{doh}/resolve")],
            funnel_scheme: "http",
            funnel_port: 1,
            connect_port: port,
            local_base: String::new(),
        },
        every: Duration::from_millis(20),
        deadline: Duration::from_secs(5),
    }
}

async fn spawn_echo() -> u16 {
    let app = Router::new().fallback(post(|headers: HeaderMap, body: Bytes| async move {
        let sig = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
        let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            json!({ "sig": sig, "cookie": cookie, "raw": String::from_utf8_lossy(&body) }).to_string(),
        )
    }));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    port
}

async fn replied(request: reqwest::RequestBuilder) -> (u16, Value) {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

#[tokio::test]
async fn webhooks_end_to_end_publish_forward_sse_replay_pause_rotate_and_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let supervisor = Arc::new(alone(&dir));
    state::write(&dir, &linked()).unwrap();
    std::fs::write(gate(&dir), "").unwrap();
    let (python, _) = spawn_fake().await;
    let mut app = AppState::new(config("127.0.0.1"));
    let (connect, webhook_addr) = (free_port(), free_port());
    app.connect = Some(connect);
    app.webhook = Some(webhook_addr);
    app.connect_supervisor = supervisor.clone();
    app.connect_webhook_reach = Arc::new(reach(webhook_addr.port()).await);
    app.webhooks = Arc::new(hangar_webhooks::Webhooks::open(dir.join("webhooks.json")));
    let main = spawn_state_for(&python, app).await;
    until("porta do Connect aberta", || std::net::TcpStream::connect(connect).is_ok()).await;
    until("porta de webhooks aberta", || supervisor.hook_port_open()).await;

    let http = client();
    let base = format!("http://{main}");

    // 1. Sem auth -> 401 e não publica nem gasta certificado
    let (st, _) = replied(http.post(format!("{base}/api/webhooks")).json(&json!({"name": "Stripe", "port": 3000}))).await;
    assert_eq!(st, 401);
    assert!(!state::read(&dir).unwrap().unwrap().hook_published);

    // 2. Portas reservadas recusadas sem publicar `--hook`
    for bad_port in [0u16, 8765, 8766, 8768, 8769, 8770, 8317, 18080, 18443, main.port(), connect.port(), webhook_addr.port()] {
        let (st, body) = replied(
            http.post(format!("{base}/api/webhooks"))
                .bearer_auth(OWNER)
                .json(&json!({"name": "Bad", "port": bad_port})),
        )
        .await;
        assert_eq!(st, 422, "port={bad_port}: {body}");
        assert_eq!(body["detail"]["code"], "erro_webhook_porta_reservada");
    }
    assert!(!state::read(&dir).unwrap().unwrap().hook_published, "recusa não pode gastar certificado");

    // 3. Cria ponte real apontando para echo local -> publica `--hook` em frpc.toml + Caddyfile
    let echo_port = spawn_echo().await;
    let (st, created) = replied(
        http.post(format!("{base}/api/webhooks"))
            .bearer_auth(OWNER)
            .json(&json!({
                "name": "Stripe local",
                "port": echo_port,
                "target_path": "/api/webhooks/stripe",
                "scope": "machine",
                "allowed_methods": ["POST"]
            })),
    )
    .await;
    assert_eq!(st, 201, "{created}");
    let id = created["webhook"]["id"].as_str().unwrap().to_owned();
    let token = created["webhook"]["token"].as_str().unwrap().to_owned();
    assert_eq!(created["webhook"]["url"], format!("https://{HOST}/{token}"));
    assert!(state::read(&dir).unwrap().unwrap().hook_published);

    let frpc = std::fs::read_to_string(dir.join("frpc.toml")).unwrap();
    assert!(frpc.contains(&format!(r#"customDomains = ["{HOST}"]"#)), "{frpc}");
    until("Caddy de pé", || read_pid(&dir, "caddy").is_some()).await;
    let caddy = std::fs::read_to_string(dir.join("Caddyfile")).unwrap();
    assert!(caddy.contains(HOST) && caddy.contains("127.0.0.1:8770"), "{caddy}");

    // 4. Abre SSE antes de disparar o evento para validar entrega ao vivo
    let sse_resp = http
        .get(format!("{base}/api/webhooks/{id}/events"))
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let mut sse_stream = sse_resp.bytes_stream();

    // 5. Envia evento externo pela porta do listener `8770` com corpo cru + assinatura + cookie do Hangar
    let raw_body = r#"{"id":"evt_live","amount":1990}"#;
    let (st, echo_body) = replied(
        http.post(format!("http://{webhook_addr}/{token}/events"))
            .header(header::HOST, HOST)
            .header("stripe-signature", "t=99,v1=hmac_ok")
            .header(header::COOKIE, "cp_token=segredo; __Host-hangar_preview=x; keep=1")
            .body(raw_body),
    )
    .await;
    assert_eq!(st, 200, "{echo_body}");
    assert_eq!(echo_body["sig"], "t=99,v1=hmac_ok");
    assert_eq!(echo_body["cookie"], "keep=1");
    assert_eq!(echo_body["raw"], raw_body);

    // Confirma que o evento chegou no stream SSE
    let mut sse_buf = String::new();
    let got_sse = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(Ok(chunk)) = sse_stream.next().await {
            sse_buf.push_str(&String::from_utf8_lossy(&chunk));
            if sse_buf.contains("evt_live") {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(got_sse, "SSE deveria emitir evento capturado: {sse_buf}");

    // 6. Consulta inspetor e faz Replay
    let (st, list_reqs) = replied(http.get(format!("{base}/api/webhooks/{id}/requests")).bearer_auth(OWNER)).await;
    assert_eq!(st, 200);
    let req_id = list_reqs["requests"][0]["id"].as_str().unwrap().to_owned();
    let (st, replayed) = replied(
        http.post(format!("{base}/api/webhooks/{id}/requests/{req_id}/replay"))
            .bearer_auth(OWNER)
            .json(&json!({})),
    )
    .await;
    assert_eq!(st, 200, "{replayed}");
    assert_eq!(replayed["request"]["is_replay"], true);
    assert_eq!(replayed["request"]["status"], 200);

    // 7. Pausar -> 503; Retomar -> 200; Girar -> token antigo 404, novo 200; Apagar -> 404
    let (st, _) = replied(http.post(format!("{base}/api/webhooks/{id}/pause")).bearer_auth(OWNER).json(&json!({}))).await;
    assert_eq!(st, 200);
    let (st, _) = replied(http.post(format!("http://{webhook_addr}/{token}/events")).header(header::HOST, HOST).body("{}")).await;
    assert_eq!(st, 503);

    let (st, _) = replied(http.post(format!("{base}/api/webhooks/{id}/resume")).bearer_auth(OWNER).json(&json!({}))).await;
    assert_eq!(st, 200);
    let (st, rotated) = replied(http.post(format!("{base}/api/webhooks/{id}/rotate")).bearer_auth(OWNER).json(&json!({}))).await;
    assert_eq!(st, 200);
    let new_token = rotated["webhook"]["token"].as_str().unwrap().to_owned();
    assert_ne!(new_token, token);

    let (st, _) = replied(http.post(format!("http://{webhook_addr}/{token}/events")).header(header::HOST, HOST).body("{}")).await;
    assert_eq!(st, 404);
    let (st, _) = replied(http.post(format!("http://{webhook_addr}/{new_token}/events")).header(header::HOST, HOST).body("{}")).await;
    assert_eq!(st, 200);

    let (st, _) = replied(http.delete(format!("{base}/api/webhooks/{id}")).bearer_auth(OWNER)).await;
    assert_eq!(st, 200);
    let (st, _) = replied(http.post(format!("http://{webhook_addr}/{new_token}/events")).header(header::HOST, HOST).body("{}")).await;
    assert_eq!(st, 404);
}
