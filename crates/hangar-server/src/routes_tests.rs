use super::*;
use std::io::Read;

#[test]
fn page_before_takes_the_events_just_before_the_cursor() {
    use crate::transcript::work_summary::page_before;
    let events: Vec<_> = (0..6).map(|i| hangar_api::chat::ChatEvent { id: format!("e{i}"), ..Default::default() }).collect();
    let ids = |page: Option<Vec<hangar_api::chat::ChatEvent>>| page.map(|p| p.into_iter().map(|e| e.id).collect::<Vec<_>>());
    assert_eq!(ids(page_before(&events, "e4", Some(2), 0)), Some(vec!["e2".to_owned(), "e3".to_owned()]));
    assert_eq!(ids(page_before(&events, "e1", Some(5), 0)), Some(vec!["e0".to_owned()]));
    assert_eq!(ids(page_before(&events, "e0", Some(5), 0)), Some(vec![]));
    assert_eq!(ids(page_before(&events, "e3", None, 0)), Some(vec!["e0".to_owned(), "e1".to_owned(), "e2".to_owned()]));
    assert_eq!(ids(page_before(&events, "sumiu", Some(5), 0)), None);
    assert_eq!(ids(HistoryCut::Tail.apply(events, Some(2), 0)).map(|ids| ids.len()), Some(6), "sem cursor a lista passa inteira");
}

#[test]
fn the_history_query_picks_tail_page_summary_or_one_run() {
    let before = |summary| HistoryCut::Before { id: "a b".into(), summary };
    assert_eq!(HistoryCut::from_query(Some("limit=400")), HistoryCut::Tail);
    assert_eq!(HistoryCut::from_query(Some("before=&work=summary")), HistoryCut::Tail);
    assert_eq!(HistoryCut::from_query(Some("before=a%20b&limit=400")), before(false));
    assert_eq!(HistoryCut::from_query(Some("before=a%20b&work=summary")), before(true));
    assert_eq!(HistoryCut::from_query(Some("work_from=x&work_to=y")), HistoryCut::Work { from: "x".into(), to: "y".into() });
    assert_eq!((before(true).mark(), HistoryCut::Tail.mark()), (Some("before"), None));
}

/// B-08: a porta do convidado (e as do Connect) abre com `SO_REUSEADDR` só fora do Windows; lá a
/// opção deixaria uma segunda escuta pegar a mesma porta. No Windows ela abre exclusiva
/// (`listen_socket`, provado em `main.rs`).
#[tokio::test]
async fn guest_socket_reuses_the_address_only_outside_windows() {
    let listener = guest_socket("127.0.0.1:0".parse().unwrap()).unwrap();
    assert_eq!(socket2::SockRef::from(&listener).reuse_address().unwrap(), cfg!(unix));
}

/// A reconexão automática do EventSource manda o id mais novo no cabeçalho e repete a URL de quando nasceu.
#[test]
fn the_last_event_id_header_wins_over_the_query_it_was_born_with() {
    assert_eq!(resume_cursor(Some("k:10".into()), Some("k:900")), Some(("k:900".into(), "header")));
    assert_eq!(resume_cursor(Some("k:10".into()), None), Some(("k:10".into(), "query")));
    assert_eq!(resume_cursor(None, Some("k:7")), Some(("k:7".into(), "header")));
    assert_eq!(resume_cursor(Some(String::new()), Some("")), None);
}

#[test]
fn the_resume_line_says_where_the_cursor_came_from_and_how_many_frames_returned() {
    let tail = vec![tail::sse_frame("message", "{}", Some("k:1")); 3];
    assert!(resume_line("s", "header", Some(66714), &tail, false).is_none(), "retomada comum não vai ao diário");
    let line = resume_line("s", "query", None, &tail, false).expect("cursor ignorado: foi a cauda");
    assert_eq!((line["evento"].as_str(), line["cursor_source"].as_str(), line["position"].as_u64(), line["frames"].as_u64(), line["reset"].as_bool()),
        (Some("sse.resume"), Some("query"), None, Some(3), Some(false)));
    let shrunk = [tail::reset_frame(), tail[0].clone()];
    let line = resume_line("s", "header", None, &shrunk, false).expect("o transcript encolheu");
    assert_eq!((line["reset"].as_bool(), line["frames"].as_u64()), (Some(true), Some(1)), "o reset não conta como quadro da conversa");
    assert_eq!(resume_line("s", "header", Some(5), &[], true).unwrap()["nivel"].as_str(), Some("erro"), "a cauda não foi lida");
}

