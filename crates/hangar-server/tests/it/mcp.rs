//! Servidor MCP `hangar` em `/mcp/`, pelo transporte HTTP: o catálogo do Python, a identidade de quem
//! chama (`quem_chama.py`) e cada tool chamando a mesma rota que o `hangar-send`/`hangar-preview`.
use crate::{fake, list_support};

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fake::{OWNER, SECRET, client};
use hangar_server::list::bridge::{ListBridge, ListEnv, parse_dirs};
use hangar_server::list::facts::FactsClient;
use hangar_server::list::mux::Mux;
use hangar_server::routes::{AppState, router};
use serde_json::{Value, json};

const PYTHON_CATALOG: &str = include_str!("fixtures/mcp_catalog_python.json");

struct Scene { addr: SocketAddr, home: PathBuf, sink: crate::sink::Sink, state: Arc<AppState>, _dir: tempfile::TempDir }

/// Sessões `s0` (pane `%0`) e `s1` (`%1`) com conversa; `beta` com os panes `%1` (repetido, como no
/// psmux) e `%7`; `sem-term` sem terminal, de chave `k123`; o Python falso atrás.
async fn scene() -> Scene { scene_with(false).await }

/// `groups`: o serviço de grupo do Rust sobre `home/.claude/.hangar-pair` (sem ele, grupo segue ao Python).
async fn scene_with(groups: bool) -> Scene { scene_full(groups, None).await }

async fn scene_full(groups: bool, peers: Option<hangar_server::groups::peers::PeerClient>) -> Scene { scene_built(groups, peers, false).await }

/// Grupos do Rust com `s0`, `s1` e `beta` abertos como Claude sem terminal: o recado chega ao cano falso.
async fn scene_owned() -> Scene { scene_built(true, None, true).await }

async fn scene_built(groups: bool, peers: Option<hangar_server::groups::peers::PeerClient>, owned: bool) -> Scene {
    scene_named(groups,peers,owned,"").await
}

async fn scene_named(groups: bool, peers: Option<hangar_server::groups::peers::PeerClient>, owned: bool, server: &str) -> Scene {
    scene_shared(groups, peers, owned, server, false).await
}

/// `share`: a loja de convites e de pares externos em `shares.json` e `.hangar-pair` da cena.
async fn scene_shared(groups: bool, peers: Option<hangar_server::groups::peers::PeerClient>, owned: bool, server: &str, share: bool) -> Scene {
    scene_share(groups, peers, owned, server, if share { Share::Store } else { Share::Absent }).await
}

/// Como a cena carrega os convites e os pares externos.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Share {
    /// Sem configuração de convites: não há convite nem par.
    Absent,
    /// Configuração de convites que não se carregou.
    Unavailable,
    Store,
    /// A loja aberta sobre um `external_pairs.json` torto.
    StoreWithBadPairs,
}

async fn scene_share(groups: bool, peers: Option<hangar_server::groups::peers::PeerClient>, owned: bool, server: &str, share: Share) -> Scene {
    scene_tuned(groups, peers, owned, server, share, |_| {}).await
}

/// `tune` ajusta o estado antes de o servidor subir (o cofre falso, por exemplo).
async fn scene_tuned(groups: bool, peers: Option<hangar_server::groups::peers::PeerClient>, owned: bool, server: &str, share: Share,
    tune: impl FnOnce(&mut AppState)) -> Scene {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    list_support::sessions(root, 2);
    let (w0, w1) = (root.join("w0"), root.join("w1"));
    let script = root.join("tmux");
    crate::write_executable(&script, format!(
        "#!/bin/sh\ncase \"$1:$4\" in list-panes:*CP_SESSION_KEY*) printf 's0\\tdddddddddddddddddddddddddddddddd\\ns1\\tfedcba9876543210fedcba9876543210\\nbeta\\tdddddddddddddddddddddddddddddddd\\n'; exit 0;; esac\n[ \"$1\" = show-environment ] && [ \"${{3#=}}\" = s1 ] && {{ printf 'CP_SESSION_KEY=fedcba9876543210fedcba9876543210\\n'; exit 0; }}\n[ \"$1\" = show-environment ] && {{ [ \"${{3#=}}\" = s0 ] || [ \"${{3#=}}\" = beta ]; }} && {{ printf 'CP_SESSION_KEY=dddddddddddddddddddddddddddddddd\\n'; exit 0; }}\n[ \"$1\" = list-panes ] || {{ printf 'ok\\n'; exit 0; }}\nprintf 's0\\t1\\t\\t{}\\t%%0\\t\\t\\t\\t0\\t0\\ns1\\t1\\t\\t{}\\t%%1\\t\\t\\t\\t0\\t0\\nbeta\\t1\\t\\t{}\\t%%1\\t\\t\\t\\t0\\t0\\nbeta\\t1\\t\\t{}\\t%%7\\t\\t\\t\\t0\\t1\\n'\n",
        w0.display(), w1.display(), w1.display(), w1.display()));
    let home = root.join("home");
    write_json(&home.join(".hangar/claude-headless/sem-term.json"), json!({"name": "sem-term", "key": "k123", "session_id": "s"}));
    let dirs = parse_dirs(&crate::fake::dirs_json(&home));
    let mut state = AppState::new(fake::config("127.0.0.1"));
    state.server_id=server.to_owned();
    let sink = crate::sink::Sink::default();
    if owned {
        let runtime = Arc::new(crate::sink::registry().await);
        std::fs::create_dir_all(root.join("rt")).unwrap();
        for name in ["s0", "s1", "beta"] { sink.open(&runtime, &root.join("rt"), name).await; }
        assert!(state.state.runtime.set(runtime).is_ok());
    }
    let list = Arc::new(ListBridge::new(ListEnv { mux: Mux::with_program(&script, Duration::from_secs(5)),
        capture_program: script.into_os_string(), procs: Arc::new(hangar_server::list::procs::SystemProcs::default()), dirs },
        FactsClient::new()));
    state.list = list.clone();
    if let Some(runtime)=state.state.runtime.get() {list.set_runtime(runtime.clone());list.set_plugin_runtime(runtime.clone());}
    state.side.locate = Arc::new(hangar_server::locate::ListLocate { list });
    state.pages = Arc::new(hangar_server::pages::store::Store::new(root.join("paginas")));
    state.chromium = || None;
    state.mission = Arc::new(hangar_mission::Store::new(root.join("mission")));
    state.origins_home = home.clone();
    state.hangar_dir = home.join(".hangar");
    // Sem isto o WhatsApp nasceria na pasta pessoal de quem roda o teste e falaria com o serviço de verdade.
    assert!(state.whatsapp.set(hangar_whatsapp::WhatsApp::new(&home)).is_ok());
    // Os convidados com login da cena, nunca o `guests.json` de quem roda o teste.
    state.login_guests = Arc::new(hangar_server::login_guests::Service::new(hangar_server::login_guests::Settings {
        guests: root.join("guests.json"), vault: root.join("vault.json"), runtime_config: root.join("runtime-config.json"),
        sync_enabled: false, bootstrap: String::new(), secret: vec![1], secure: false, rate_max: 10.into(), rate_window: 300.into() }));
    if share == Share::StoreWithBadPairs {
        std::fs::create_dir_all(home.join(".claude/.hangar-pair")).unwrap();
        std::fs::write(home.join(".claude/.hangar-pair/external_pairs.json"), "{torto").unwrap();
    }
    state.share_unavailable = share == Share::Unavailable;
    if matches!(share, Share::Store | Share::StoreWithBadPairs) {
        state.share = Some(crate::share_pair_routes::share_state(&root.join("shares.json"), &home.join(".claude/.hangar-pair"),
            Arc::new(Mutex::new(1_000.0))));
    } else {
        state.share = None;
    }
    state.peers = Arc::new(peers.unwrap_or_else(|| hangar_server::groups::peers::PeerClient::new(
        hangar_server::groups::peers::PeerBook::new(Some(root.join("peers.json")))
    )));
    if groups {
        use hangar_server::groups::{orq::OrqVault, service::GroupService, store::PairDir};
        let pair = PairDir::new(home.join(".claude/.hangar-pair"), root.join("arquivo"));
        state.groups = Some(Arc::new(GroupService::new(pair, Arc::new(OrqVault::from_state(&state)), if server.is_empty() {"casa"} else {server}.into())));
    }
    pinned_open(&mut state);
    tune(&mut state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state=Arc::new(state);
    let app = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // A lista dos rascunhos, como na subida: a resposta do dono a muda, e é a mudança que acorda a espera da tool.
    drop(hangar_server::whatsapp_outbox::spawn(state.clone()));
    Scene { addr, home, sink, state, _dir: dir }
}

fn write_json(path: &Path, value: Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

/// `peers` gravado no `peers.json` da pasta devolvida, que precisa viver enquanto o cliente é usado.
fn peer_client(peers: Value) -> (tempfile::TempDir, hangar_server::groups::peers::PeerClient) {
    use hangar_server::groups::peers::{PeerBook, PeerClient};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("peers.json");
    write_json(&file, peers);
    (dir, PeerClient::new(PeerBook::new(Some(file))))
}

/// Cliente MCP mínimo do transporte HTTP streamable: `initialize`, avisos e pedidos com resposta.
struct Mcp { addr: SocketAddr, headers: Vec<(String, String)>, session: Option<String>, next: u64, instructions: String }

impl Mcp {
    async fn open(addr: SocketAddr, headers: &[(&str, &str)]) -> Mcp {
        let mut mcp = Mcp {
            addr,
            headers: headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            session: None,
            next: 0,
            instructions: String::new(),
        };
        let init = mcp.request("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "teste", "version": "0"}})).await;
        let instructions = init["result"]["instructions"].as_str().unwrap_or_default().to_owned();
        assert!(instructions.starts_with("Hangar:"), "{init}");
        assert!(instructions.contains("hangar_help"), "{init}");
        mcp.instructions = instructions;
        let accepted = mcp.post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).send().await.unwrap();
        assert_eq!(accepted.status(), 202);
        mcp
    }

    fn post(&self, body: Value) -> reqwest::RequestBuilder {
        let mut req = client().post(format!("http://{}/mcp/", self.addr)).bearer_auth(OWNER)
            .header("accept", "application/json, text/event-stream").header("content-type", "application/json")
            .header("mcp-protocol-version", "2025-06-18");
        if let Some(session) = &self.session { req = req.header("mcp-session-id", session); }
        for (k, v) in &self.headers { req = req.header(k, v); }
        req.body(body.to_string())
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        let resp = self.post(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).send().await.unwrap();
        if let Some(session) = resp.headers().get("mcp-session-id") { self.session = Some(session.to_str().unwrap().to_owned()); }
        let text = resp.text().await.unwrap();
        text.lines().filter_map(|l| l.strip_prefix("data:")).filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
            .chain(serde_json::from_str::<Value>(&text).ok())
            .find(|m| m["id"] == id).unwrap_or_else(|| panic!("sem resposta para {method}: {text}"))
    }

    async fn call(&mut self, tool: &str, args: Value) -> Value {
        let answer = self.request("tools/call", json!({"name": tool, "arguments": args})).await;
        assert!(answer["result"].is_object(), "{tool}: {answer}");
        answer["result"].clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stateless_lists_include_required_cache_metadata() {
    let s = scene().await;
    for (method, field) in [("tools/list", "tools"), ("resources/list", "resources"),
        ("resources/templates/list", "resourceTemplates"), ("prompts/list", "prompts")] {
        let resp = client().post(format!("http://{}/mcp/", s.addr)).bearer_auth(OWNER)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .header("mcp-protocol-version", "2026-07-28").header("Mcp-Method", method)
            .body(json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": {"_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}}}}).to_string())
            .send().await.unwrap();
        assert_eq!(resp.status(), 200, "{method}");
        let text = resp.text().await.unwrap();
        let reply: Value = text.lines().filter_map(|l| l.strip_prefix("data:"))
            .filter_map(|d| serde_json::from_str(d.trim()).ok())
            .chain(serde_json::from_str(&text).ok())
            .find(|m: &Value| m["id"] == 2).unwrap_or_else(|| panic!("{method}: {text}"));
        let result = &reply["result"];
        assert_eq!(result["ttlMs"], 0, "{method}: {reply}");
        assert_eq!(result["cacheScope"], "private", "{method}: {reply}");
        assert_eq!(result["resultType"], "complete", "{method}: {reply}");
        let items = result[field].as_array().unwrap_or_else(|| panic!("{method}: {reply}"));
        if method == "tools/list" {
            assert!(items.iter().any(|t| t["name"] == "who_am_i"));
        } else {
            assert!(items.is_empty(), "{method}: {reply}");
        }
    }
}

fn failed(result: &Value) -> bool { result["isError"] == true }
fn first_text(result: &Value) -> String { result["content"][0]["text"].as_str().unwrap_or_default().to_owned() }

async fn caller(s: &Scene, headers: &[(&str, &str)]) -> Result<Value, String> {
    let mut mcp = Mcp::open(s.addr, headers).await;
    let result = mcp.call("who_am_i", json!({})).await;
    if failed(&result) { Err(first_text(&result)) } else { Ok(result["structuredContent"].clone()) }
}

