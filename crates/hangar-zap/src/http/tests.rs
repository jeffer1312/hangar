//! As rotas contra um zap de mentira no socket da conta de agente, na pasta de dados temporária.
use std::sync::atomic::{AtomicBool, Ordering};

use axum::body::Body;
use hangar_core::auth::{Auth, TrustedHosts};
use hangar_core::diag::DiagClient;
use hangar_core::guest::GuestGrant;
use hangar_managed_binary::record;
use tower::ServiceExt;

use super::*;
use crate::release::{Github, Platform};

const OWNER: &str = "dono-zap";

struct Scene {
    _home: tempfile::TempDir,
    zap: Arc<ZapManager>,
    here: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<(String, Value)>>>,
    /// A resposta do zap ao `POST /api/desconectar`.
    logout: Arc<Mutex<(u16, Value)>>,
    /// A resposta do zap ao `POST /chamadas/desligar`.
    hangup: Arc<Mutex<(u16, Value)>>,
    _server: Option<tokio::task::JoinHandle<()>>,
}

impl Scene {
    fn new(platform: Platform) -> Self {
        let home = tempfile::tempdir().unwrap();
        let ctx = Context {
            paths: install::Paths::new(home.path()),
            platform,
            github: Github { api: "http://127.0.0.1:9".into(), download: "http://127.0.0.1:9".into() },
            binary: crate::release::BINARY,
            prerelease: false,
            glibc: Some("2.39".into()),
        };
        let here = Arc::new(AtomicBool::new(true));
        let flag = here.clone();
        let assistant_here: AssistantHere = Arc::new(move || {
            let here = flag.load(Ordering::SeqCst);
            Box::pin(async move { here })
        });
        Self { _home: home, zap: ZapManager::with_context(ctx, assistant_here), here, seen: Arc::default(),
            logout: Arc::new(Mutex::new((200, json!({"ok": true})))), hangup: Arc::new(Mutex::new((200, json!({"ok": true})))), _server: None }
    }

    fn linux() -> Self {
        Self::new(Platform { os: "linux", arch: "x86_64" })
    }

    fn paths(&self) -> &install::Paths {
        &self.zap.ctx.paths
    }

    /// `install.json` apontando para um programa que existe no disco (e nunca roda nestas provas).
    fn install(&self) {
        let binary = self.paths().service.join("bin/0.3.1/zap");
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, b"x").unwrap();
        record::write(&self.paths().record(), "v0.3.1", &binary).unwrap();
    }

    /// A conta de agente com o zap de mentira atendendo no socket dela.
    #[cfg(unix)]
    async fn serve_agent(&mut self) {
        let dir = self.paths().data.join("contas/hangar");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("conta.toml"), "tipo = \"agente\"\n").unwrap();
        let listener = tokio::net::UnixListener::bind(dir.join("zap.sock")).unwrap();
        let (seen, logout, hangup) = (self.seen.clone(), self.logout.clone(), self.hangup.clone());
        let app = Router::new().fallback(move |request: Request| fake_zap(request, seen.clone(), logout.clone(), hangup.clone()));
        self._server = Some(tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }));
    }

    async fn call(&self, method: Method, uri: &str, owner: bool, body: Option<&str>) -> (u16, Value) {
        self.send(method, uri, owner, None, body).await
    }

    async fn send(&self, method: Method, uri: &str, owner: bool, guest: Option<Caller>, body: Option<&str>) -> (u16, Value) {
        let edge = Edge { trusted: TrustedHosts::parse("127.0.0.1"), auth: Auth::new(OWNER), diag: DiagClient::new() };
        let app: Router = router(edge, self.zap.clone());
        let mut request = axum::http::Request::builder().method(method).uri(uri);
        if owner {
            request = request.header("authorization", format!("Bearer {OWNER}"));
        }
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let mut request = request.body(body.map_or_else(Body::empty, |b| Body::from(b.to_owned()))).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
        if let Some(guest) = guest {
            request.extensions_mut().insert(guest);
        }
        let response = app.oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let raw = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }
}