/// A tela Status não se mede: o `GET` frio esperando os peers e o 503 dela não entram na lentidão
/// nem nos 5xx que ela mesma mostra.
#[test]
fn status_routes_stay_out_of_the_access_line() {
    assert!(reads_the_diary("/api/status") && reads_the_diary("/api/status/events"));
    assert!(reads_the_diary("/api/diag") && reads_the_diary("/api/diag/arquivo"));
    assert!(!reads_the_diary("/api/statusx") && !reads_the_diary("/api/sessions"), "só as rotas da tela");
}

/// Long-poll do plugin e tool MCP demoram de propósito: a linha só sai com 5xx.
#[test]
fn long_waits_are_not_slow_requests() {
    assert!(waits_on_purpose(&Method::POST, "/api/plugin/pull") && waits_on_purpose(&Method::POST, "/mcp/"));
    assert!(!waits_on_purpose(&Method::GET, "/api/plugin/pull") && !waits_on_purpose(&Method::POST, "/api/plugin/pullx"));
    assert!(!waits_on_purpose(&Method::POST, "/api/sessions"));
    assert!(waits_on_purpose(&Method::POST, "/api/jev/aux/proxy/chat/completions"), "o provedor do auxiliar leva segundos de propósito");
    assert!(waits_on_purpose(&Method::POST, "/mcp/call/"), "a tool da ligação espera o Assistente como a do /mcp/");
    assert_eq!(masked_route("/mcp/"), "/mcp/", "a rota do diário é a mesma que o filtro casa");
    assert_eq!(masked_route("/mcp/call/"), "/mcp/call/");
    assert!(waits_on_purpose(&Method::POST, "/mcp/voice/"), "a tool da voz do Google espera a chamada");
}

/// A linha `api.servidor` nunca leva nome ou id escolhido por alguém (I-14).
#[test]
fn masked_route_hides_every_user_chosen_segment() {
    for (path, expected) in [
        ("/api/sessions/minha-sessao/input", "/api/sessions/*/input"),
        ("/api/sessions/minha-sessao/queue/entrada/steer", "/api/sessions/*/queue/*/steer"),
        ("/api/sessions/minha-sessao/workflows/rodada/agents/agente", "/api/sessions/*/workflows/*/agents/*"),
        ("/api/fleet/sessions/casa/cliente-acme/input", "/api/fleet/sessions/*/*/input"),
        ("/api/fleet/sessions", "/api/fleet/sessions"),
        ("/api/credenciais/claude/trabalho", "/api/credenciais/claude/*"),
        ("/api/credenciais/kimi/pessoal/login", "/api/credenciais/kimi/*/login"),
        ("/api/engines/meu-motor", "/api/engines/*"),
        ("/api/plugins/marketplaces/meu-mercado/update", "/api/plugins/marketplaces/*/update"),
        ("/api/plugins/marketplaces", "/api/plugins/marketplaces"),
        ("/api/plugins/algum-plugin/enable", "/api/plugins/*/enable"),
        ("/api/archive/projeto/sessao/resume", "/api/archive/*/*/resume"),
        ("/api/codex-contas/pessoal/login", "/api/codex-contas/*/login"),
        ("/api/guests/ana/delete", "/api/guests/*/delete"),
        ("/api/external-pairs/amigo", "/api/external-pairs/*"),
        ("/api/peers/casa/enabled", "/api/peers/*/enabled"),
        ("/api/connect/devices/celular/approve", "/api/connect/devices/*/approve"),
        ("/api/scheduled-tasks/backup/run", "/api/scheduled-tasks/*/run"),
        ("/api/orgs/profile", "/api/orgs/profile"),
        ("/api/orgs/profile/avatar", "/api/orgs/profile/avatar"),
        ("/api/orgs/acme/members/ana/avatar", "/api/orgs/*/members/*/avatar"),
        ("/api/orgs/join", "/api/orgs/join"),
        ("/api/orgs/invites", "/api/orgs/invites"),
        ("/api/orgs/invites/convite-abc/link", "/api/orgs/invites/*/link"),
        ("/api/orgs/promedico/members", "/api/orgs/*/members"),
        ("/api/orgs/promedico/members/waldir", "/api/orgs/*/members/*"),
        ("/api/orgs/promedico/join-invites/inv-abc", "/api/orgs/*/join-invites/*"),
        ("/api/orgs/profile/members/waldir", "/api/orgs/*/members/*"),
        ("/api/orgs/join/join-invites/inv-abc", "/api/orgs/*/join-invites/*"),
        ("/api/orgs/invites/members/waldir", "/api/orgs/*/members/*"),
        ("/api/nada/12345/xyz", "/api/nada/*/xyz"),
    ] {
        assert_eq!(masked_route(path), expected, "{path}");
    }
}