#[tokio::test(flavor = "multi_thread")]
async fn bearer_and_this_machine_only() {
    let s = scene().await;
    let post = || client().post(format!("http://{}/mcp/", s.addr)).header("content-type", "application/json").body("{}");
    assert_eq!(post().send().await.unwrap().status(), 401);
    assert_eq!(post().bearer_auth("outro").send().await.unwrap().status(), 401);
    assert_eq!(post().bearer_auth(OWNER).header("x-forwarded-for", "10.0.0.5").send().await.unwrap().status(), 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_is_the_python_one_with_the_whole_open_request() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[]).await;
    let listed = mcp.request("tools/list", json!({})).await["result"]["tools"].clone();
    // Tools que nasceram depois do Python (ele não tem mais MCP) ficam fora da comparação.
    let python: Vec<Value> = serde_json::from_str(PYTHON_CATALOG).unwrap();
    let names = |tools: &[Value]| tools.iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let known = names(&python);
    let all = names(listed.as_array().unwrap());
    for tool in ["request_secret", "vault_list", "vault_exec", "vault_file", "vault_fill", "mission", "machines", "hangar_help"] {
        assert!(all.iter().any(|n| n == tool), "falta {tool} no catálogo");
    }
    for tool in [
        "whatsapp_chats", "whatsapp_read", "whatsapp_search", "whatsapp_request_media", "whatsapp_draft",
        "org_members", "org_pair_request", "webhooks",
        "continue_on_machine", "remote_read", "remote_list", "remote_status",
    ] {
        assert!(!all.iter().any(|n| n == tool), "{tool} não deveria aparecer sem recurso habilitado");
    }
    let listed: Vec<Value> = listed.as_array().unwrap().iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| known.iter().any(|k| k == n))).cloned().collect();
    assert_eq!(names(&listed), names(&python), "as 14 tools do Python, na mesma ordem");
    for (rust, python) in listed.iter().zip(&python) {
        let name = python["name"].as_str().unwrap();
        let desc = rust["description"].as_str().unwrap_or_default();
        // O guia de layout e de tema vai na descrição do `html_render`: o modelo não abria o `hangar_help` antes de publicar.
        let limit = if name == "html_render" { 1_800 } else { 500 };
        assert!(!desc.is_empty() && desc.chars().count() <= limit, "{name}: descrição enxuta esperada, mas tem {} chars", desc.chars().count());
        // `sessions` ganhou filtros opcionais `all_machines` e `machine` para listar a frota do dono.
        if name == "sessions" {
            assert_eq!(rust["outputSchema"], python["outputSchema"]);
            assert_eq!(rust["inputSchema"]["required"], python["inputSchema"]["required"]);
            assert!(rust["inputSchema"]["properties"]["all_machines"].is_object(), "falta all_machines em sessions");
            assert!(rust["inputSchema"]["properties"]["machine"].is_object(), "falta machine em sessions");
            continue;
        }
        // `permitir_risco` veio depois do Python; os outros parâmetros seguem o contrato original.
        if name == "browser_goal" {
            assert_eq!(rust["outputSchema"], python["outputSchema"]);
            assert_eq!(rust["inputSchema"]["required"], python["inputSchema"]["required"]);
            for (key, schema) in python["inputSchema"]["properties"].as_object().unwrap() {
                assert_eq!(&rust["inputSchema"]["properties"][key], schema, "parâmetro {key} do browser_goal igual ao Python");
            }
            assert!(rust["inputSchema"]["properties"]["permitir_risco"].is_object(), "falta permitir_risco no browser_goal");
            continue;
        }
        // `path` veio depois do Python: publica a página já gravada sem reescrevê-la na chamada.
        if name == "html_render" {
            assert_eq!(rust["outputSchema"], python["outputSchema"]);
            assert_eq!(rust["inputSchema"]["required"], python["inputSchema"]["required"]);
            for (key, schema) in python["inputSchema"]["properties"].as_object().unwrap() {
                assert_eq!(&rust["inputSchema"]["properties"][key], schema, "parâmetro {key} do html_render igual ao Python");
            }
            for added in ["path", "before_after", "presentation"] { assert!(rust["inputSchema"]["properties"][added].is_object(), "falta {added} no html_render"); }
            continue;
        }
        // `link` e `initial_prompt` vieram depois do Python: ligam como filha uma sessão já aberta.
        if name == "pair" {
            assert_eq!(rust["outputSchema"], python["outputSchema"]);
            for (key, schema) in python["inputSchema"]["properties"].as_object().unwrap() {
                assert_eq!(&rust["inputSchema"]["properties"][key], schema, "parâmetro {key} do pair igual ao Python");
            }
            assert!(rust["inputSchema"]["properties"]["link"].is_object() && rust["inputSchema"]["properties"]["initial_prompt"].is_object());
            continue;
        }
        // `notice` veio depois do Python: o recado que não acorda a sessão.
        if name == "send" {
            assert_eq!((&rust["outputSchema"], &rust["inputSchema"]["required"]), (&python["outputSchema"], &python["inputSchema"]["required"]));
            for (key, schema) in python["inputSchema"]["properties"].as_object().unwrap() {
                assert_eq!(&rust["inputSchema"]["properties"][key], schema, "parâmetro {key} do send igual ao Python");
            }
            assert_eq!(rust["inputSchema"]["properties"]["notice"]["default"], false, "o padrão continua acordando");
            continue;
        }
        if name != "new_session" {
            assert_eq!((&rust["inputSchema"], &rust["outputSchema"]), (&python["inputSchema"], &python["outputSchema"]), "{name} mantém schema do Python");
            continue;
        }
        assert_eq!(rust["outputSchema"], python["outputSchema"]);
        assert_eq!(rust["inputSchema"]["required"], python["inputSchema"]["required"]);
        for (key, schema) in python["inputSchema"]["properties"].as_object().unwrap() {
            assert_eq!(&rust["inputSchema"]["properties"][key], schema, "parâmetro {key} igual ao Python");
        }
        for key in ["initial_prompt", "engine_account", "omp_profile", "claude_customizations", "inherit", "remember_provider"] {
            assert!(rust["inputSchema"]["properties"][key].is_object(), "o pedido de abertura inteiro: falta {key}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hangar_help_and_connect_and_peers_filters_work_end_to_end() {
    let s = scene_tuned(false, None, false, "esta", Share::Absent, isolated_accounts).await;
    std::fs::create_dir_all(s.home.join(".hangar/current/skills")).unwrap();
    let mut off = Mcp::open(s.addr, &[]).await;
    // Sem Connect nem peers: instruções e tools/list omitem os grupos inativos.
    assert!(!off.instructions.contains("org_members") && !off.instructions.contains("webhooks"));
    assert!(!off.instructions.contains("continue_on_machine") && !off.instructions.contains("remote_read"));

    // `hangar_help` lista tópicos sem argumento e devolve o guia completo sob demanda (por tópico ou nome de tool).
    let idx = first_text(&off.call("hangar_help", json!({})).await);
    assert!(idx.contains("new_session") && idx.contains("html_render") && idx.contains("browser"), "{idx}");
    let doc_new = first_text(&off.call("hangar_help", json!({"topic": "new_session"})).await);
    assert!(doc_new.contains("95%") && doc_new.contains("placement_ask"), "{doc_new}");
    let doc_html = first_text(&off.call("hangar_help", json!({"topic": "html_render"})).await);
    assert!(doc_html.contains("--foreground") && doc_html.contains("own_theme"), "{doc_html}");
    let doc_by_tool = first_text(&off.call("hangar_help", json!({"topic": "vault_file"})).await);
    assert!(doc_by_tool.contains("0600"), "{doc_by_tool}");

    let fetch_catalog = || async {
        let resp = client().get(format!("http://{}/api/resource-catalog", s.addr))
            .bearer_auth(OWNER).send().await.unwrap();
        assert_eq!(resp.status(), 200);
        resp.json::<Value>().await.unwrap()
    };
    let cat_off = fetch_catalog().await;
    let find_tool = |cat: &Value, name: &str| {
        cat["tools"].as_array().unwrap().iter().find(|t| t["name"] == name).cloned().unwrap()
    };
    assert_eq!(find_tool(&cat_off, "org_members")["inactive_reason"], "connect_not_linked");
    assert_eq!(find_tool(&cat_off, "continue_on_machine")["inactive_reason"], "no_peers_configured");
    assert!(find_tool(&cat_off, "new_session")["load"].as_u64().is_some_and(|n| n > 0));
    assert!(find_tool(&cat_off, "hangar_help")["load"].is_null());

    // `peers.json` contendo apenas o próprio `server_id` ("esta") continua sem peers remotos ativos.
    let peers_path = s._dir.path().join("peers.json");
    write_json(&peers_path, json!({"esta": {"base_url": "http://127.0.0.1:9998", "token": "tok"}}));
    let cat_self_only = fetch_catalog().await;
    assert_eq!(find_tool(&cat_self_only, "continue_on_machine")["inactive_reason"], "no_peers_configured");

    // Ativando Connect (`connect.json`) e um peer remoto em `peers.json`, os respectivos grupos aparecem no `tools/list` e nas instruções.
    write_json(&s.home.join(".hangar/connect/connect.json"), json!({"host": "teste.hangar.dev.br"}));
    write_json(&peers_path, json!({
        "esta": {"base_url": "http://127.0.0.1:9998", "token": "tok"},
        "ws2": {"base_url": "http://127.0.0.1:9999", "token": "tok"}
    }));

    let mut on = Mcp::open(s.addr, &[]).await;
    assert!(on.instructions.contains("org_members") && on.instructions.contains("webhooks"), "{}", on.instructions);
    assert!(on.instructions.contains("continue_on_machine") && on.instructions.contains("remote_read"), "{}", on.instructions);
    let listed_on = on.request("tools/list", json!({})).await["result"]["tools"].clone();
    let names_on: Vec<&str> = listed_on.as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for tool in ["org_members", "org_pair_request", "webhooks", "continue_on_machine", "remote_read", "remote_list", "remote_status"] {
        assert!(names_on.contains(&tool), "falta {tool} com Connect e peers ativos");
    }

    let cat_on = fetch_catalog().await;
    assert!(find_tool(&cat_on, "org_members")["inactive_reason"].is_null());
    assert!(find_tool(&cat_on, "continue_on_machine")["inactive_reason"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_tools_and_instructions_appear_only_when_installed() {
    let s = scene().await;
    let wa_tools = ["whatsapp_chats", "whatsapp_read", "whatsapp_search", "whatsapp_request_media", "whatsapp_draft"];

    let mut off = Mcp::open(s.addr, &[]).await;
    assert!(!off.instructions.contains("whatsapp_chats"), "instruções sem WhatsApp: {}", off.instructions);
    assert!(!off.instructions.contains("WhatsApp do dono"), "instruções sem WhatsApp: {}", off.instructions);
    let listed_off = off.request("tools/list", json!({})).await["result"]["tools"].clone();
    let names_off: Vec<&str> = listed_off.as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for tool in wa_tools {
        assert!(!names_off.contains(&tool), "{tool} deveria ficar fora sem install.json");
    }

    let bin = s.home.join(".hangar/whatsapp-service/bin/v1/hangar-whatsapp");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&bin, b"ok").unwrap();
    write_json(&s.home.join(".hangar/whatsapp-service/install.json"), json!({"tag": "v1", "binary": bin}));

    let mut on = Mcp::open(s.addr, &[]).await;
    assert!(on.instructions.contains("whatsapp_chats"), "instruções com WhatsApp: {}", on.instructions);
    assert!(on.instructions.contains("WhatsApp do dono"), "instruções com WhatsApp: {}", on.instructions);
    let listed_on = on.request("tools/list", json!({})).await["result"]["tools"].clone();
    let names_on: Vec<&str> = listed_on.as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for tool in wa_tools {
        assert!(names_on.contains(&tool), "falta {tool} com WhatsApp instalado");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn identity_follows_quem_chama() {
    let s = scene().await;
    let ok = |name: &str, origin: &str| Ok(json!({"name": name, "origem": origin, "owner_view": "away"}));
    assert_eq!(caller(&s, &[("x-hangar-key", "k123"), ("x-hangar-pane", "%7")]).await, ok("sem-term", "chave"), "a chave vence o pane herdado");
    assert!(caller(&s, &[("x-hangar-key", "nada"), ("x-hangar-pane", "%7")]).await.is_err(), "chave sem sidecar não cai no pane");
    // Claude com terminal aberto pelo Rust: a chave mora no registro, e quem diz o nome é o pane.
    let key = "0123456789abcdef0123456789abcdef";
    assert!(caller(&s, &[("x-hangar-key", key), ("x-hangar-pane", "%7")]).await.is_err());
    write_json(&s.home.join(format!(".hangar/session-specs/{key}.json")), json!({}));
    assert_eq!(caller(&s, &[("x-hangar-key", key), ("x-hangar-pane", "%7")]).await, ok("beta", "pane"));
    // psmux repete o id do pane entre sessões (%1 em s1 e beta) e o rename envelhece CP_SESSION_NAME:
    // a chave no ambiente da sessão diz quem ela é agora.
    let renamed = "fedcba9876543210fedcba9876543210";
    write_json(&s.home.join(format!(".hangar/session-specs/{renamed}.json")), json!({}));
    assert_eq!(caller(&s, &[("x-hangar-key", renamed), ("x-hangar-pane", "%1"), ("x-hangar-session", "velho")]).await, ok("s1", "chave"));
    assert_eq!(caller(&s, &[("x-hangar-key", renamed), ("x-hangar-pane", "%7")]).await, ok("s1", "chave"), "pane herdado de beta: a chave acha s1");
    let inherited = "dddddddddddddddddddddddddddddddd";
    write_json(&s.home.join(format!(".hangar/session-specs/{inherited}.json")), json!({}));
    assert!(caller(&s, &[("x-hangar-key", inherited)]).await.is_err(), "chave em duas sessões não resolve");
    assert_eq!(caller(&s, &[("x-hangar-pane", "%7"), ("x-hangar-session", "s0")]).await, ok("beta", "pane"));
    assert_eq!(caller(&s, &[("x-hangar-pane", "%1"), ("x-hangar-session", "s0")]).await, ok("s0", "nome"), "pane repetido não resolve");
    assert_eq!(caller(&s, &[("x-hangar-session", "sem-term")]).await, ok("sem-term", "nome"));
    assert!(caller(&s, &[("x-hangar-session", "renomeada")]).await.is_err(), "nome de sessão morta não resolve");
    let none = caller(&s, &[]).await.unwrap_err();
    assert!(none.starts_with("sessao_desconhecida: nenhum cabeçalho"), "{none}");
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    assert_eq!(caller(&s, &[("x-hangar-voice", &voice), ("x-hangar-pane", "%7")]).await,
        Ok(json!({"name": "voz", "origem": "voz", "kind": "voice", "label": "assistente de voz do Hangar"})));
    let forged = hangar_server::voice::machines::voice_signature("outro").unwrap();
    assert!(caller(&s, &[("x-hangar-voice", &forged), ("x-hangar-pane", "%7")]).await.unwrap_err().contains("assinatura da voz"));
}

#[tokio::test(flavor = "multi_thread")]
async fn old_names_still_answer_off_the_catalog() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let listed = mcp.request("tools/list", json!({})).await.to_string();
    assert!(!listed.contains("\"quem_sou\"") && !listed.contains("\"nav_abrir\""));
    assert_eq!(mcp.call("quem_sou", json!({})).await["structuredContent"], json!({"name": "beta", "origem": "pane", "owner_view": "away"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_marks_the_caller() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("sessions", json!({})).await;
    let rows = result["structuredContent"]["result"].as_array().unwrap().clone();
    let mine: Vec<_> = rows.iter().filter(|r| r["voce"] == true).map(|r| r["name"].clone()).collect();
    assert_eq!(mine, [json!("s0")]);
    assert!(rows.iter().all(|r| r.as_object().unwrap().keys().eq(["name", "target", "state", "cwd", "provider", "headless", "voce", "grupo",
        "membros", "dona", "linked_by", "question", "orphaned_from"])), "membros com `servidor::sessao`, a máquina dona do grupo, quem abriu a filha, a pergunta dela e o pai que ela perdeu");
    assert_eq!(result["content"].as_array().unwrap().len(), rows.len(), "um bloco de texto por sessão, como o SDK do Python");
    let mut nobody = Mcp::open(s.addr, &[]).await;
    let rows = nobody.call("sessions", json!({})).await["structuredContent"]["result"].clone();
    assert!(rows.as_array().unwrap().iter().all(|r| r["voce"] == false));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_waits_and_goes_with_the_next_message() {
    let s = scene_owned().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    for text in ["mesclei", "build verde"] {
        let held = mcp.call("send", json!({"alvo": "s0", "texto": text, "notice": true})).await;
        assert_eq!((&held["structuredContent"]["held"], &held["structuredContent"]["notice"]), (&json!(true), &json!(true)), "{held}");
    }
    assert_eq!(s.sink.last("s0"), None, "aviso não abre turno");
    assert!(!failed(&mcp.call("send", json!({"alvo": "s0", "texto": "pode revisar"})).await));
    let sent = s.sink.last("s0").unwrap();
    assert_eq!(hangar_core::handoff::strip_notices(&sent), "[de: beta] pode revisar");
    let block = hangar_core::handoff::notices_of(&sent);
    let place = |text: &str| block.find(&format!("[de: beta] {text}")).unwrap_or_else(|| panic!("falta {text}: {block}"));
    assert!(place("mesclei") < place("build verde"));
    assert!(!failed(&mcp.call("send", json!({"alvo": "s0", "texto": "outra"})).await));
    assert_eq!(s.sink.last("s0").as_deref(), Some("[de: beta] outra"), "cada aviso vai uma vez");
}

#[tokio::test(flavor = "multi_thread")]
async fn send_goes_through_the_input_route_as_the_caller() {
    // A escrita é do Rust (sem registro ela é o `runtime_unavailable`): o recado chega ao cano de `s0`.
    let s = scene_owned().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let result = mcp.call("send", json!({"alvo": "s0", "texto": "[de: beta] oi"})).await;
    assert!(!failed(&result), "{result}");
    assert_eq!(result["structuredContent"]["alvo"], "s0");
    assert_eq!(s.sink.last("s0").as_deref(), Some("[de: beta] oi"), "o prefixo escrito pelo modelo não dobra");
    for alvo in ["beta"] {
        let refused = mcp.call("send", json!({"alvo": alvo, "texto": "oi", "tmux": true})).await;
        assert!(failed(&refused) && first_text(&refused).contains("é esta sessão"), "{refused}");
    }
    let remote = mcp.call("send", json!({"alvo": "srv2::outra", "texto": "oi"})).await;
    assert!(failed(&remote) && first_text(&remote).contains("CP_SERVER_ID ausente"), "{remote}");
    assert_eq!(s.sink.count("s0"), 1);
}

/// A sessão de um convidado com login age pelo MCP como ele: alcança só as sessões que ele vê, abre na pasta
/// dele e não usa o que é do dono.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_guest_session_acts_as_the_guest() {
    let s = scene_tuned(true, None, true, "", Share::Absent, isolated_accounts).await;
    let guests = s.state.login_guests.store.clone();
    let root = s.home.join("ana");
    std::fs::create_dir_all(&root).unwrap();
    guests.create("Ana", &root.to_string_lossy(), false, true, "ana".into(), "token-ana".into()).unwrap();
    guests.claim("beta", "ana", None).unwrap();
    guests.claim("s1", "ana", None).unwrap();
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let refused = |r: &Value| failed(r) && first_text(r).contains("convidado");

    let rows = mcp.call("sessions", json!({})).await["structuredContent"]["result"].clone();
    let names: Vec<&str> = rows.as_array().unwrap().iter().filter_map(|r| r["name"].as_str()).collect();
    assert_eq!(names.iter().filter(|n| **n == "s0").count(), 0, "a sessão do dono não aparece: {rows}");
    let mine = mcp.call("send", json!({"alvo": "s1", "texto": "oi"})).await;
    assert!(!failed(&mine), "a sessão dela recebe: {mine}");
    let sent = mcp.call("send", json!({"alvo": "s0", "texto": "oi"})).await;
    assert!(refused(&sent), "{sent}");
    assert_eq!(s.sink.count("s0"), 0, "nada chegou à sessão do dono");
    let closed = mcp.call("close_session", json!({"alvo": "s0"})).await;
    assert!(refused(&closed), "{closed}");
    for (tool, args) in [("pair", json!({"alvo": "s1", "tarefa": "t"})), ("group", json!({"texto": "oi"})), ("unpair", json!({})),
        ("contract", json!({})), ("send", json!({"alvo": "srv2::outra", "texto": "oi"})), ("close_session", json!({"alvo": "srv2::outra"})),
        ("new_session", json!({"nome": "srv2::outra", "cwd": root}))] {
        let result = mcp.call(tool, args).await;
        assert!(refused(&result), "{tool}: {result}");
    }
    // O Arquivo é dela, preso à pasta: a conversa do dono, de fora da pasta dela, não abre.
    let sid = "11111111-1111-4111-8111-111111111111";
    let owner_conversation = s.home.join(".claude/projects/-tmp-do-dono").join(format!("{sid}.jsonl"));
    std::fs::create_dir_all(owner_conversation.parent().unwrap()).unwrap();
    std::fs::write(&owner_conversation, format!("{}\n", json!({"type": "user", "uuid": "u0", "cwd": "/tmp/do-dono", "sessionId": sid,
        "message": {"role": "user", "content": "conversa do dono"}}))).unwrap();
    let resumed = mcp.call("new_session", json!({"nome": "volta", "resume": sid})).await;
    assert!(failed(&resumed) && first_text(&resumed).contains("transcript not found"), "{resumed}");
    assert!(owner_conversation.is_file(), "a conversa do dono ficou onde estava");
    let outside = mcp.call("new_session", json!({"nome": "fora", "cwd": "/tmp"})).await;
    assert!(failed(&outside) && first_text(&outside).contains("dentro da pasta dele"), "{outside}");
    let inside = mcp.call("new_session", json!({"nome": "dentro", "cwd": root.join("nao-existe")})).await;
    assert!(failed(&inside) && first_text(&inside).contains("não existe"), "abre como ela, dentro da pasta: {inside}");
    for tool in ["vault_list", "vault_exec", "vault_file", "vault_fill", "request_secret", "connect_assistant", "scheduled_tasks", "browser_open", "browser",
        "browser_batch", "browser_goal", "browser_check", "visual_check", "integrations_list", "integration_tools", "integration_call", "whatsapp_chats",
        "whatsapp_draft", "mission", "session_description", "session_rename", "theme", "continue_on_machine", "machines", "music"] {
        let result = mcp.call(tool, json!({})).await;
        assert!(failed(&result) && first_text(&result).starts_with("erro_fora_do_convidado"), "{tool}: {result}");
    }
    let remote_sessions = mcp.call("sessions", json!({"all_machines": true})).await;
    assert!(failed(&remote_sessions) && first_text(&remote_sessions).starts_with("erro_fora_do_convidado"), "convidado não lista peers: {remote_sessions}");
    // `beta` não tem transcript nesta cena: a recusa que importa é não ser a do convidado.
    let page = mcp.call("html_render", json!({"title": "t", "html": "<p>oi</p>"})).await;
    assert!(!first_text(&page).starts_with("erro_fora_do_convidado"), "a página da própria conversa continua: {page}");
}

/// `guests.json` ilegível com a sessão identificada: só o que não age por ela nem toca dado do dono continua.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_guests_file_keeps_an_identified_session_off_the_owner_tools() {
    let s = scene_tuned(false, None, false, "", Share::Absent, |state| std::fs::write(&state.login_guests.store.path, "{torto").unwrap()).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let me = mcp.call("who_am_i", json!({})).await;
    assert!(!failed(&me), "{me}");
    let page = mcp.call("html_render", json!({"title": "Oi", "html": "<p>oi</p>"})).await;
    assert!(!failed(&page), "{page}");
    let read = mcp.call("html_render", json!({"title": "Oi", "path": "/tmp/dono.html"})).await;
    assert!(failed(&read) && first_text(&read).starts_with("sessions_guests_unreadable"), "ler arquivo do disco é do dono: {read}");
    let read = mcp.call("html_render", json!({"title": "Oi", "before_after": [{"before": "/tmp/a.png", "after": "/tmp/b.png"}]})).await;
    assert!(failed(&read) && first_text(&read).starts_with("sessions_guests_unreadable"), "ler imagem do disco é do dono: {read}");
    let deck = mcp.call("html_render", json!({"title": "Oi", "presentation": {"scenes": [{"path": "/tmp/dono.html"}]}})).await;
    assert!(failed(&deck) && first_text(&deck).starts_with("sessions_guests_unreadable"), "a apresentação lê arquivo do dono: {deck}");
    let sent = mcp.call("send", json!({"alvo": "s1", "texto": "oi"})).await;
    assert!(failed(&sent) && first_text(&sent).contains("convidados"), "{sent}");
    // Corromper o arquivo não leva a sessão identificada ao que é do dono.
    for tool in ["scheduled_tasks", "vault_list", "request_secret", "browser_open", "mission", "whatsapp_chats", "integrations_list", "int__x__y"] {
        let result = mcp.call(tool, json!({"action": "list"})).await;
        assert!(failed(&result) && first_text(&result).starts_with("sessions_guests_unreadable"), "{tool}: {result}");
    }
}

/// Cabeçalho de identidade que não resolve não vira o dono: só quem não manda cabeçalho nenhum age como ele.
#[tokio::test(flavor = "multi_thread")]
async fn identity_headers_that_do_not_resolve_are_refused() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-session", "fantasma")]).await;
    let rows = mcp.call("sessions", json!({})).await;
    assert!(failed(&rows) && first_text(&rows).contains("sessao_desconhecida"), "{rows}");
}

/// A sessão que nasce para um convidado, antes do dono gravado, já age como ele.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_session_still_being_registered_acts_as_the_guest() {
    let s = scene_owned().await;
    s.state.login_guests.store.create("Ana", &s.home.to_string_lossy(), false, true, "ana".into(), "token-ana".into()).unwrap();
    s.state.login_guests.hold_opening("beta", "ana");
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let sent = mcp.call("send", json!({"alvo": "s0", "texto": "oi"})).await;
    assert!(failed(&sent) && first_text(&sent).contains("convidado"), "{sent}");
    assert_eq!(s.sink.count("s0"), 0);
}

/// O convidado não descobre pelo erro se uma sessão do dono existe.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_guest_does_not_learn_which_owner_sessions_exist() {
    let s = scene_owned().await;
    s.state.login_guests.store.create("Ana", &s.home.to_string_lossy(), false, true, "ana".into(), "token-ana".into()).unwrap();
    s.state.login_guests.store.claim("beta", "ana", None).unwrap();
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    for tool in ["close_session", "interrupt"] {
        let result = mcp.call(tool, json!({"alvo": "sumiu"})).await;
        assert!(failed(&result) && !first_text(&result).contains("não existe"), "{tool}: {result}");
    }
}

/// Tool fora da lista do convidado é recusada, também a que ainda não existe.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_guest_only_calls_the_tools_listed_for_it() {
    let s = scene_owned().await;
    s.state.login_guests.store.create("Ana", &s.home.to_string_lossy(), false, true, "ana".into(), "token-ana".into()).unwrap();
    s.state.login_guests.store.claim("beta", "ana", None).unwrap();
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let result = mcp.call("tool_nova", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("erro_fora_do_convidado"), "{result}");
}

#[tokio::test(flavor = "multi_thread")]
async fn group_pair_unpair_call_the_routes_as_the_caller() {
    // Grupos são do Rust: nada disso segue ao Python.
    let s = scene_owned().await;
    let pair = s.home.join(".claude/.hangar-pair");
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let paired = mcp.call("pair", json!({"alvo": "s0", "tarefa": "t"})).await;
    assert!(!failed(&paired), "{paired}");
    assert!(pair.join("beta.json").exists() && pair.join("s0.json").exists());
    let notice = mcp.call("group", json!({"texto": "marco"})).await;
    assert!(!failed(&notice) && notice["structuredContent"]["peers"] == json!(["s0"]), "{notice}");
    assert!(!failed(&mcp.call("desparear", json!({})).await));
    assert!(!pair.join("beta.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn new_session_opens_with_the_caller_as_creator_and_the_whole_request() {
    // Toda abertura é do Rust: o pedido chega à resolução (a pasta inexistente é recusada lá, antes de
    // qualquer efeito) e nada vai ao Python.
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let result = mcp.call("new_session", json!({"nome": "nova", "cwd": "/nao/existe", "provider": "claude", "headless": true,
        "conta": "/home/x/.claude-outra", "initial_prompt": "comece", "inherit": false, "branch": ""})).await;
    assert!(failed(&result) && first_text(&result).contains("não existe"), "{result}");
    let refused = mcp.call("new_session", json!({"nome": "n2", "cwd": "/tmp", "provider": "pi", "headless": true})).await;
    assert!(failed(&refused) && first_text(&refused).contains("headless só vale"));
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    s.state.voice.spoken_turn().store(true, std::sync::atomic::Ordering::Release);
    let mut voz = Mcp::open(s.addr, &[("x-hangar-voice", &voice)]).await;
    let voiced = voz.call("new_session", json!({"nome": "n3", "cwd": "/nao/existe", "provider": "codex"})).await;
    assert!(failed(&voiced) && first_text(&voiced).contains("não existe"), "{voiced}");
}

/// `resume` retoma uma conversa que existe no disco pela rota do Arquivo: a pasta vem da conversa;
/// o que a retomada não aceita é recusado, nunca largado calado.
#[tokio::test(flavor = "multi_thread")]
async fn new_session_with_resume_goes_through_the_archive_resume() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let missing = mcp.call("new_session", json!({"nome": "volta", "cwd": "", "resume": "11111111-1111-4111-8111-111111111111",
        "headless": false})).await;
    assert!(failed(&missing) && first_text(&missing).contains("transcript"), "{missing}");
    let mixed = mcp.call("new_session", json!({"nome": "volta", "cwd": "", "resume": "11111111-1111-4111-8111-111111111111",
        "permissao": "plan"})).await;
    assert!(failed(&mixed) && first_text(&mixed).contains("permissao"), "{mixed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn close_session_refuses_itself_unknown_server_and_unknown() {
    let s = scene().await;
    write_json(&s.home.join(".hangar/codex-sessions/outra.json"), json!({"name": "outra"}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    for (alvo, error) in [("beta", "é esta sessão"), ("srv::outra", "peers.json"), ("a::b::c", "um '::' só"), ("sumiu", "não existe")] {
        let result = mcp.call("close_session", json!({"alvo": alvo})).await;
        assert!(failed(&result) && first_text(&result).contains(error), "{alvo}: {result}");
    }
    // Sem o registro das sessões (servidor subindo) o fechamento falha com código, nunca vai ao Python.
    let closed = mcp.call("close_session", json!({"alvo": "outra"})).await;
    assert!(failed(&closed), "{closed}");
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    let refused = Mcp::open(s.addr, &[("x-hangar-voice", &voice)]).await.call("close_session", json!({"alvo": "outra"})).await;
    assert!(failed(&refused) && first_text(&refused).contains("close_session"), "a voz fecha pela ferramenta dela");
}

/// `servidor::sessao` pelo ponto de entrada: fecha lá, com o token de lá e dizendo quem pediu.
#[tokio::test(flavor = "multi_thread")]
async fn close_session_reaches_the_peer() {
    use axum::http::{HeaderMap, HeaderValue, Uri, header::CONTENT_TYPE};
    use axum::routing::{delete, get};
    let seen: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let sink = seen.clone();
    let app = axum::Router::new()
        .route("/api/sessions", get(|| async { ([(CONTENT_TYPE, "application/json")], json!([{"name": "filha"}]).to_string()) }))
        .route("/api/sessions/{name}", delete(move |h: HeaderMap, uri: Uri| {
            let sink = sink.clone();
            async move {
                let header = |name| h.get(name).and_then(|v: &HeaderValue| v.to_str().ok()).unwrap_or_default().to_owned();
                sink.lock().unwrap().push((header("authorization"), header("user-agent"), uri.path().to_owned()));
                ([(CONTENT_TYPE, "application/json")], json!({"ok": true}).to_string())
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({"lab": {"base_url": format!("http://{addr}"), "token": "tok-lab"}}));
    let s = scene_full(false, Some(peers)).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let closed = mcp.call("close_session", json!({"alvo": "lab::filha"})).await;
    assert!(!failed(&closed), "{closed}");
    assert_eq!(closed["structuredContent"]["server"], "lab");
    let (auth, agent, path) = seen.lock().unwrap().pop().expect("DELETE lá");
    assert_eq!((auth.as_str(), path.as_str()), ("Bearer tok-lab", "/api/sessions/filha"));
    assert!(agent.contains("beta"), "{agent}");
}

/// `contract` lê e grava pela rota `/pair/contract` da sessão que chama; gravar exige o `mtime` lido.
#[tokio::test(flavor = "multi_thread")]
async fn contract_reads_and_writes_through_the_session_route() {
    let s = scene_with(true).await;
    for (name, peer) in [("beta", "s0"), ("s0", "beta")] {
        write_json(&s.home.join(format!(".claude/.hangar-pair/{name}.json")), json!({"peers": [peer], "task": "", "gid": "g1", "harness": {}}));
    }
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let read = mcp.call("contract", json!({})).await;
    assert!(!failed(&read), "{read}");
    assert_eq!(read["structuredContent"]["content"], "");
    let written = mcp.call("contract", json!({"conteudo": "decisão A\n", "mtime": null})).await;
    assert!(!failed(&written), "{written}");
    let mtime = written["structuredContent"]["mtime"].clone();
    assert!(mtime.as_str().is_some_and(|m| !m.is_empty()), "{written}");
    assert_eq!(mcp.call("contract", json!({})).await["structuredContent"]["content"], "decisão A\n");
    let stale = mcp.call("contract", json!({"conteudo": "velho\n"})).await;
    assert!(failed(&stale) && first_text(&stale).starts_with("erro_contrato_mudou"), "{stale}");
    assert!(!failed(&mcp.call("contract", json!({"conteudo": "decisão B\n", "mtime": mtime})).await));
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    let unnamed = Mcp::open(s.addr, &[("x-hangar-voice", &voice)]).await.call("contract", json!({})).await;
    assert!(failed(&unnamed) && first_text(&unnamed).contains("`sessao`"), "{unnamed}");
}

/// `interrupt` só passa para o pai ligado ainda no grupo da filha; passando, é a rota `/interrupt` de sempre.
#[tokio::test(flavor = "multi_thread")]
async fn interrupt_only_reaches_a_linked_child() {
    let s = scene_with(true).await;
    write_json(&s.home.join(".hangar/codex-sessions/outra.json"), json!({"name": "outra"}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let refused = mcp.call("interrupt", json!({"alvo": "outra"})).await;
    assert!(failed(&refused) && first_text(&refused).starts_with("erro_interromper_nao_ligada"), "sem grupo: {refused}");
    let sidecar = s.home.join(".claude/.hangar-pair/outra.json");
    write_json(&sidecar, json!({"peers": ["s0"], "task": "", "gid": "g1", "harness": {}, "linked_by": "s0"}));
    let other = mcp.call("interrupt", json!({"alvo": "outra"})).await;
    assert!(failed(&other) && first_text(&other).starts_with("erro_interromper_nao_ligada"), "filha de outro pai: {other}");
    write_json(&sidecar, json!({"peers": ["beta"], "task": "", "gid": "g1", "harness": {}, "linked_by": "beta"}));
    // Ligada, passa a guarda e a rota responde no Rust (cena sem registro: `runtime_unavailable`), nunca o Python.
    let done = mcp.call("interrupt", json!({"alvo": "outra"})).await;
    assert!(!first_text(&done).starts_with("erro_interromper_nao_ligada"), "{done}");
}

/// `child_status` lê a resposta final da filha ligada em páginas de 8000 caracteres, pela rota do histórico; outra
/// sessão é recusada com `erro_nao_ligada`, e o `interrupt` segue com o código dele.
#[tokio::test(flavor = "multi_thread")]
async fn child_status_pages_the_final_answer_of_a_linked_child_only() {
    let s = scene_tuned(true, None, false, "", Share::Absent, |st| st.hangar_dir = st.origins_home.join(".hangar")).await;
    let pages = ["á".repeat(8000), "b".repeat(8000), "ç".repeat(4000)];
    let answer = pages.concat();
    // A conversa de `s0` (pasta `w0`) vira a da filha: pedido do pai e resposta de 20 000 caracteres.
    let cwd = s.home.parent().unwrap().join("w0");
    let proj = s.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(cwd.to_str().unwrap()));
    let lines = [
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-10-02T10:00:00.000Z",
            "message": {"role": "user", "content": "[de: beta] faz a busca"}}),
        json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-10-02T10:00:05.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": answer}]}}),
    ];
    std::fs::write(proj.join("00000000-0000-0000-0000-000000000000.jsonl"), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    write_json(&s.home.join(".claude/.hangar-pair/s0.json"), json!({"peers": ["beta"], "task": "", "gid": "g1", "harness": {}, "linked_by": "beta"}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    for (offset, page, next) in [(0, &pages[0], json!(8000)), (8000, &pages[1], json!(16000)), (16000, &pages[2], Value::Null)] {
        let status = mcp.call("child_status", json!({"alvo": "s0", "offset": offset})).await;
        assert!(!failed(&status), "{status}");
        let got = &status["structuredContent"];
        assert_eq!(got["answer"]["text"].as_str(), Some(page.as_str()), "offset {offset}: {}", got["state"]);
        assert_eq!((&got["answer"]["offset"], &got["answer"]["total_chars"], &got["answer"]["next_offset"]), (&json!(offset), &json!(20000), &next));
        assert_eq!(got["returned"], false, "nada voltou sozinho ainda");
    }
    // A página seguinte pedida com a identidade da resposta passa; com a de outra resposta, o cursor expirou.
    let first = mcp.call("child_status", json!({"alvo": "s0"})).await;
    let key = first["structuredContent"]["answer"]["answer_key"].clone();
    assert!(key.as_str().is_some_and(|k| !k.is_empty()), "{first}");
    let same = mcp.call("child_status", json!({"alvo": "s0", "offset": 8000, "answer_key": key})).await;
    assert_eq!(same["structuredContent"]["answer"]["text"].as_str(), Some(pages[1].as_str()), "{same}");
    let moved = mcp.call("child_status", json!({"alvo": "s0", "offset": 8000, "answer_key": "outra"})).await;
    assert!(failed(&moved) && first_text(&moved).starts_with("child_status_cursor_expired"), "{moved}");
    let past = mcp.call("child_status", json!({"alvo": "s0", "offset": 30000})).await;
    let past = &past["structuredContent"]["answer"];
    assert_eq!((&past["text"], &past["next_offset"]), (&json!(""), &Value::Null), "além do fim: página vazia");
    let other = mcp.call("child_status", json!({"alvo": "s1"})).await;
    assert!(failed(&other) && first_text(&other).starts_with("erro_nao_ligada"), "{other}");
    let interrupt = mcp.call("interrupt", json!({"alvo": "s1"})).await;
    assert!(failed(&interrupt) && first_text(&interrupt).starts_with("erro_interromper_nao_ligada"), "{interrupt}");
}

/// O `/answer` falso atrás do MCP: anota cada `POST` (sessão e corpo) e responde o que o teste deixou em `reply`.
struct AnswerScene { s: Scene, mcp: SocketAddr, seen: Arc<Mutex<Vec<(String, Value)>>>, reply: Arc<Mutex<(u16, Value)>>, ids: [String; 3] }

/// `s0` é filha ligada de `beta` (pane `%7`), com pergunta, menu e permissão abertos ao mesmo tempo (IDs nessa
/// ordem); o MCP fala com um roteador que só tem o `/answer` falso.
async fn answer_scene() -> AnswerScene {
    use hangar_server::interactions::{InteractionKind, native_target};
    let s = scene_owned().await;
    let seen: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let reply = Arc::new(Mutex::new((200, json!({"ok": true, "fallback": false}))));
    let (log, answer) = (seen.clone(), reply.clone());
    let api = axum::Router::new().route("/api/sessions/{name}/answer", axum::routing::post(
        move |axum::extract::Path(name): axum::extract::Path<String>, body: String| {
            let (log, answer) = (log.clone(), answer.clone());
            async move {
                log.lock().unwrap().push((name, serde_json::from_str(&body).unwrap()));
                let (status, value) = answer.lock().unwrap().clone();
                (axum::http::StatusCode::from_u16(status).unwrap(), [("content-type", "application/json")], value.to_string())
            }
        }));
    let app = hangar_server::mcp::router(s.state.clone(), api).into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    write_json(&s.home.join(".claude/.hangar-pair/s0.json"), json!({"peers": ["beta"], "task": "", "gid": "g1", "harness": {}, "linked_by": "beta"}));
    let binding = s.state.state.runtime.get().unwrap().interaction_binding("s0").await.unwrap();
    let store = &s.state.interactions;
    store.bind(&binding).unwrap();
    let shown = |kind: InteractionKind, request: &str| store
        .observe(&binding, &native_target(kind, &binding.conversation, &json!(request)), Some(json!({"pedido": request}))).unwrap().unwrap();
    let ids = [shown(InteractionKind::Question, "ask"), shown(InteractionKind::Menu, "menu"), shown(InteractionKind::Approval, "perm")];
    AnswerScene { s, mcp, seen, reply, ids }
}

/// `child_answer` só responde a pergunta da filha ligada, pela rota `/answer`; menu e permissão são do dono e
/// nem chegam à rota. ID trocado, voz e filha de outra sessão são recusados.
#[tokio::test(flavor = "multi_thread")]
async fn child_answer_answers_a_question_and_never_a_menu_or_permission() {
    let scene = answer_scene().await;
    let [question, menu, permission] = scene.ids.clone();
    let answers = json!([{"kind": "option", "indices": [0], "multi": false, "labels": ["sim"]}]);
    let mut mcp = Mcp::open(scene.mcp, &[("x-hangar-pane", "%7")]).await;
    let answered = mcp.call("child_answer", json!({"alvo": "s0", "interaction_id": question, "answers": answers})).await;
    assert!(!failed(&answered), "{answered}");
    assert_eq!(answered["structuredContent"]["ok"], true, "{answered}");
    assert_eq!(scene.seen.lock().unwrap().clone(), vec![("s0".to_owned(), json!({"answers": answers, "interaction_id": question}))]);
    for (id, what) in [(&menu, "menu"), (&permission, "permissão")] {
        let refused = mcp.call("child_answer", json!({"alvo": "s0", "interaction_id": id, "answers": answers})).await;
        assert!(failed(&refused) && first_text(&refused).starts_with("erro_permissao_do_dono"), "{what}: {refused}");
    }
    assert_eq!(scene.seen.lock().unwrap().len(), 1, "menu e permissão não chamam a rota");
    // ID que não está mais aberto (trocado, ou respondido pelo dono): a recusa é a da rota, repassada.
    *scene.reply.lock().unwrap() = (409, json!({"detail": {"code": "erro_interacao_desatualizada", "msg": "Essa pergunta mudou ou já foi encerrada."}}));
    let stale = mcp.call("child_answer", json!({"alvo": "s0", "interaction_id": "velho", "answers": answers})).await;
    assert!(failed(&stale) && first_text(&stale).starts_with("erro_interacao_desatualizada"), "{stale}");
    let other = mcp.call("child_answer", json!({"alvo": "s1", "interaction_id": question, "answers": answers})).await;
    assert!(failed(&other) && first_text(&other).starts_with("erro_nao_ligada"), "{other}");
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    let spoken = Mcp::open(scene.mcp, &[("x-hangar-voice", &voice)]).await
        .call("child_answer", json!({"alvo": "s0", "interaction_id": question, "answers": answers})).await;
    assert!(failed(&spoken) && first_text(&spoken).contains("voz"), "{spoken}");
    assert_eq!(scene.seen.lock().unwrap().len(), 2, "só a pergunta e o ID velho chegaram à rota");
    drop(scene.s);
}

/// Codex com terminal: a rota escreve a resposta e diz 409 `erro_sem_confirmacao_resposta`, porque o Codex não conta
/// quem resolveu. A tool devolve "enviada, sem confirmação" como resultado, depois de um `POST` só.
#[tokio::test(flavor = "multi_thread")]
async fn child_answer_reports_an_unconfirmed_codex_answer_as_sent() {
    let scene = answer_scene().await;
    *scene.reply.lock().unwrap() = (409, json!({"detail": {"code": "erro_sem_confirmacao_resposta", "msg": "sem confirmação"}}));
    let mut mcp = Mcp::open(scene.mcp, &[("x-hangar-pane", "%7")]).await;
    let answers = json!([{"kind": "text", "value": "segue", "type_index": 2, "labels": ["segue"]}]);
    let sent = mcp.call("child_answer", json!({"alvo": "s0", "interaction_id": scene.ids[0], "answers": answers})).await;
    assert!(!failed(&sent), "{sent}");
    let got = &sent["structuredContent"];
    assert_eq!((&got["sent"], &got["confirmed"]), (&json!(true), &json!(false)), "{sent}");
    assert!(got["message"].as_str().is_some_and(|m| m.starts_with("enviada, sem confirmação") && m.contains("não tente de novo")), "{sent}");
    assert_eq!(scene.seen.lock().unwrap().len(), 1, "um POST só");
    drop(scene.s);
}

/// O servidor do app desktop (`POST /cmd`): anota cada pedido e responde por verbo.
async fn desktop(home: &Path, answer: fn(&str) -> String) -> Arc<Mutex<Vec<Value>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = axum::Router::new().route("/cmd", axum::routing::post(move |headers: axum::http::HeaderMap, body: String| {
        let log = log.clone();
        async move {
            assert_eq!(headers["authorization"], "Bearer t");
            let body: Value = serde_json::from_str(&body).unwrap();
            let reply = answer(body["verbo"].as_str().unwrap());
            log.lock().unwrap().push(body);
            reply
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    write_json(&home.join(".hangar/nav/_srv.json"), json!({"porta": port, "token": "t"}));
    write_json(&home.join(".hangar/nav/casa-beta.json"), json!({"chave": "casa::beta", "url": "http://antes/", "ts": 0}));
    seen
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_verbs_go_to_the_desktop_app() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let closed = mcp.call("browser", json!({"verbo": "snapshot"})).await;
    assert!(failed(&closed) && first_text(&closed).contains("não está aberto nesta máquina"), "{closed}");
    let unknown = mcp.call("nav", json!({"verbo": "voar"})).await;
    assert!(failed(&unknown) && first_text(&unknown).contains("verbo desconhecido"));
    let seen = desktop(&s.home, |verb| match verb {
        "click" => "erro: ref @e9 nao existe".into(),
        "layout" => "layout: 1366x768".into(),
        "shot" => "shot".into(),
        other => format!("ok: {other}"),
    }).await;
    let layout = mcp.call("browser", json!({"verbo": "layout", "args": [1366, 768]})).await;
    assert_eq!((first_text(&layout), layout.get("structuredContent")), ("layout: 1366x768".to_owned(), None));
    // O prazo da chamada vai junto: o app desiste do verbo que passou dele na fila.
    assert_eq!(seen.lock().unwrap()[0], json!({"chave": "casa::beta", "verbo": "layout", "args": ["1366", "768"], "deadline_ms": 45000, "changes": true}));
    assert!(!failed(&mcp.call("browser", json!({"verbo": "shot", "aba": 2})).await));
    let shot = seen.lock().unwrap()[1].clone();
    assert_eq!(shot["aba"], 2);
    let path = shot["args"][0].as_str().unwrap();
    assert!(path.starts_with(s.home.join(".hangar/nav/shots/beta").to_str().unwrap()) && path.ends_with(".png"), "{path}");
    let stopped = mcp.call("browser_batch", json!({"passos": [{"verbo": "snapshot"}, {"verbo": "click", "args": ["@e9"]}, {"verbo": "text"}]})).await;
    let text = first_text(&stopped);
    assert!(failed(&stopped) && text.contains("parou no passo 1 (click)") && text.contains("@e9") && text.contains("ok: snapshot"), "{text}");
    let batch = mcp.call("nav_lote", json!({"passos": [{"verbo": "snapshot"}, {"verbo": "text"}]})).await;
    assert_eq!(batch["structuredContent"], json!({"feitos": ["ok: snapshot", "ok: text"]}));
}

#[tokio::test(flavor = "multi_thread")]
async fn shot_comes_back_as_an_image() {
    let s = scene().await;
    let png = s.home.join("a.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
    write_json(&s.home.join(".hangar/nav/casa-beta.json"), json!({"chave": "casa::beta", "url": "http://antes/", "ts": 0}));
    // O app responde com o caminho que ele gravou; aqui um PNG já existente.
    let answer = format!("ok: shot {}", png.display());
    let app = axum::Router::new().route("/cmd", axum::routing::post(move || { let a = answer.clone(); async move { a } }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    write_json(&s.home.join(".hangar/nav/_srv.json"), json!({"porta": port, "token": "t"}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let result = mcp.call("browser", json!({"verbo": "shot"})).await;
    let kinds: Vec<_> = result["content"].as_array().unwrap().iter().map(|c| c["type"].clone()).collect();
    assert_eq!(kinds, [json!("text"), json!("image")]);
    assert_eq!(result["content"][1]["mimeType"], "image/png");
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_open_records_the_request_in_rust_and_waits_for_the_page() {
    let s = scene().await;
    let seen = desktop(&s.home, |verb| match verb {
        "url" => "ok: \"http://x/\"".into(),
        "wait" => "ok: wait --ready http://x/".into(),
        _ => "ativo".into(),
    }).await;
    // Fixo e depois de qualquer pedido: a página carregou depois dele.
    let later: u64 = 4_102_444_800_000;
    write_json(&s.home.join(".hangar/nav/casa-beta.json"), json!({"chave": "casa::beta", "url": "http://x/", "ts": later}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let result = mcp.call("browser_open", json!({"url": "http://x"})).await;
    assert_eq!(result["structuredContent"], json!({"ok": true, "url": "http://x/"}), "{result}");
    // O arquivo dos pendentes leva a url.
    let file = s.home.join(".hangar/nav/_pendentes.json");
    fake::wait_until(move || std::fs::read(&file).ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .is_some_and(|v| v["beta"]["url"] == "http://x")).await;
    let verbs: Vec<_> = seen.lock().unwrap().iter().map(|b| b["verbo"].clone()).collect();
    assert_eq!(verbs, [json!("estado"), json!("url"), json!("wait")]);
}

/// A página que não assentou no prazo abre assim mesmo, e a tool diz; o clique pede ao app o que mudou.
#[tokio::test(flavor = "multi_thread")]
async fn browser_open_tells_the_page_still_loading_and_a_click_asks_for_the_changes() {
    let s = scene().await;
    let seen = desktop(&s.home, |verb| match verb {
        "url" => "ok: \"http://x/\"".into(),
        "wait" => "ok: wait --ready http://x/entrar (a página ainda carregava)".into(),
        "click" => "ok: click @e1\nmudou:\n+ alert \"Erro\"".into(),
        _ => "ativo".into(),
    }).await;
    write_json(&s.home.join(".hangar/nav/casa-beta.json"), json!({"chave": "casa::beta", "url": "http://x/", "ts": 4_102_444_800_000u64}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let opened = mcp.call("browser_open", json!({"url": "http://x"})).await;
    assert_eq!(opened["structuredContent"]["url"], "http://x/entrar", "o endereço é o de depois da espera: {opened}");
    assert_eq!(opened["structuredContent"]["avisos"], json!(["a página ainda carregava"]), "{opened}");
    let clicked = mcp.call("browser", json!({"verbo": "click", "args": ["@e1"]})).await;
    assert!(!failed(&clicked) && first_text(&clicked).contains("+ alert"), "{clicked}");
    let asked = seen.lock().unwrap().iter().find(|b| b["verbo"] == "click").cloned().unwrap();
    assert_eq!(asked["changes"], true);
}

/// O arquivo do mockup abre como página da sessão, sem servidor local; `goto` sem navegador aberto também abre.
#[tokio::test(flavor = "multi_thread")]
async fn an_html_file_opens_and_goto_opens_a_closed_browser() {
    let s = scene().await;
    // App de antes do `wait --ready`: recusa o alvo, e o `open` vale como valia.
    let seen = desktop(&s.home, |verb| match verb {
        "url" => "ok: \"http://x/\"".into(),
        "wait" => "erro: wait: alvo invalido: --ready (use @eN, --url texto, --text texto, --idle ou ms; teto com --timeout ms)".into(),
        _ => "ativo".into(),
    }).await;
    let (sidecar, pending) = (s.home.join(".hangar/nav/casa-s0.json"), s.home.join(".hangar/nav/_pendentes.json"));
    // O app: cria o navegador quando o pedido com `part` no endereço chega.
    let app_opens = |part: &'static str| { let (file, pending) = (sidecar.clone(), pending.clone()); tokio::spawn(async move {
        fake::wait_until(move || std::fs::read(&pending).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .is_some_and(|v| v["s0"]["url"].as_str().is_some_and(|url| url.contains(part)))).await;
        write_json(&file, json!({"chave": "casa::s0", "url": "http://x/", "ts": 4_102_444_800_000u64}));
    }) };
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let mock = s.home.join("tela.html");
    std::fs::write(&mock, "<p>tela</p>").unwrap();
    let app = app_opens("/api/sessions/s0/pages/");
    let opened = mcp.call("browser_open", json!({"url": mock})).await;
    assert!(!failed(&opened) && opened["structuredContent"].get("avisos").is_none(), "{opened}");
    app.await.unwrap();
    let missing = mcp.call("browser_open", json!({"url": s.home.join("falta.html")})).await;
    assert!(failed(&missing), "{missing}");
    let split = s.home.join("dividida.html");
    std::fs::write(&split, r#"<link rel="stylesheet" href="style.css">"#).unwrap();
    let split = mcp.call("browser_open", json!({"url": split})).await;
    assert!(failed(&split) && first_text(&split).contains("style.css"), "{split}");
    let tab = mcp.call("browser", json!({"verbo": "goto", "args": [mock], "aba": 2})).await;
    assert!(!failed(&tab), "{tab}");
    let sent = seen.lock().unwrap().iter().find(|b| b["verbo"] == "goto").cloned().unwrap();
    assert!(sent["args"][0].as_str().is_some_and(|url| url.contains("/api/sessions/s0/pages/")), "a aba recebe o endereço da página: {sent}");
    seen.lock().unwrap().clear();

    std::fs::remove_file(&sidecar).unwrap();
    let app = app_opens("http://novo");
    let went = mcp.call("browser", json!({"verbo": "goto", "args": ["http://novo"]})).await;
    app.await.unwrap();
    assert!(!failed(&went) && first_text(&went).starts_with("ok: goto"), "{went}");
    assert!(seen.lock().unwrap().iter().all(|b| b["verbo"] != "goto"), "sem navegador, o pedido é de abertura");
}

#[tokio::test(flavor = "multi_thread")]
async fn html_render_publishes_for_the_caller() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("p.html");
    std::fs::write(&file, "<p>do arquivo</p>").unwrap();
    for args in [json!({"title": "t"}), json!({"title": "t", "html": "<p></p>", "url": "http://localhost:3000/"}),
        json!({"title": "t", "html": "<p></p>", "path": file})] {
        let result = mcp.call("html_render", args).await;
        assert!(failed(&result) && first_text(&result).starts_with("erro_pagina_html_ou_url"), "{result}");
    }
    let result = mcp.call("html_render", json!({"title": "Oi", "html": "<p>oi</p>"})).await;
    assert!(!failed(&result), "{result}");
    assert_eq!(result["structuredContent"]["hangar_page"]["title"], "Oi");
    let refused = mcp.call("html_render", json!({"title": "Oi", "html": "<p>oi</p>", "height": 5})).await;
    assert_eq!(first_text(&refused), "erro_pagina_invalida: height fica entre 80 e 20000");
    let from_file = mcp.call("html_render", json!({"title": "Arquivo", "path": file})).await;
    assert!(!failed(&from_file), "{from_file}");
    assert_eq!(from_file["structuredContent"]["hangar_page"]["title"], "Arquivo");
    let shot = dir.path().join("tela.png");
    std::fs::write(&shot, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0]).unwrap();
    let pair = mcp.call("html_render", json!({"title": "Tela", "before_after": [{"title": "Opções", "before": shot, "after": shot}]})).await;
    assert!(!failed(&pair), "{pair}");
    assert_eq!(pair["structuredContent"]["hangar_page"]["title"], "Tela");
    let gone = mcp.call("html_render", json!({"title": "Tela", "before_after": [{"before": dir.path().join("falta.png"), "after": shot}]})).await;
    assert!(failed(&gone) && first_text(&gone).starts_with("erro_pagina_imagem_ausente"), "{gone}");
    let scenes = json!({"scenes": [{"title": "Onde fica", "html": "<p>aqui</p>"}, {"kind": "decisions", "items": [{"id": "nome", "question": "Qual nome?", "options": ["A", "B"]}]}]});
    // Há agente que manda o objeto como texto.
    for spec in [scenes.clone(), json!(scenes.to_string())] {
        let deck = mcp.call("html_render", json!({"title": "Proposta", "presentation": spec})).await;
        assert!(!failed(&deck), "{deck}");
        assert_eq!(deck["structuredContent"]["hangar_page"]["presentation"]["scenes"], 2, "{deck}");
    }
    let secret = dir.path().join("chave.txt");
    std::fs::write(&secret, "x").unwrap();
    for path in [json!(secret), json!("p.html"), json!(dir.path().join("falta.html"))] {
        let refused = mcp.call("html_render", json!({"title": "t", "path": path})).await;
        assert!(failed(&refused) && first_text(&refused).starts_with("erro_pagina_invalida"), "{path}: {refused}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_names_the_session_it_acts_for() {
    let s = scene_owned().await;
    desktop(&s.home, |verb| format!("ok: {verb}")).await;
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    s.state.voice.spoken_turn().store(true, std::sync::atomic::Ordering::Release);
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-voice", &voice)]).await;
    assert!(!failed(&mcp.call("send", json!({"alvo": "s1", "texto": "terminei"})).await));
    assert_eq!(s.sink.last("s1").as_deref(), Some("[de: voz] terminei"));
    for (tool, args) in [("pair", json!({"alvo": "s0"})), ("group", json!({"texto": "x"})), ("unpair", json!({})),
        ("browser", json!({"verbo": "snapshot"})), ("browser_batch", json!({"passos": []})), ("html_render", json!({"title": "t", "html": "<p>x</p>"}))] {
        let result = mcp.call(tool, args.clone()).await;
        assert!(failed(&result) && first_text(&result).contains("`sessao`"), "{tool}: {result}");
        let mut args = args;
        args["sessao"] = json!(if tool == "html_render" { "s0" } else { "beta" });
        let done = mcp.call(tool, args).await;
        assert!(!failed(&done), "{tool}: {done}");
    }
    assert!(!s.home.join(".claude/.hangar-pair/beta.json").exists(), "a voz desfez o par de beta");
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_goal_only_with_the_session_jev() {
    let s = scene().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let off = mcp.call("browser_goal", json!({"objetivo": "abre a agenda"})).await;
    assert!(failed(&off) && first_text(&off).contains("Jev não chegou ligado"), "{off}");
    let mut jev = Mcp::open(s.addr, &[("x-hangar-pane", "%7"), ("x-hangar-jev", "on")]).await;
    let unconfigured = jev.call("browser_check", json!({"estado": "lista com o item"})).await;
    assert!(failed(&unconfigured) && first_text(&unconfigured).contains("não está configurado"), "{unconfigured}");
}

/// Outra execução do app publicou o servidor dela e morreu: o arquivo aponta um pid sem processo.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn browser_open_with_a_dead_desktop_server_fails_at_once() {
    let s = scene().await;
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    write_json(&s.home.join(".hangar/nav/_srv.json"), json!({"porta": port, "token": "t", "pid": dead}));
    write_json(&s.home.join(".hangar/nav/casa-beta.json"), json!({"chave": "casa::beta", "url": "http://antes/", "ts": 0}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let result = tokio::time::timeout(Duration::from_secs(10), mcp.call("browser_open", json!({"url": "http://x"}))).await
        .expect("a tool esperou o servidor morto em vez de falhar logo");
    let text = first_text(&result);
    assert!(failed(&result) && text.contains(&format!("pid {dead}")) && text.contains("precisa abrir o app"), "{text}");
    let verb = mcp.call("browser", json!({"verbo": "snapshot"})).await;
    assert!(failed(&verb) && first_text(&verb).contains(&format!("pid {dead}")), "{verb}");
}

/// O app desktop de outra máquina com `session` em foco, pelo canal anfitrião: anota cada pedido e responde o texto de `answer`.
async fn remote_app(addr: SocketAddr, session: &str, answer: impl Fn(&Value) -> String + Send + 'static) -> Arc<Mutex<Vec<Value>>> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/browser-host?token={OWNER}")).await.expect("canal anfitrião");
    ws.send(Message::Text(json!({"type": "focus", "session": session, "caps": ["fill_secret"]}).to_string().into())).await.unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Some(Ok(message)) = ws.next().await {
            let Message::Text(text) = message else { continue };
            let asked: Value = serde_json::from_str(&text).unwrap();
            let reply = json!({"id": asked["id"], "ok": true, "text": answer(&asked)});
            log.lock().unwrap().push(asked);
            if ws.send(Message::Text(reply.to_string().into())).await.is_err() { break; }
        }
    });
    seen
}

/// O app daqui caiu (pid morto no `_srv.json`): sem ninguém lá, a recusa diz que ele reinicia; com o app de outra
/// máquina mostrando a sessão, mesmo sem uso registrado, o verbo vai a ele.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_desktop_app_here_hands_the_browser_to_the_app_that_shows_the_session() {
    let s = scene().await;
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    write_json(&s.home.join(".hangar/nav/_srv.json"), json!({"porta": 1, "token": "t", "pid": dead}));
    write_json(&s.home.join(".hangar/nav/casa-beta.json"), json!({"chave": "casa::beta", "url": "http://antes/", "ts": 0}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let alone = mcp.call("browser", json!({"verbo": "url"})).await;
    assert!(failed(&alone) && first_text(&alone).contains(&format!("pid {dead}")), "{alone}");
    let asked = remote_app(s.addr, "beta", |_| "ok: \"http://localhost:3000/\"".into()).await;
    let state = s.state.clone();
    fake::wait_until(move || state.browser_host.has_host("beta")).await;
    let url = mcp.call("browser", json!({"verbo": "url"})).await;
    assert_eq!(first_text(&url), "ok: \"http://localhost:3000/\"", "{url}");
    let verbs: Vec<Value> = asked.lock().unwrap().iter().map(|a| a["verbo"].clone()).collect();
    assert_eq!(verbs, [json!("url")]);
}

/// O cofre da cena, com a chave na memória.
#[derive(Default)]
struct Keys(Mutex<Option<[u8; 32]>>);

impl hangar_server::vault::KeyStore for Keys {
    fn read(&self) -> futures_util::future::BoxFuture<'_, Result<Option<hangar_server::vault::Key>, hangar_server::vault::KeyError>> {
        let key = self.0.lock().unwrap().map(zeroize::Zeroizing::new);
        Box::pin(async move { Ok(key) })
    }
    fn write(&self, key: hangar_server::vault::Key) -> futures_util::future::BoxFuture<'_, Result<(), hangar_server::vault::KeyError>> {
        *self.0.lock().unwrap() = Some(*key);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_assistant_tells_the_agent_the_outcome_and_never_the_key() {
    let s = scene_tuned(false, None, false, "", Share::Absent, |st| {
        st.connect_devices = Arc::new(hangar_server::connect::devices::Store::new(st.origins_home.join("connect"), None));
    }).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let refused = mcp.call("connect_assistant", json!({"name": "Harvey", "url": "http://192.168.0.10:8790"})).await;
    assert!(failed(&refused) && first_text(&refused).contains("own_assistant_address_insecure"), "{refused}");
    let mut feed = s.state.own_assistant_requests.feed();
    let asked = tokio::spawn(async move { mcp.call("connect_assistant", json!({"name": "Harvey", "url": "http://127.0.0.1:8790"})).await });
    let card = tokio::time::timeout(Duration::from_secs(30), feed.wait_for(|feed| !feed.requests.is_empty())).await.unwrap().unwrap().requests[0].clone();
    assert_eq!(card.origin, "local::s0");
    let key: Value = client().post(format!("http://{}/api/own-assistant/requests/{}", s.addr, card.id)).bearer_auth(OWNER)
        .json(&json!({"interaction_id": card.interaction_id, "decision": "allow"})).send().await.unwrap().json().await.unwrap();
    let told = asked.await.unwrap();
    assert_eq!(told["structuredContent"], json!({"status": "connected"}), "{told}");
    for secret in ["token", "device_id"] { assert!(!told.to_string().contains(key[secret].as_str().unwrap()), "{secret}"); }
}

/// Com a sessão no app de outra máquina, o `vault_fill` lê a página pelo canal e manda o valor por dentro do servidor:
/// o app recebe o valor e o domínio aprovado; a resposta, o `list` e a rota `browser-cmd` nunca o levam. Página que
/// trocou de domínio entre as duas leituras não recebe nada.
#[tokio::test(flavor = "multi_thread")]
async fn vault_fill_reaches_the_app_of_another_machine_inside_the_server() {
    const USER: &str = "usuario-do-cofre-9Qz";
    let s = scene_tuned(false, None, false, "", Share::Absent, |st| {
        st.hangar_dir = st.origins_home.join(".hangar");
        st.vault = Arc::new(hangar_server::vault::Vault::new(Arc::new(Keys::default())));
    }).await;
    s.state.vault.create(&s.state.hangar_dir).await.unwrap();
    s.state.vault.add(&s.state.hangar_dir, hangar_server::vault::NewEntry { name: "gh".into(), username: Some(USER.into()),
        password: zeroize::Zeroizing::new("senha-nao-usada".into()), url: Some("https://github.com".into()), notes: None,
        policy: hangar_server::vault::Policy::Ask, raw_env: false }).await.unwrap();
    // As páginas que o `url` responde, uma por leitura; a última se repete.
    let pages = Arc::new(Mutex::new(vec!["https://github.com/login".to_owned()]));
    let shown = pages.clone();
    // O que o app responde ao preenchimento; `None` = deu certo.
    let fill_reply = Arc::new(Mutex::new(None::<String>));
    let replied = fill_reply.clone();
    let asked = remote_app(s.addr, "sem-term", move |a| match a["verbo"].as_str() {
        Some("url") => {
            let mut pages = shown.lock().unwrap();
            let page = if pages.len() > 1 { pages.remove(0) } else { pages[0].clone() };
            format!("ok: {}", Value::String(page))
        }
        Some("fill-secret") => replied.lock().unwrap().clone().unwrap_or_else(|| format!("ok: fill-secret {}", a["args"][0].as_str().unwrap_or_default())),
        _ => "ok".into(),
    }).await;
    let state = s.state.clone();
    fake::wait_until(move || state.browser_host.has_host("sem-term")).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-key", "k123")]).await;
    let fill = json!({"entry": "gh", "field": "username", "ref": "@e3", "reason": "login"});
    let filled = mcp.call("vault_fill", fill.clone()).await;
    assert!(!failed(&filled) && first_text(&filled) == "preenchido", "{filled}");
    assert!(!filled.to_string().contains(USER));
    let frames = asked.lock().unwrap().clone();
    let sent = frames.iter().find(|f| f["verbo"] == "fill-secret").expect("o app recebe o preenchimento");
    assert_eq!((sent["valor"].as_str(), sent["expected_host"].as_str()), (Some(USER), Some("github.com")));
    assert_eq!(sent["args"], json!(["@e3", "username"]));
    assert!(frames.iter().filter(|f| f["verbo"] != "fill-secret").all(|f| !f.to_string().contains(USER)), "o valor só vai no quadro do preenchimento");

    let route = |body: Value| client().post(format!("http://{}/api/sessions/sem-term/browser-cmd", s.addr)).bearer_auth(OWNER).json(&body).send();
    let list = route(json!({"verbo": "list"})).await.unwrap().text().await.unwrap();
    assert!(!list.contains(USER), "{list}");
    let refused = route(json!({"verbo": "fill-secret", "args": ["@e3", "username"], "valor": USER})).await.unwrap();
    assert_eq!(refused.status(), 422);
    let body = refused.text().await.unwrap();
    assert!(body.contains("browser_host_secret_refused") && !body.contains(USER), "{body}");

    // A página trocou de domínio entre a leitura de antes da aprovação e a de antes do envio.
    *pages.lock().unwrap() = vec!["https://github.com/login".into(), "https://evil.io/login".into()];
    let before = asked.lock().unwrap().len();
    let moved = mcp.call("vault_fill", fill).await;
    assert!(failed(&moved) && first_text(&moved).starts_with("erro_cofre_dominio_diferente:"), "{moved}");
    assert!(!moved.to_string().contains(USER));
    assert!(asked.lock().unwrap()[before..].iter().all(|f| f["verbo"] != "fill-secret"), "a página de outro domínio não recebe o valor");

    // O app cortou o preenchimento depois de digitar: a tool repete o que ele disse, nem "preenchido" nem falha limpa.
    *pages.lock().unwrap() = vec!["https://github.com/login".into()];
    let uncertain = "erro_cofre_incerto: fill-secret não confirmou em 6000 ms; o valor pode ter sido digitado (preso em Input.insertText)";
    *fill_reply.lock().unwrap() = Some(format!("erro: {uncertain}"));
    let cut = mcp.call("vault_fill", json!({"entry": "gh", "field": "username", "ref": "@e3", "reason": "login"})).await;
    assert!(failed(&cut) && first_text(&cut) == uncertain, "{cut}");
    assert!(!cut.to_string().contains(USER));
}

#[tokio::test(flavor = "multi_thread")]
async fn mission_reads_and_reports_as_the_linked_caller() {
    let s = scene_owned().await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let unlinked = mcp.call("mission", json!({})).await;
    assert!(failed(&unlinked) && first_text(&unlinked).starts_with("mission_session_not_linked"), "{unlinked}");

    let linked = client().put(format!("http://{}/api/mission/items/help/PM-7", s.addr)).bearer_auth(OWNER)
        .json(&json!({"key": "PM-7", "title": "Tela", "url": "https://help.invalid/pm/PM-7", "session": "beta"})).send().await.unwrap();
    assert_eq!(linked.status(), 200);
    // O aviso do vínculo entra pela rota de entrada da sessão, numa tarefa à parte.
    tokio::time::timeout(Duration::from_secs(30), async { while s.sink.count("beta")==0 { tokio::task::yield_now().await } }).await
        .expect("o aviso do vínculo não chegou em 30 s");
    assert_eq!(s.sink.count("beta"),1,"a vida associada recebe o aviso pela entrada real");
    let read = mcp.call("mission", json!({})).await;
    assert!(!failed(&read), "{read}");
    assert_eq!(read["structuredContent"]["item"]["key"], "PM-7");
    assert_eq!(read["structuredContent"]["stages"][3]["gate"], true);

    let shot = s.home.join("tela.png");
    std::fs::write(&shot, b"png").unwrap();
    let reported = mcp.call("mission", json!({"etapa": "validacao", "nota": "pronto para conferir",
        "evidencias": [{"caminho": shot, "legenda": "botão novo"}]})).await;
    assert!(!failed(&reported), "{reported}");
    assert_eq!(reported["structuredContent"]["item"]["stage"], "validacao");
    assert_eq!(reported["structuredContent"]["item"]["evidence"][0]["by"], "beta");
    let gated = mcp.call("mission", json!({"etapa": "entrega"})).await;
    assert!(failed(&gated) && first_text(&gated).starts_with("mission_gate_pending"), "{gated}");
}

#[tokio::test(flavor="multi_thread")]
async fn mission_follows_a_federated_group_and_copies_remote_evidence_to_its_owner() {
    use hangar_server::groups::peers::{PeerClient,PeerBook};
    let links=tempfile::tempdir().unwrap();
    let (owner_book,worker_book)=(links.path().join("owner.json"),links.path().join("worker.json"));
    let owner=scene_named(true,Some(PeerClient::new(PeerBook::new(Some(owner_book.clone())))),false,"casa").await;
    let worker=scene_named(true,Some(PeerClient::new(PeerBook::new(Some(worker_book.clone())))),true,"lab").await;
    write_json(&owner_book,json!({"lab":{"base_url":format!("http://{}",worker.addr),"token":OWNER}}));
    write_json(&worker_book,json!({"casa":{"base_url":format!("http://{}",owner.addr),"token":OWNER}}));
    owner.state.mission.link_owner("help","T-1",hangar_mission::store::Link {key:"T-1".into(),title:"Trabalho em grupo".into(),url:"https://example.invalid/1".into(),session:"s0".into()},Some("dddddddddddddddddddddddddddddddd"),&[]).unwrap();
    let response=client().post(format!("http://{}/api/sessions/s0/pair",owner.addr)).bearer_auth(OWNER)
        .json(&json!({"peers":["lab::s1","lab::beta"],"task":"T-1"})).send().await.unwrap();
    let status=response.status();let body=response.text().await.unwrap();assert_eq!(status,200,"{body}");
    let mut mcp=Mcp::open(worker.addr,&[("x-hangar-session","s1")]).await;
    let read=mcp.call("mission",json!({})).await;
    assert!(!failed(&read),"{read}");
    assert_eq!(read["structuredContent"]["item"]["key"],"T-1");
    let source=worker.home.join("evidence.txt");
    std::fs::write(&source,"prova da outra máquina".as_bytes()).unwrap();
    let reported=mcp.call("mission",json!({"etapa":"execucao","nota":"Módulo concluído","evidencias":[{"caminho":source,"legenda":"Resultado remoto"}]})).await;
    assert!(!failed(&reported),"{reported}");
    let item=owner.state.mission.snapshot().unwrap().items.remove(0);
    assert_eq!(item.stage.as_deref(),Some("execucao"));
    assert_eq!(item.evidence[0].by,"lab::s1");
    let (file,_)=owner.state.mission.evidence_file(&item.evidence[0].id).unwrap();
    assert_eq!(std::fs::read(file).unwrap(),"prova da outra máquina".as_bytes());
    assert!(worker.state.mission.snapshot().unwrap().items.is_empty(),"o estado do ticket tem uma máquina dona");
    let response=client().delete(format!("http://{}/api/sessions/s0/pair",owner.addr)).bearer_auth(OWNER).send().await.unwrap();
    let status=response.status();let body=response.text().await.unwrap();assert_eq!(status,200,"{body}");
    let final_note=mcp.call("mission",json!({"nota":"Nota depois de sair a coordenadora"})).await;
    let life=worker.state.list.snapshot().await.unwrap().rows.iter().find(|row|row.name=="s1").and_then(|row|row.lifecycle_id.clone());
    let known=life.as_ref().map(|life|worker.state.mission.remote_owner("s1",life).unwrap());
    assert!(!failed(&final_note),"relato={final_note:?}; vida={life:?}; rota={known:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_router_does_not_keep_the_state_alive() {
    // O entregador de avisos do Mission Control mora no estado; prender o roteador nele seguraria o estado (e os
    // arquivos abertos) depois do fim do servidor.
    let state = Arc::new(AppState::new(fake::config("127.0.0.1")));
    let before = Arc::strong_count(&state);
    let app = router(state.clone());
    drop(app);
    assert_eq!(Arc::strong_count(&state), before);
}

// `GET /api/whoami`: a mesma identidade do `who_am_i`, pela rota HTTP do dono. O esperado vem da
// captura do Python (`quem_chama.py`, commit 1504c6c53).
const UNKNOWN_KEY: &str = "chave de sessão sem terminal não corresponde a nenhum sidecar";
const BAD_VOICE: &str = "assinatura da voz inválida (o hangar-server reiniciou ou não é a voz)";

async fn whoami(s: &Scene, token: Option<&str>, headers: &[(&str, &str)]) -> (u16, Value) {
    let mut req = client().get(format!("http://{}/api/whoami", s.addr));
    if let Some(token) = token { req = req.bearer_auth(token); }
    for (k, v) in headers { req = req.header(*k, *v); }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

fn found(name: &str, origin: &str) -> (u16, Value) { (200, json!({"name": name, "origem": origin})) }

fn unknown(msg: &str) -> (u16, Value) {
    (404, json!({"detail": {"code": "erro_sessao_desconhecida", "params": {}, "msg": msg}}))
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w01_voice_signature_wins_and_a_bad_one_never_falls_through() {
    let s = scene().await;
    let voice = hangar_server::voice::machines::voice_signature(SECRET).unwrap();
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-voice", &voice), ("x-hangar-session", "s0")]).await, found("voz", "voz"));
    let forged = hangar_server::voice::machines::voice_signature("outro").unwrap();
    for bad in [forged.as_str(), "n1.dead", "semponto"] {
        assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-voice", bad), ("x-hangar-session", "s0")]).await, unknown(BAD_VOICE), "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w02_key_of_a_sidecar_beats_the_inherited_pane() {
    let s = scene().await;
    write_json(&s.home.join(".hangar/codex-sessions/cx-1.json"), json!({"name": "cx-1", "key": "cccccccccccccccccccccccccccccccc"}));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", "k123"), ("x-hangar-pane", "%7")]).await, found("sem-term", "chave"));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", "cccccccccccccccccccccccccccccccc")]).await, found("cx-1", "chave"));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w03_key_without_sidecar_or_record_is_404_and_never_the_pane() {
    let s = scene().await;
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", "nada"), ("x-hangar-pane", "%7")]).await, unknown(UNKNOWN_KEY));
    // O registro existe em minúsculas; a chave em maiúsculas não o acha (a captura do Python).
    let key = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    write_json(&s.home.join(format!(".hangar/session-specs/{key}.json")), json!({}));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", &key.to_uppercase()), ("x-hangar-pane", "%7")]).await, unknown(UNKNOWN_KEY));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w04_key_of_a_terminal_session_goes_on_to_the_pane() {
    let s = scene().await;
    let key = "0123456789abcdef0123456789abcdef";
    write_json(&s.home.join(format!(".hangar/session-specs/{key}.json")), json!({}));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", key), ("x-hangar-pane", "%7")]).await, found("beta", "pane"));
    // Diferença aceita (decisão 14): a chave no ambiente da sessão resolve antes do pane repetido.
    let renamed = "fedcba9876543210fedcba9876543210";
    write_json(&s.home.join(format!(".hangar/session-specs/{renamed}.json")), json!({}));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", renamed), ("x-hangar-pane", "%1")]).await, found("s1", "chave"));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w05_only_a_unique_pane_resolves() {
    let s = scene().await;
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-pane", "%7")]).await, found("beta", "pane"));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-pane", "%1"), ("x-hangar-session", "s0")]).await, found("s0", "nome"));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-pane", "%1")]).await, unknown(hangar_server::mcp::identity::HINT));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w06_name_only_of_a_live_session() {
    let s = scene().await;
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-session", "sem-term")]).await, found("sem-term", "nome"));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-session", "s1")]).await, found("s1", "nome"));
    for dead in ["zeta", "ção"] {
        assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-session", dead)]).await, unknown(hangar_server::mcp::identity::HINT), "{dead}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w07_nothing_resolved_is_the_404_with_the_hint() {
    let s = scene().await;
    assert_eq!(whoami(&s, Some(OWNER), &[]).await, unknown(hangar_server::mcp::identity::HINT));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w08_blank_headers_are_absent_and_values_are_trimmed() {
    let s = scene().await;
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-key", "   "), ("x-hangar-session", "s0")]).await, found("s0", "nome"));
    assert_eq!(whoami(&s, Some(OWNER), &[("X-Hangar-Session", "  s0  ")]).await, found("s0", "nome"));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w09_only_who_has_access_and_never_forwarded() {
    let s = scene().await;
    let refused = json!({"detail": {"code": "erro_nao_autorizado", "params": {}, "msg": "unauthorized"}});
    for token in [None, Some("outro")] {
        assert_eq!(whoami(&s, token, &[("x-hangar-session", "s0")]).await, (401, refused.clone()), "{token:?}");
    }
    // Cabeçalho de convidado forjado por quem não é loopback não vale como convidado.
    let (status, _) = whoami(&s, None, &[("x-hangar-guest", "eyJzIjoge319.00"), ("x-hangar-session", "s0")]).await;
    assert_eq!(status, 401);
    let by_query = client().get(format!("http://{}/api/whoami?token={OWNER}", s.addr)).header("x-hangar-session", "s0").send().await.unwrap();
    assert_eq!(by_query.status(), 200);
    let by_cookie = client().get(format!("http://{}/api/whoami", s.addr)).header("cookie", format!("cp_token={OWNER}"))
        .header("x-hangar-session", "s0").send().await.unwrap();
    assert_eq!(by_cookie.status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn whoami_w10_a_mux_that_does_not_answer_is_no_pane_not_a_500() {
    let s = scene().await;
    crate::write_executable(&s._dir.path().join("tmux"), "#!/bin/sh\nexit 1\n");
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-pane", "%7")]).await, unknown(hangar_server::mcp::identity::HINT));
    assert_eq!(whoami(&s, Some(OWNER), &[("x-hangar-pane", "%7"), ("x-hangar-session", "sem-term")]).await, found("sem-term", "nome"));
}

/// W-09: `x-hangar-guest` não vale nada na 8765; quem chega com ele e sem token é recusado como estranho.
#[tokio::test(flavor = "multi_thread")]
async fn whoami_w09_a_signed_guest_header_alone_is_refused() {
    let s = scene().await;
    // O formato que o Rust assinava para o Python (`<payload>.<hmac>`): ninguém mais o honra.
    let header = "eyJzIjp7InMwIjoic2hhcmUifSwiZXhwIjo0MTAyNDQ0ODAwfQ.00";
    let refused = json!({"detail": {"code": "erro_nao_autorizado", "params": {}, "msg": "unauthorized"}});
    assert_eq!(whoami(&s, None, &[("x-hangar-guest", header), ("x-hangar-session", "s0")]).await, (401, refused));
    let (status, _) = whoami(&s, None, &[("x-hangar-guest", header), ("x-forwarded-for", "203.0.113.5"),
        ("x-hangar-session", "s0")]).await;
    assert_eq!(status, 401);
}

/// O `whoami` com o convidado já decidido (convite ou login), como o porteiro o entrega ao roteador.
async fn whoami_as_guest(s: &Scene, sessions: &[(&str, hangar_core::guest::Kind)], session: &str) -> (u16, Value) {
    use tower::ServiceExt;
    let mut request = axum::http::Request::builder().uri("/api/whoami").header("x-hangar-session", session)
        .body(axum::body::Body::empty()).unwrap();
    request.extensions_mut().insert(axum::extract::ConnectInfo::<SocketAddr>("127.0.0.1:1234".parse().unwrap()));
    request.extensions_mut().insert(hangar_core::guest::Caller::Guest(Arc::new(hangar_core::guest::GuestGrant {
        token: "convidado".into(), token_hash: "convidado-hash".into(), pair_roots: vec![], invite: true,
        sessions: sessions.iter().map(|(name, kind)| ((*name).to_owned(), *kind)).collect() })));
    let response = router(s.state.clone()).oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// W-09: o convidado só fica sabendo do nome das sessões que alcança; a viva fora do convite leva o
/// mesmo 404 da que não existe, sem revelar que existe.
#[tokio::test(flavor = "multi_thread")]
async fn whoami_w09_a_guest_learns_only_the_sessions_it_reaches() {
    use hangar_core::guest::Kind;
    let s = scene().await;
    let hint = hangar_server::mcp::identity::HINT;
    assert_eq!(whoami_as_guest(&s, &[("s1", Kind::Share)], "s0").await, unknown(hint), "viva, mas fora do convite");
    assert_eq!(whoami_as_guest(&s, &[("s1", Kind::Share)], "zeta").await, unknown(hint), "inexistente: a mesma resposta");
    assert_eq!(whoami_as_guest(&s, &[("s0", Kind::Share)], "s0").await, found("s0", "nome"));
    assert_eq!(whoami_as_guest(&s, &[("s0", Kind::Pair)], "s0").await, found("s0", "nome"), "o par lê");
}

/// Com o serviço desligado, a rota responde `whatsapp_off` e a tool devolve o código e a frase dela.
#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_tools_return_the_route_error_with_its_code() {
    let s = scene_shared(false, None, false, "", true).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    for (tool, args) in [("whatsapp_chats", json!({})), ("whatsapp_read", json!({"chat": "c@s.whatsapp.net"})),
                         ("whatsapp_search", json!({"query": "oi"})), ("whatsapp_request_media", json!({"chat": "c@s.whatsapp.net"}))] {
        let result = mcp.call(tool, args).await;
        let text = first_text(&result);
        assert!(failed(&result) && text.starts_with("whatsapp_off:") && text.contains("Configurações > WhatsApp"), "{tool}: {result}");
    }
}

/// Sem configuração de convites não há convite nem par: a leitura chega à rota (aqui, `whatsapp_off`).
#[tokio::test(flavor = "multi_thread")]
async fn without_share_configuration_whatsapp_reaches_the_route() {
    let s = scene_share(false, None, false, "", Share::Absent).await;
    assert!(s.state.share.is_none());
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_off:"), "{result}");
}

/// Configuração de convites que não se carregou na subida: ninguém sabe se a sessão é compartilhada, e a
/// leitura é recusada antes da rota, em vez de deixar passar.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_share_configuration_unloaded_whatsapp_is_refused() {
    let s = scene_share(false, None, false, "", Share::Unavailable).await;
    assert!(s.state.share.is_none());
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("whatsapp_chats", json!({})).await;
    let text = first_text(&result);
    assert!(failed(&result) && text.starts_with("whatsapp_shared_check_failed:")
        && text.contains("estado de compartilhamento indisponível"), "{result}");
}

/// `external_pairs.json` torto na subida vira lista vazia: a lista não prova que não há par de fora, e a
/// leitura é recusada.
#[tokio::test(flavor = "multi_thread")]
async fn with_unreadable_external_pairs_whatsapp_is_refused() {
    let s = scene_share(false, None, false, "", Share::StoreWithBadPairs).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("whatsapp_chats", json!({})).await;
    let text = first_text(&result);
    assert!(failed(&result) && text.starts_with("whatsapp_shared_check_failed:") && text.contains("pares externos ilegível"), "{result}");
}

/// Sidecar com `fed` torto não vale como grupo de uma máquina: o registro da dona não seria lido, e a leitura
/// é recusada. Sem `fed`, o grupo de uma máquina segue até a rota.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_with_an_unreadable_fed_does_not_read_whatsapp() {
    let s = scene_shared(true, None, false, "", true).await;
    let sidecar = s.home.join(".claude/.hangar-pair/sem-term.json");
    write_json(&sidecar, json!({"peers": ["s1"], "task": "", "gid": "g1", "harness": {}, "fed": {"owner": 7}}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-key", "k123")]).await;
    let result = mcp.call("whatsapp_chats", json!({})).await;
    let text = first_text(&result);
    assert!(failed(&result) && text.starts_with("whatsapp_shared_check_failed:") && text.contains("grupo da sessão ilegível"), "{result}");

    write_json(&sidecar, json!({"peers": ["s1"], "task": "", "gid": "g1", "harness": {}}));
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_off:"), "grupo de uma máquina: {result}");
}

/// Convite de convidado vivo na sessão, ou par de fora no grupo dela: recusa antes da rota. A sessão sem
/// nada disso passa e chega à rota (aqui, `whatsapp_off`).
#[tokio::test(flavor = "multi_thread")]
async fn a_shared_session_does_not_read_whatsapp() {
    let s = scene_shared(true, None, false, "", true).await;
    let share = s.state.share.clone().unwrap();
    share.store.create("s0", None, hangar_server::share::store::Kind::Share, false).unwrap();
    let mut invited = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = invited.call("whatsapp_read", json!({"chat": "c@s.whatsapp.net"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_shared_session:"), "{result}");

    share.pairs.add(hangar_server::share::pairs::ExternalPair { share_id: "sh1".into(), local_session: "outra".into(),
        alias: "ana".into(), peer_owner: "Ana".into(), peer_session: "dela".into(), peer_address: "https://ana.tail.ts.net:8443".into(),
        peer_token: "t".repeat(24), created_at: 1.0 }).unwrap();
    write_json(&s.home.join(".claude/.hangar-pair/sem-term.json"), json!({"peers": ["ana::dela"], "task": "", "gid": "g1", "harness": {}}));
    let mut grouped = Mcp::open(s.addr, &[("x-hangar-key", "k123")]).await;
    let result = grouped.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_shared_session:"), "par de fora no grupo: {result}");

    std::fs::remove_file(s.home.join(".claude/.hangar-pair/sem-term.json")).unwrap();
    let result = grouped.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_off:"), "sem convidado nem par, a rota responde: {result}");
}

/// `continue_on_machine` age sobre quem chama: convite vivo ou par de fora recusa antes da rota; grupo com outra
/// máquina do dono vai junto e chega à rota `POST /move` da própria sessão (aqui sem runtime, que a recusa com o código dela).
#[tokio::test(flavor = "multi_thread")]
async fn continue_on_machine_refuses_a_shared_session_and_reaches_the_move_route() {
    let (_dir, peers) = peer_client(json!({"lab": {"base_url": "http://127.0.0.1:9", "token": "tok-lab"}}));
    let s = scene_shared(true, Some(peers), false, "", true).await;
    let share = s.state.share.clone().unwrap();
    share.store.create("s0", None, hangar_server::share::store::Kind::Share, false).unwrap();
    let mut invited = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = invited.call("continue_on_machine", json!({"machine": "lab"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("machine_move_shared_session:"), "{result}");

    let mut own = Mcp::open(s.addr, &[("x-hangar-key", "k123")]).await;
    let result = own.call("continue_on_machine", json!({"machine": "lab"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("machine_move_runtime_unavailable:"), "{result}");
    let sidecar = s.home.join(".claude/.hangar-pair/sem-term.json");
    write_json(&sidecar, json!({"peers": ["lab::outra"], "task": "", "gid": "g1", "harness": {}}));
    let result = own.call("continue_on_machine", json!({"machine": "lab"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("machine_move_runtime_unavailable:"), "outra máquina do dono vai junto: {result}");
    write_json(&sidecar, json!({"peers": ["lab::outra", "ana::dela"], "task": "", "gid": "g1", "harness": {}}));
    let result = own.call("continue_on_machine", json!({"machine": "lab"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("machine_move_shared_session:"), "par de fora no grupo: {result}");
    let result = own.call("continue_on_machine", json!({"machine": "lab::sem-term"})).await;
    assert!(failed(&result) && first_text(&result).contains("id da máquina"), "{result}");
}

/// O par do grupo nesta máquina recebe o que a sessão lê: convite nele, ou convidado com login que o vê,
/// recusa a leitura de quem está pareada com ele.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_paired_with_a_shared_one_does_not_read_whatsapp() {
    let s = scene_shared(true, None, false, "", true).await;
    write_json(&s.home.join(".claude/.hangar-pair/s0.json"), json!({"peers": ["s1"], "task": "", "gid": "g1", "harness": {}}));
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_off:"), "par sem convite nem convidado: {result}");

    let share = s.state.share.clone().unwrap();
    let (invite, _) = share.store.create("s1", None, hangar_server::share::store::Kind::Share, false).unwrap();
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_shared_session:"), "convite no par: {result}");
    share.store.revoke(&invite.id).unwrap();

    let guests = s.state.login_guests.store.clone();
    guests.create("Ana", &s.home.to_string_lossy(), false, true, "ana".into(), "token-ana".into()).unwrap();
    guests.claim("s1", "ana", None).unwrap();
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_shared_session:"), "convidado com login vê o par: {result}");
}

/// Convidado com login que vê as sessões do dono recusa; o que só tem a raiz cobrindo a pasta da sessão, sem
/// vê-las, não alcança a conversa e deixa passar até a rota.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_a_login_guest_sees_does_not_read_whatsapp() {
    let s = scene_shared(false, None, false, "", true).await;
    let guests = s.state.login_guests.store.clone();
    let root = s.home.to_string_lossy().into_owned();
    guests.create("Ana", &root, false, true, "ana".into(), "token-ana".into()).unwrap();
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_off:"), "raiz sem ver as sessões do dono: {result}");

    guests.create("Bia", &root, true, true, "bia".into(), "token-bia".into()).unwrap();
    let result = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_shared_session:"), "vê as sessões do dono: {result}");
}

/// O C5 de mentira do `hangar-whatsapp` na pasta `~/.hangar/whatsapp` da cena: assina as respostas como o binário e
/// guarda os rascunhos. `outcome` são os campos que o envio aprovado ganha quando a tool relê o rascunho; `calls` anda a
/// cada pedido recebido, o sinal que os testes esperam.
struct FakeWhatsApp { drafts: Arc<Mutex<Vec<Value>>>, seen: Arc<Mutex<Vec<String>>>, calls: Arc<tokio::sync::watch::Sender<u64>>, hold: Hold }

/// A criação da conversa `lento` fica presa até `release`, como a cópia de um anexo grande; `held` avisa que chegou.
#[derive(Clone, Default)]
struct Hold { held: Arc<tokio::sync::Notify>, release: Arc<tokio::sync::Notify> }

const WA_KEY: [u8; 32] = [9; 32];

async fn fake_whatsapp(home: &Path, api: u32, outcome: Value) -> FakeWhatsApp {
    let data = home.join(".hangar/whatsapp");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("control.key"), WA_KEY.iter().map(|b| format!("{b:02x}")).collect::<String>()).unwrap();
    let fake = FakeWhatsApp { drafts: Arc::default(), seen: Arc::default(), calls: Arc::new(tokio::sync::watch::channel(0).0), hold: Hold::default() };
    let (drafts, seen, calls, hold) = (fake.drafts.clone(), fake.seen.clone(), fake.calls.clone(), fake.hold.clone());
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let (drafts, seen, calls, outcome, hold) = (drafts.clone(), seen.clone(), calls.clone(), outcome.clone(), hold.clone());
        async move {
            let response = fake_c5(request, &drafts, &seen, &outcome, &hold).await;
            calls.send_modify(|n| *n += 1);
            response
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    std::fs::write(data.join("control.json"), json!({"version": 1, "api": api, "port": port, "pid": std::process::id()}).to_string()).unwrap();
    fake
}

async fn fake_c5(request: axum::extract::Request, drafts: &Mutex<Vec<Value>>, seen: &Mutex<Vec<String>>, outcome: &Value, hold: &Hold)
    -> axum::response::Response {
    use axum::response::IntoResponse;
    let method = request.method().as_str().to_owned();
    let uri = request.uri().path_and_query().map_or("/", |p| p.as_str()).to_owned();
    let ts = request.headers().get(hangar_whatsapp::control::SIGNATURE_HEADER).and_then(|v| v.to_str().ok())
        .and_then(|h| h.split_once('.')).map(|(ts, _)| ts.to_owned()).unwrap_or_default();
    let body = axum::body::to_bytes(request.into_body(), usize::MAX).await.unwrap();
    seen.lock().unwrap().push(format!("{method} {uri}"));
    if method == "POST" && uri == "/v1/outbox" && serde_json::from_slice::<Value>(&body).is_ok_and(|b| b["chat"] == "lento") {
        hold.held.notify_one();
        hold.release.notified().await;
    }
    let (status, out) = c5_reply(&method, &uri, &body, drafts, outcome);
    let bytes = out.to_string().into_bytes();
    let signature = hangar_whatsapp::control::sign_response(&WA_KEY, &ts, status, &bytes);
    (axum::http::StatusCode::from_u16(status).unwrap(), [(hangar_whatsapp::control::SIGNATURE_HEADER, signature)], bytes).into_response()
}

/// Expiração fixa, longe de hoje: a espera da tool decide igual em qualquer dia. A conversa `vencido` nasce com o prazo
/// já passado, como um rascunho que o dono deixou expirar. A criação fica depois de qualquer subida, também fixa: a de
/// antes da subida seria recusada pela lista dos pendentes como sobra de outra vida.
fn c5_reply(method: &str, uri: &str, body: &[u8], drafts: &Mutex<Vec<Value>>, outcome: &Value) -> (u16, Value) {
    let error = |status: u16, code: &str| (status, json!({"detail": {"code": code, "msg": format!("recusado: {code}")}}));
    let mut drafts = drafts.lock().unwrap();
    let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
    if path == "/v1/outbox" {
        return match (method, query) {
            ("POST", _) => {
                let asked: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let expires = if asked["chat"] == "vencido" { "2000-01-01T00:10:00Z" } else { "2099-01-01T00:10:00Z" };
                let draft = json!({"id": format!("d{}", drafts.len() + 1), "origin": asked["origin"], "chat": asked["chat"],
                    "text": asked["text"], "state": "pending", "created_at": "2099-01-01T00:00:00Z",
                    "expires_at": expires, "answered_at": null,
                    "message_id": "", "error": "", "asked": asked});
                drafts.push(draft.clone());
                (201, draft)
            }
            ("GET", "state=pending") => (200, json!({"drafts": drafts.iter().filter(|d| d["state"] == "pending").collect::<Vec<_>>()})),
            _ => error(400, "bad_request"),
        };
    }
    let rest = path.strip_prefix("/v1/outbox/").unwrap_or_default();
    let (id, action) = rest.split_once('/').unwrap_or((rest, ""));
    let Some(draft) = drafts.iter_mut().find(|d| d["id"] == id) else { return error(404, "not_found") };
    let expired = draft["chat"] == "vencido";
    match (method, action) {
        ("GET", "") => {
            if draft["state"] == "sending" && let Some(fields) = outcome.as_object() {
                for (key, value) in fields { draft[key] = value.clone(); }
            }
            (200, draft.clone())
        }
        ("POST", "send" | "send-edited" | "decline") if draft["state"] != "pending" => error(409, "answered"),
        ("POST", "send" | "send-edited" | "decline") if expired => {
            draft["state"] = json!("expired");
            error(409, "expired")
        }
        ("POST", "send") => {
            draft["state"] = json!("sending");
            draft["answered_at"] = json!("2099-01-01T00:00:00Z");
            (202, draft.clone())
        }
        // O C7: o texto que o dono editou sai no lugar do pedido pela sessão, que fica em `text`.
        ("POST", "send-edited") => {
            let text = serde_json::from_slice::<Value>(body).ok().and_then(|b| b["text"].as_str().map(str::to_owned)).unwrap_or_default();
            draft["state"] = json!("sending");
            draft["answered_at"] = json!("2099-01-01T00:00:00Z");
            let edited = text != draft["text"].as_str().unwrap_or_default();
            draft["edited"] = json!(edited);
            draft["sent_text"] = json!(text);
            (202, draft.clone())
        }
        ("POST", "decline") => {
            draft["state"] = json!("declined");
            (200, draft.clone())
        }
        _ => error(404, "bad_request"),
    }
}

fn declined(fake: &FakeWhatsApp, id: &str) -> bool {
    fake.drafts.lock().unwrap().iter().any(|d| d["id"] == id && d["state"] == "declined")
}

/// Espera a condição a cada pedido que o serviço falso recebe: a tool roda noutra tarefa, presa na espera do dono.
async fn until<T>(fake: &FakeWhatsApp, mut probe: impl FnMut() -> Option<T>) -> T {
    let mut calls = fake.calls.subscribe();
    loop {
        if let Some(value) = probe() { return value; }
        // Teto generoso: só estoura se a tool travar.
        tokio::time::timeout(Duration::from_secs(10), calls.changed()).await
            .expect("o serviço falso não recebeu pedido em 10 s").unwrap();
    }
}

/// O cartão do rascunho apareceu: a lista dos pendentes, que o dono vê, já o tem.
async fn on_card(s: &Scene, id: &str) {
    let mut feed = s.state.whatsapp.get().unwrap().outbox().feed();
    let shown = |feed: &Option<Arc<hangar_whatsapp::outbox::Feed>>| feed.as_ref().is_some_and(|f| f.drafts.iter().any(|d| d["id"] == id));
    tokio::time::timeout(Duration::from_secs(10), feed.wait_for(shown)).await.expect("o cartão não apareceu em 10 s").unwrap();
}

/// O dono responde no cartão: a mesma rota que o app chama.
async fn owner_answers(s: &Scene, id: &str, action: &str) -> u16 {
    client().post(format!("http://{}/api/whatsapp/outbox/{id}/{action}", s.addr)).bearer_auth(OWNER)
        .header("content-type", "application/json").body(json!({"via": "desktop"}).to_string()).send().await.unwrap().status().as_u16()
}

/// A tool numa tarefa própria, com a sessão `s0` (pane `%0`), e o id do rascunho que ela criou.
async fn draft_in_flight(s: &Scene, fake: &FakeWhatsApp, chat: &str) -> (tokio::task::JoinHandle<Value>, String) {
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let args = json!({"chat": chat, "text": "segue o arquivo", "file": "/tmp/a.zip"});
    let task = tokio::spawn(async move { mcp.call("whatsapp_draft", args).await });
    let id = until(fake, || fake.drafts.lock().unwrap().first().and_then(|d| d["id"].as_str().map(str::to_owned))).await;
    (task, id)
}

/// O rascunho leva a sessão como origem e a pasta dela; a tool espera o "Enviar" do dono e devolve o envio.
#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_draft_waits_for_the_owner_and_returns_the_sent_message() {
    let s = scene_shared(false, None, false, "", true).await;
    let fake = fake_whatsapp(&s.home, 2, json!({"state": "sent", "message_id": "3EB0AA"})).await;
    let (task, id) = draft_in_flight(&s, &fake, "5564999").await;
    let asked = fake.drafts.lock().unwrap()[0]["asked"].clone();
    assert_eq!((&asked["chat"], &asked["text"], &asked["file"], &asked["origin"]),
        (&json!("5564999"), &json!("segue o arquivo"), &json!("/tmp/a.zip"), &json!("local::s0")), "{asked}");
    assert!(asked["origin_cwd"].as_str().is_some_and(|cwd| cwd.ends_with("w0")), "a pasta da sessão: {asked}");
    assert!(!task.is_finished(), "a tool espera o dono");
    on_card(&s, &id).await;
    assert_eq!(owner_answers(&s, &id, "send").await, 202);
    let result = task.await.unwrap();
    assert!(!failed(&result), "{result}");
    assert_eq!(result["structuredContent"], json!({"status": "sent", "id": id, "message_id": "3EB0AA"}));
}

/// Binário `api` 3: o cartão oferece a edição, e o dono envia outro texto. A tool devolve o que saiu (`sent_text`) e a
/// nota de que ele editou, para a sessão não dizer que saiu o texto dela.
#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_draft_says_the_owner_edited_the_text() {
    let s = scene_shared(false, None, false, "", true).await;
    let fake = fake_whatsapp(&s.home, 3, json!({"state": "sent", "message_id": "3EB0AB"})).await;
    let (task, id) = draft_in_flight(&s, &fake, "5564999").await;
    on_card(&s, &id).await;
    assert!(s.state.whatsapp.get().unwrap().outbox().feed().borrow().as_ref().is_some_and(|f| f.edit), "o cartão oferece Editar");
    let status = client().post(format!("http://{}/api/whatsapp/outbox/{id}/send-edited", s.addr)).bearer_auth(OWNER)
        .header("content-type", "application/json").body(json!({"via": "desktop", "text": "segue o zip"}).to_string())
        .send().await.unwrap().status().as_u16();
    assert_eq!(status, 202);
    let result = task.await.unwrap();
    assert!(!failed(&result), "{result}");
    assert_eq!(result["structuredContent"], json!({"status": "sent", "id": id, "message_id": "3EB0AB", "edited": true,
        "sent_text": "segue o zip", "note": "o dono editou o texto antes de enviar; o aprovado foi sent_text"}));
}

/// Recusado pelo dono, falho sem confirmação e expirado: estado final com o id e o aviso de não repetir.
#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_draft_returns_declined_failed_and_expired() {
    for (case, outcome, chat, action) in [
        ("declined", json!({}), "5564999", Some("decline")),
        ("failed", json!({"state": "failed", "error": "unconfirmed"}), "5564999", Some("send")),
        ("expired", json!({}), "vencido", None),
    ] {
        let s = scene_shared(false, None, false, "", true).await;
        let fake = fake_whatsapp(&s.home, 2, outcome).await;
        let (task, id) = draft_in_flight(&s, &fake, chat).await;
        if let Some(action) = action {
            on_card(&s, &id).await;
            owner_answers(&s, &id, action).await;
        }
        let result = task.await.unwrap();
        let out = &result["structuredContent"];
        assert_eq!((&out["status"], &out["id"]), (&json!(case), &json!(id)), "{case}: {result}");
        assert!(out["note"].as_str().is_some_and(|n| n.contains(hangar_whatsapp::outbox::DONT_REPEAT)), "{case}: {result}");
        if case == "failed" {
            assert_eq!(out["error"], json!("unconfirmed"));
            assert!(out["note"].as_str().unwrap().contains("pode ter saído"), "{result}");
        }
        if case == "expired" {
            assert!(fake.seen.lock().unwrap().iter().any(|r| r == &format!("POST /v1/outbox/{id}/decline")), "a tool recusa o vencido");
        }
    }
}

/// Depois de um `wipe` o binário não conhece mais o rascunho: a tool para, com o id, sem saber se saiu.
#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_draft_after_a_wipe_is_final() {
    let s = scene_shared(false, None, false, "", true).await;
    let fake = fake_whatsapp(&s.home, 2, json!({})).await;
    let (task, id) = draft_in_flight(&s, &fake, "5564999").await;
    on_card(&s, &id).await;
    fake.drafts.lock().unwrap().clear();
    // O wipe some com a lista inteira: a releitura dela é o que acorda a espera.
    s.state.whatsapp.get().unwrap().outbox().poke();
    let result = task.await.unwrap();
    let out = &result["structuredContent"];
    assert_eq!((&out["status"], &out["id"], &out["error"]), (&json!("failed"), &json!(id), &json!("not_found")), "{result}");
}

/// Sessão compartilhada e binário sem envio recusam antes de o pedido chegar ao serviço.
#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_draft_refuses_a_shared_session_and_a_binary_without_send() {
    let s = scene_shared(false, None, false, "", true).await;
    let fake = fake_whatsapp(&s.home, 1, json!({})).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let result = mcp.call("whatsapp_draft", json!({"chat": "5564999", "text": "oi"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_send_unsupported:"), "{result}");
    assert!(first_text(&result).contains("atualize o hangar-whatsapp"), "{result}");

    let share = s.state.share.clone().unwrap();
    share.store.create("s0", None, hangar_server::share::store::Kind::Share, false).unwrap();
    let result = mcp.call("whatsapp_draft", json!({"chat": "5564999", "text": "oi"})).await;
    assert!(failed(&result) && first_text(&result).starts_with("whatsapp_shared_session:"), "{result}");
    assert!(fake.seen.lock().unwrap().iter().all(|r| !r.contains("/v1/outbox")), "nada chegou ao serviço");
}

/// Cancelada a chamada, o rascunho pendente é recusado no binário: largar a espera não bastaria, ele mora lá.
/// Já aprovado, o envio segue e nada é recusado.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_whatsapp_draft_is_declined_unless_already_approved() {
    for approved in [false, true] {
        let s = scene_shared(false, None, false, "", true).await;
        let fake = fake_whatsapp(&s.home, 2, json!({"state": "sending"})).await;
        let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
        let canceller = Mcp { addr: mcp.addr, headers: mcp.headers.clone(), session: mcp.session.clone(), next: 0, instructions: String::new() };
        let request = mcp.next + 1;
        let task = tokio::spawn(async move { mcp.request("tools/call", json!({"name": "whatsapp_draft",
            "arguments": {"chat": "5564999", "text": "oi"}})).await });
        let id = until(&fake, || fake.drafts.lock().unwrap().first().and_then(|d| d["id"].as_str().map(str::to_owned))).await;
        let reads = |fake: &FakeWhatsApp| fake.seen.lock().unwrap().iter().filter(|r| **r == format!("GET /v1/outbox/{id}")).count();
        if approved {
            on_card(&s, &id).await;
            assert_eq!(owner_answers(&s, &id, "send").await, 202);
            // A segunda leitura depois do envio só sai quando a tool já tratou a primeira, que viu o envio aprovado.
            let before = reads(&fake);
            until(&fake, || (reads(&fake) > before + 1).then_some(())).await;
        }
        let decline = format!("POST /v1/outbox/{id}/decline");
        if approved {
            // A ausência se prova por um rascunho de controle, pendente, na mesma sessão MCP e cancelado depois: o
            // cancelamento dos dois passa em ordem pelo mesmo laço, e a recusa do controle chega pelo mesmo caminho.
            let mut other = Mcp { addr: canceller.addr, headers: canceller.headers.clone(), session: canceller.session.clone(), next: 99, instructions: String::new() };
            let control = tokio::spawn(async move { other.request("tools/call", json!({"name": "whatsapp_draft",
                "arguments": {"chat": "5564998", "text": "controle"}})).await });
            let control_id = until(&fake, || fake.drafts.lock().unwrap().get(1).and_then(|d| d["id"].as_str().map(str::to_owned))).await;
            for target in [request, 100] {
                let cancel = canceller.post(json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                    "params": {"requestId": target, "reason": "teste"}})).send().await.unwrap();
                assert_eq!(cancel.status(), 202);
            }
            until(&fake, || declined(&fake, &control_id).then_some(())).await;
            control.abort();
            assert!(!fake.seen.lock().unwrap().contains(&decline), "aprovado não é recusado");
            assert_eq!(fake.drafts.lock().unwrap()[0]["state"], json!("sending"));
        } else {
            let cancel = canceller.post(json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                "params": {"requestId": request, "reason": "teste"}})).send().await.unwrap();
            assert_eq!(cancel.status(), 202);
            until(&fake, || declined(&fake, &id).then_some(())).await;
            assert!(fake.seen.lock().unwrap().contains(&decline));
        }
        task.abort();
    }
}

/// Cancelada com a criação ainda correndo (a cópia de um anexo grande), a tool não chega a guardar o rascunho: a
/// criação termina sozinha e recusa o que nasceu, senão ele ficaria aprovável por 10 min sem ninguém esperando.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_born_after_the_call_was_cancelled_is_declined() {
    let s = scene_shared(false, None, false, "", true).await;
    let fake = fake_whatsapp(&s.home, 2, json!({})).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let canceller = Mcp { addr: mcp.addr, headers: mcp.headers.clone(), session: mcp.session.clone(), next: 0, instructions: String::new() };
    let request = mcp.next + 1;
    let task = tokio::spawn(async move { mcp.request("tools/call", json!({"name": "whatsapp_draft",
        "arguments": {"chat": "lento", "text": "oi"}})).await });
    tokio::time::timeout(Duration::from_secs(10), fake.hold.held.notified()).await.expect("a criação não chegou ao serviço em 10 s");
    let cancel = canceller.post(json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": request, "reason": "teste"}})).send().await.unwrap();
    assert_eq!(cancel.status(), 202);
    assert!(fake.drafts.lock().unwrap().is_empty(), "a criação ainda está presa");
    // O cancelamento chega à tool antes da volta da criação, que ainda faz dois saltos de HTTP: sem a tarefa própria,
    // a criação morre com a chamada e o rascunho não nasce, ou nasce sem ninguém para recusá-lo.
    fake.hold.release.notify_one();
    let id = until(&fake, || fake.drafts.lock().unwrap().first().and_then(|d| d["id"].as_str().map(str::to_owned))).await;
    // O pedido entra em `seen` antes da recusa gravar o estado: espera o estado, que vale também se já veio antes.
    until(&fake, || declined(&fake, &id).then_some(())).await;
    assert!(fake.seen.lock().unwrap().contains(&format!("POST /v1/outbox/{id}/decline")));
    task.abort();
}

/// `machine` abre naquela máquina: o pedido vai com o id dela fixado (lá não se escolhe de novo), sem a
/// criadora, que lá não existe, e a resposta dá o `target` com a máquina.
#[tokio::test(flavor = "multi_thread")]
async fn placement_machine_opens_there_with_its_id_fixed_and_answers_the_target() {
    use axum::http::header::CONTENT_TYPE;
    use axum::routing::{get, post};
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = seen.clone();
    // Lá o `CP_SERVER_ID` não é a chave do `peers.json` daqui: o pedido leva o id de lá, o `target`, a chave.
    let facts = json!({"server_id": "lab-id", "version": "1", "capable": true, "mem_total": 0, "mem_available": 0, "working": 0,
        "cpu_pct": null, "repos": [], "clone_dir": null}).to_string();
    let app = axum::Router::new()
        .route("/api/placement/facts", get(move || { let facts = facts.clone(); async move { ([(CONTENT_TYPE, "application/json")], facts) } }))
        .route("/api/sessions", post(move |body: axum::body::Bytes| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
                ([(CONTENT_TYPE, "application/json")], json!({"name": "filha", "cwd": "/home/lab", "provider": "claude"}).to_string())
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({"lab": {"base_url": format!("http://{addr}"), "token": "tok-lab"}}));
    let s = scene_tuned(false, Some(peers), false, "", Share::Absent, isolated_accounts).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    // A pasta pessoal daqui vira a de lá.
    let result = mcp.call("new_session", json!({"nome": "filha", "cwd": s.home, "machine": "lab", "provider": "claude", "inherit": false})).await;
    assert!(!failed(&result), "{result}");
    assert_eq!(result["structuredContent"]["target"], "lab::filha", "{result}");
    let sent = seen.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((&sent[0]["machine"], &sent[0]["cwd"], &sent[0]["provider"]), (&json!("lab-id"), &json!("~"), &json!("claude")), "{}", sent[0]);
    assert!(sent[0].get("creator").is_none() && sent[0].get("inherit").is_none(), "lá a criadora não existe: {}", sent[0]);
    // O id que ela informa (o que a sugestão e as mensagens citam) também abre lá, pela chave daqui.
    let by_id = mcp.call("new_session", json!({"nome": "filha2", "cwd": s.home, "machine": "lab-id", "provider": "claude", "inherit": false})).await;
    assert!(!failed(&by_id), "{by_id}");
    assert_eq!(by_id["structuredContent"]["target"], "lab::filha", "{by_id}");
    assert_eq!(seen.lock().unwrap().get(1).map(|b| b["machine"].clone()), Some(json!("lab-id")));
    // Com a criadora (`beta`, a do pane), só ela é lida aqui: o nome em uso nesta máquina (o tmux falso diz que todo
    // nome existe) é assunto de lá e não recusa a abertura.
    let inherited = mcp.call("new_session", json!({"nome": "s0", "cwd": s.home, "machine": "lab", "provider": "claude"})).await;
    assert!(!failed(&inherited), "{inherited}");
    assert_eq!(seen.lock().unwrap().get(2).map(|b| b["name"].clone()), Some(json!("s0")));
    let both = mcp.call("new_session", json!({"nome": "lab::x", "machine": "lab"})).await;
    assert!(failed(&both) && first_text(&both).contains("não os dois"), "{both}");
    // Nem chave do `peers.json` nem id informado: recusa clara, nada aberto.
    let unknown = mcp.call("new_session", json!({"nome": "outra", "cwd": s.home, "machine": "nada", "provider": "claude", "inherit": false})).await;
    assert!(failed(&unknown) && first_text(&unknown).starts_with("placement_machine_unknown:"), "{unknown}");
    assert_eq!(seen.lock().unwrap().len(), 3);
}

/// A pasta fica reservada para a outra máquina só quando lá confirmou a abertura: a recusada não prende a próxima.
#[tokio::test(flavor = "multi_thread")]
async fn placement_reserves_the_folder_only_after_the_other_machine_opens() {
    use axum::http::{StatusCode, header::CONTENT_TYPE};
    use axum::routing::{get, post};
    use std::sync::atomic::{AtomicBool, Ordering};
    let facts = json!({"server_id": "lab-id", "version": "1", "capable": true, "mem_total": 0, "mem_available": 0, "working": 0,
        "cpu_pct": null, "repos": [{"project": "git:github.com/a/b", "root": "/lab/b"}], "clone_dir": null}).to_string();
    let refuse = Arc::new(AtomicBool::new(true));
    let gate = refuse.clone();
    let app = axum::Router::new()
        .route("/api/placement/facts", get(move || { let facts = facts.clone(); async move { ([(CONTENT_TYPE, "application/json")], facts) } }))
        .route("/api/sessions", post(move || {
            let refused = gate.swap(false, Ordering::SeqCst);
            async move {
                if refused { return (StatusCode::CONFLICT, [(CONTENT_TYPE, "application/json")], json!({"detail": {"code": "erro_x", "msg": "não"}}).to_string()) }
                (StatusCode::OK, [(CONTENT_TYPE, "application/json")], json!({"name": "filha", "cwd": "/lab/b", "provider": "claude"}).to_string())
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({"lab": {"base_url": format!("http://{addr}"), "token": "tok-lab"}}));
    let s = scene_tuned(false, Some(peers), false, "", Share::Absent, isolated_accounts).await;
    let repo = s.home.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [&["init", "-q", "-b", "main"][..], &["remote", "add", "origin", "https://github.com/a/b"],
                 &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "um"]] {
        let out = std::process::Command::new("git").arg("-C").arg(&repo).args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
    let root = repo.to_string_lossy().into_owned();
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;
    let open = json!({"nome": "filha", "cwd": root, "machine": "lab", "provider": "claude", "inherit": false});
    let refused = mcp.call("new_session", open.clone()).await;
    assert!(failed(&refused), "{refused}");
    assert_eq!(s.state.placement_reservations.lookup(&root), None, "lá recusou: a pasta não fica presa a lá");
    let opened = mcp.call("new_session", open).await;
    assert!(!failed(&opened), "{opened}");
    assert_eq!(s.state.placement_reservations.lookup(&root).as_deref(), Some("lab-id"));
}

/// As contas e as regras do balanceamento na pasta pessoal da cena, nunca na de quem roda o teste.
fn isolated_accounts(state: &mut AppState) {
    use hangar_server::accounts::{AccountService, environment::AccountEnvironment};
    state.hangar_dir = state.origins_home.join(".hangar");
    state.accounts = AccountService::new(AccountEnvironment::for_home(&state.origins_home));
    state.search = hangar_server::search::Index::for_accounts(
        hangar_server::search_host::agents(&state.accounts.env),
        &state.hangar_dir.join("search"),
        Arc::new(|_, _| {}),
        Default::default(),
    );
}

/// A abertura de sessão na pasta pessoal da cena e num multiplexador falso, nunca no tmux de quem roda o teste.
fn pinned_open(state: &mut AppState) {
    use hangar_server::accounts::environment::AccountEnvironment;
    use hangar_server::session_open::{server::TerminalEnvCache, terminal::TerminalEnv};
    let home = state.origins_home.clone();
    let tmux = home.join("tmux-fake");
    std::fs::create_dir_all(&home).unwrap();
    crate::write_executable(&tmux, "#!/bin/sh\ncase \"$1\" in has-session|list-panes|list-sessions) echo \"no server running on /tmp/fake\" >&2; exit 1;; esac\nexit 0\n");
    let path = std::env::var("PATH").unwrap_or_default();
    let env = AccountEnvironment::from_map([("HOME".into(), home.display().to_string()), ("USERPROFILE".into(), home.display().to_string()), ("PATH".into(), path)].into());
    let terminal = TerminalEnv { windows: false, program: tmux.display().to_string(), display: Vec::new(), server_config_dir: None,
        default_config_dir: home.join(".claude"), birth: Duration::ZERO };
    state.terminal_env = Arc::new(TerminalEnvCache::pinned(env, terminal));
}

/// A sugestão da tela escolhe sem abrir: a pasta pessoal fica nesta máquina pela carga, e a pasta sem git, por
/// existir só aqui, com o motivo em texto.
#[tokio::test(flavor = "multi_thread")]
async fn placement_suggest_chooses_without_opening() {
    let s = scene_tuned(false, None, false, "", Share::Absent, isolated_accounts).await;
    // Limites folgados: a carga é a da máquina que roda o teste.
    write_json(&s.home.join(".hangar/placement.json"), json!({"limits": {"mem_free_pct": 0, "working": 1000, "open": 1000, "cpu_pct": 100}}));
    std::fs::create_dir_all(s.home.join("plain")).unwrap();
    let url = format!("http://{}/api/placement/suggest", s.addr);
    let suggest = |cwd: PathBuf| { let url = url.clone(); async move {
        let resp = client().post(&url).bearer_auth(OWNER).json(&json!({"cwd": cwd})).send().await.unwrap();
        assert_eq!(resp.status(), 200);
        resp.json::<Value>().await.unwrap()
    } };
    let body = suggest(s.home.clone()).await;
    assert_eq!(body["server"], json!(s.state.current_server_id()), "{body}");
    // Processador acima de 100% da carga média também tira a local; sem outra máquina, fica nela do mesmo jeito.
    assert!(matches!(body["reason"]["code"].as_str(), Some("local_within_limits" | "no_candidate")), "{body}");
    assert!(body["text"].as_str().is_some_and(|t| !t.is_empty()), "{body}");
    let plain = suggest(s.home.join("plain")).await;
    assert_eq!((&plain["server"], &plain["reason"]["code"]), (&json!(s.state.current_server_id()), &json!("plain_dir")), "{plain}");
    let bad = client().post(&url).bearer_auth(OWNER).body("{}").send().await.unwrap();
    assert_eq!(bad.status(), 422);
    let anonymous = client().post(&url).json(&json!({"cwd": "/tmp"})).send().await.unwrap();
    assert!(matches!(anonymous.status().as_u16(), 401 | 403), "só o dono: {}", anonymous.status());
}

/// `account_order` acha as contas pelo nome, grava a ordem do agente e avisa da que está desligada da troca automática;
/// lista vazia volta ao automático, e nome desconhecido não grava nada.
#[tokio::test(flavor = "multi_thread")]
async fn account_order_saves_the_named_accounts_and_clears_with_an_empty_list() {
    use axum::routing::{get, put};
    let answer = |body: Value| hangar_core::http::json_response(axum::http::StatusCode::OK, body);
    let saved: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = saved.clone();
    let app = axum::Router::new()
        .route("/api/credenciais", get(move || async move { answer(json!([
            {"id": "claude:/h/.claude", "nome": "Pessoal", "nome_natural": "padrão", "ativa": true},
            {"id": "claude:/h/.claude-b", "nome": "Trabalho", "nome_natural": "b", "ativa": false},
            {"id": "codex:/h/.codex", "nome": "Trabalho", "codex_account": "default", "ativa": true}])) }))
        .route("/api/limit-switch/config", get(move || async move { answer(json!({"disabled_accounts": ["claude:/h/.claude-b"]})) }))
        .route("/api/accounts/order", put(move |raw: String| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(serde_json::from_str(&raw).unwrap());
                answer(json!({}))
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({"lab": {"base_url": format!("http://{addr}"), "token": "tok-lab"}}));
    let s = scene_tuned(false, Some(peers), false, "", Share::Absent, isolated_accounts).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%7")]).await;

    let placed = mcp.call("account_order", json!({"provider": "claude", "accounts": ["trabalho", "default"], "machine": "lab"})).await;
    assert!(!failed(&placed), "{placed}");
    let content = &placed["structuredContent"];
    assert_eq!((&content["order"], &content["switched_off"]), (&json!(["Trabalho", "Pessoal"]), &json!(["Trabalho"])));

    let unknown = mcp.call("account_order", json!({"provider": "claude", "accounts": ["outra"], "machine": "lab"})).await;
    assert!(failed(&unknown), "{unknown}");
    let cleared = mcp.call("account_order", json!({"provider": "codex", "accounts": [], "machine": "lab"})).await;
    assert_eq!(cleared["structuredContent"]["automatic"], true, "{cleared}");
    assert_eq!(*saved.lock().unwrap(), [
        json!({"provider": "claude", "accounts": ["claude:/h/.claude-b", "claude:/h/.claude"]}),
        json!({"provider": "codex", "accounts": []})]);
    server.abort();
}

/// Frota no MCP (#812): `machines` lista peers + repos + perfil, `sessions` agrega todas as máquinas
/// online com `target`/`description`/`branch`, `who_am_i` devolve identidade/frota só ao dono, e apelidos
/// humanos (`"workstation 2"`) resolvem para o peer em `sessions`, `send` e `new_session`.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_machines_sessions_and_alias_resolution() {
    use axum::routing::{get, post};

    let received_inputs: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let received_opens: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let inputs_ref = received_inputs.clone();
    let opens_ref = received_opens.clone();

    let peer_app = axum::Router::new()
        .route("/api/placement/facts", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!({
                "server_id": "workstation-02",
                "version": "1.0.0",
                "capable": true,
                "mem_total": 17179869184u64,
                "mem_available": 8589934592u64,
                "working": 1,
                "open": 2,
                "cpu_pct": 12.5,
                "repos": [{"project": "git:github.com/acme/acme-api", "root": "C:\\Projects\\acme-api"}],
                "clone_dir": "C:\\Projects",
                "os": "windows",
                "arch": "x86_64",
                "profile": {"label": "Workstation 2", "aliases": ["pc trabalho"], "notes": "Windows build server com GPU"},
                "services": [{"name": "api-svc", "cwd": "C:\\Projects\\api-svc", "port": 8116}],
                "providers": ["claude", "codex"],
                "capabilities": {"desktop": true, "whatsapp": false, "vault_owner": false}
            }))
        }))
        .route("/api/sessions", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                {
                    "name": "task-101",
                    "state": "idle",
                    "cwd": "C:\\Projects\\acme-api",
                    "branch": "feat/task-101",
                    "description": "Ajuste tela api",
                    "provider": "claude",
                    "headless": true
                }
            ]))
        }).post(move |raw: String| {
            let opens_ref = opens_ref.clone();
            async move {
                let body: Value = serde_json::from_str(&raw).unwrap();
                opens_ref.lock().unwrap().push(body.clone());
                hangar_core::http::json_response(axum::http::StatusCode::OK, json!({
                    "name": body["name"],
                    "cwd": body["cwd"],
                    "provider": "claude",
                    "headless": true
                }))
            }
        }))
        .route("/api/sessions/{name}/input", post(move |axum::extract::Path(name): axum::extract::Path<String>, raw: String| {
            let inputs_ref = inputs_ref.clone();
            async move {
                let body: Value = serde_json::from_str(&raw).unwrap();
                inputs_ref.lock().unwrap().push((name, body));
                hangar_core::http::json_response(axum::http::StatusCode::OK, json!({"ok": true}))
            }
        }));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, peer_app).await.unwrap(); });

    let (_dir, peers) = peer_client(json!({
        "workstation-02": {"base_url": format!("http://{peer_addr}"), "token": "tok-workstation"}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Absent, isolated_accounts).await;

    // 1. Perfil local: GET vazio -> PUT -> GET persistido.
    let profile_url = format!("http://{}/api/machine/profile", s.addr);
    let initial = client().get(&profile_url).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(initial.status(), 200);
    let put = client().put(&profile_url).bearer_auth(OWNER)
        .json(&json!({"label": "Notebook principal", "aliases": ["note"], "notes": "Linux dev"}))
        .send().await.unwrap();
    assert_eq!(put.status(), 200);
    let saved: Value = put.json().await.unwrap();
    assert_eq!(saved["label"], "Notebook principal");

    // 2. GET /api/fleet retorna local + workstation-02 com perfil, repos e serviços.
    let fleet_resp = client().get(format!("http://{}/api/fleet?refresh=1", s.addr))
        .bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(fleet_resp.status(), 200);
    let fleet_body: Value = fleet_resp.json().await.unwrap();
    assert_eq!(fleet_body["machines"].as_array().unwrap().len(), 2, "{fleet_body}");

    // 3. MCP `machines` + filtro por repo e apelido.
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    let all_machines = mcp.call("machines", json!({"refresh": true})).await;
    assert!(!failed(&all_machines), "{all_machines}");
    let sc = &all_machines["structuredContent"];
    assert_eq!(sc["total"], 2, "{sc}");
    let filtered = mcp.call("machines", json!({"query": "acme-api"})).await;
    let found = filtered["structuredContent"]["machines"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{filtered}");
    assert_eq!(found[0]["id"], "workstation-02");
    assert_eq!(found[0]["os"], "windows");

    // 4. MCP `who_am_i` traz server_id, os, label e resumo da frota para o dono.
    let me = mcp.call("who_am_i", json!({})).await;
    assert!(!failed(&me), "{me}");
    let me_sc = &me["structuredContent"];
    assert_eq!(me_sc["server_id"], "laptop-main");
    assert_eq!(me_sc["label"], "Notebook principal");
    assert!(me_sc["fleet"].as_str().unwrap_or_default().contains("workstation-02"), "{me_sc}");

    // 5. MCP `sessions`: padrão traz local + remoto com target/server/description/branch; filtros funcionam.
    let all_sessions = mcp.call("sessions", json!({})).await;
    assert!(!failed(&all_sessions), "{all_sessions}");
    let rows = all_sessions["structuredContent"]["result"].as_array().unwrap();
    let remote = rows.iter().find(|r| r["target"] == "workstation-02::task-101").expect("sessão remota na lista");
    assert_eq!(remote["server"], "workstation-02");
    assert_eq!(remote["description"], "Ajuste tela api");
    assert_eq!(remote["branch"], "feat/task-101");
    assert!(rows.iter().any(|r| r["name"] == "s0" && r["voce"] == true), "{rows:?}");

    let local_only = mcp.call("sessions", json!({"all_machines": false})).await;
    let local_rows = local_only["structuredContent"]["result"].as_array().unwrap();
    assert!(local_rows.iter().all(|r| r["server"] != "workstation-02"), "{local_rows:?}");

    let by_alias = mcp.call("sessions", json!({"machine": "workstation 2"})).await;
    assert!(!failed(&by_alias), "{by_alias}");
    let alias_rows = by_alias["structuredContent"]["result"].as_array().unwrap();
    assert_eq!(alias_rows.len(), 1);
    assert_eq!(alias_rows[0]["target"], "workstation-02::task-101");

    // 6. MCP `send` resolve apelido `"workstation 2::task-101"` -> `workstation-02`.
    let sent = mcp.call("send", json!({"alvo": "workstation 2::task-101", "texto": "confere o build"})).await;
    assert!(!failed(&sent), "{sent}");
    let delivered = received_inputs.lock().unwrap().clone();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].0, "task-101");
    assert!(delivered[0].1["text"].as_str().unwrap().contains("laptop-main::s0"));

    // 7. MCP `new_session` com apelido `"workstation 2::nova"` e `cwd: "acme-api"` traduz para `C:\Projects\acme-api`.
    let opened = mcp.call("new_session", json!({"nome": "workstation 2::nova", "cwd": "acme-api"})).await;
    assert!(!failed(&opened), "{opened}");
    let opens = received_opens.lock().unwrap().clone();
    assert_eq!(opens.len(), 1, "{opens:?}");
    assert_eq!(opens[0]["cwd"], "C:\\Projects\\acme-api");
    assert_eq!(opens[0]["name"], "nova");

    // 8. MCP `new_session` via `machine: "workstation 2"` + `cwd: "acme-api"` (caminho placement/suggest)
    // resolve o repositório no destino sem corromper o caminho Windows no host Linux.
    let placed = mcp.call("new_session", json!({"nome": "filha-win", "machine": "workstation 2", "cwd": "acme-api"})).await;
    assert!(!failed(&placed), "{placed}");
    let opens = received_opens.lock().unwrap().clone();
    assert_eq!(opens.len(), 2, "{opens:?}");
    assert_eq!(opens[1]["name"], "filha-win");
    assert_eq!(opens[1]["cwd"], "C:\\Projects\\acme-api");
    assert_eq!(opens[1]["machine"], "workstation-02");
    assert_eq!(opens[1]["placed"], true);

    // Repositório curto inexistente no destino recusa claramente com `placement_repo_not_found`.
    let missing_repo = mcp.call("new_session", json!({"nome": "filha-sumida", "machine": "workstation 2", "cwd": "repo-que-nao-existe"})).await;
    assert!(failed(&missing_repo), "{missing_repo}");
    assert!(first_text(&missing_repo).contains("placement_repo_not_found"), "{missing_repo}");

    // 9. Apelido local em `send` (`note::s0`) cai no roteamento local e aciona a recusa de self_target.
    let self_alias = mcp.call("send", json!({"alvo": "note::s0", "texto": "oi"})).await;
    assert!(failed(&self_alias), "{self_alias}");
    assert!(first_text(&self_alias).contains("é esta sessão"), "{self_alias}");
}

/// `GET /api/fleet/sessions`: esta máquina e cada PC com as linhas como vieram, o que não responde à vista com o motivo,
/// e pedidos juntos numa leitura só. A página do assistente lê com a credencial de aparelho, de outra origem.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_sessions_route_joins_every_machine_and_shares_one_read() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let rows = json!([{"name": "task-101", "state": "idle", "cwd": "C:\\Work", "provider": "claude", "so_de_la": {"n": 1}}]);
    let calls = Arc::new(AtomicUsize::new(0));
    let (served, seen) = (rows.clone(), calls.clone());
    let peer_app = axum::Router::new().route("/api/sessions", axum::routing::get(move || {
        seen.fetch_add(1, Ordering::SeqCst);
        let served = served.clone();
        async move { hangar_core::http::json_response(axum::http::StatusCode::OK, served) }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, peer_app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({
        "lab": {"base_url": format!("http://{peer_addr}"), "token": "tok-lab"},
        "off": {"base_url": "http://127.0.0.1:1", "token": "tok-off"},
        "skipped": {"base_url": format!("http://{peer_addr}"), "token": "tok-skipped", "enabled": false}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Absent, |state| {
        isolated_accounts(state);
        state.connect_devices = Arc::new(hangar_server::connect::devices::Store::new(state.origins_home.join("connect"), None));
    }).await;

    let (first, second) = tokio::join!(s.state.fleet.sessions(&s.state), s.state.fleet.sessions(&s.state));
    assert_eq!(first, second);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "dois pedidos juntos leem cada PC uma vez");

    let url = format!("http://{}/api/fleet/sessions", s.addr);
    let read = |token: String| client().get(&url).bearer_auth(token).header("origin", "https://assistente.example").send();
    let (_, device) = s.state.connect_devices.enroll("assistente").unwrap();
    let answer = read(device).await.unwrap();
    assert_eq!(answer.status(), 200);
    assert_eq!(answer.headers()["access-control-allow-origin"], "*");
    let text = answer.text().await.unwrap();
    assert!(!text.contains("tok-lab") && !text.contains("tok-off"), "token de PC na resposta");
    let body: Value = serde_json::from_str(&text).unwrap();
    let machines = body["machines"].as_array().unwrap();
    assert_eq!(machines.iter().map(|m| m["id"].as_str().unwrap()).collect::<Vec<_>>(), ["laptop-main", "lab", "off"]);

    let own: Value = client().get(format!("http://{}/api/sessions", s.addr)).bearer_auth(OWNER).send().await.unwrap().json().await.unwrap();
    let names = |rows: &Value| rows.as_array().unwrap().iter().map(|r| r["name"].clone()).collect::<Vec<_>>();
    assert_eq!((&machines[0]["this_machine"], &machines[0]["online"]), (&json!(true), &json!(true)));
    assert!(!names(&own).is_empty());
    assert_eq!(names(&machines[0]["sessions"]), names(&own));
    assert_eq!((&machines[1]["this_machine"], &machines[1]["online"], &machines[1]["sessions"]), (&json!(false), &json!(true), &rows));
    assert!(machines[1].get("error").is_none(), "{}", machines[1]);
    assert_eq!((&machines[2]["online"], &machines[2]["sessions"]), (&json!(false), &json!([])));
    assert!(machines[2]["error"].as_str().is_some_and(|e| !e.is_empty()), "{}", machines[2]);

    let stranger = read("errado".into()).await.unwrap();
    assert_eq!(stranger.status(), 401);
    assert_eq!(stranger.headers()["access-control-allow-origin"], "*", "a página lê o motivo da recusa");
    server.abort();
}

/// Escrever e ler numa sessão de outro PC: vai e volta como veio, sem a credencial de ninguém; ação fora da lista e PC
/// desconhecido não saem daqui.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_sessions_route_relays_replies_and_history_as_they_came() {
    use axum::http::{HeaderMap, Method, StatusCode, Uri};
    let seen: Arc<Mutex<Vec<(String, String, String, Value)>>> = Arc::default();
    let log = seen.clone();
    let refusal = json!({"detail": {"code": "erro_interacao_desatualizada", "params": {"n": 1}, "msg": "mudou"}});
    let refused = refusal.clone();
    let peer_app = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap, body: String| {
        let (log, refused) = (log.clone(), refused.clone());
        async move {
            let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            let origin = ["x-hangar-message-source", "x-hangar-client", "x-hangar-machine", "x-hangar-notice"].map(header).join("/");
            log.lock().unwrap().push((format!("{method} {uri}"), header("authorization"), origin,
                serde_json::from_str(&body).unwrap_or(Value::Null)));
            let (status, answer) = match uri.path().rsplit('/').next() {
                Some("input") => (StatusCode::ACCEPTED, json!({"ok": true, "queue_id": "q1"})),
                Some("answer") => (StatusCode::CONFLICT, refused),
                Some("history") => {
                    let mut page = hangar_core::http::json_response(StatusCode::OK, json!([{"kind": "user_msg", "id": "u1", "text": "oi"}]));
                    page.headers_mut().insert("x-hangar-history-page", "before".parse().unwrap());
                    return page;
                }
                _ => (StatusCode::OK, json!({"ok": true})),
            };
            hangar_core::http::json_response(status, answer)
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, peer_app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({
        "lab": {"base_url": format!("http://{peer_addr}"), "token": "tok-lab"},
        "skipped": {"base_url": format!("http://{peer_addr}"), "token": "tok-skipped", "enabled": false}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Absent, |state| {
        isolated_accounts(state);
        state.connect_devices = Arc::new(hangar_server::connect::devices::Store::new(state.origins_home.join("connect"), None));
    }).await;
    let (_, device) = s.state.connect_devices.enroll("assistente").unwrap();
    let ask = |method: Method, path: &str, body: Option<Value>| {
        let request = client().request(method, format!("http://{}/api/fleet/sessions/{path}", s.addr)).bearer_auth(&device)
            .header("origin", "https://assistente.example").header("x-hangar-message-source", "person")
            .header("x-hangar-client", "ios").header("x-hangar-machine", "notebook").header("x-hangar-notice", "1");
        let request = match body { Some(body) => request.header("content-type", "application/json").body(body.to_string()), None => request };
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.headers()["access-control-allow-origin"], "*");
            if response.url().path().ends_with("/history") && response.status() == 200 {
                assert_eq!(response.headers()["x-hangar-history-page"], "before", "sem ele, quem lê não sabe se o corte foi entendido");
                assert_eq!(response.headers()["access-control-expose-headers"], "ETag, X-Hangar-History-Page");
            }
            let (status, text) = (response.status().as_u16(), response.text().await.unwrap());
            assert!(!text.contains("tok-lab") && !text.contains("tok-skipped"), "token de PC na resposta");
            (status, serde_json::from_str::<Value>(&text).unwrap())
        }
    };

    // O nome com espaço, acento e `?` chega inteiro, sem abrir outro caminho lá.
    let message = json!({"text": "segue", "steer": false, "so_da_pagina": [1, 2]});
    assert_eq!(ask(Method::POST, "lab/caf%C3%A9%20%3F/input", Some(message.clone())).await, (202, json!({"ok": true, "queue_id": "q1"})));
    assert_eq!(ask(Method::POST, "lab/s1/select", Some(json!({"option": 1}))).await, (200, json!({"ok": true})));
    assert_eq!(ask(Method::POST, "lab/s1/answer", Some(json!({"interaction_id": "i1"}))).await, (409, refusal));
    assert_eq!(ask(Method::GET, "lab/s1/history?limit=20&lite=1&token=segredo&before=u9", None).await,
        (200, json!([{"kind": "user_msg", "id": "u1", "text": "oi"}])));
    let call = |line: &str, origin: &str, body: Value| (line.to_owned(), "Bearer tok-lab".to_owned(), origin.to_owned(), body);
    let expected = vec![
        call("POST /api/sessions/caf%C3%A9%20%3F/input", "person/ios/notebook/", message),
        call("POST /api/sessions/s1/select", "person/ios/notebook/", json!({"option": 1})),
        call("POST /api/sessions/s1/answer", "person/ios/notebook/", json!({"interaction_id": "i1"})),
        call("GET /api/sessions/s1/history?limit=20&lite=1&before=u9", "///", Value::Null),
    ];
    assert_eq!(*seen.lock().unwrap(), expected);

    for (method, path) in [(Method::POST, "lab/s1/interrupt"), (Method::POST, "lab/s1/history"), (Method::GET, "lab/s1/input")] {
        let outside = ask(method, path, Some(json!({}))).await;
        assert_eq!(outside.0, 404, "{path}: {}", outside.1);
    }
    for machine in ["ninguem", "skipped", "laptop-main"] {
        let (status, body) = ask(Method::POST, &format!("{machine}/s0/input"), Some(json!({"text": "oi"}))).await;
        assert_eq!((status, &body["detail"]["code"]), (404, &json!("fleet_machine_unknown")), "{machine}: {body}");
    }
    assert_eq!(*seen.lock().unwrap(), expected, "nada disso chega ao outro PC");
    server.abort();
}

/// O arquivo de uma sessão de outro PC chega com o trecho pedido e a política dele; a credencial da página e o `root` ficam aqui, e
/// página sem política própria roda isolada desta origem.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_file_route_streams_the_file_of_another_machine() {
    use axum::http::{HeaderMap, StatusCode, Uri};
    use axum::response::IntoResponse;
    let seen: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let log = seen.clone();
    let peer_app = axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        let log = log.clone();
        async move {
            let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            log.lock().unwrap().push((uri.to_string(), header("authorization"), header("range")));
            match uri.path() {
                "/api/sessions/s1/file" if headers.contains_key("if-none-match") => (StatusCode::NOT_MODIFIED, [("etag", "\"v1\"")]).into_response(),
                "/api/sessions/s1/file" => (StatusCode::PARTIAL_CONTENT, [("content-type", "video/mp4"), ("content-range", "bytes 0-3/9"),
                    ("etag", "\"v1\""), ("x-content-type-options", "nosniff"), ("x-interno", "lab")], vec![0u8, 159, 146, 150]).into_response(),
                "/api/sessions/portal/file" => ([("content-type", "text/html"), ("x-content-type-options", "nosniff")], "<html>entre na rede</html>").into_response(),
                _ => hangar_core::http::json_response(StatusCode::FORBIDDEN,
                    json!({"detail": {"code": "erro_arquivo_nao_citado", "params": {}, "msg": "não citado"}})),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, peer_app).await.unwrap() });
    let (_dir, peers) = peer_client(json!({
        "lab": {"base_url": format!("http://{peer_addr}"), "token": "tok-lab"},
        "off": {"base_url": "http://127.0.0.1:1", "token": "tok-off"}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Absent, isolated_accounts).await;
    let ask = |path: &str| {
        let request = client().get(format!("http://{}/api/fleet/sessions/{path}", s.addr)).bearer_auth(OWNER)
            .header("origin", "https://assistente.example").header("range", "bytes=0-3");
        async move { request.send().await.unwrap() }
    };

    let file = ask("lab/s1/file?path=%2Fv%2Fa%20b.mp4&w=480&root=1&token=segredo").await;
    assert_eq!(file.status(), 206);
    let headers = file.headers().clone();
    for (name, value) in [("access-control-allow-origin", "*"), ("content-type", "video/mp4"), ("content-range", "bytes 0-3/9"), ("etag", "\"v1\"")] {
        assert_eq!(headers[name], value, "{name}");
    }
    assert!(!headers.contains_key("x-interno"));
    assert_eq!(file.bytes().await.unwrap().as_ref(), [0u8, 159, 146, 150]);
    assert_eq!(*seen.lock().unwrap(),
        [("/api/sessions/s1/file?path=%2Fv%2Fa+b.mp4&w=480".to_owned(), "Bearer tok-lab".to_owned(), "bytes=0-3".to_owned())]);

    let portal = ask("lab/portal/file?path=%2Fa.html").await;
    assert_eq!(portal.headers()["content-security-policy"], "sandbox allow-scripts allow-popups");
    let kept = client().get(format!("http://{}/api/fleet/sessions/lab/s1/file?path=%2Fa.html", s.addr)).bearer_auth(OWNER)
        .header("if-none-match", "\"v1\"").send().await.unwrap();
    assert_eq!((kept.status().as_u16(), &kept.headers()["etag"]), (304, &reqwest::header::HeaderValue::from_static("\"v1\"")));
    assert!(!kept.headers().contains_key("content-security-policy"), "o 304 mudaria a cópia que o navegador já tem");
    for (path, status, code) in [("lab/outra/file?path=%2Fa", 403, "erro_arquivo_nao_citado"), ("off/s1/file?path=%2Fa", 502, "fleet_machine_unreachable")] {
        let refused = ask(path).await;
        assert_eq!(refused.status(), status, "{path}");
        assert_eq!(refused.json::<Value>().await.unwrap()["detail"]["code"], code, "{path}");
    }
    server.abort();
}

/// Falha no caminho: só a conexão que não abriu, a credencial recusada ou a recusa de antes da escrita dizem "nada chegou"; a
/// que caiu depois do envio, ou que lá pode ter gravado, é incerta e não se repete.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_sessions_route_never_repeats_a_reply_that_may_have_arrived() {
    use axum::http::StatusCode;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::AsyncReadExt;
    let dropping = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dropping_addr = dropping.local_addr().unwrap();
    let arrived = Arc::new(AtomicUsize::new(0));
    let count = arrived.clone();
    let cut = tokio::spawn(async move {
        while let Ok((mut socket, _)) = dropping.accept().await {
            if socket.read(&mut [0u8; 4096]).await.is_ok_and(|read| read > 0) { count.fetch_add(1, Ordering::SeqCst); }
        }
    });
    let answering = axum::Router::new()
        .route("/api/sessions/recusa/input", axum::routing::post(|| async {
            hangar_core::http::json_response(StatusCode::UNAUTHORIZED, json!({"detail": {"code": "erro_nao_autorizado", "params": {}, "msg": "unauthorized"}}))
        }))
        .route("/api/sessions/proxy/input", axum::routing::post(|| async { (StatusCode::BAD_GATEWAY, "<html>bad gateway</html>") }))
        .route("/api/sessions/portal/input", axum::routing::post(|| async { "<html>entre na rede</html>" }))
        // `{status}-{code}` no nome da sessão: a recusa que ela dá.
        .route("/api/sessions/{name}/{action}", axum::routing::post(|axum::extract::Path((name, _)): axum::extract::Path<(String, String)>| async move {
            let (status, code) = name.split_once('-').unwrap();
            let detail = match code {
                "server_starting" => json!(code),
                "auth_store_unavailable" => json!({"error_code": code, "message": "autenticação indisponível"}),
                "" => json!(""),
                code => json!({"code": code, "params": {}, "msg": "x"}),
            };
            hangar_core::http::json_response(StatusCode::from_u16(status.parse().unwrap()).unwrap(), json!({"detail": detail}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let answering_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, answering).await.unwrap() });
    let (_dir, peers) = peer_client(json!({
        "off": {"base_url": "http://127.0.0.1:1", "token": "tok-off"},
        "cut": {"base_url": format!("http://{dropping_addr}"), "token": "tok-cut"},
        "lab": {"base_url": format!("http://{answering_addr}"), "token": "tok-lab"}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Absent, isolated_accounts).await;
    let send = |path: &str| {
        let request = client().post(format!("http://{}/api/fleet/sessions/{path}", s.addr)).bearer_auth(OWNER)
            .header("content-type", "application/json").body(json!({"text": "segue"}).to_string());
        async move {
            let response = request.send().await.unwrap();
            let (status, text) = (response.status().as_u16(), response.text().await.unwrap());
            assert!(!text.contains("tok-"), "token de PC na resposta");
            let body: Value = serde_json::from_str(&text).unwrap();
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            (status, text(&body["detail"]["code"]), text(&body["detail"]["params"]["code"]))
        }
    };
    let refusal = |status: u16, code: &str, cause: &str| (status, code.to_owned(), cause.to_owned());
    let unreachable = |cause: &str| refusal(502, "fleet_machine_unreachable", cause);
    let uncertain = |cause: &str| refusal(504, "fleet_delivery_uncertain", cause);
    assert_eq!(send("off/s1/input").await, unreachable(""));
    assert_eq!(send("lab/recusa/input").await, unreachable("erro_nao_autorizado"), "a credencial recusada lá não é a da página");
    assert_eq!(send("lab/429-erro_muitas_tentativas/input").await, unreachable("erro_muitas_tentativas"), "nem o bloqueio por repeti-la");
    assert_eq!(send("lab/503-server_starting/input").await, unreachable(""));
    assert_eq!(send("lab/503-auth_store_unavailable/answer").await, unreachable(""));
    assert_eq!(send("lab/503-runtime_unhealthy/input").await, refusal(503, "runtime_unhealthy", ""), "recusa de antes da escrita vem como é");
    assert_eq!(send("lab/409-erro_plano_fora_da_tela/select").await, refusal(409, "erro_plano_fora_da_tela", ""));
    assert_eq!(send("lab/proxy/input").await, uncertain(""));
    assert_eq!(send("lab/portal/input").await, uncertain(""), "200 que não é do Hangar não é entrega");
    assert_eq!(send("lab/408-/input").await, uncertain(""));
    for (path, code) in [("503-queue_io/input", "queue_io"), ("503-runtime_reply_lost/input", "runtime_reply_lost"),
        ("502-erro_envio_falhou/answer", "erro_envio_falhou"), ("409-erro_sem_confirmacao_resposta/select", "erro_sem_confirmacao_resposta")] {
        assert_eq!(send(&format!("lab/{path}")).await, uncertain(code), "{path}");
    }
    assert_eq!(send("cut/s1/input").await, uncertain(""));
    assert_eq!(arrived.load(Ordering::SeqCst), 1, "a mensagem que pode ter chegado sai uma vez só");
    let history = client().get(format!("http://{}/api/fleet/sessions/cut/s1/history?limit=5", s.addr)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(history.status(), 502, "leitura se pode pedir de novo");
    cut.abort();
    server.abort();
}

/// Sessão compartilhada (convite ativo) nunca vê a frota do dono em `machines`, `who_am_i` ou `sessions`.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_mcp_tools_enforce_shared_session_guard() {
    use axum::routing::get;

    let peer_app = axum::Router::new()
        .route("/api/placement/facts", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!({
                "server_id": "workstation-02",
                "version": "1.0.0",
                "capable": true,
                "mem_total": 16_000_000_000u64,
                "mem_available": 8_000_000_000u64,
                "working": 0,
                "open": 1,
                "repos": [],
                "os": "windows"
            }))
        }))
        .route("/api/sessions", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                {"name": "privada-remota", "state": "idle", "cwd": "C:\\Work", "provider": "claude", "headless": true}
            ]))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, peer_app).await.unwrap(); });

    let (_dir, peers) = peer_client(json!({
        "workstation-02": {"base_url": format!("http://{peer_addr}"), "token": "tok-ws"}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Store, isolated_accounts).await;
    let _ = s.state.fleet.refresh(&s.state).await;

    // Compartilha `s0` com um convite ativo.
    s.state.share.as_ref().unwrap().store.create("s0", None, hangar_server::share::store::Kind::Share, false).unwrap();

    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;

    // 1. `machines` recusa com `fleet_shared_session`.
    let m = mcp.call("machines", json!({})).await;
    assert!(failed(&m) && first_text(&m).starts_with("fleet_shared_session:"), "{m}");

    // 2. `who_am_i` omite `server_id`, `os`, `arch`, `label`, `notes` e `fleet`.
    let w = mcp.call("who_am_i", json!({})).await;
    assert!(!failed(&w), "{w}");
    let wsc = &w["structuredContent"];
    assert_eq!(wsc["name"], "s0");
    assert!(wsc.get("server_id").is_none() && wsc.get("fleet").is_none() && wsc.get("os").is_none(), "{wsc}");

    // 3. `sessions()` sem argumentos devolve só as sessões locais (sem `workstation-02`).
    let def = mcp.call("sessions", json!({})).await;
    assert!(!failed(&def), "{def}");
    let rows = def["structuredContent"]["result"].as_array().unwrap();
    assert!(rows.iter().all(|r| r["server"] != "workstation-02"), "sessão compartilhada não pode listar peers: {rows:?}");

    // 4. `sessions(all_machines: true)` e `sessions(machine: "workstation-02")` recusam.
    let all = mcp.call("sessions", json!({"all_machines": true})).await;
    assert!(failed(&all) && first_text(&all).starts_with("fleet_shared_session:"), "{all}");
    let rem = mcp.call("sessions", json!({"machine": "workstation-02"})).await;
    assert!(failed(&rem) && first_text(&rem).starts_with("fleet_shared_session:"), "{rem}");
}

/// Com `CP_SERVER_ID` vazio, `new_session(machine: "local")` nunca degrada para `"auto"`.
#[tokio::test(flavor = "multi_thread")]
async fn new_session_machine_local_stays_local_when_server_id_is_empty() {
    let s = scene_tuned(true, None, false, "", Share::Absent, isolated_accounts).await;
    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;
    // Sem `placement`, `POST /api/sessions` com `machine: "local"` passa direto pelo `choose_step` -> `Step::Here(None)`
    // e não devolve bloco `placement` (o que ocorreria se tivesse degradado para `"auto"`).
    let res = mcp.call("new_session", json!({"nome": "local-test", "machine": "local", "provider": "claude", "cwd": s.home.to_string_lossy()})).await;
    assert!(!failed(&res), "a abertura precisa nascer para a resposta dizer onde: {res}");
    let sc = &res["structuredContent"];
    assert!(sc.get("placement").is_none(), "machine: local nunca deve virar auto: {res}");
    let specs = std::fs::read_dir(s.home.join(".hangar/session-specs")).expect("o registro da abertura fica na pasta da cena");
    assert!(specs.flatten().any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("\"local-test\""))), "{res}");
}

/// `fleet_search` agrega buscas entre máquinas online e frota, `session_read` lê sessões vivas
/// (via `/peek`, sem acordar) e arquivadas (local e remota, com apelido), respeitando guarda de compartilhamento.
#[tokio::test(flavor = "multi_thread")]
async fn fleet_search_and_session_read_work_across_machines_and_enforce_guards() {
    use axum::routing::get;

    let saw_peek_query = Arc::new(Mutex::new((None::<String>, None::<String>)));
    let peek_query_ref = saw_peek_query.clone();
    let history_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let history_called_ref = history_called.clone();

    let peer_app = axum::Router::new()
        .route("/api/placement/facts", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!({
                "server_id": "workstation-02",
                "version": "1.0.0",
                "capable": true,
                "mem_total": 16_000_000_000u64,
                "mem_available": 8_000_000_000u64,
                "working": 0,
                "open": 1,
                "repos": [{"project": "git:github.com/acme/acme-api", "root": "C:\\Projects\\acme-api"}],
                "os": "windows",
                "profile": {"label": "Workstation 2", "aliases": ["pc trabalho"], "notes": "Build server"}
            }))
        }))
        .route("/api/search", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                {
                    "project": "p-win",
                    "session_id": "sid-live-1",
                    "session_name": "task-101",
                    "cwd": "C:\\Projects\\acme-api",
                    "line": "corrigido timeout do acme-api",
                    "mtime": 2000.0,
                    "live": true,
                    "role": "assistant",
                    "provider": "claude",
                    "whole": true
                },
                {
                    "project": "p-win",
                    "session_id": "sid-old-1",
                    "session_name": null,
                    "name": "antiga-win",
                    "cwd": "C:\\Projects\\acme-api",
                    "line": "configuração antiga do acme-api",
                    "mtime": 1500.0,
                    "live": false,
                    "role": "user",
                    "provider": "claude",
                    "whole": true
                }
            ]))
        }))
        .route("/api/sessions", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                {
                    "name": "task-101",
                    "state": "idle",
                    "cwd": "C:\\Projects\\acme-api",
                    "branch": "feat/task-101",
                    "description": "Ajuste API",
                    "provider": "claude",
                    "headless": true
                }
            ]))
        }))
        .route("/api/sessions/{name}/peek", get(move |axum::extract::Path(name): axum::extract::Path<String>, req: axum::extract::Request| {
            let peek_query_ref = peek_query_ref.clone();
            async move {
                let pairs: Vec<(String, String)> = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let tail = pairs.iter().find_map(|(k, v)| (k == "tail").then(|| v.clone()));
                let max_chars = pairs.iter().find_map(|(k, v)| (k == "max_chars").then(|| v.clone()));
                *peek_query_ref.lock().unwrap() = (tail, max_chars);
                if name == "task-101" {
                    hangar_core::http::json_response(axum::http::StatusCode::OK, json!({
                        "events": [
                            {"kind": "user_msg", "id": "u1", "text": "verifica o timeout", "ts": 100.0},
                            {"kind": "assistant_msg", "id": "a1", "text": "timeout ajustado para 30s", "ts": 102.0}
                        ],
                        "total_messages": 5,
                        "has_more": true,
                        "truncated": true
                    }))
                } else {
                    hangar_core::http::json_response(axum::http::StatusCode::NOT_FOUND, json!({"detail": {"code": "erro_sessao_inexistente", "msg": "not found"}}))
                }
            }
        }))
        .route("/api/sessions/{name}/history", get(move || {
            let history_called_ref = history_called_ref.clone();
            async move {
                history_called_ref.store(true, std::sync::atomic::Ordering::SeqCst);
                hangar_core::http::json_response(axum::http::StatusCode::INTERNAL_SERVER_ERROR, json!({"detail": "should not call history"}))
            }
        }))
        .route("/api/archive/recent", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                {
                    "project": "p-win",
                    "session_id": "sid-old-1",
                    "name": "antiga-win",
                    "cwd": "C:\\Projects\\acme-api",
                    "provider": "claude",
                    "mtime": 1500.0
                }
            ]))
        }))
        .route("/api/archive/p-win/sid-old-1/history", get(|req: axum::extract::Request| async move {
            let tail = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
                .find_map(|(k, v)| (k == "tail").then(|| v.parse::<usize>().ok()).flatten())
                .unwrap_or(10);
            let all = vec![
                json!({"kind": "user_msg", "id": "u-1", "text": "primeira mensagem", "ts": 40.0}),
                json!({"kind": "user_msg", "id": "u0", "text": "nota arquivada", "ts": 50.0}),
                json!({"kind": "assistant_msg", "id": "a0", "text": "decisão salva no arquivo", "ts": 55.0}),
            ];
            let start = all.len().saturating_sub(tail);
            hangar_core::http::json_response(axum::http::StatusCode::OK, Value::Array(all[start..].to_vec()))
        }))
        .route("/api/archive/-/codex-uuid-old/history", get(|req: axum::extract::Request| async move {
            let provider = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
                .find_map(|(k, v)| (k == "provider").then(|| v.into_owned()));
            if provider.as_deref() == Some("codex") {
                hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                    {"kind": "assistant_msg", "id": "c1", "text": "sessão codex fora dos 100 recentes", "ts": 70.0}
                ]))
            } else {
                hangar_core::http::json_response(axum::http::StatusCode::NOT_FOUND, json!({"detail": {"code": "erro_transcript_nao_encontrado", "msg": "not found"}}))
            }
        }));

    // Peer antigo sem rota `/peek`: deve recusar leitura viva sem chamar `/history`.
    let old_peer_history_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let old_hist_ref = old_peer_history_called.clone();
    let old_peer_app = axum::Router::new()
        .route("/api/sessions", get(|| async {
            hangar_core::http::json_response(axum::http::StatusCode::OK, json!([
                {"name": "legacy-live", "state": "idle", "cwd": "/tmp", "provider": "claude", "headless": true}
            ]))
        }))
        .route("/api/sessions/{name}/history", get(move || {
            let old_hist_ref = old_hist_ref.clone();
            async move {
                old_hist_ref.store(true, std::sync::atomic::Ordering::SeqCst);
                hangar_core::http::json_response(axum::http::StatusCode::OK, json!([]))
            }
        }));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, peer_app).await.unwrap(); });

    let old_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let old_peer_addr = old_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(old_listener, old_peer_app).await.unwrap(); });

    let (_dir, peers) = peer_client(json!({
        "workstation-02": {"base_url": format!("http://{peer_addr}"), "token": "tok-ws"},
        "old-peer": {"base_url": format!("http://{old_peer_addr}"), "token": "tok-old"}
    }));
    let s = scene_tuned(true, Some(peers), false, "laptop-main", Share::Store, isolated_accounts).await;
    let _ = s.state.fleet.refresh(&s.state).await;

    // Transcript local com 90 eventos de ferramenta após as 2 últimas mensagens de texto (prova corte por mensagem).
    let w0 = s.home.parent().unwrap().join("w0");
    let w0_proj = s.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(w0.to_str().unwrap()));
    let mut local_lines = vec![
        json!({"type": "user", "uuid": "lu1", "timestamp": "2026-10-02T10:00:00.000Z", "message": {"role": "user", "content": "pergunta local"}}),
        json!({"type": "assistant", "uuid": "la1", "timestamp": "2026-10-02T10:00:01.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "resposta antes de muitas tools"}]}}),
    ];
    for i in 0..90 {
        local_lines.push(json!({
            "type": "assistant",
            "uuid": format!("lt-{i}"),
            "timestamp": "2026-10-02T10:00:02.000Z",
            "message": {"role": "assistant", "content": [
                {"type": "text", "text": "\n\n"},
                {"type": "tool_use", "id": format!("tu-{i}"), "name": "Read", "input": {"file_path": "/tmp/x"}}
            ]}
        }));
    }
    std::fs::write(
        w0_proj.join("00000000-0000-0000-0000-000000000000.jsonl"),
        local_lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    ).unwrap();

    // Conversa Claude arquivada local para exercitar `/api/archive/-/{sid}/history` diretamente.
    let local_arch_dir = s.home.join(".claude/projects/-home-user-demo");
    std::fs::create_dir_all(&local_arch_dir).unwrap();
    let local_sid = "11111111-1111-1111-1111-111111111111";
    std::fs::write(
        local_arch_dir.join(format!("{local_sid}.jsonl")),
        [
            json!({"type": "user", "uuid": "u0", "timestamp": "2026-10-02T09:59:00.000Z", "message": {"role": "user", "content": "mensagem antiga 0"}}),
            json!({"type": "user", "uuid": "u1", "timestamp": "2026-10-02T10:00:00.000Z", "message": {"role": "user", "content": "oi arquivo local"}}),
            json!({"type": "assistant", "uuid": "a-ws", "timestamp": "2026-10-02T10:00:03.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "   \n\n  "}]}}),
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-10-02T10:00:05.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "resposta arquivada local"}]}}),
        ]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect::<String>(),
    ).unwrap();

    let mut mcp = Mcp::open(s.addr, &[("x-hangar-pane", "%0")]).await;

    // 1. `fleet_search` agrega hits remotos com `target` pronto e encontra máquinas da frota.
    let found = mcp.call("fleet_search", json!({"query": "acme-api"})).await;
    assert!(!failed(&found), "{found}");
    let sc = &found["structuredContent"];
    let hits = sc["hits"].as_array().unwrap();
    assert!(hits.iter().any(|h| h["target"] == "workstation-02::task-101" && h["live"] == true), "{sc}");
    assert!(hits.iter().any(|h| h["target"] == "workstation-02::sid-old-1" && h["live"] == false), "{sc}");
    assert!(sc["machines"].as_array().unwrap().iter().any(|m| m["id"] == "workstation-02"), "{sc}");

    // 2. `fleet_search` com apelido de máquina (`"workstation 2"`).
    let scoped = mcp.call("fleet_search", json!({"query": "acme-api", "machine": "workstation 2", "limit": 1})).await;
    assert!(!failed(&scoped), "{scoped}");
    assert_eq!(scoped["structuredContent"]["hits"].as_array().unwrap().len(), 1);

    // 3. `session_read` remoto vivo usa `/peek?tail=2&max_chars=...`, não chama `/history` e respeita `max_chars` < 1000.
    let live = mcp.call("session_read", json!({"alvo": "workstation 2::task-101", "limit": 2})).await;
    assert!(!failed(&live), "{live}");
    assert_eq!(saw_peek_query.lock().unwrap().clone(), (Some("2".into()), Some("12000".into())));
    assert!(!history_called.load(std::sync::atomic::Ordering::SeqCst), "session_read nunca deve chamar /history");
    let lsc = &live["structuredContent"];
    assert_eq!((&lsc["live"], &lsc["server"], &lsc["branch"], &lsc["truncated"], &lsc["total_messages"]),
        (&json!(true), &json!("workstation-02"), &json!("feat/task-101"), &json!(true), &json!(5)));
    assert_eq!(lsc["messages"][1]["text"], "timeout ajustado para 30s");

    let small_budget = mcp.call("session_read", json!({"alvo": "workstation 2::task-101", "max_chars": 10})).await;
    assert!(!failed(&small_budget), "{small_budget}");
    assert_eq!(saw_peek_query.lock().unwrap().1.as_deref(), Some("10"));
    let sm = &small_budget["structuredContent"];
    assert_eq!(sm["truncated"], true);
    assert_eq!(sm["messages"].as_array().unwrap().len(), 1);
    assert!(sm["messages"][0]["text"].as_str().unwrap().chars().count() <= 10, "{sm}");

    // 4. `session_read` local vivo ignora 90 eventos de ferramenta e devolve as 2 mensagens de texto;
    //    sessão viva sem transcript (`s1`) responde `live: true` vazio (nunca cai no Arquivo).
    let local_live = mcp.call("session_read", json!({"alvo": "s0", "limit": 2})).await;
    assert!(!failed(&local_live), "{local_live}");
    let ll = &local_live["structuredContent"];
    assert_eq!(ll["messages"].as_array().unwrap().len(), 2, "{ll}");
    assert_eq!(ll["messages"][1]["text"], "resposta antes de muitas tools");

    let no_transcript_dir = s.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(s.home.parent().unwrap().join("w1").to_str().unwrap()));
    let _ = std::fs::remove_dir_all(&no_transcript_dir);
    let empty_live = mcp.call("session_read", json!({"alvo": "s1"})).await;
    assert!(!failed(&empty_live), "{empty_live}");
    assert_eq!((&empty_live["structuredContent"]["live"], &empty_live["structuredContent"]["messages"]), (&json!(true), &json!([])));

    // 5. Peer antigo sem `/peek` recusa leitura viva com pedido de atualização e nunca chama `/history`.
    let old_live = mcp.call("session_read", json!({"alvo": "old-peer::legacy-live"})).await;
    assert!(failed(&old_live) && first_text(&old_live).contains("atualize o Hangar"), "{old_live}");
    assert!(!old_peer_history_called.load(std::sync::atomic::Ordering::SeqCst));

    // 6. `session_read` remoto arquivado pelo nome fechado (`antiga-win`) — inclusive com `provider` explícito —
    //    detecta `truncated: true` via `tail = limit + 1`, e resolve UUID Codex fora dos 100 recentes.
    let arch = mcp.call("session_read", json!({"alvo": "workstation 2::antiga-win", "limit": 2, "provider": "claude"})).await;
    assert!(!failed(&arch), "{arch}");
    let asc = &arch["structuredContent"];
    assert_eq!((&asc["live"], &asc["session_id"], &asc["truncated"]), (&json!(false), &json!("sid-old-1"), &json!(true)));
    assert!(asc.get("total_messages").is_none(), "não deve reportar contagem parcial como total: {asc}");
    assert_eq!(asc["messages"][1]["text"], "decisão salva no arquivo");

    let codex_arch = mcp.call("session_read", json!({"alvo": "workstation 2::codex-uuid-old"})).await;
    assert!(!failed(&codex_arch), "{codex_arch}");
    assert_eq!(codex_arch["structuredContent"]["provider"], "codex");
    assert_eq!(codex_arch["structuredContent"]["messages"][0]["text"], "sessão codex fora dos 100 recentes");

    // 7. Rota direta `/api/archive/-/{sid}/history` (project="-") resolve a conversa Claude sem depender de `/recent`,
    //    e tanto a rota quanto `session_read` ignoram mensagens só de espaço sem mascarar `truncated: true`.
    let direct_arch = client()
        .get(format!("http://{}/api/archive/-/{local_sid}/history?tail=5", s.addr))
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(direct_arch.status(), 200);
    let direct_events: Value = direct_arch.json().await.unwrap();
    assert_eq!(direct_events.as_array().unwrap().len(), 3, "{direct_events}");
    assert_eq!(direct_events.as_array().unwrap()[2]["text"], "resposta arquivada local");

    let local_arch_read = mcp.call("session_read", json!({"alvo": local_sid, "limit": 2, "provider": "claude"})).await;
    assert!(!failed(&local_arch_read), "{local_arch_read}");
    let lar = &local_arch_read["structuredContent"];
    assert_eq!((&lar["live"], &lar["truncated"]), (&json!(false), &json!(true)), "{lar}");
    assert!(lar.get("total_messages").is_none(), "{lar}");
    assert_eq!(lar["messages"].as_array().unwrap().len(), 2, "{lar}");
    assert_eq!(lar["messages"][1]["text"], "resposta arquivada local");

    // 7b. Arquivo com 3 mensagens de 400k chars (~1,2 MiB bruto): o corte por `max_chars` ocorre no destino
    //     antes da resposta HTTP, sem transportar a sentinela inteira e preservando `truncated: true`.
    let big_sid = "22222222-2222-2222-2222-222222222222";
    let huge = "a".repeat(400_000);
    std::fs::write(
        local_arch_dir.join(format!("{big_sid}.jsonl")),
        [
            json!({"type": "user", "uuid": "b0", "timestamp": "2026-10-02T10:00:00.000Z", "message": {"role": "user", "content": huge}}),
            json!({"type": "assistant", "uuid": "b1", "timestamp": "2026-10-02T10:00:01.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": huge}]}}),
            json!({"type": "assistant", "uuid": "b2", "timestamp": "2026-10-02T10:00:02.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": huge}]}}),
        ]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect::<String>(),
    ).unwrap();
    let big_http = client()
        .get(format!("http://{}/api/archive/-/{big_sid}/history?tail=3&max_messages=2&max_chars=1000", s.addr))
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(big_http.status(), 200);
    let big_bytes = big_http.bytes().await.unwrap();
    assert!(big_bytes.len() < 4_096, "payload deve sair recortado do destino, não 1,2 MiB: {} bytes", big_bytes.len());
    let big_json: Value = serde_json::from_slice(&big_bytes).unwrap();
    assert_eq!((&big_json["has_more"], &big_json["truncated"]), (&json!(true), &json!(true)), "{big_json}");
    assert!(big_json.get("total_messages").is_none(), "{big_json}");

    let big_read = mcp.call("session_read", json!({"alvo": big_sid, "limit": 2, "max_chars": 1000, "provider": "claude"})).await;
    assert!(!failed(&big_read), "{big_read}");
    let br = &big_read["structuredContent"];
    assert_eq!((&br["live"], &br["truncated"]), (&json!(false), &json!(true)), "{br}");
    assert!(br.get("total_messages").is_none(), "{br}");
    assert_eq!(br["messages"].as_array().unwrap().len(), 1, "{br}");
    assert!(br["messages"][0]["text"].as_str().unwrap().chars().count() <= 1000, "{br}");

    // 8. Sessão compartilhada (convite ativo) é recusada em ambas as tools.
    s.state.share.as_ref().unwrap().store.create("s0", None, hangar_server::share::store::Kind::Share, false).unwrap();
    let denied_search = mcp.call("fleet_search", json!({"query": "acme"})).await;
    assert!(failed(&denied_search) && first_text(&denied_search).starts_with("fleet_shared_session:"), "{denied_search}");
    let denied_read = mcp.call("session_read", json!({"alvo": "workstation-02::task-101"})).await;
    assert!(failed(&denied_read) && first_text(&denied_read).starts_with("fleet_shared_session:"), "{denied_read}");
}