/// As respostas do `zap serve` de uma conta de agente sem sessão, com o QR da vez (formatos do `zap-api`).
#[cfg(unix)]
async fn fake_zap(request: Request, seen: Arc<Mutex<Vec<(String, Value)>>>, logout: Arc<Mutex<(u16, Value)>>,
    hangup: Arc<Mutex<(u16, Value)>>) -> Response {
    let (method, path) = (request.method().to_string(), request.uri().path().to_owned());
    let query = request.uri().query().unwrap_or_default().to_owned();
    let raw = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    seen.lock().unwrap().push((format!("{method} {path}"), body.clone()));
    let (status, reply) = match (method.as_str(), path.as_str()) {
        ("GET", "/status") => (200, json!({"conectado": false, "sincronizado": false, "jid": "5511999990001:7@s.whatsapp.net"})),
        ("GET", "/api/estado") => (200, json!({"conectado": false, "eu": "", "anonimo": false,
            "pareamento": {"qr": "2@abc,def,ghi", "qrVencido": false, "codigo": null, "confirmado": false, "desconectada": false, "erro": ""}})),
        ("POST", "/api/pareamento/codigo") => (200, json!({"codigo": "ABCD-EFGH", "telefone": body["telefone"], "validoAte": 1796656900})),
        ("GET", "/conta") => (200, json!({"dono": "5511999990002@s.whatsapp.net",
            "autorizados": ["5511999990002@s.whatsapp.net"], "grupos": []})),
        ("POST", "/conta") if body["dono"] == "x" => (400, json!({"erro": "dono inválido: x"})),
        ("POST", "/conta") => (200, body),
        ("POST", "/api/desconectar") => logout.lock().unwrap().clone(),
        ("POST", "/chamadas/desligar") => hangup.lock().unwrap().clone(),
        ("GET", "/contatos") => (200, contacts(&query)),
        _ => (404, json!({"erro": "rota desconhecida"})),
    };
    json_response(StatusCode::from_u16(status).unwrap(), reply)
}

/// A busca de `GET /contatos?q=` do zap sobre canal, grupo, telefone, o mesmo contato em `@lid` e `@lid` com e sem número.
#[cfg(unix)]
fn contacts(query: &str) -> Value {
    let q = query.split('&').filter_map(|pair| pair.split_once('=')).find(|(key, _)| *key == "q").map(|(_, value)| value).unwrap_or_default();
    let q = percent_encoding::percent_decode_str(q).decode_utf8_lossy().to_lowercase();
    let all = [
        json!({"jid": "120363000000000099@newsletter", "nome": "Canal de Notícias Fictício", "numero": ""}),
        json!({"jid": "120363000000000012@g.us", "nome": "Trilhas Fictícias", "numero": "", "participantes": 12}),
        json!({"jid": "120363000000000011@g.us", "nome": "Avisos da Comunidade", "numero": ""}),
        json!({"jid": "5511999990011@s.whatsapp.net", "nome": "Ana Fictícia", "numero": "5511999990011"}),
        json!({"jid": "190000000000011@lid", "nome": "Ana Fictícia", "numero": "5511999990011"}),
        json!({"jid": "190000000000012@lid", "nome": "Sem Número", "numero": ""}),
        json!({"jid": "190000000000014@lid", "nome": "Davi Exemplo", "numero": "5511999990014"}),
    ];
    let found: Vec<Value> = all.into_iter().filter(|c| c["nome"].as_str().unwrap_or_default().to_lowercase().contains(&q)).collect();
    json!({"contatos": found})
}

impl Drop for Scene {
    fn drop(&mut self) {
        if let Some(server) = self._server.take() {
            server.abort();
        }
    }
}