/// A foto da empresa é rota do dono: quem não é recebe a recusa antes do handler; o dono chega a ele
/// (409 da máquina sem Connect, numa pasta temporária, nunca a ligação real).
#[tokio::test]
async fn org_photo_routes_are_owner_only() {
    use tower::ServiceExt;
    let home = tempfile::tempdir().unwrap();
    let mut app = AppState::new(Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
        auth_token: "dono".into(), log_path: None, trusted: auth::TrustedHosts::parse("127.0.0.1") });
    let connect_dir = home.path().join("connect");
    let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
    app.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices, 0));
    let state = Arc::new(app);
    let router = owner_share_router(&state, None);
    let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    let routes = [(Method::PUT, "/api/orgs/profile/avatar"), (Method::DELETE, "/api/orgs/profile/avatar"),
        (Method::GET, "/api/orgs/acme/members/ana/avatar")];
    for (method, path) in routes {
        for (token, expected) in [("errado", StatusCode::UNAUTHORIZED), ("dono", StatusCode::CONFLICT)] {
            let mut req = request(path, "198.51.100.77", false, token);
            *req.method_mut() = method.clone();
            req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            *req.body_mut() = axum::body::Body::from(r#"{"content_type":"image/png","data_base64":"iVBORw0KGgo="}"#);
            req.extensions_mut().insert(ConnectInfo(peer));
            let response = router.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), expected, "{method} {path} com {token}");
        }
    }
}

#[tokio::test]
async fn migrated_provider_routes_authenticate_before_validation_and_never_fall_back() {
    let state = test_state().await;
    let peer = "127.0.0.1:5000".parse().unwrap();
    for path in ["/api/sessions/demo/pi/model", "/api/sessions/demo/kimi/model", "/api/sessions/demo/antigravity/model", "/api/sessions/demo/orq/papeis"] {
        for (token, expected) in [("errado", StatusCode::UNAUTHORIZED), ("dono", StatusCode::UNPROCESSABLE_ENTITY)] {
            let mut req = request(path, "198.51.100.50", false, token);
            *req.method_mut() = Method::POST;
            req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            *req.body_mut() = axum::body::Body::from("[]");
            let response = pass_any(State(state.clone()), ConnectInfo(peer), req).await;
            assert_eq!(response.status(), expected, "{path}, token {token}");
        }
    }
    let response = pass_any(State(state.clone()), ConnectInfo(peer), request("/api/omp/plugin-sync", "198.51.100.51", false, "dono")).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), serde_json::json!({"code":"omp_sync_unavailable"}));
    for method in [Method::GET, Method::POST, Method::OPTIONS, Method::HEAD] {
        let mut req = request("/api/pi/inbox", "198.51.100.53", false, "errado");
        *req.method_mut() = method;
        let response = pass_any(State(state.clone()), ConnectInfo(peer), req).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn orchestration_history_uses_the_orq_parser() {
    const NAME: &str = "routes::tests::orchestration_history_uses_the_orq_parser";
    if std::env::var_os("ORQ_REGISTRY_PROBE").is_none() {
        // O leitor do orq é global ao processo: num filho, só o AppState pode tê-lo registrado.
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--test-threads=1"]).env("ORQ_REGISTRY_PROBE", "1").output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let timeline = dir.path().join("timeline.jsonl");
    let lines = crate::orchestration::orq_cases::CASES.iter().map(|(input, _)| format!("{input}\n")).collect::<String>();
    std::fs::write(&timeline, lines).unwrap();
    let mut state = Arc::try_unwrap(test_state().await).ok().unwrap();
    state.side.locate = Arc::new(crate::locate::Fixed(Some(InternalInfo {
        provider: "orq".into(), jsonl: Some(timeline), session_key: "run".into(),
        history: serde_json::Value::Null, headless: false, lifecycle_id: Some("life".into()), cwd: None,
    })));
    let state = Arc::new(state);
    let peer = "127.0.0.1:5000".parse().unwrap();
    let public = history(State(state.clone()), ConnectInfo(peer), Ok(Path("run-orq".into())),
        request("/api/sessions/run-orq/history", "198.51.100.52", false, "dono")).await;
    assert_eq!(public.status(), StatusCode::OK);
    let expected = axum::body::to_bytes(public.into_body(), 1024 * 1024).await.unwrap();
    assert!(!serde_json::from_slice::<Vec<serde_json::Value>>(&expected).unwrap().is_empty());
}

#[tokio::test]
async fn memory_beta_access_is_limited_to_the_owner() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let mut app = Arc::try_unwrap(test_state().await).ok().unwrap();
    app.hangar_dir = dir.path().to_path_buf();
    let state = Arc::new(app);
    let api = owner_share_router(&state, None);
    let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    for (token, method, status) in [
        ("estranho", Method::PUT, StatusCode::UNAUTHORIZED),
        ("dono", Method::GET, StatusCode::OK),
        ("dono", Method::PUT, StatusCode::OK),
        ("dono", Method::GET, StatusCode::OK),
    ] {
        let mut req = request("/api/memory/config", "198.51.100.10", false, token);
        req.extensions_mut().insert(ConnectInfo(peer));
        *req.method_mut() = method.clone();
        if method == Method::PUT {
            *req.body_mut() = Body::from(r#"{"enabled":true}"#);
        }
        let before = hangar_memory::settings::enabled(dir.path());
        let resp = api.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), status);
        if status == StatusCode::OK {
            let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
            let data: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(data["enabled"], before || method == Method::PUT);
        } else {
            assert!(!dir.path().join("memory").exists());
        }
    }
    assert!(hangar_memory::settings::enabled(dir.path()));
}

