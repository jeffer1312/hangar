//! Autenticação, saúde e parada do hangar-server.
use crate::fake;

use std::time::Duration;

use fake::*;

#[tokio::test]
async fn health_answers_without_token_and_with_cors() {
    let (_fake, _) = spawn_fake().await;
    let srv = spawn_server_for(&_fake, config("127.0.0.1")).await;
    let r = client()
        .get(format!("http://{srv}/__hangar_server/health"))
        .header("origin", "http://outra.maquina")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["access-control-allow-origin"], "*");
    assert!(r.headers()["access-control-expose-headers"].to_str().unwrap().split(", ").any(|header| header == "ETag"));
    let v: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["protocol"], hangar_server::INTERNAL_PROTOCOL);
    // A saúde anuncia também a posse dos provedores migrados, com e sem terminal.
    assert_eq!(v["owns"], serde_json::json!([
        {"provider": "claude", "headless": true}, {"provider": "claude", "headless": false},
        {"provider": "codex", "headless": true}, {"provider": "codex", "headless": false},
        {"provider": "pi", "headless": false}, {"provider": "omp", "headless": false},
        {"provider": "kimi", "headless": false},
        {"provider": "antigravity", "headless": true}, {"provider": "antigravity", "headless": false},
        {"provider": "opencode", "headless": true}, {"provider": "opencode", "headless": false}]));
    assert!(v.get("terminal_address").is_none(), "{v}");
    assert!(v["groups"].is_boolean(), "{v}");
}

#[tokio::test]
async fn closed_stdin_stops_the_server() {
    // Porta pública nova a cada tentativa: em paralelo, outro teste pode estar na porta da ponte do
    // plugin (127.0.0.1 na mesma porta), e aí o servidor sai com `AddrInUse` antes de atender.
    let mut started = None;
    for _ in 0..5 {
        let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // O duplex faz o papel de quem segura o cano: soltar a ponta de escrita pede a parada.
        let (parent, child_stdin) = tokio::io::duplex(64);
        let server = tokio::spawn(hangar_server::serve_until(
            listener,
            config("127.0.0.1"),
            hangar_server::parent_gone(child_stdin),
        ));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let health = loop {
            if server.is_finished() {
                break None;
            }
            if let Ok(r) = client().get(format!("http://{addr}/__hangar_server/health")).send().await {
                break Some(r);
            }
            assert!(tokio::time::Instant::now() < deadline, "a saúde pública não respondeu em 5 s");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        match health {
            Some(r) => {
                assert_eq!(r.status(), 200);
                started = Some((addr, parent, server));
                break;
            }
            None => {
                let error = server.await.unwrap().expect_err("o servidor saiu sem erro antes da saúde");
                assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse, "{error}");
            }
        }
    }
    let (addr, parent, server) = started.expect("nenhuma porta livre para a ponte");
    let plugin = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, addr.port()));
    assert_eq!(client().get(format!("http://{plugin}/api/sessions")).send().await.unwrap().status(), 404);
    drop(parent);
    let ended = tokio::time::timeout(Duration::from_secs(5), server).await.expect("parou em 5 s");
    assert!(ended.unwrap().is_ok(), "fim pelo cano é saída limpa");
    crate::assert_closed(addr, "a porta pública").await;
    crate::assert_closed(plugin, "a ponte do plugin").await;
}

#[tokio::test]
async fn unknown_token_gets_401_from_rust() {
    let (fake, _) = spawn_fake().await;
    let srv = spawn_server_for(&fake, config("127.0.0.1")).await;
    let r = client()
        .get(format!("http://{srv}/api/sessions/s/history"))
        .bearer_auth("token-de-convidado")
        .send()
        .await
        .unwrap();
    // R5 (decisão 5): token que nenhum porteiro reconhece leva o 401 do Rust, sem chegar ao Python.
    assert_eq!(r.status().as_u16(), 401);
    assert_eq!(fake.info_calls(), 0, "convidado nunca chega às rotas internas");

    // Controle: o mesmo pedido com o token do dono passa pelo atalho e consulta a rota interna.
    client().get(format!("http://{srv}/api/sessions/s/history")).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(fake.info_calls(), 1);
}

#[tokio::test]
async fn blocked_origin_never_gets_the_owner_shortcut() {
    let (fake, _) = spawn_fake().await;
    let srv = spawn_server_for(&fake, config("127.0.0.1")).await;
    let ip = "198.51.100.7";
    for _ in 0..8 {
        let r = client()
            .get(format!("http://{srv}/api/probe"))
            .header("x-forwarded-for", ip)
            .bearer_auth("errado")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
    }
    // `test_backoff_barra_apos_max_fails`: bloqueada, nem a senha certa passa; o 429 agora é do Rust.
    let r = client()
        .get(format!("http://{srv}/api/sessions/s/history"))
        .header("x-forwarded-for", ip)
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 429);
    assert_eq!(r.headers()["retry-after"], "30");
    assert_eq!(fake.info_calls(), 0, "bloqueado: o token do dono nem é avaliado");

    // Controle: outra origem com o mesmo token segue pelo atalho.
    client()
        .get(format!("http://{srv}/api/sessions/s/history"))
        .header("x-forwarded-for", "198.51.100.8")
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(fake.info_calls(), 1);
}