fn code(body: &Value) -> &str {
    body["detail"]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_guest_is_refused_and_a_stranger_needs_the_token() {
    let s = Scene::linux();
    let guest = Caller::Guest(Arc::new(GuestGrant {
        token: "convidado".into(), token_hash: String::new(), sessions: Default::default(), pair_roots: vec![], invite: true }));
    for (method, uri, body) in [(Method::GET, "/api/zap", None), (Method::GET, "/api/zap/allowed", None), (Method::GET, "/api/zap/chats", None),
        (Method::POST, "/api/zap/install", Some(r#"{"accept":true}"#)), (Method::PUT, "/api/zap/allowed", Some(r#"{"owner":"1"}"#))] {
        let (status, reply) = s.send(method.clone(), uri, true, Some(guest.clone()), body).await;
        assert_eq!((status, code(&reply)), (403, "zap_owner_only"), "{method} {uri}");
    }
    assert!(!s.paths().accepted().exists(), "convidado não aceita por ninguém");
    let (status, _) = s.call(Method::GET, "/api/zap", false, None).await;
    assert_eq!(status, 401, "sem o token do dono");
}

#[tokio::test]
async fn install_needs_the_acceptance_and_the_assistant_on_this_machine() {
    let s = Scene::linux();
    for body in [None, Some("{}"), Some(r#"{"accept":false}"#), Some(r#"{"accept":"sim"}"#)] {
        let (status, reply) = s.call(Method::POST, "/api/zap/install", true, body).await;
        assert_eq!((status, code(&reply)), (400, "zap_accept_required"), "{body:?}");
    }
    s.here.store(false, Ordering::SeqCst);
    let (status, reply) = s.call(Method::POST, "/api/zap/install", true, Some(r#"{"accept":true}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_assistant_elsewhere"));
    assert!(!s.paths().accepted().exists());
    assert_eq!(s.zap.installer.job(), Value::Null, "nenhuma tarefa começou");
}

#[tokio::test]
async fn the_account_is_created_only_where_the_assistant_runs() {
    let s = Scene::linux();
    let (status, reply) = s.call(Method::POST, "/api/zap/account", true, Some(r#"{"owner":"5511999990002"}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_not_installed"));
    s.install();
    s.here.store(false, Ordering::SeqCst);
    let (status, reply) = s.call(Method::POST, "/api/zap/account", true, Some(r#"{"owner":"5511999990002"}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_assistant_elsewhere"));
    let (status, reply) = s.call(Method::POST, "/api/zap/account", true, Some(r#"{"owner":"  "}"#)).await;
    assert_eq!((status, code(&reply)), (400, "zap_bad_request"));
    for typed in ["11999990002", "1199990002"] {
        let (status, reply) = s.call(Method::POST, "/api/zap/account", true, Some(&json!({"owner": typed}).to_string())).await;
        assert_eq!((status, code(&reply)), (400, "zap_owner_country_code"), "{typed}");
    }
    assert_eq!(s.zap.installer.job(), Value::Null);
}

/// O estado diz onde o zap tem pacote, sem confundir com instalado.
#[tokio::test]
async fn the_state_says_where_the_zap_is_supported() {
    for (platform, supported) in [(Platform { os: "linux", arch: "x86_64" }, true), (Platform { os: "windows", arch: "x86_64" }, true),
        (Platform { os: "macos", arch: "aarch64" }, false), (Platform { os: "linux", arch: "aarch64" }, false)] {
        let s = Scene::new(platform);
        let (status, state) = s.call(Method::GET, "/api/zap", true, None).await;
        assert_eq!(status, 200);
        assert_eq!((&state["supported"], &state["installed"], &state["service"]), (&json!(supported), &json!(false), &json!("absent")), "{platform:?}");
    }
    let s = Scene::new(Platform { os: "macos", arch: "aarch64" });
    let (status, reply) = s.call(Method::POST, "/api/zap/install", true, Some(r#"{"accept":true}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_unsupported"));
    assert!(!s.paths().accepted().exists());
}

#[cfg(unix)]
#[tokio::test]
async fn the_state_shows_the_number_the_version_and_the_qr() {
    let mut s = Scene::linux();
    s.install();
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!((&state["installed"], &state["account"], &state["service"]), (&json!(true), &Value::Null, &json!("stopped")), "sem conta");
    s.serve_agent().await;
    let (status, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["account"], "hangar");
    assert_eq!(state["service"], "running");
    assert_eq!(state["reachable"], true);
    assert_eq!(state["connected"], false);
    assert_eq!(state["number"], "5511999990001", "sem o aparelho nem o domínio");
    assert_eq!(state["version"], "0.3.1");
    assert!(state["pairing"]["qr_svg"].as_str().is_some_and(|svg| svg.starts_with("<svg")), "{state}");
}

/// Ninguém no socket é o serviço parado; quem aceita a conexão e falha no `/status` está de pé e não responde.
#[cfg(unix)]
#[tokio::test]
async fn a_zap_that_takes_the_connection_but_fails_the_status_is_unreachable_not_stopped() {
    let mut s = Scene::linux();
    s.install();
    let dir = s.paths().data.join("contas/hangar");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("conta.toml"), "tipo = \"agente\"\n").unwrap();
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!((&state["service"], &state["reachable"]), (&json!("stopped"), &json!(false)), "{state}");
    let listener = tokio::net::UnixListener::bind(dir.join("zap.sock")).unwrap();
    let broken = Router::new().fallback(|| async { json_response(StatusCode::INTERNAL_SERVER_ERROR, json!({"erro": "quebrado"})) });
    s._server = Some(tokio::spawn(async move { axum::serve(listener, broken).await.unwrap() }));
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!((&state["service"], &state["reachable"], &state["connected"]), (&json!("running"), &json!(false), &json!(false)), "{state}");
}

#[cfg(unix)]
#[tokio::test]
async fn pairing_by_code_goes_to_the_zap_with_the_phone() {
    let mut s = Scene::linux();
    s.install();
    let (status, reply) = s.call(Method::POST, "/api/zap/pair", true, Some(r#"{"method":"code","phone":"5511999990001"}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_account"));
    s.serve_agent().await;
    let (status, reply) = s.call(Method::POST, "/api/zap/pair", true, Some(r#"{"method":"code","phone":"5511999990001"}"#)).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply, json!({"code": "ABCD-EFGH", "phone": "5511999990001", "valid_until": 1796656900}));
    let (status, reply) = s.call(Method::POST, "/api/zap/pair", true, Some(r#"{"method":"code"}"#)).await;
    assert_eq!((status, code(&reply)), (400, "zap_bad_request"));
}

/// A lista de quem pode falar vai e volta do `/conta` do zap, com a recusa dele como 400.
#[cfg(unix)]
#[tokio::test]
async fn the_allowed_list_is_read_and_saved_in_the_zap() {
    let mut s = Scene::linux();
    s.install();
    s.serve_agent().await;
    let (status, list) = s.call(Method::GET, "/api/zap/allowed", true, None).await;
    assert_eq!(status, 200);
    assert_eq!(list, json!({"owner": "5511999990002@s.whatsapp.net", "allowed": ["5511999990002@s.whatsapp.net"], "groups": []}));
    let wanted = r#"{"owner":"5511999990002","allowed":["5511999990012"],"groups":["120363000000000077@g.us"]}"#;
    let (status, saved) = s.call(Method::PUT, "/api/zap/allowed", true, Some(wanted)).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved, json!({"owner": "5511999990002", "allowed": ["5511999990012"], "groups": ["120363000000000077@g.us"]}));
    let sent = s.seen.lock().unwrap().iter().find(|(call, _)| call == "POST /conta").map(|(_, body)| body.clone());
    assert_eq!(sent, Some(json!({"dono": "5511999990002", "autorizados": ["5511999990012"], "grupos": ["120363000000000077@g.us"]})),
        "só os três campos, com os nomes do zap");
    let (status, reply) = s.call(Method::PUT, "/api/zap/allowed", true, Some(r#"{"owner":"x","allowed":[],"groups":[]}"#)).await;
    assert_eq!((status, code(&reply), reply["detail"]["msg"].as_str()), (400, "zap_refused", Some("dono inválido: x")));
    let (status, reply) = s.call(Method::PUT, "/api/zap/allowed", true, Some(r#"{"owner":"1","allowed":"todos"}"#)).await;
    assert_eq!((status, code(&reply)), (400, "zap_bad_request"));
}

/// "Escolher contato" lista os contatos e grupos do número de agente pela busca do zap: sem canal nem `@lid` sem número,
/// o `@lid` de número conhecido como a conversa do telefone e a mesma pessoa uma vez só. O grupo de tamanho conhecido
/// traz quantas pessoas tem; o de tamanho desconhecido vem sem o campo, para a tela não mostrar "0 pessoas".
#[cfg(unix)]
#[tokio::test]
async fn the_chats_come_from_the_zap_search_as_people_and_groups() {
    let mut s = Scene::linux();
    s.install();
    let (status, reply) = s.call(Method::GET, "/api/zap/chats", true, None).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_account"));
    s.serve_agent().await;
    let (status, list) = s.call(Method::GET, "/api/zap/chats", true, None).await;
    assert_eq!(status, 200, "{list}");
    assert_eq!(list, json!({"chats": [
        {"jid": "120363000000000012@g.us", "name": "Trilhas Fictícias", "number": "", "group": true, "participants": 12},
        {"jid": "120363000000000011@g.us", "name": "Avisos da Comunidade", "number": "", "group": true},
        {"jid": "5511999990011@s.whatsapp.net", "name": "Ana Fictícia", "number": "5511999990011", "group": false},
        {"jid": "5511999990014@s.whatsapp.net", "name": "Davi Exemplo", "number": "5511999990014", "group": false},
    ]}));
    let (status, list) = s.call(Method::GET, "/api/zap/chats?q=ana%20f", true, None).await;
    assert_eq!(status, 200, "{list}");
    let names: Vec<&str> = list["chats"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(names, ["Ana Fictícia"], "a busca chega ao zap como foi digitada");
}

#[tokio::test]
async fn reads_without_the_account_are_409() {
    let s = Scene::linux();
    s.install();
    let (status, reply) = s.call(Method::GET, "/api/zap/allowed", true, None).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_account"));
}


/// A glibc abaixo da do pacote do zap tira o recurso desta máquina com o motivo próprio; fora do Linux ela não conta.
#[tokio::test]
async fn the_state_says_an_old_glibc_is_not_supported() {
    let cases = [("linux", Some("2.31"), false, json!("glibc_too_old")), ("linux", None, false, json!("glibc_too_old")),
        ("linux", Some("2.39"), true, Value::Null), ("windows", None, true, Value::Null)];
    for (os, glibc, supported, reason) in cases {
        let mut s = Scene::new(Platform { os, arch: "x86_64" });
        Arc::get_mut(&mut s.zap).unwrap().ctx.glibc = glibc.map(str::to_owned);
        let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
        assert_eq!((&state["supported"], &state["unsupported_reason"]), (&json!(supported), &reason), "{os} {glibc:?}");
    }
    let (_, state) = Scene::new(Platform { os: "macos", arch: "aarch64" }).call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["unsupported_reason"], "platform");
    let mut s = Scene::linux();
    Arc::get_mut(&mut s.zap).unwrap().ctx.glibc = Some("2.31".into());
    let (status, reply) = s.call(Method::POST, "/api/zap/install", true, Some(r#"{"accept":true}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_unsupported"));
}

/// O ouvinte do Assistente só atende o zap instalado, sem pausa, na máquina que é a do Assistente; o estado diz quando
/// ele está noutra.
#[cfg(unix)]
#[tokio::test]
async fn the_assistant_listens_only_to_the_installed_zap_on_its_machine() {
    let mut s = Scene::linux();
    s.serve_agent().await;
    assert_eq!(s.zap.serves_assistant().await, None, "conta sem o zap instalado (removido)");
    s.install();
    assert_eq!(s.zap.serves_assistant().await.map(|a| a.name).as_deref(), Some("hangar"));
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["assistant_elsewhere"], false);
    s.here.store(false, Ordering::SeqCst);
    assert_eq!(s.zap.serves_assistant().await, None, "Assistente noutra máquina");
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["assistant_elsewhere"], true);
}

/// Pausar para o zap e o marca no estado: o ouvinte sai, e atualizar pede religar antes. Sem o zap ou sem a conta, nada
/// a pausar nem religar.
#[cfg(unix)]
#[tokio::test]
async fn pausing_stops_the_listener_and_the_update_until_resumed() {
    let mut s = Scene::linux();
    for route in ["/api/zap/pause", "/api/zap/resume"] {
        let (status, reply) = s.call(Method::POST, route, true, None).await;
        assert_eq!((status, code(&reply)), (409, "zap_not_installed"), "{route}");
    }
    s.install();
    for route in ["/api/zap/pause", "/api/zap/resume"] {
        let (status, reply) = s.call(Method::POST, route, true, None).await;
        assert_eq!((status, code(&reply)), (409, "zap_no_account"), "{route}");
    }
    s.serve_agent().await;
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["paused"], false);
    let (status, reply) = s.call(Method::POST, "/api/zap/pause", true, None).await;
    assert_eq!(status, 200, "{reply}");
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["paused"], true);
    assert_eq!(s.zap.serves_assistant().await, None, "pausado, o ouvinte não liga");
    tokio::time::timeout(Duration::from_secs(10), s.zap.changed()).await.expect("quem segue o zap é acordado");
    let (status, reply) = s.call(Method::POST, "/api/zap/update", true, None).await;
    assert_eq!((status, code(&reply)), (409, "zap_paused"));
}

/// Desconectar faz o logout no zap: confirmado ou não pelo WhatsApp, a sessão daqui saiu e a conta volta a pedir
/// pareamento; a recusa do zap (409) chega ao dono com a frase dele, sem nada ter mudado. Convidado nem chega ao zap.
#[cfg(unix)]
#[tokio::test]
async fn disconnecting_logs_out_and_passes_on_the_refusal_and_the_unconfirmed_logout() {
    let mut s = Scene::linux();
    let (status, reply) = s.call(Method::POST, "/api/zap/disconnect", true, None).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_account"));
    s.install();
    s.serve_agent().await;
    let guest = Caller::Guest(Arc::new(GuestGrant {
        token: "convidado".into(), token_hash: String::new(), sessions: Default::default(), pair_roots: vec![], invite: true }));
    let (status, reply) = s.send(Method::POST, "/api/zap/disconnect", true, Some(guest), None).await;
    assert_eq!((status, code(&reply)), (403, "zap_owner_only"));
    let logouts = || s.seen.lock().unwrap().iter().filter(|(call, _)| call == "POST /api/desconectar").count();
    assert_eq!(logouts(), 0, "o convidado não desconecta");

    let (status, reply) = s.call(Method::POST, "/api/zap/disconnect", true, None).await;
    assert_eq!((status, &reply), (200, &json!({"ok": true, "confirmed": true})));
    assert_eq!(logouts(), 1);

    *s.logout.lock().unwrap() = (409, json!({"erro": "a conta não está conectada ao WhatsApp; tente de novo quando conectar"}));
    let (status, reply) = s.call(Method::POST, "/api/zap/disconnect", true, None).await;
    assert_eq!((status, code(&reply), reply["detail"]["msg"].as_str()),
        (409, "zap_disconnect_refused", Some("a conta não está conectada ao WhatsApp; tente de novo quando conectar")));

    *s.logout.lock().unwrap() = (502, json!({"erro": "o WhatsApp não confirmou o logout (prazo); a sessão daqui saiu, confira os aparelhos conectados no celular"}));
    let (status, reply) = s.call(Method::POST, "/api/zap/disconnect", true, None).await;
    assert_eq!(status, 200, "a sessão daqui saiu: a tela volta ao pareamento, {reply}");
    assert_eq!((&reply["ok"], &reply["confirmed"]), (&json!(true), &json!(false)));
    assert_eq!(reply["warning"], "a sessão daqui saiu; confira no celular se o aparelho saiu da lista");
    assert_eq!(logouts(), 3);
}

/// A ligação que o motor anunciou aparece no estado, com o nome achado depois, até o fim dela; o fim de outra ligação não
/// a tira. Desligar vai ao zap só com ela no ar e com o id dela; outra no lugar, ou a que acabou no caminho (409 do zap), é a
/// mesma recusa de sem ligação.
#[cfg(unix)]
#[tokio::test]
async fn the_live_call_shows_in_the_state_and_hangs_up_in_the_zap() {
    let mut s = Scene::linux();
    s.install();
    s.serve_agent().await;
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["call"], Value::Null, "sem ligação, {state}");
    let hangups = || s.seen.lock().unwrap().iter().filter(|(call, _)| call == "POST /chamadas/desligar").count();
    let (status, reply) = s.call(Method::POST, "/api/zap/call/hangup", true, Some(r#"{"id":"C1"}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_call"));
    assert_eq!(hangups(), 0, "sem ligação, nada vai ao zap");

    let started_at = DateTime::parse_from_rfc3339("2026-12-21T14:03:00Z").unwrap().with_timezone(&Utc);
    s.zap.call_started(LiveCall { id: "C1".into(), contact: "5511999990011@s.whatsapp.net".into(), name: String::new(), started_at,
        voice: LiveVoice::Gemini, mode: CallMode::Message });
    s.zap.call_named("C0", "Outra Pessoa".into());
    s.zap.call_named("C1", "Ana Fictícia".into());
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["call"], json!({"id": "C1", "contact": "5511999990011@s.whatsapp.net", "name": "Ana Fictícia",
        "started_at": "2026-12-21T14:03:00Z", "voice": "gemini", "mode": "message"}));

    let (status, reply) = s.call(Method::POST, "/api/zap/call/hangup", true, Some(r#"{"id":"C0"}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_call"), "a tela mostrava outra ligação");
    assert_eq!(hangups(), 0, "a ligação que ninguém pediu para desligar fica");
    let (status, reply) = s.call(Method::POST, "/api/zap/call/hangup", true, Some(r#"{"id":"C1"}"#)).await;
    assert_eq!((status, &reply), (200, &json!({"ok": true})));
    assert_eq!(hangups(), 1);
    *s.hangup.lock().unwrap() = (409, json!({"erro": "nenhuma chamada em andamento"}));
    let (status, reply) = s.call(Method::POST, "/api/zap/call/hangup", true, Some(r#"{"id":"C1"}"#)).await;
    assert_eq!((status, code(&reply)), (409, "zap_no_call"), "a ligação que acabou no caminho");

    s.zap.call_ended("C0");
    assert!(s.zap.live_call().is_some(), "o fim de outra ligação não tira esta");
    s.zap.call_ended("C1");
    let (_, state) = s.call(Method::GET, "/api/zap", true, None).await;
    assert_eq!(state["call"], Value::Null, "a ligação que acabou some");
}