#[tokio::test]
async fn music_routes_are_mounted_for_the_owner_only() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let mut app = Arc::try_unwrap(test_state().await).ok().unwrap();
    app.hangar_dir = dir.path().to_path_buf();
    let api = router(Arc::new(app));
    let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    // Corpo inválido: a rota responde sem tocar no controle de mídia desta máquina.
    let post = |token: &str| {
        let mut req = request("/api/music/command", "198.51.100.10", false, token);
        req.extensions_mut().insert(ConnectInfo(peer));
        *req.method_mut() = Method::POST;
        req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        *req.body_mut() = Body::from(r#"{"action":"dance"}"#);
        req
    };
    assert_eq!(api.clone().oneshot(post("estranho")).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let resp = api.clone().oneshot(post("dono")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["detail"]["code"], "music_invalid_command");
}

#[tokio::test]
async fn private_memory_refuses_unknown_callers_and_ignores_injected_scope() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let mut app = Arc::try_unwrap(test_state().await).ok().unwrap();
    app.hangar_dir = dir.path().to_path_buf();
    let state = Arc::new(app);
    let api = owner_share_router(&state, None);
    let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    for (enabled, path, input, expected) in [
        (false, "/api/memory", r#"{"session":"missing","action":"search","query":"abc"}"#, StatusCode::FORBIDDEN),
        (true, "/api/memory", r#"{"session":"missing","action":"read","id":"known","cwd":"/tmp","project":"outro"}"#, StatusCode::BAD_REQUEST),
        (true, "/api/memory", r#"{"session":"","action":"save","note":{"title":"a","body":"privado"}}"#, StatusCode::FORBIDDEN),
        (true, "/api/memory/config", r#"{"enabled":false}"#, StatusCode::FORBIDDEN),
    ] {
        if enabled { hangar_memory::settings::set(dir.path(), true).unwrap(); }
        let mut req = request(path, "198.51.100.10", false, "dono");
        req.extensions_mut().insert(ConnectInfo(peer));
        *req.method_mut() = if path.ends_with("config") {
            req.headers_mut().insert("x-hangar-session", "missing".parse().unwrap());
            Method::PUT
        } else { Method::POST };
        *req.body_mut() = Body::from(input);
        let resp = api.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), expected);
        let raw = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("privado"));
        assert_eq!(hangar_memory::settings::enabled(dir.path()), enabled);
        assert!(!dir.path().join("memory/private").exists());
    }
}

/// A falha de leitura passa sozinha; a leitura boa é uma só até reiniciar.
#[test]
fn a_failed_settings_read_is_not_kept() {
    let home = tempfile::tempdir().unwrap();
    let env = home.path().join(".hangar/config/.env");
    std::fs::create_dir_all(&env).unwrap();
    let mut state = AppState::new(Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
        auth_token: "dono".into(), log_path: None, trusted: auth::TrustedHosts::parse("127.0.0.1") });
    let path = home.path().to_string_lossy().into_owned();
    state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
        [("HOME".into(), path.clone()), ("USERPROFILE".into(), path)].into()));
    assert!(state.settings_snapshot().is_err());
    std::fs::remove_dir(&env).unwrap();
    std::fs::write(&env, "CP_AUTOMACOES=0\n").unwrap();
    let value = || state.settings_snapshot().unwrap().value("CP_AUTOMACOES").unwrap();
    assert_eq!(value().as_deref(), Some("0"));
    std::fs::write(&env, "CP_AUTOMACOES=1\n").unwrap();
    assert_eq!(value().as_deref(), Some("0"));
}

async fn test_state() -> Arc<AppState> {
    let cfg = Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        internal_secret: "s".into(),
        auth_token: "dono".into(),
        log_path: None,
        trusted: auth::TrustedHosts::parse("127.0.0.1"),
    };
    Arc::new(AppState::new(cfg))
}

fn request(path: &str, ip: &str, ws: bool, token: &str) -> Request {
    let mut b = Request::builder()
        .uri(path)
        .header("x-forwarded-for", ip)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if ws {
        b = b.header("connection", "Upgrade").header("upgrade", "websocket");
    }
    b.body(axum::body::Body::empty()).unwrap()
}