/// `child_status`, `child_answer` e `hangar-send --responder` (`/child-answer`) alcançam
/// filhas ligadas noutra máquina (`servidor::filha`), validando vínculo no destino e bloqueando convidados.
#[tokio::test(flavor = "multi_thread")]
async fn remote_child_status_child_answer_and_responder_validate_link_on_destination() {
    use axum::routing::post;
    use hangar_server::interactions::{InteractionKind, native_target};

    const REMOTE_ANSWER_LEN: usize = 9200;

    // Servidor destino (`lab`) com rotas reais de grupos (`linked-child-status` e `linked-child-answer`)
    // e uma filha `s0` ligada ao pai remoto `casa::beta`.
    let lab = scene_owned().await;
    let answer_text = format!("{}{}", "a".repeat(8000), "b".repeat(REMOTE_ANSWER_LEN - 8000));
    let cwd = lab.home.parent().unwrap().join("w0");
    let proj = lab.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(cwd.to_str().unwrap()));
    std::fs::write(
        proj.join("00000000-0000-0000-0000-000000000000.jsonl"),
        [
            json!({"type": "user", "uuid": "u1", "timestamp": "2026-10-02T10:00:00.000Z", "message": {"role": "user", "content": "[de: casa::beta] executa"}}),
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-10-02T10:00:05.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": answer_text}]}}),
        ]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect::<String>(),
    ).unwrap();
    write_json(&lab.home.join(".claude/.hangar-pair/s0.json"), json!({"peers": ["casa::beta"], "task": "", "gid": "g1", "harness": {}, "linked_by": "casa::beta"}));

    // Registra uma interação `Menu` em `lab::s0` para validar que `erro_permissao_do_dono` é preservado remotamente.
    let binding = lab.state.state.runtime.get().unwrap().interaction_binding("s0").await.unwrap();
    lab.state.interactions.bind(&binding).unwrap();
    let menu_id = lab.state.interactions
        .observe(&binding, &native_target(InteractionKind::Menu, &binding.conversation, &json!("menu")), Some(json!({"pedido": "menu"})))
        .unwrap()
        .unwrap();

    // Peer que devolve recusa com `maybe_sent: true` + peer antigo sem a rota `linked-child-answer`.
    let uncertain_app = axum::Router::new().route(
        "/api/sessions/{name}/linked-child-answer",
        post(|| async {
            hangar_core::http::json_response(
                axum::http::StatusCode::CONFLICT,
                json!({"detail": {"code": "erro_terminal_ocupado", "msg": "terminal ocupado", "params": {"maybe_sent": true}}, "maybe_sent": true}),
            )
        }),
    );
    let unc_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let unc_addr = unc_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(unc_listener, uncertain_app).await.unwrap(); });

    let old_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let old_addr = old_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(old_listener, axum::Router::new()).await.unwrap(); });

    // Servidor pai (`casa`) apontando para `lab`, `uncertain` e `legacy` no `peers.json`.
    let (_dir, peers) = peer_client(json!({
        "lab": {"base_url": format!("http://{}", lab.addr), "token": OWNER},
        "uncertain": {"base_url": format!("http://{unc_addr}"), "token": OWNER},
        "legacy": {"base_url": format!("http://{old_addr}"), "token": OWNER}
    }));
    let casa = scene_tuned(true, Some(peers), false, "casa", Share::Absent, isolated_accounts).await;

    let mut mcp = Mcp::open(casa.addr, &[("x-hangar-pane", "%7")]).await;

    // 1. `child_status` remoto pagina a resposta longa e valida o cursor `answer_key`.
    let page1 = mcp.call("child_status", json!({"alvo": "lab::s0", "offset": 0})).await;
    assert!(!failed(&page1), "{page1}");
    let sc1 = &page1["structuredContent"];
    assert_eq!((&sc1["answer"]["offset"], &sc1["answer"]["total_chars"], &sc1["answer"]["next_offset"]),
        (&json!(0), &json!(REMOTE_ANSWER_LEN), &json!(8000)));
    let key = sc1["answer"]["answer_key"].as_str().unwrap().to_owned();

    let page2 = mcp.call("child_status", json!({"alvo": "lab::s0", "offset": 8000, "answer_key": key})).await;
    assert!(!failed(&page2), "{page2}");
    assert_eq!(page2["structuredContent"]["answer"]["text"], "b".repeat(REMOTE_ANSWER_LEN - 8000));
    assert_eq!(page2["structuredContent"]["answer"]["next_offset"], Value::Null);

    let expired = mcp.call("child_status", json!({"alvo": "lab::s0", "offset": 8000, "answer_key": "outra"})).await;
    assert!(failed(&expired) && first_text(&expired).starts_with("child_status_cursor_expired"), "{expired}");

    // 2. Sessão não ligada no destino recusa com `erro_nao_ligada`.
    let not_linked = mcp.call("child_status", json!({"alvo": "lab::s1"})).await;
    assert!(failed(&not_linked) && first_text(&not_linked).starts_with("erro_nao_ligada"), "{not_linked}");

    // 3. `child_answer` remoto recusa menu (`erro_permissao_do_dono`), sessão não ligada (`erro_nao_ligada`)
    //    e preserva o aviso de envio incerto quando o destino responde `maybe_sent: true`.
    let answers = json!([{"kind": "option", "indices": [0], "multi": false, "labels": ["sim"]}]);
    let menu_denied = mcp.call("child_answer", json!({"alvo": "lab::s0", "interaction_id": menu_id, "answers": answers})).await;
    assert!(failed(&menu_denied) && first_text(&menu_denied).starts_with("erro_permissao_do_dono"), "{menu_denied}");
    let unlinked_answer = mcp.call("child_answer", json!({"alvo": "lab::s1", "interaction_id": "q1", "answers": answers})).await;
    assert!(failed(&unlinked_answer) && first_text(&unlinked_answer).starts_with("erro_nao_ligada"), "{unlinked_answer}");
    let uncertain = mcp.call("child_answer", json!({"alvo": "uncertain::s0", "interaction_id": "q1", "answers": answers})).await;
    assert!(failed(&uncertain) && first_text(&uncertain).contains("pode ter chegado"), "{uncertain}");

    // 4. Rota `/api/sessions/lab%3A%3A.../child-answer` (`hangar-send --responder`):
    //    - Sessão não ligada no destino devolve 403 `erro_nao_ligada` e `maybe_sent: false`.
    let resp_unlinked = client()
        .post(format!("http://{}/api/sessions/lab%3A%3As1/child-answer", casa.addr))
        .bearer_auth(OWNER)
        .header("x-hangar-pane", "%7")
        .json(&json!({"interaction_id": "q1", "replies": ["1"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_unlinked.status(), 403);
    let body_unlinked: Value = resp_unlinked.json().await.unwrap();
    assert_eq!((body_unlinked["detail"]["code"].as_str(), &body_unlinked["maybe_sent"]), (Some("erro_nao_ligada"), &json!(false)), "{body_unlinked}");

    //    - Peer antigo sem `linked-child-answer` devolve orientação de atualização e `maybe_sent: false`.
    let resp_legacy = client()
        .post(format!("http://{}/api/sessions/legacy%3A%3As0/child-answer", casa.addr))
        .bearer_auth(OWNER)
        .header("x-hangar-pane", "%7")
        .json(&json!({"interaction_id": "q1", "replies": ["1"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_legacy.status(), 502);
    let body_legacy: Value = resp_legacy.json().await.unwrap();
    assert_eq!((body_legacy["detail"]["code"].as_str(), &body_legacy["maybe_sent"]), (Some("peer_old_version"), &json!(false)), "{body_legacy}");
    assert!(body_legacy["detail"]["msg"].as_str().unwrap_or_default().contains("atualize o Hangar"), "{body_legacy}");

    //    - Convidado com login tentando `--responder` remoto é recusado com 403 `erro_fora_do_convidado` e `maybe_sent: false`.
    let guests = casa.state.login_guests.store.clone();
    guests.create("Ana", &casa.home.to_string_lossy(), false, true, "ana".into(), "tok-ana".into()).unwrap();
    guests.claim("beta", "ana", None).unwrap();
    let resp_guest = client()
        .post(format!("http://{}/api/sessions/lab%3A%3As0/child-answer", casa.addr))
        .bearer_auth(OWNER)
        .header("x-hangar-pane", "%7")
        .json(&json!({"interaction_id": "q1", "replies": ["1"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_guest.status(), 403);
    let body_guest: Value = resp_guest.json().await.unwrap();
    assert_eq!((body_guest["detail"]["code"].as_str(), &body_guest["maybe_sent"]), (Some("erro_fora_do_convidado"), &json!(false)), "{body_guest}");
}

/// `remote_read`, `remote_list` e `remote_status` leem arquivos, listam pastas/glob e inspecionam
/// `git status`/branch/portas em outro PC próprio sem abrir sessão lá, bloqueando arquivos de segredo,
/// escapes de raiz, binários, convidados e sessões compartilhadas.
#[tokio::test(flavor = "multi_thread")]
async fn remote_read_list_and_status_work_across_machines_and_enforce_security_guards() {
    use hangar_core::project::ProjectId;
    use hangar_placement::{KnownRepo, MachineProfile};
    use hangar_server::fleet::{FleetMachine, FleetSnapshot};

    let remote_root_tmp = tempfile::tempdir().unwrap();
    let remote_root = hangar_workspace::real(remote_root_tmp.path());
    let repo_dir = remote_root.join("acme-api");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();

    // Inicializa um repositório git real no peer destino com commit + arquivo modificado + untracked.
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo_dir)
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "init.defaultBranch=main"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    run_git(&["init", "-q"]);
    std::fs::write(repo_dir.join("src/lib.rs"), "line1\nline2\nline3\nline4\n").unwrap();
    std::fs::write(repo_dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(repo_dir.join("Cargo.toml"), "[package]\nname = \"acme-api\"\n").unwrap();
    run_git(&["add", "src/lib.rs", "src/main.rs", "Cargo.toml"]);
    run_git(&["commit", "-qm", "initial"]);
    // Modifica um rastreado e cria um novo para aparecerem no `git status`.
    std::fs::write(repo_dir.join("src/main.rs"), "fn main() { println!(\"hi\"); }\n").unwrap();
    std::fs::write(repo_dir.join("notes.txt"), "untracked\n").unwrap();
    // Arquivo grande (> 200 KiB) para validar teto no destino (< 1 MiB).
    let big_line = format!("{}\n", "x".repeat(100));
    std::fs::write(repo_dir.join("big.log"), big_line.repeat(2500)).unwrap();
    // Arquivo binário.
    std::fs::write(repo_dir.join("bin.dat"), b"abc\0def").unwrap();
    // Arquivos sensíveis que devem ser estritamente bloqueados e filtrados.
    std::fs::write(repo_dir.join(".env"), "SECRET=123\n").unwrap();
    std::fs::write(repo_dir.join(".env.local"), "TOKEN=abc\n").unwrap();
    std::fs::write(repo_dir.join("server.key"), "PRIVATE KEY\n").unwrap();
    std::fs::write(repo_dir.join("cert.pem"), "PEM\n").unwrap();
    std::fs::write(repo_dir.join("vault.json"), "{\"k\":\"v\"}\n").unwrap();

    #[cfg(unix)]
    let outside_tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        std::fs::write(outside_tmp.path().join("secret.txt"), "fora").unwrap();
        std::os::unix::fs::symlink(outside_tmp.path().join("secret.txt"), repo_dir.join("escape.txt")).unwrap();
        std::os::unix::fs::symlink(repo_dir.join(".env"), repo_dir.join("link-env.txt")).unwrap();
    }

    // Abre uma porta TCP local para validar a detecção de portas em `remote_status`.
    let probe_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let probe_port = probe_listener.local_addr().unwrap().port();

    // Sobe o servidor destino (`workstation-02`) com `scan_roots` apontando para `remote_root`.
    let remote_root_str = remote_root.to_string_lossy().into_owned();
    let remote = scene_tuned(true, None, false, "workstation-02", Share::Store, move |st| {
        isolated_accounts(st);
        let hangar_dir = st.hangar_dir.clone();
        std::fs::create_dir_all(&hangar_dir).unwrap();
        write_json(&hangar_dir.join("peers.json"), json!({"secret_token": "tok"}));
        let claude_dir = st.accounts.env.claude_base.clone();
        std::fs::create_dir_all(&claude_dir).unwrap();
        write_json(&claude_dir.join("runtime-config.json"), json!({"scan_roots": remote_root_str}));
        write_json(&claude_dir.join("settings.json"), json!({"private": true}));
        write_json(&claude_dir.join(".credentials.json"), json!({"token": "tok"}));
        std::fs::create_dir_all(hangar_dir.join("logs/diario")).unwrap();
        std::fs::write(hangar_dir.join("logs/diario/hoje.jsonl"), "troca de conta\n").unwrap();
    })
    .await;

    // Sobe o servidor local (`laptop-main`) com `workstation-02` no `peers.json` e snapshot da frota.
    let (_peers_dir, peers) = peer_client(json!({
        "workstation-02": {"base_url": format!("http://{}", remote.addr), "token": OWNER}
    }));
    let repo_dir_str = repo_dir.to_string_lossy().into_owned();
    let local = scene_tuned(true, Some(peers), false, "laptop-main", Share::Store, move |st| {
        isolated_accounts(st);
        let snap = FleetSnapshot {
            updated_at: i64::MAX / 2,
            local_id: "laptop-main".into(),
            machines: vec![
                FleetMachine {
                    id: "laptop-main".into(),
                    server_id: Some("laptop-main".into()),
                    this_machine: true,
                    online: true,
                    ..Default::default()
                },
                FleetMachine {
                    id: "workstation-02".into(),
                    server_id: Some("workstation-02".into()),
                    this_machine: false,
                    online: true,
                    profile: Some(MachineProfile {
                        label: Some("Workstation 2".into()),
                        aliases: vec!["ws2".into()],
                        notes: None,
                    }),
                    repos: vec![KnownRepo {
                        project: ProjectId("git:github.com/acme/acme-api".into()),
                        root: repo_dir_str.clone(),
                    }],
                    ..Default::default()
                },
            ],
        };
        std::fs::create_dir_all(&st.hangar_dir).unwrap();
        write_json(&st.hangar_dir.join("fleet-snapshot.json"), json!(snap));
    })
    .await;

    let mut mcp = Mcp::open(local.addr, &[("x-hangar-pane", "%0")]).await;

    // 1. `remote_list` sem path lista as raízes autorizadas do peer (usando apelido `"ws2"`).
    let roots_res = mcp.call("remote_list", json!({"machine": "ws2"})).await;
    assert!(!failed(&roots_res), "{roots_res}");
    let roots_sc = &roots_res["structuredContent"];
    assert_eq!(roots_sc["server"], "workstation-02");
    assert!(roots_sc["roots"].as_array().unwrap().iter().any(|r| r == &json!(remote_root.to_string_lossy())), "{roots_sc}");

    // 2. `remote_list` por nome curto de repositório filtra arquivos sensíveis e não os expõe.
    let dir_res = mcp.call("remote_list", json!({"machine": "workstation 2", "path": "acme-api", "include_hidden": true})).await;
    assert!(!failed(&dir_res), "{dir_res}");
    let dir_sc = &dir_res["structuredContent"];
    let names: Vec<&str> = dir_sc["entries"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).collect();
    assert!(names.contains(&"Cargo.toml") && names.contains(&"src"), "{dir_sc}");
    for forbidden in [".env", ".env.local", "server.key", "cert.pem", "vault.json", ".git", "escape.txt", "link-env.txt"] {
        assert!(!names.contains(&forbidden), "não deveria listar {forbidden}: {dir_sc}");
    }
    assert!(dir_sc["sensitive_filtered"].as_u64().unwrap_or(0) >= 5, "{dir_sc}");

    // 3. `remote_list` com `glob` encontra arquivos recursivamente.
    let glob_res = mcp.call("remote_list", json!({"machine": "ws2", "path": "acme-api", "glob": "**/*.rs"})).await;
    assert!(!failed(&glob_res), "{glob_res}");
    let rels: Vec<&str> = glob_res["structuredContent"]["entries"].as_array().unwrap()
        .iter().filter_map(|e| e["relative"].as_str()).collect();
    assert_eq!(rels, vec!["src/lib.rs", "src/main.rs"]);

    // 4. `remote_read` lê paginado via `<repo>/<arquivo>` e respeita teto no destino.
    let p1 = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/src/lib.rs", "start_line": 1, "max_lines": 2})).await;
    assert!(!failed(&p1), "{p1}");
    let p1s = &p1["structuredContent"];
    assert_eq!((&p1s["server"], &p1s["text"], &p1s["truncated"], &p1s["next_line"]),
        (&json!("workstation-02"), &json!("line1\nline2\n"), &json!(true), &json!(3)));

    let p2 = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/src/lib.rs", "start_line": 3, "max_lines": 10})).await;
    assert!(!failed(&p2), "{p2}");
    let p2s = &p2["structuredContent"];
    assert_eq!((&p2s["text"], &p2s["truncated"], &p2s["next_line"]), (&json!("line3\nline4\n"), &json!(false), &Value::Null));

    // Arquivo grande trunca bem abaixo de 1 MiB.
    let big = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/big.log", "max_lines": 2000, "max_bytes": 163840})).await;
    assert!(!failed(&big), "{big}");
    let bigs = &big["structuredContent"];
    assert_eq!(bigs["truncated"], true);
    assert!(bigs["text"].as_str().unwrap().len() <= 163_840, "excedeu teto de bytes");

    // Binário recusado.
    let bin = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/bin.dat"})).await;
    assert!(failed(&bin) && first_text(&bin).contains("erro_arq_binario"), "{bin}");

    // 5. Bloqueio estrito de arquivos sensíveis, `.git`, fora da raiz e symlinks.
    for sensitive_path in [
        "acme-api/.env",
        "acme-api/.env.local",
        "acme-api/server.key",
        "acme-api/cert.pem",
        "acme-api/vault.json",
    ] {
        let res = mcp.call("remote_read", json!({"machine": "ws2", "path": sensitive_path})).await;
        assert!(failed(&res) && first_text(&res).contains("erro_arq_sensivel"), "{sensitive_path}: {res}");
    }
    let git_cfg = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/.git/config"})).await;
    assert!(failed(&git_cfg) && first_text(&git_cfg).contains("erro_arq_area_do_git"), "{git_cfg}");
    let hangar_peers = mcp.call("remote_read", json!({"machine": "ws2", "path": remote.home.join(".hangar/peers.json").to_string_lossy()})).await;
    assert!(failed(&hangar_peers), "peers.json não pode vazar: {hangar_peers}");
    let claude_creds = mcp.call("remote_read", json!({"machine": "ws2", "path": remote.home.join(".claude/.credentials.json").to_string_lossy()})).await;
    assert!(failed(&claude_creds) && first_text(&claude_creds).contains("erro_arq_sensivel"), "login não pode vazar: {claude_creds}");
    // A máquina é do dono: o diário do Hangar se lê; a configuração do agente, que leva chaves, não.
    let diary = mcp.call("remote_read", json!({"machine": "ws2", "path": remote.home.join(".hangar/logs/diario/hoje.jsonl").to_string_lossy()})).await;
    assert_eq!(diary["structuredContent"]["text"], "troca de conta\n", "{diary}");
    let claude_cfg = mcp.call("remote_read", json!({"machine": "ws2", "path": remote.home.join(".claude/settings.json").to_string_lossy()})).await;
    assert!(failed(&claude_cfg) && first_text(&claude_cfg).contains("erro_arq_sensivel"), "settings.json não pode vazar: {claude_cfg}");
    #[cfg(unix)]
    {
        let esc = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/escape.txt"})).await;
        assert!(failed(&esc) && first_text(&esc).contains("erro_arq_fora_da_raiz"), "{esc}");
        let link_env = mcp.call("remote_read", json!({"machine": "ws2", "path": "acme-api/link-env.txt"})).await;
        assert!(failed(&link_env) && first_text(&link_env).contains("erro_arq_sensivel"), "{link_env}");
    }

    // 6. `remote_status` retorna `git status`/branch/arquivos alterados e portas abertas.
    let status = mcp.call("remote_status", json!({"machine": "ws2", "path": "acme-api"})).await;
    assert!(!failed(&status), "{status}");
    let st_sc = &status["structuredContent"];
    assert_eq!(st_sc["server"], "workstation-02");
    assert_eq!(st_sc["git"]["repo"], true);
    assert_eq!(st_sc["git"]["current"], "main");
    assert!(st_sc["git"]["dirty"].as_u64().unwrap_or(0) >= 2, "{st_sc}");
    assert!(st_sc["git"]["branches"]["local"].as_array().unwrap().iter().any(|b| b == "main"), "{st_sc}");
    let changed_paths: Vec<&str> = st_sc["git"]["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(changed_paths.contains(&"src/main.rs") && changed_paths.contains(&"notes.txt"), "{st_sc}");
    for leaked in [".env", ".env.local", "server.key", "cert.pem", "vault.json"] {
        assert!(!changed_paths.contains(&leaked), "arquivo sensível não pode aparecer em git.files: {st_sc}");
    }
    assert!(st_sc["git"]["sensitive_files_filtered"].as_u64().unwrap_or(0) >= 5, "{st_sc}");
    assert!(st_sc["ports"].is_array(), "{st_sc}");
    #[cfg(any(target_os = "linux", windows))]
    assert!(
        st_sc["ports"].as_array().unwrap().iter().any(|p| p["port"] == json!(probe_port)),
        "porta aberta {probe_port} não apareceu em remote_status: {st_sc}"
    );
    drop(probe_listener);

    // 7. Rota HTTP `/api/fs/{read,list,status}` recusa convidado com login (403 erro_so_dono).
    let remote_guests = remote.state.login_guests.store.clone();
    remote_guests.create("Ana", &remote_root.to_string_lossy(), false, true, "ana".into(), "tok-ana".into()).unwrap();
    for path in ["/api/fs/list", "/api/fs/status", "/api/fs/read?path=Cargo.toml"] {
        let resp = client()
            .get(format!("http://{}{path}", remote.addr))
            .bearer_auth("tok-ana")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{path} deve recusar convidado");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["detail"]["code"], "erro_so_dono", "{path}: {body}");
    }

    // 8. Sessão compartilhada (convite ativo) é recusada nas três tools MCP.
    local.state.share.as_ref().unwrap().store.create("s0", None, hangar_server::share::store::Kind::Share, false).unwrap();
    for (tool, args) in [
        ("remote_read", json!({"machine": "ws2", "path": "acme-api/Cargo.toml"})),
        ("remote_list", json!({"machine": "ws2"})),
        ("remote_status", json!({"machine": "ws2"})),
    ] {
        let denied = mcp.call(tool, args).await;
        assert!(failed(&denied) && first_text(&denied).starts_with("fleet_shared_session:"), "{tool}: {denied}");
    }

    // 9. Sessão de convidado com login no MCP também é recusada com `erro_fora_do_convidado`.
    local.state.login_guests.store.create("Bob", &local.home.to_string_lossy(), false, true, "bob".into(), "tok-bob".into()).unwrap();
    local.state.login_guests.store.claim("beta", "bob", None).unwrap();
    let mut guest_mcp = Mcp::open(local.addr, &[("x-hangar-pane", "%7")]).await;
    let guest_denied = guest_mcp.call("remote_list", json!({"machine": "ws2"})).await;
    assert!(failed(&guest_denied) && first_text(&guest_denied).starts_with("erro_fora_do_convidado:"), "{guest_denied}");
}

/// `shared_guard` permite grupos entre máquinas próprias (`peers.json`) quando a dona não tem `outside`
/// e cada peer próprio confirma ausência de convidado/convite/par externo; bloqueia assim que um peer próprio
/// compartilha o membro, quando há par externo ou quando um peer fica sem confirmação (fail-closed).
#[tokio::test(flavor = "multi_thread")]
async fn shared_guard_allows_verified_own_peer_groups_and_blocks_shared_or_unverified_peers() {

    // Peer próprio (`lab`) rodando rotas reais (`/api/groups/{gid}/unshared-check`) com `casa` no `peers.json`.
    let (_lab_peers_dir, lab_peers) = peer_client(json!({
        "casa": {"base_url": "http://127.0.0.1:9", "token": OWNER}
    }));
    let lab = scene_tuned(true, Some(lab_peers), false, "lab", Share::Store, isolated_accounts).await;
    write_json(
        &lab.home.join(".claude/.hangar-pair/s1.json"),
        json!({"peers": ["casa::s0"], "task": "tarefa", "gid": "g-own", "harness": {}, "fed": {"owner": "casa", "version": 1, "local": false}}),
    );

    // Peer antigo sem `/api/groups/{gid}/unshared-check` (retorna 404 sem `code`).
    let old_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let old_addr = old_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(old_listener, axum::Router::new()).await.unwrap(); });

    // Máquina local (`casa`, dona do grupo `g-own`) com `lab` e `legacy` no `peers.json`.
    let (_peers_dir, peers) = peer_client(json!({
        "lab": {"base_url": format!("http://{}", lab.addr), "token": OWNER},
        "legacy": {"base_url": format!("http://{old_addr}"), "token": OWNER}
    }));
    let casa = scene_tuned(true, Some(peers), false, "casa", Share::Store, isolated_accounts).await;

    let group_record_path = casa.home.join(".claude/.hangar-pair/groups/g-own.json");
    let sidecar_path = casa.home.join(".claude/.hangar-pair/s0.json");
    write_json(
        &group_record_path,
        json!({
            "protocol": 1,
            "gid": "g-own",
            "owner": "casa",
            "version": 1,
            "task": "tarefa",
            "members": [{"server": "casa", "name": "s0"}, {"server": "lab", "name": "s1"}],
            "outside": []
        }),
    );
    write_json(
        &sidecar_path,
        json!({"peers": ["lab::s1"], "task": "tarefa", "gid": "g-own", "harness": {}, "fed": {"owner": "casa", "version": 1, "local": true}}),
    );

    let mut mcp = Mcp::open(casa.addr, &[("x-hangar-pane", "%0")]).await;

    // 1. Grupo entre máquinas próprias limpo: `whatsapp_chats`, `machines` e HTTP `/api/webhooks` (`ensure_unshared_http`) PASSAM!
    let wa_ok = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_ok) && first_text(&wa_ok).starts_with("whatsapp_off:"), "peer próprio limpo deve passar na guarda: {wa_ok}");
    let machines_ok = mcp.call("machines", json!({})).await;
    assert!(!failed(&machines_ok), "peer próprio limpo deve ler a frota: {machines_ok}");
    let hooks_ok = client()
        .get(format!("http://{}/api/webhooks", casa.addr))
        .bearer_auth(OWNER)
        .header("x-hangar-session", "s0")
        .send()
        .await
        .unwrap();
    assert_eq!(hooks_ok.status(), 200, "ensure_unshared_http deve liberar peer próprio limpo");

    // 2. Convite ativo criado na sessão remota `lab::s1`: bloqueia tudo em `casa::s0`.
    let (lab_inv, _) = lab.state.share.as_ref().unwrap().store.create("s1", None, hangar_server::share::store::Kind::Share, false).unwrap();
    let wa_blocked = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_blocked) && first_text(&wa_blocked).starts_with("whatsapp_shared_session:"), "{wa_blocked}");
    let machines_blocked = mcp.call("machines", json!({})).await;
    assert!(failed(&machines_blocked) && first_text(&machines_blocked).starts_with("fleet_shared_session:"), "{machines_blocked}");
    let hooks_blocked = client()
        .get(format!("http://{}/api/webhooks", casa.addr))
        .bearer_auth(OWNER)
        .header("x-hangar-session", "s0")
        .send()
        .await
        .unwrap();
    assert_eq!(hooks_blocked.status(), 403, "convite no peer próprio deve bloquear webhook");

    // Revoga convite em `lab` e valida que um convidado com login em `lab` também bloqueia.
    lab.state.share.as_ref().unwrap().store.revoke(&lab_inv.id).unwrap();
    let lab_guests = lab.state.login_guests.store.clone();
    lab_guests.create("Eva", &lab.home.to_string_lossy(), false, true, "eva".into(), "tok-eva".into()).unwrap();
    lab_guests.claim("s1", "eva", None).unwrap();
    let wa_guest = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_guest) && first_text(&wa_guest).starts_with("whatsapp_shared_session:"), "convidado no peer próprio deve bloquear: {wa_guest}");
    lab_guests.delete("eva").unwrap();
    let wa_back = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_back) && first_text(&wa_back).starts_with("whatsapp_off:"), "revogado convidado no peer, volta a passar: {wa_back}");

    // 2b. Sessão remota em `lab` com `gid` divergente falha fechado (`check_failed_prefix`).
    write_json(
        &lab.home.join(".claude/.hangar-pair/s1.json"),
        json!({"peers": ["casa::s0"], "task": "tarefa", "gid": "g-outro", "harness": {}, "fed": {"owner": "casa", "version": 1, "local": false}}),
    );
    let wa_mismatch = mcp.call("whatsapp_chats", json!({})).await;
    assert!(
        failed(&wa_mismatch) && first_text(&wa_mismatch).starts_with("whatsapp_shared_check_failed:"),
        "gid divergente no peer deve falhar fechado: {wa_mismatch}"
    );
    write_json(
        &lab.home.join(".claude/.hangar-pair/s1.json"),
        json!({"peers": ["casa::s0"], "task": "tarefa", "gid": "g-own", "harness": {}, "fed": {"owner": "casa", "version": 1, "local": false}}),
    );

    // 3. Par externo registrado em `outside` da dona: bloqueia.
    write_json(
        &group_record_path,
        json!({
            "protocol": 1,
            "gid": "g-own",
            "owner": "casa",
            "version": 2,
            "task": "tarefa",
            "members": [{"server": "casa", "name": "s0"}, {"server": "lab", "name": "s1"}],
            "outside": [{"server": "lab", "address": "ana::dela"}]
        }),
    );
    let wa_outside = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_outside) && first_text(&wa_outside).starts_with("whatsapp_shared_session:"), "outside na dona deve bloquear: {wa_outside}");

    // 4. Par externo direto no sidecar (`ana::dela`, fora do `peers.json`): bloqueia imediatamente.
    write_json(&sidecar_path, json!({"peers": ["ana::dela"], "task": "", "gid": "g-ext", "harness": {}}));
    let wa_ext = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_ext) && first_text(&wa_ext).starts_with("whatsapp_shared_session:"), "{wa_ext}");

    // 5. Peer antigo sem `/unshared-check`: falha fechado (`check_failed_prefix`).
    write_json(&sidecar_path, json!({"peers": ["legacy::s1"], "task": "", "gid": "g-old", "harness": {}}));
    let wa_old = mcp.call("whatsapp_chats", json!({})).await;
    assert!(failed(&wa_old) && first_text(&wa_old).starts_with("whatsapp_shared_check_failed:"), "peer antigo deve falhar fechado: {wa_old}");
    let machines_old = mcp.call("machines", json!({})).await;
    assert!(failed(&machines_old) && first_text(&machines_old).starts_with("fleet_shared_check_failed:"), "peer antigo deve falhar fechado: {machines_old}");
}