/// Aparelho ligado a um hub sem fontes do estado: só o que o teste entrega chega.
async fn device(dir: &std::path::Path) -> (SideCtx, std::pin::Pin<Box<dyn futures_util::Stream<Item = Bytes> + Send>>) {
    device_with(dir, false).await
}

async fn device_with(dir: &std::path::Path, deltas: bool) -> (SideCtx, std::pin::Pin<Box<dyn futures_util::Stream<Item = Bytes> + Send>>) {
    device_announcing(dir, deltas, false).await
}

async fn device_announcing(dir: &std::path::Path, deltas: bool, live: bool) -> (SideCtx, std::pin::Pin<Box<dyn futures_util::Stream<Item = Bytes> + Send>>) {
    let ctx = SideCtx {
        watchers: Watchers::default(),
        hubs: Hubs::default(),
        locate: Arc::new(crate::locate::Unavailable),
        monitors: None,
        mods: Default::default(),
        runtime: Default::default(),
        queue_dir: None,
        problem_hold: std::time::Duration::ZERO,
        shown_problems: Default::default(),
        hub_idle_ttl: std::time::Duration::ZERO,
        diag: crate::diag::DiagClient::new(),
    };
    let jsonl = dir.join("t.jsonl");
    std::fs::write(&jsonl, "").unwrap();
    let lease = ctx.hubs.acquire("s", Binding { provider: crate::transcript::Provider::Claude, jsonl, key: "k".into(), headless: false, life: None }, &ctx);
    let hub = lease.hub.clone();
    let (tx, mut rx) = mpsc::channel::<Queued>(64);
    tokio::spawn(client_loop(lease, None, tail::BACKFILL_LINES, false, tx));
    // O marcador `Has` sai depois do retrato, e o `attach` assina o canal antes de montá-lo: com ele na
    // mão, o aparelho já assinou, e o que for entregue daqui em diante vai pela fila dele. Os quadros
    // anteriores seguem na frente, como sairiam.
    let early = tokio::time::timeout(Duration::from_secs(5), async {
        let mut early = Vec::new();
        loop {
            match rx.recv().await.expect("o aparelho entra") {
                Queued::Frame(frame) => early.push(frame),
                Queued::Has(None) => return early,
                Queued::Has(Some(_)) | Queued::Ui(_) => panic!("hub novo: o retrato não tem faixa"),
            }
        }
    }).await.unwrap();
    (ctx, Box::pin(futures_util::stream::iter(early).chain(device_stream(rx, hub, deltas, live.then(LiveSent::default), false))))
}

/// Os próximos quadros sem `ping`, como (evento, dado), até o evento `until` inclusive.
async fn read_until(stream: &mut (impl futures_util::Stream<Item = Bytes> + Unpin), until: (&str, &str)) -> Vec<(String, String)> {
    let mut out = Vec::new();
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap();
        let text = String::from_utf8_lossy(&frame).into_owned();
        let event = text.lines().find_map(|line| line.strip_prefix("event: ")).unwrap_or("").to_owned();
        let data = text.lines().find_map(|line| line.strip_prefix("data: ")).unwrap_or("").to_owned();
        if event == "ping" || event.is_empty() { continue; }
        let done = (event.as_str(), data.as_str()) == until;
        out.push((event, data));
        if done { return out; }
    }
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(event, data)| (event.to_string(), data.to_string())).collect()
}

#[tokio::test]
async fn slow_device_gets_only_the_newest_band_and_every_other_event_in_order() {
    // I2: o aparelho que não lê enquanto a faixa muda não acumula as vistas intermediárias; os outros
    // eventos chegam todos, na ordem, e a faixa sai no lugar do último marcador dela.
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut stream) = device(dir.path()).await;
    for (event, data) in [("state", "1"), ("plugin_ui", "u1"), ("state", "2"), ("plugin_ui", "u2"),
                          ("message", "{\"id\":\"m1\"}"), ("plugin_ui", "u3"), ("state", "3")] {
        ctx.hubs.deliver("s", event, data);
    }
    // A entrega grava o retrato na hora: o aparelho só lê depois de tudo, e cada marcador (não quadro)
    // se resolve contra a vista mais nova, já esteja na fila dele ou ainda no canal.
    assert_eq!(read_until(&mut stream, ("state", "3")).await,
        pairs(&[("state", "1"), ("state", "2"), ("message", "{\"id\":\"m1\"}"), ("plugin_ui", "u3"), ("state", "3")]));
}

#[tokio::test]
async fn repeated_band_does_not_drop_the_view_a_slow_device_still_has_to_send() {
    // N1: a mesma vista de novo (o Python reenvia a faixa a cada religação; o Rust limpa duas vezes) não
    // pode invalidar o marcador que a fila do aparelho lento ainda tem.
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut stream) = device(dir.path()).await;
    ctx.hubs.deliver("s", "plugin_ui", "u1");
    ctx.hubs.deliver("s", "plugin_ui", "u1");
    ctx.hubs.deliver("s", "state", "1");
    assert_eq!(read_until(&mut stream, ("state", "1")).await, pairs(&[("plugin_ui", "u1"), ("state", "1")]));
}

#[tokio::test]
async fn device_that_keeps_up_gets_every_band_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut stream) = device(dir.path()).await;
    for (event, data) in [("plugin_ui", "u1"), ("state", "1"), ("plugin_ui", "u2"), ("plugin_ui", "u3")] {
        ctx.hubs.deliver("s", event, data);
        assert_eq!(read_until(&mut stream, (event, data)).await, pairs(&[(event, data)]));
    }
    // A mesma vista de novo não sai.
    ctx.hubs.deliver("s", "plugin_ui", "u3");
    ctx.hubs.deliver("s", "state", "2");
    assert_eq!(read_until(&mut stream, ("state", "2")).await, pairs(&[("state", "2")]));
}

fn mods_view(band: &str, second: &str) -> String {
    serde_json::json!({"above": {"type": "Text", "children": [band]}, "panes": [
        {"id": "a", "tree": {"type": "Text", "children": ["painel grande"]}},
        {"id": "b", "tree": {"type": "Text", "children": [second]}}], "source": "terminal"}).to_string()
}

#[tokio::test]
async fn device_that_announced_gets_only_what_changed_in_the_view() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut stream) = device_with(dir.path(), true).await;
    let first = mods_view("1", "x");
    ctx.hubs.deliver("s", "plugin_ui", &first);
    assert_eq!(read_until(&mut stream, ("plugin_ui", &first)).await.len(), 1, "a primeira vista sai inteira");
    ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "x"));
    ctx.hubs.deliver("s", "state", "1");
    let got = read_until(&mut stream, ("state", "1")).await;
    assert_eq!(got[0].0, "plugin_ui_delta");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&got[0].1).unwrap(), serde_json::json!({
        "above": {"type": "Text", "children": ["2"]}, "panes": [{"id": "a", "same": true}, {"id": "b", "same": true}], "source": "terminal"}));
    // Só o segundo painel muda: a faixa igual não vai.
    ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "y"));
    ctx.hubs.deliver("s", "state", "2");
    let got = read_until(&mut stream, ("state", "2")).await;
    assert_eq!(serde_json::from_str::<serde_json::Value>(&got[0].1).unwrap(), serde_json::json!({
        "panes": [{"id": "a", "same": true}, {"id": "b", "tree": {"type": "Text", "children": ["y"]}}], "source": "terminal"}));
}

#[tokio::test]
async fn device_that_skipped_a_view_or_did_not_announce_gets_it_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut slow) = device_with(dir.path(), true).await;
    let (first, last) = (mods_view("1", "x"), mods_view("3", "x"));
    ctx.hubs.deliver("s", "plugin_ui", &first);
    read_until(&mut slow, ("plugin_ui", &first)).await;
    // Duas vistas enquanto ele não lê: a diferença da última é sobre a do meio, que ele não tem.
    ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "x"));
    ctx.hubs.deliver("s", "plugin_ui", &last);
    ctx.hubs.deliver("s", "state", "1");
    assert_eq!(read_until(&mut slow, ("state", "1")).await, pairs(&[("plugin_ui", &last), ("state", "1")]));

    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut old) = device_with(dir.path(), false).await;
    for view in [&first, &last] {
        ctx.hubs.deliver("s", "plugin_ui", view);
        assert_eq!(read_until(&mut old, ("plugin_ui", view)).await, pairs(&[("plugin_ui", view)]));
    }
}

#[tokio::test]
async fn device_that_arrives_gets_the_whole_view_then_differences() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut early) = device_with(dir.path(), true).await;
    let first = mods_view("1", "x");
    ctx.hubs.deliver("s", "plugin_ui", &first);
    read_until(&mut early, ("plugin_ui", &first)).await;
    // Quem entra agora recebe a vista inteira no retrato, e a próxima já como diferença sobre ela.
    let (tx, rx) = mpsc::channel::<Queued>(64);
    let lease = ctx.hubs.acquire("s", Binding { provider: crate::transcript::Provider::Claude, jsonl: dir.path().join("t.jsonl"),
        key: "k".into(), headless: false, life: None }, &ctx);
    let hub = lease.hub.clone();
    tokio::spawn(client_loop(lease, None, tail::BACKFILL_LINES, false, tx));
    let mut late = Box::pin(device_stream(rx, hub, true, None, false));
    // O retrato só sai depois de o `attach` assinar o canal: com ele lido, o que vier agora chega.
    assert_eq!(read_until(&mut late, ("plugin_ui", &first)).await.last().unwrap().1, first);
    ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "x"));
    ctx.hubs.deliver("s", "state", "1");
    assert_eq!(read_until(&mut late, ("state", "1")).await[0].0, "plugin_ui_delta");
}

fn live_text(tail: &str) -> String { format!("{{\"text\":\"{}{tail}\"}}", "a".repeat(200)) }

#[tokio::test]
async fn device_that_announced_live_gets_the_first_frame_whole_then_differences_even_when_slow() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut stream) = device_announcing(dir.path(), false, true).await;
    // Tudo entregue antes da primeira leitura: cada diferença parte do quadro escrito antes dela.
    for (event, data) in [("preview", live_text("")), ("preview", live_text("b")), ("pensamento", live_text("")),
                          ("preview", live_text("bc")), ("preview", "{\"text\":\"\"}".into()), ("preview", live_text("z")), ("state", "1".into())] {
        ctx.hubs.deliver("s", event, &data);
    }
    assert_eq!(read_until(&mut stream, ("state", "1")).await, pairs(&[
        ("preview", &live_text("")),
        ("preview_delta", r#"{"base":211,"ops":[[209,0,"b"]]}"#),
        ("pensamento", &live_text("")),
        ("preview_delta", r#"{"base":212,"ops":[[210,0,"c"]]}"#),
        ("preview", "{\"text\":\"\"}"),
        ("preview", &live_text("z")),
        ("state", "1")]));
}

#[tokio::test]
async fn device_that_reconnects_starts_from_the_whole_live_text() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut early) = device_announcing(dir.path(), false, true).await;
    ctx.hubs.deliver("s", "preview", &live_text(""));
    ctx.hubs.deliver("s", "preview", &live_text("b"));
    read_until(&mut early, ("preview_delta", r#"{"base":211,"ops":[[209,0,"b"]]}"#)).await;
    let (tx, rx) = mpsc::channel::<Queued>(64);
    let lease = ctx.hubs.acquire("s", Binding { provider: crate::transcript::Provider::Claude, jsonl: dir.path().join("t.jsonl"),
        key: "k".into(), headless: false, life: None }, &ctx);
    let hub = lease.hub.clone();
    tokio::spawn(client_loop(lease, None, tail::BACKFILL_LINES, false, tx));
    let mut late = Box::pin(device_stream(rx, hub, false, Some(LiveSent::default()), false));
    assert_eq!(read_until(&mut late, ("preview", &live_text("b"))).await, pairs(&[("preview", &live_text("b"))]));
    ctx.hubs.deliver("s", "preview", &live_text("bc"));
    let next = ("preview_delta", r#"{"base":212,"ops":[[210,0,"c"]]}"#);
    assert_eq!(read_until(&mut early, next).await, pairs(&[next]));
    assert_eq!(read_until(&mut late, next).await, pairs(&[next]));
}

#[tokio::test]
async fn device_that_did_not_announce_live_gets_every_frame_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut stream) = device_with(dir.path(), true).await;
    for tail in ["", "b", "bc"] {
        ctx.hubs.deliver("s", "preview", &live_text(tail));
        assert_eq!(read_until(&mut stream, ("preview", &live_text(tail))).await, pairs(&[("preview", &live_text(tail))]));
    }
}

#[test]
fn cors_only_with_origin() {
    let mut resp = HeaderMap::new();
    cors(&HeaderMap::new(), &mut resp);
    assert!(resp.is_empty());
    let mut req = HeaderMap::new();
    req.insert(header::ORIGIN, HeaderValue::from_static("http://outra"));
    cors(&req, &mut resp);
    assert_eq!(resp[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(resp[header::ACCESS_CONTROL_EXPOSE_HEADERS], "ETag");
}

#[tokio::test]
async fn json_is_compressed_only_for_who_accepts() {
    let shown = serde_json::json!({"prompt": "faça a tarefa ".repeat(800)}).to_string().into_bytes();
    let plain = json_compressed(&HeaderMap::new(), shown.clone()).await;
    assert_eq!((plain.status(), &plain.headers()[header::CONTENT_TYPE]), (StatusCode::OK, &HeaderValue::from_static("application/json")));
    assert!(!plain.headers().contains_key(header::CONTENT_ENCODING), "cliente antigo recebe como antes");
    let raw = axum::body::to_bytes(plain.into_body(), usize::MAX).await.unwrap();
    assert_eq!(raw, shown);

    let asks = HeaderMap::from_iter([(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip")), (header::ORIGIN, HeaderValue::from_static("http://outra"))]);
    let packed = json_compressed(&asks, shown.clone()).await;
    assert_eq!(packed.headers()[header::CONTENT_ENCODING], "gzip");
    assert_eq!(packed.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(packed.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    let body = axum::body::to_bytes(packed.into_body(), usize::MAX).await.unwrap();
    assert!(body.len() < raw.len());
    let mut unpacked = Vec::new();
    flate2::read::GzDecoder::new(body.as_ref()).read_to_end(&mut unpacked).unwrap();
    assert_eq!(unpacked, raw);
}

#[test]
fn gzip_only_when_asked_and_large() {
    let big = vec![b'a'; 2048];
    let mut resp = HeaderMap::new();
    assert_eq!(maybe_gzip(&HeaderMap::new(), &mut resp, big.clone()), big);
    let mut req = HeaderMap::new();
    req.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip, deflate"));
    assert_eq!(maybe_gzip(&req, &mut resp, b"curto".to_vec()), b"curto");
    assert!(resp.get(header::CONTENT_ENCODING).is_none());
    let packed = maybe_gzip(&req, &mut resp, big.clone());
    assert_eq!(resp[header::CONTENT_ENCODING], "gzip");
    assert_eq!(resp[header::VARY], "Accept-Encoding");
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&packed[..]).read_to_end(&mut out).unwrap();
    assert_eq!(out, big);

    let mut sse = HeaderMap::new();
    sse.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    assert_eq!(maybe_gzip(&req, &mut sse, big.clone()), big);
    assert!(sse.get(header::CONTENT_ENCODING).is_none());
}

#[test]
fn diag_req_prefers_header_then_valid_query() {
    let r = axum::http::Request::builder()
        .uri("/api/sessions/s/events?diag_req=abc_1-Z")
        .body(Body::empty())
        .unwrap();
    assert_eq!(diag_req(&r), "abc_1-Z");
    let r = axum::http::Request::builder()
        .uri("/api/sessions/s/events?diag_req=tem%20espaco")
        .body(Body::empty())
        .unwrap();
    assert_eq!(diag_req(&r), "");
    let long = "x".repeat(40);
    let r = axum::http::Request::builder()
        .uri("/api/sessions/s/events?diag_req=q")
        .header("x-hangar-req", long.as_str())
        .body(Body::empty())
        .unwrap();
    assert_eq!(diag_req(&r), "x".repeat(32));
}

#[test]
fn history_helpers_compose_antigravity_and_kimi_with_and_without_jsonl() {
    use hangar_conversation_transfer::{
        ConversationSource, Store, TransferPhase, TransferRecord, digest,
    };
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();

    assert!(
        history_handoff_home(crate::transcript::Provider::Antigravity, Some(home.to_path_buf())).is_some(),
        "handoff_home deve incluir Antigravity"
    );
    assert!(
        history_handoff_home(crate::transcript::Provider::Kimi, Some(home.to_path_buf())).is_some(),
        "handoff_home deve incluir Kimi"
    );

    let src = home.join("source.jsonl");
    let bytes = format!(
        "{}\n{}\n",
        serde_json::json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Contexto inicial"}]}}),
        serde_json::json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta inicial"}]}}),
    )
    .into_bytes();
    std::fs::write(&src, &bytes).unwrap();

    for (provider, name, id) in [
        ("antigravity", "sess-agy-no-jsonl", "aaaaaaaa-1111-4111-8111-111111111111"),
        ("kimi", "sess-kimi-no-jsonl", "bbbbbbbb-1111-4111-8111-111111111111"),
    ] {
        Store::new(home.join(".hangar/conversation-transfers"))
            .save(&TransferRecord {
                id: id.into(),
                name: name.into(),
                source_life: "k:src1".into(),
                phase: TransferPhase::Complete,
                source: Some(ConversationSource {
                    path: src.to_string_lossy().into_owned(),
                    provider: "claude".into(),
                    digest: digest(&bytes),
                    selected_uuids: vec!["u1".into(), "a1".into()],
                }),
                origin_meta: serde_json::json!({"provider":"claude","model":"opus","key":"src1"}),
                destination_meta: Some(serde_json::json!({"provider":provider,"model":"next","key":"dst1","lifecycle_id":"k:dst1"})),
                boundary: None,
                error_code: None,
                inline_pending: None,
            })
            .unwrap();

        let info = InternalInfo {
            provider: provider.into(),
            jsonl: None,
            session_key: String::new(),
            history: serde_json::json!({}),
            headless: provider == "antigravity",
            lifecycle_id: Some("k:dst1".into()),
            cwd: None,
        };
        let events = history_without_jsonl(Some(home), name, &info, Some(50)).unwrap();
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["user_msg", "assistant_msg", "handoff"],
            "GET /history sem jsonl deve devolver histórico transferido para {provider}"
        );
    }
}
