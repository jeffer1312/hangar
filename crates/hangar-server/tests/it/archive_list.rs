//! R6+R7: o Arquivo (`GET /api/archive`, `/api/archive/{project}`, `/api/archive/recent` e
//! `/api/archive-por-cwd`) no Rust, comparado com a captura do Python
//! (`tests/fixtures/search/contract/archive/archive_{index,noindex}.json`) sobre o HOME de
//! `tests/fixtures/search/home/`, com o índice pronto e sem ele. O esperado é a captura com as
//! diferenças aceitas aplicadas: F7 (reserva sem usuário não ocupa vaga), F8 (conversa interna fora,
//! só a que o índice já marcou) e F9 (conversa que mudou de pasta só na pasta do caminho mais novo).
// O multiplexador falso é um script de shell (`write_executable`).
#![cfg(unix)]
use hangar_server::{auth::TrustedHosts, config::Config, routes::{AppState, router}};
use serde_json::{Value, json};
use std::{net::SocketAddr, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::{Duration, SystemTime, UNIX_EPOCH}};

const OWNER: &str = "dono-de-teste";
const SECRET: &str = "interno-de-teste";
const T0: u64 = 1_793_000_000;
// Os mtimes da captura, do mais velho ao mais novo (T0 + 100 * posição).
const MTIMES: [&str; 14] = [
    ".codex/sessions/2026/08/30/rollout-2026-08-30T20-47-12-01a05511-e980-71b3-93a9-befda5704b20.jsonl",
    ".pi/agent/sessions/--home-jefferson-Projetos-hangar-.worktrees-contas-modelos--/2026-08-11T09-37-57-248Z_d337d6b8-0b3c-4bbe-8034-939d7c48f246.jsonl",
    ".omp/agent/sessions/-tmp-omp-teste/2026-09-03T21-35-10-766Z_01a06932-79ae-77e9-b95a-286b6e2e9288.jsonl",
    ".kimi-code/sessions/wd_hangar_5112ff7a84e0/session_ab697d05-66da-4b2a-8e80-3d769951e752/agents/main/wire.jsonl",
    ".codex-b/sessions/2026/09/23/rollout-2026-09-23T17-41-59-01a0d000-f6ac-74e3-b19b-98d42af1a712.jsonl",
    ".claude-b/projects/-tmp-cx-probe-work/f8f12de6-7941-4bd0-8f0c-02bc0b4b7f53.jsonl",
    ".claude-a/projects/-home-jefferson/42a7c450-7f7e-4fd7-84ed-ee699d11098d.jsonl",
    ".claude-b/projects/-home-jefferson-Projetos-hangar-mobile-deliveries-cad3e6fe-t32/db401d8f-fc08-463c-a3cc-4734fc5dc634.jsonl",
    ".claude-b/projects/-home-jefferson-Projetos-hangar/db401d8f-fc08-463c-a3cc-4734fc5dc634.jsonl",
    ".claude-b/projects/-home-jefferson-Projetos-hangar-computer-control-9c0b634f-t1/0cc60e6c-eafc-4915-9936-f0c7b81191d9.from-a.jsonl",
    ".claude-b/projects/-home-jefferson-Projetos-hangar/a5a5a5a5-0000-4000-8000-000000000001.jsonl",
    ".claude-a/projects/-home-jefferson-Projetos-hangar/75fea57d-2237-43fe-a669-bb1ed97c6eae.jsonl",
    ".claude-a/projects/-home-jefferson-Projetos-hangar/75fea57d-2237-43fe-a669-bb1ed97c6eae/subagents/agent-a23f817306f1d1b6a.jsonl",
    ".claude-a/projects/-home-jefferson-Projetos-hangar-computer-control-9c0b634f-t1/0cc60e6c-eafc-4915-9936-f0c7b81191d9.jsonl",
];
const RESERVE: &str = ".claude-a/projects/-home-jefferson/f2afaa93-d2aa-45db-9d68-b430c22deab2.jsonl";
const NORMAL_CWD: &str = "/home/jefferson/Projetos/hangar-computer-control-9c0b634f-t1";
const HANGAR: &str = "-home-jefferson-Projetos-hangar";
const INTERNAL: &str = "a5a5a5a5-0000-4000-8000-000000000001";
const MOVED: &str = "db401d8f-fc08-463c-a3cc-4734fc5dc634";
const MOVED_OLD_PROJECT: &str = "-home-jefferson-Projetos-hangar-mobile-deliveries-cad3e6fe-t32";
const THREAD: &str = "019f99de-9572-7221-89c0-80c62f883d44";
const TRANSFER: &str = "a563a017-af37-42e8-a8e5-2bd837584f8e";

fn fixtures() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/search") }

fn capture(mode: Mode) -> Value {
    let name = match mode { Mode::Index => "archive_index.json", Mode::NoIndex => "archive_noindex.json" };
    let raw = std::fs::read_to_string(fixtures().join("contract/archive").join(name)).unwrap();
    serde_json::from_str::<Value>(&raw).unwrap()["data"].clone()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() { copy_tree(&entry.path(), &target) } else { std::fs::copy(entry.path(), &target).unwrap(); }
    }
}

fn set_mtime(path: &Path, at: SystemTime) {
    std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
}

#[derive(Clone, Copy, PartialEq)]
enum Mode { Index, NoIndex }

struct Harness {
    _dir: tempfile::TempDir,
    home: PathBuf,
    address: SocketAddr,
    client: reqwest::Client,
    search: hangar_server::search::Index,
    /// O diário do índice: (código, detalhe).
    reports: Arc<Mutex<Vec<(&'static str, String)>>>,
    list: Arc<hangar_server::list::bridge::ListBridge>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// O cadastro de convidados com login deste servidor.
    guests: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) { for task in &self.tasks { task.abort(); } }
}

/// O HOME da captura: fixtures copiadas, mtimes fixos, a reserva de agora há pouco e o nome fechado
/// da cópia mais nova de `db401d8f`.
fn prepare_home(home: &Path) {
    copy_tree(&fixtures().join("home"), home);
    let index = home.join(".kimi-code/session_index.jsonl");
    // Escapado como texto JSON: o `\` do caminho do Windows quebrava a linha do índice do Kimi.
    let escaped = serde_json::to_string(&*home.to_string_lossy()).unwrap();
    std::fs::write(&index, std::fs::read_to_string(&index).unwrap().replace("{HOME}", escaped.trim_matches('"'))).unwrap();
    for (i, rel) in MTIMES.iter().enumerate() {
        set_mtime(&home.join(rel), UNIX_EPOCH + Duration::from_secs(T0 + 100 * (i as u64 + 1)));
    }
    set_mtime(&home.join(RESERVE), SystemTime::now() - Duration::from_secs(60));
    let moved_new = home.join(MTIMES[8]).canonicalize().unwrap();
    std::fs::write(home.join(".claude-a/closed-sessions.json"),
        json!({moved_new.to_string_lossy(): {"name": "nome-fechado", "closed_at": T0}}).to_string()).unwrap();
}

impl Harness {
    async fn new(mode: Mode) -> Self { Self::with(mode, |_| {}).await }

    /// `edit` mexe no HOME antes do índice ser montado.
    async fn with(mode: Mode, edit: impl FnOnce(&Path)) -> Self { Self::build(mode, edit, &[]).await }

    /// `extra`: variáveis a mais no ambiente das contas, com `{HOME}` trocado pelo HOME do teste.
    async fn build(mode: Mode, edit: impl FnOnce(&Path), extra: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("home");
        prepare_home(&home);
        edit(&home);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut state = AppState::new(Config { listen: address, internal_secret: SECRET.into(), auth_token: OWNER.into(),
            log_path: None, trusted: TrustedHosts::parse("127.0.0.1") });
        hangar_server::accounts::quotas::disable_open_network_read();
        let claude = home.join(".claude-a");
        let env = [("HOME", home.to_string_lossy().into_owned()), ("USERPROFILE", home.to_string_lossy().into_owned()),
            ("CLAUDE_CONFIG_DIR", claude.to_string_lossy().into_owned())];
        let extra = extra.iter().map(|(k, v)| (*k, v.replace("{HOME}", &home.to_string_lossy())));
        state.accounts = hangar_server::accounts::AccountService::new(hangar_server::accounts::environment::AccountEnvironment::from_map(
            env.into_iter().chain(extra).map(|(k, v)| (k.to_owned(), v)).collect()));
        // O índice numa pasta própria, com as duas contas da captura.
        let dirs = vec![claude.to_string_lossy().into_owned(), home.join(".claude-b").to_string_lossy().into_owned()];
        let server_dir = claude.clone();
        let accounts: hangar_server::search::AccountSource = Arc::new(move || Ok(hangar_server::search::server_accounts(&dirs, &server_dir)));
        let reports = Arc::new(Mutex::new(Vec::new()));
        let diary = reports.clone();
        let search = hangar_server::search::Index::new(&dir.path().join("idx"), accounts,
            Arc::new(move |code, detail| diary.lock().unwrap().push((code, detail))), Default::default())
            .with_agents(hangar_server::search_host::agents(&state.accounts.env));
        if mode == Mode::Index { search.update().unwrap(); }
        state.search = search.clone();
        let list = Arc::new(live_list(dir.path(), &home));
        state.list = list.clone();
        let guests = dir.path().join("guests.json");
        state.login_guests = Arc::new(hangar_server::login_guests::Service::new(hangar_server::login_guests::Settings {
            guests: guests.clone(), vault: dir.path().join("vault.json"), runtime_config: dir.path().join("runtime-config.json"),
            sync_enabled: false, bootstrap: String::new(), secret: b"fixture".to_vec(), secure: false, rate_max: 10.into(), rate_window: 300.into() }));
        let app = router(Arc::new(state));
        let server = tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
        Self { _dir: dir, home, address, client: reqwest::Client::new(), search, reports, list, tasks: vec![server], guests }
    }

    fn reported(&self, code: &str) -> usize { self.reports.lock().unwrap().iter().filter(|(c, _)| *c == code).count() }

    fn url(&self, path: &str) -> String { format!("http://{}{path}", self.address) }

    /// (status, corpo com o HOME trocado por `{HOME}`, como a captura).
    async fn get(&self, path: &str) -> (u16, Value) {
        let response = self.client.get(self.url(path)).bearer_auth(OWNER).send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap().replace(&*self.home.to_string_lossy(), "{HOME}");
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    fn dir(&self, name: &str) -> String { self.home.join(name).to_string_lossy().into_owned() }

    /// Cadastra a convidada `ana`, presa a `root`, e devolve o token dela.
    fn guest(&self, root: &str) -> &'static str {
        let hash = hangar_server::login_guests::store::hash(GUEST.as_bytes());
        std::fs::write(&self.guests, json!({"guests": [{"id": "ana", "name": "Ana", "root": root, "token_hash": hash}], "sessions": {}})
            .to_string()).unwrap();
        GUEST
    }

    async fn get_as(&self, token: &str, path: &str) -> (u16, Value) {
        let response = self.client.get(self.url(path)).bearer_auth(token).send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }
}

const GUEST: &str = "token-da-convidada";
const NORMAL_PROJECT: &str = "-home-jefferson-Projetos-hangar-computer-control-9c0b634f-t1";
const NORMAL_SID: &str = "0cc60e6c-eafc-4915-9936-f0c7b81191d9";
const HANGAR_SID: &str = "75fea57d-2237-43fe-a669-bb1ed97c6eae";

/// O convidado com login vê no Arquivo só as conversas cuja pasta fica dentro da dele, ignora a
/// conta pedida e não sabe se uma pasta de fora existe; o dono continua vendo tudo.
#[tokio::test]
async fn guest_archive_stays_inside_its_root() {
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::new(mode).await;
        let token = h.guest(NORMAL_CWD);
        let closed = |rel: &str| h.home.join(rel).canonicalize().unwrap().to_string_lossy().into_owned();
        std::fs::write(h.home.join(".claude-a/closed-sessions.json"), json!({closed(MTIMES[8]): {"name": "nome-fechado", "closed_at": T0},
            closed(MTIMES[13]): {"name": "sessao-do-dono", "closed_at": T0}}).to_string()).unwrap();
        // Conta, caminhos das contas e nome de sessão do dono não chegam ao convidado.
        let scrubbed = |v: &Value| v.as_array().unwrap().iter().all(|e| e["config_dir"].is_null() && e["conta"] == ""
            && e["codex_home"].is_null() && e["codex_account"].is_null() && e["name"].is_null());
        let inside = |v: &Value| !v.as_array().unwrap().is_empty()
            && v.as_array().unwrap().iter().all(|e| e["cwd"].as_str().is_some_and(|c| Path::new(c).starts_with(NORMAL_CWD)));
        let (status, folders) = h.get_as(token, "/api/archive").await;
        assert_eq!(status, 200, "{folders}");
        assert!(inside(&folders), "{folders}");
        let (status, recent) = h.get_as(token, "/api/archive/recent").await;
        assert_eq!(status, 200, "{recent}");
        assert!(inside(&recent), "{recent}");
        assert!(scrubbed(&recent), "{recent}");
        let (status, list) = h.get_as(token, &format!("/api/archive/{NORMAL_PROJECT}?config_dir=/conta/do/dono")).await;
        assert_eq!(status, 200, "a conta pedida não vale para o convidado: {list}");
        assert!(inside(&list), "{list}");
        assert!(scrubbed(&list), "{list}");
        let (_, owner_list) = h.get(&format!("/api/archive/{NORMAL_PROJECT}")).await;
        assert!(owner_list.as_array().unwrap().iter().any(|e| e["name"] == "sessao-do-dono" && !e["config_dir"].is_null()), "{owner_list}");
        assert_eq!(h.get_as(token, &format!("/api/archive/{HANGAR}")).await.0, 404, "pasta de fora é inexistente");
        let (status, by_cwd) = h.get_as(token, &format!("/api/archive-por-cwd?cwd={}", enc("/home/jefferson/Projetos/hangar"))).await;
        assert_eq!((status, by_cwd), (200, json!([])));
        let (status, history) = h.get_as(token, &format!("/api/archive/{NORMAL_PROJECT}/{NORMAL_SID}/history")).await;
        assert_eq!(status, 200, "{history}");
        let (status, history) = h.get_as(token, &format!("/api/archive/{HANGAR}/{HANGAR_SID}/history")).await;
        assert_eq!((status, history["detail"]["code"].as_str()), (404, Some("erro_transcript_nao_encontrado")), "{history}");
        let response = h.client.post(h.url(&format!("/api/archive/{HANGAR}/{HANGAR_SID}/resume"))).bearer_auth(token).send().await.unwrap();
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap();
        assert_eq!((status, body["detail"]["code"].as_str()), (404, Some("erro_transcript_nao_encontrado")), "retomar só do Arquivo dele: {body}");
        let response = h.client.post(h.url(&format!("/api/archive/{HANGAR}/{HANGAR_SID}/resume"))).bearer_auth(token)
            .json(&json!({"provider": "bogus"})).send().await.unwrap();
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap();
        assert_eq!((status, body["detail"]["code"].as_str()), (400, Some("erro_provider_invalido")), "{body}");
        let (_, owner) = h.get("/api/archive").await;
        assert!(owner.as_array().unwrap().iter().any(|f| f["project"] == HANGAR), "o dono continua vendo tudo: {owner}");
    }
}

/// A lista do dono com uma sessão Claude viva (`sessao-viva`) no transcript normal da captura.
fn live_list(root: &Path, home: &Path) -> hangar_server::list::bridge::ListBridge {
    use hangar_server::list::bridge::{ListBridge, ListEnv, parse_dirs};
    let script = root.join("tmux");
    crate::write_executable(&script, format!(
        "#!/bin/sh\n[ \"$1\" = list-panes ] || {{ printf '● pronto\\n❯\\n'; exit 0; }}\nprintf 'sessao-viva\\t1\\t\\t{NORMAL_CWD}\\t%%0\\t\\t\\t\\t0\\t0\\n'\n"));
    let dirs = parse_dirs(&json!({"home": home, "claude": home.join(".claude-a"), "codex_home": home.join(".codex"),
        "pi_sessions": home.join(".pi/agent/sessions"), "omp_config": home.join(".omp"),
        "omp_agent": home.join(".omp/agent"), "kimi_home": home.join(".kimi-code")}).to_string());
    ListBridge::new(ListEnv { mux: hangar_server::list::mux::Mux::with_program(&script, Duration::from_secs(5)),
        capture_program: script.into_os_string(), procs: Arc::new(hangar_server::list::procs::SystemProcs::default()), dirs },
        hangar_server::list::facts::FactsClient::new())
}

/// F8 (só com o índice: fora dele a conversa interna entra, como no Python) e F9 numa lista de
/// conversas da captura.
fn accepted(entries: &Value, mode: Mode) -> Value {
    Value::Array(entries.as_array().unwrap().iter().filter(|e| {
        !(mode == Mode::Index && e["session_id"] == INTERNAL) && !(e["session_id"] == MOVED && e["project"] == MOVED_OLD_PROJECT)
    }).cloned().collect())
}

/// O `msg` das contas Codex: o roteiro de captura escreve "conta", a rota escreve a frase.
fn account_msg(v: &Value) -> Value {
    let mut v = v.clone();
    if v["detail"]["code"].as_str().is_some_and(|c| c.starts_with("codex_account")) { v["detail"]["msg"] = Value::Null; }
    v
}

fn enc(text: &str) -> String { form_urlencoded::byte_serialize(text.as_bytes()).collect() }

fn sids(v: &Value) -> Vec<&str> { v.as_array().unwrap().iter().map(|e| &e["session_id"].as_str().unwrap()[..8]).collect() }

/// ARQ-01: as quatro rotas são só do dono; sem token o Rust recusa com 401.
#[tokio::test]
async fn arq01_owner_only() {
    let h = Harness::new(Mode::NoIndex).await;
    for path in ["/api/archive", format!("/api/archive/{HANGAR}").as_str(), "/api/archive/recent", "/api/archive-por-cwd?cwd=/x"] {
        let response = h.client.get(h.url(path)).send().await.unwrap();
        assert_eq!(response.status(), 401, "{path}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["detail"]["code"], "erro_nao_autorizado", "{path}");
    }
    let response = h.client.get(h.url(&format!("/api/archive?token={OWNER}"))).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

/// O esperado da lista de pastas: F8 (com o índice) tira `a5a5a5a5` da contagem e F9 tira a pasta
/// que só tinha a cópia velha de `db401d8f`.
fn folders_expected(mode: Mode) -> Value {
    let mut folders = capture(mode)["folders"].as_array().unwrap().clone();
    folders.retain(|f| f["project"] != MOVED_OLD_PROJECT);
    let internal = u64::from(mode == Mode::Index);
    for f in folders.iter_mut().filter(|f| f["project"] == HANGAR) { f["count"] = json!(f["count"].as_u64().unwrap() - internal); }
    Value::Array(folders)
}

/// ARQ-02, 03, 04, 05, 06, 08, 09, 14, 16, F8, F9, M4: as pastas de todas as contas somadas, com os
/// outros agentes na pasta do Claude, mtime desc, com e sem índice.
#[tokio::test]
async fn arq02_folders_match_the_python() {
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::new(mode).await;
        let (status, body) = h.get("/api/archive").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body, folders_expected(mode));
    }
}

/// ARQ-22..28, 36, 37, PRV-04, 06..08, 11..14, 17, F8, F9: cada pasta da captura, com prévia, última
/// mensagem, conta, viva, nome no fechamento e os outros agentes; erros de caminho e de pasta.
#[tokio::test]
async fn arq22_folder_conversations_match_the_python() {
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::new(mode).await;
        for (project, want) in capture(mode)["folder"].as_object().unwrap() {
            let (status, body) = h.get(&format!("/api/archive/{}", enc(project))).await;
            assert_eq!(status, want["status"].as_u64().unwrap() as u16, "{project}: {body}");
            let want = if want["body"].is_array() { accepted(&want["body"], mode) } else { want["body"].clone() };
            assert_eq!(body, want, "{project}");
        }
    }
}

/// ARQ-29, 30, PRV-15, 17: `codex_account` filtra o Codex antes do teto; conta desconhecida ou de
/// nome inválido é o erro da conta, com a frase do `_erro_conta_codex`.
#[tokio::test]
async fn arq29_folder_codex_account() {
    let h = Harness::new(Mode::Index).await;
    for (case, want) in capture(Mode::Index)["folder_codex_account"].as_object().unwrap() {
        let (project, account) = case.split_once('|').unwrap();
        let (status, body) = h.get(&format!("/api/archive/{project}?codex_account={}", enc(account))).await;
        assert_eq!(status, want["status"].as_u64().unwrap() as u16, "{case}: {body}");
        let want = if want["body"].is_array() { accepted(&want["body"], Mode::Index) } else { account_msg(&want["body"]) };
        assert_eq!(account_msg(&body), want, "{case}");
    }
    let (_, body) = h.get(&format!("/api/archive/{HANGAR}?codex_account=zz")).await;
    assert_eq!(body["detail"]["msg"], "conta Codex não encontrada");
    let (_, body) = h.get(&format!("/api/archive/{HANGAR}?codex_account=BAD%20NAME")).await;
    assert_eq!(body["detail"]["msg"], "nome de conta Codex inválido");
}

/// ARQ-34, 35, F7, F8, F9: as mais novas de tudo, `cap` limitado a 1..100; a reserva sem usuário
/// (a mais nova de todas) não toma a vaga de `cap=1`.
#[tokio::test]
async fn arq34_recent() {
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::new(mode).await;
        let all = accepted(&capture(mode)["recent"]["500"], mode);
        let first = |n: usize| Value::Array(all.as_array().unwrap()[..n].to_vec());
        for (query, want) in [("?cap=1", first(1)), ("?cap=3", first(3)), ("", all.clone()), ("?cap=0", first(1)),
            ("?cap=500", all.clone()), ("?cap=-4", first(1))] {
            let (status, body) = h.get(&format!("/api/archive/recent{query}")).await;
            assert_eq!(status, 200, "{query}: {body}");
            assert_eq!(body, want, "{query}");
        }
        let third = if mode == Mode::Index { "db401d8f" } else { "a5a5a5a5" };
        assert_eq!(sids(&first(3)), ["0cc60e6c", "75fea57d", third]);
        assert_eq!(capture(mode)["recent"]["40"], capture(mode)["recent"]["500"]);
        let (status, body) = h.get("/api/archive/recent?cap=abc").await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["detail"][0]["loc"], json!(["query", "cap"]));
    }
}

/// ARQ-05, 07, 31, 32, 33, F8, F9: as conversas de uma pasta pelo cwd, do agente e da conta pedidos;
/// pasta sem conversa é `[]`; conta e agente inválidos são 400.
#[tokio::test]
async fn arq31_by_cwd() {
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::new(mode).await;
        let (a, b) = (h.dir(".claude-a"), h.dir(".claude-b"));
        let hangar = "/home/jefferson/Projetos/hangar";
        let fixture = "/tmp/hangar-native-task4-fixture-jf";
        for (case, want) in capture(mode)["por_cwd"].as_object().unwrap() {
            let query = match case.as_str() {
                "hangar|claude|a" => format!("cwd={hangar}&config_dir={}", enc(&a)),
                "hangar|claude|b" => format!("cwd={hangar}&config_dir={}", enc(&b)),
                "hangar|claude|bad_dir" => format!("cwd={hangar}&config_dir=/nao/conta"),
                "hangar|bad_provider" => format!("cwd={hangar}&provider=gemini"),
                "hangar|claude|cap1" => format!("cwd={hangar}&cap=1"),
                "hangar|codex|b" => format!("cwd={hangar}&provider=codex&codex_account=b"),
                "fixture-jf|codex|b" => format!("cwd={fixture}&provider=codex&codex_account=b"),
                "fixture-jf|codex|default" => format!("cwd={fixture}&provider=codex&codex_account=default"),
                "fixture-jf|codex|zz" => format!("cwd={fixture}&provider=codex&codex_account=zz"),
                other => {
                    let (cwd, provider) = other.rsplit_once('|').unwrap();
                    format!("cwd={}&provider={provider}", enc(cwd))
                }
            };
            let (status, body) = h.get(&format!("/api/archive-por-cwd?{query}")).await;
            assert_eq!(status, want["status"].as_u64().unwrap() as u16, "{case}: {body}");
            let want = if want["body"].is_array() { accepted(&want["body"], mode) } else { account_msg(&want["body"]) };
            assert_eq!(account_msg(&body), want, "{case}");
        }
        let (status, body) = h.get("/api/archive-por-cwd").await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["detail"][0]["loc"], json!(["query", "cwd"]));
    }
}

/// M4: com o índice pronto, a lista não abre o transcript: o conteúdo trocado no disco, com o mesmo
/// tamanho e o mesmo mtime, não muda prévia nem última mensagem.
#[tokio::test]
async fn m4_index_listing_does_not_read_the_transcript() {
    let h = Harness::new(Mode::Index).await;
    let path = h.home.join(MTIMES[11]);
    let (size, modified) = { let md = std::fs::metadata(&path).unwrap(); (md.len(), md.modified().unwrap()) };
    std::fs::write(&path, vec![b'x'; size as usize]).unwrap();
    set_mtime(&path, modified);
    let (status, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, accepted(&capture(Mode::Index)["folder"][HANGAR]["body"], Mode::Index));
}

/// F8 sem custo de leitura: com o índice não pronto, a lista de pastas abre só os transcripts que o
/// Python abria (o cabeçalho do mais novo de cada pasta por conta e a varredura da reserva recente).
/// A cópia de `db401d8f` em `-home-jefferson-Projetos-hangar` não é a mais nova da pasta: não abre.
// Só o inotify avisa abertura de arquivo; nos outros sistemas o contador ficaria sempre vazio.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn f8_folders_without_index_open_only_what_the_python_opened() {
    let h = Harness::new(Mode::NoIndex).await;
    let opened = Arc::new(Mutex::new(std::collections::HashSet::new()));
    let seen = opened.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event && matches!(event.kind, notify::EventKind::Access(notify::event::AccessKind::Open(_))) {
            seen.lock().unwrap().extend(event.paths.into_iter().filter(|p| p.extension().is_some_and(|e| e == "jsonl")));
        }
    }).unwrap();
    for projects in [".claude-a/projects", ".claude-b/projects"] {
        notify::Watcher::watch(&mut watcher, &h.home.join(projects), notify::RecursiveMode::Recursive).unwrap();
    }
    let (status, body) = h.get("/api/archive").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, folders_expected(Mode::NoIndex));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let python: std::collections::HashSet<PathBuf> = [MTIMES[13], MTIMES[11], RESERVE, MTIMES[6], MTIMES[5], MTIMES[10], MTIMES[7]]
        .iter().map(|rel| h.home.join(rel)).collect();
    let opened = opened.lock().unwrap().clone();
    assert!(!opened.is_empty(), "o observador não viu nenhuma abertura");
    let extra: Vec<_> = opened.difference(&python).collect();
    assert!(extra.is_empty(), "abriu além do Python: {extra:?}");
}

/// Cada abertura de `.jsonl`/`.json` dentro de `roots` enquanto `during` roda (o inotify avisa cada uma).
#[cfg(target_os = "linux")]
async fn opened_during<F: std::future::Future<Output = ()>>(roots: &[PathBuf], during: F) -> Vec<PathBuf> {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = opened.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event && matches!(event.kind, notify::EventKind::Access(notify::event::AccessKind::Open(_))) {
            seen.lock().unwrap().extend(event.paths.into_iter().filter(|p| p.extension().is_some_and(|e| e == "jsonl" || e == "json")));
        }
    }).unwrap();
    for root in roots { notify::Watcher::watch(&mut watcher, root, notify::RecursiveMode::Recursive).unwrap(); }
    during.await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(watcher);
    opened.lock().unwrap().clone()
}

/// M4 nos outros agentes: com o índice pronto, pastas, conversas e recentes não abrem o transcript de
/// Codex, Pi, omp nem Kimi (cabeçalho e última mensagem vêm do índice); fora do índice, o disco.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn m4_agents_listing_with_the_index_opens_no_agent_transcript() {
    let agents: Vec<PathBuf> = [".codex/sessions", ".codex-b/sessions", ".pi/agent/sessions", ".omp/agent/sessions", ".kimi-code/sessions"]
        .iter().map(PathBuf::from).collect();
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::new(mode).await;
        let roots: Vec<PathBuf> = agents.iter().map(|r| h.home.join(r)).collect();
        let opened = opened_during(&roots, async {
            for path in ["/api/archive".to_owned(), format!("/api/archive/{HANGAR}"), "/api/archive/recent".to_owned()] {
                let (status, body) = h.get(&path).await;
                assert_eq!(status, 200, "{path}: {body}");
            }
        }).await;
        let transcripts: Vec<PathBuf> = MTIMES[..5].iter().map(|rel| h.home.join(rel)).collect();
        let read: Vec<&PathBuf> = transcripts.iter().filter(|p| opened.contains(*p)).collect();
        match mode {
            Mode::Index => assert!(read.is_empty(), "abriu transcript de agente com o índice pronto: {read:?}"),
            Mode::NoIndex => assert_eq!(read.len(), 5, "sem índice o disco é lido: {opened:?}"),
        }
    }
}

/// ARQ-15: índice ilegível cai no disco; a resposta é a mesma.
#[tokio::test]
async fn arq15_unreadable_index_falls_back_to_disk() {
    let h = Harness::new(Mode::NoIndex).await;
    std::fs::create_dir_all(h.search.path().parent().unwrap()).unwrap();
    std::fs::write(h.search.path(), b"isto nao e sqlite").unwrap();
    let (status, body) = h.get("/api/archive").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, folders_expected(Mode::NoIndex));
    let (_, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
    assert_eq!(body, accepted(&capture(Mode::NoIndex)["folder"][HANGAR]["body"], Mode::NoIndex));
}

/// ARQ-10, 11: arquivo parado há mais de 15 min conta como conversa (a reserva velha aparece, como no
/// Python), com e sem índice; a de agora há pouco, sem linha `user` nem prévia, não.
#[tokio::test]
async fn arq10_old_reserve() {
    let old = |home: &Path| set_mtime(&home.join(RESERVE), SystemTime::now() - Duration::from_secs(20 * 60));
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, old).await;
        let (_, body) = h.get("/api/archive/-home-jefferson").await;
        assert_eq!(sids(&body), ["f2afaa93", "42a7c450"]);
        let h = Harness::new(mode).await;
        let (_, body) = h.get("/api/archive/-home-jefferson").await;
        assert_eq!(sids(&body), ["42a7c450"]);
    }
}

/// F12: com o índice, a última mensagem real vale mesmo antes do último 1 MB do arquivo.
#[tokio::test]
async fn f12_index_keeps_the_last_message_beyond_one_megabyte() {
    let big = |home: &Path| {
        let path = home.join(MTIMES[6]);
        let mut raw = std::fs::read(&path).unwrap();
        for _ in 0..3 {
            raw.extend(json!({"type": "progress", "data": "x".repeat(600_000)}).to_string().bytes());
            raw.push(b'\n');
        }
        std::fs::write(&path, raw).unwrap();
        set_mtime(&path, UNIX_EPOCH + Duration::from_secs(T0 + 700));
    };
    let want = capture(Mode::Index)["folder"]["-home-jefferson"]["body"][0]["ultima"].clone();
    assert_ne!(want, "");
    let h = Harness::with(Mode::Index, big).await;
    let (_, body) = h.get("/api/archive/-home-jefferson").await;
    assert_eq!(body[0]["ultima"], want);
    let h = Harness::with(Mode::NoIndex, big).await;
    let (_, body) = h.get("/api/archive/-home-jefferson").await;
    assert_eq!(body[0]["ultima"], "", "sem o índice o fim lido é o do Python");
}

/// PRV-03: agente que falha sai da lista sem derrubar os outros (Codex com rollout em duas contas).
#[cfg(unix)]
#[tokio::test]
async fn prv03_broken_agent_does_not_drop_the_others() {
    let broken = |home: &Path| {
        std::fs::remove_dir_all(home.join(".codex-b/sessions")).unwrap();
        std::os::unix::fs::symlink(home.join(".codex/sessions"), home.join(".codex-b/sessions")).unwrap();
    };
    let h = Harness::with(Mode::Index, broken).await;
    let (status, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(sids(&body), ["75fea57d", "db401d8f", "session_"]);
    let (_, body) = h.get("/api/archive-por-cwd?cwd=/home/jefferson/Projetos/hangar/.worktrees/contas-modelos&provider=pi").await;
    assert_eq!(sids(&body), ["d337d6b8"]);
}

/// PRV-12: sessão Kimi sem `wire.jsonl` fica fora.
#[tokio::test]
async fn prv12_kimi_without_wire_is_left_out() {
    let h = Harness::with(Mode::Index, |home: &Path| std::fs::remove_file(home.join(MTIMES[3])).unwrap()).await;
    let (_, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
    assert_eq!(sids(&body), ["75fea57d", "db401d8f", "01a05511"]);
}

/// PRV-07: subagente do Pi e do omp (`<stem>/…`) não é conversa.
#[tokio::test]
async fn prv07_pi_subagents_are_left_out() {
    let sub = |home: &Path| {
        let main = home.join(MTIMES[1]);
        let nested = main.with_extension("").join("task/run-1");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::copy(&main, nested.join("session.jsonl")).unwrap();
    };
    let h = Harness::with(Mode::Index, sub).await;
    let (_, body) = h.get("/api/archive/recent").await;
    assert_eq!(body.as_array().unwrap().iter().filter(|e| e["provider"] == "pi").count(), 1);
}

/// ARQ-27: `closed-sessions.json` corrompido não derruba a lista; fica sem nome.
#[tokio::test]
async fn arq27_corrupt_closed_names() {
    let h = Harness::with(Mode::Index, |home: &Path| std::fs::write(home.join(".claude-a/closed-sessions.json"), "{").unwrap()).await;
    let (status, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.as_array().unwrap().iter().all(|e| e["name"].is_null()), "{body}");
}

fn sha(bytes: &[u8]) -> String { ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect() }

fn line(row: &Value) -> String { format!("{row}\n") }

/// Um rollout que veio de uma transferência Claude→Codex sem turno novo: o fim cru é a mensagem
/// importada ("ok"), o da composição é a última da origem ("antigo").
fn transferred(home: &Path, phase: &str) -> PathBuf {
    let base = home.join("transfer");
    std::fs::create_dir_all(&base).unwrap();
    let rows = [
        json!({"type": "user", "uuid": "u1", "parentUuid": null, "timestamp": "2026-01-01T00:00:00Z",
            "message": {"role": "user", "content": [{"type": "text", "text": "ok"}]}}),
        json!({"type": "assistant", "uuid": "after", "parentUuid": "u1", "timestamp": "2026-01-01T00:03:00Z",
            "message": {"role": "assistant", "content": "antigo"}}),
    ];
    let snapshot = base.join("snapshot.jsonl");
    let snapshot_bytes: String = rows.iter().map(line).collect();
    std::fs::write(&snapshot, &snapshot_bytes).unwrap();
    let message = json!({"timestamp": "2026-02-01T00:00:00Z", "type": "response_item",
        "payload": {"type": "message", "id": "imported", "role": "user", "content": [{"type": "input_text", "text": "ok"}]}});
    let prefix = line(&json!({"type": "session_meta", "payload": {"id": THREAD, "cwd": base}})) + &line(&message);
    let codex_home = home.join(".codex");
    let rollout = codex_home.join("sessions/2026/02/02").join(format!("rollout-fixture-{THREAD}.jsonl"));
    std::fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    std::fs::write(&rollout, &prefix).unwrap();
    let record = json!({"id": TRANSFER, "name": "s", "source_life": "k:original", "phase": phase,
        "source": {"path": snapshot, "provider": "claude", "digest": sha(snapshot_bytes.as_bytes()), "selected_uuids": ["u1", "after"]},
        "origin_meta": {"provider": "claude", "jsonl": base.join("original.jsonl"), "cwd": base, "key": "original"},
        "destination_meta": {"provider": "codex", "thread_id": THREAD, "codex_home": codex_home, "lifecycle_id": "k:original", "transfer_id": TRANSFER},
        "boundary": {"thread_id": THREAD, "rollout_path": rollout, "min_offset": prefix.len(), "imported_item_ids": ["imported"], "prefix_digest": sha(prefix.as_bytes())},
        "error_code": null});
    let store = home.join(".hangar/conversation-transfers");
    std::fs::create_dir_all(store.join("indexes")).unwrap();
    std::fs::write(store.join(format!("{TRANSFER}.json")), record.to_string()).unwrap();
    let key = format!("[{}, {}]", serde_json::to_string(&codex_home.canonicalize().unwrap()).unwrap(), serde_json::to_string(THREAD).unwrap());
    std::fs::write(store.join("indexes").join(format!("thread-{}.json", sha(key.as_bytes()))), json!([TRANSFER]).to_string()).unwrap();
    base
}

/// ARQ-21: a última mensagem do Codex transferido sai do histórico composto.
#[tokio::test]
async fn arq21_transferred_codex_last_message_is_the_composition() {
    let dir = std::sync::OnceLock::new();
    let h = Harness::with(Mode::Index, |home: &Path| { dir.set(transferred(home, "complete")).unwrap(); }).await;
    let cwd = dir.get().unwrap().to_string_lossy().into_owned();
    let (status, body) = h.get(&format!("/api/archive-por-cwd?cwd={}&provider=codex", enc(&cwd))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(sids(&body), [&THREAD[..8]]);
    assert_eq!(body[0]["ultima"], "antigo");
}

/// PRV-16: transferência em andamento esconde o rollout.
#[tokio::test]
async fn prv16_transfer_in_progress_hides_the_rollout() {
    let dir = std::sync::OnceLock::new();
    let h = Harness::with(Mode::Index, |home: &Path| { dir.set(transferred(home, "imported")).unwrap(); }).await;
    let cwd = dir.get().unwrap().to_string_lossy().into_owned();
    let (status, body) = h.get(&format!("/api/archive-por-cwd?cwd={}&provider=codex", enc(&cwd))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!([]));
}

/// Um rollout com o registro da transferência ilegível sai sozinho, com uma linha no diário; os outros
/// rollouts Codex continuam no Arquivo.
#[tokio::test]
async fn codex_rollout_with_an_unreadable_transfer_record_is_skipped_and_the_rest_listed() {
    let h = Harness::with(Mode::NoIndex, |home: &Path| {
        transferred(home, "complete");
        for entry in std::fs::read_dir(home.join(".hangar/conversation-transfers/indexes")).unwrap().flatten() {
            std::fs::write(entry.path(), "{").unwrap();
        }
    }).await;
    for _ in 0..2 {
        let (status, body) = h.get(&format!("/api/archive-por-cwd?cwd={}&provider=codex", enc("/home/jefferson/Projetos/hangar"))).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(sids(&body), ["01a05511"]);
    }
    assert_eq!(h.reported("arquivo.conversa_ilegivel"), 1, "uma linha por rollout, não por pedido");
}

/// Pasta de projeto sem permissão sai da lista com uma linha no diário; o resto continua.
#[cfg(unix)]
#[tokio::test]
async fn unreadable_project_folder_is_skipped_with_one_diary_line() {
    use std::os::unix::fs::PermissionsExt;
    let locked = std::sync::OnceLock::new();
    let h = Harness::with(Mode::NoIndex, |home: &Path| {
        let dir = home.join(".claude-b/projects/-tmp-cx-probe-work");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        locked.set(dir).unwrap();
    }).await;
    let dir = locked.get().unwrap();
    let readable = std::fs::read_dir(dir).is_ok(); // root lê mesmo assim
    let (status, body) = h.get("/api/archive").await;
    let (_, again) = h.get("/api/archive").await;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable { return; }
    assert_eq!(status, 200, "{body}");
    let projects: Vec<&str> = body.as_array().unwrap().iter().map(|f| f["project"].as_str().unwrap()).collect();
    assert!(projects.contains(&HANGAR) && !projects.contains(&"-tmp-cx-probe-work"), "{projects:?}");
    assert_eq!(body, again);
    assert_eq!(h.reported("arquivo.pasta_ilegivel"), 1, "uma linha por pasta, não por pedido");
}

fn at(secs: u64) -> SystemTime { UNIX_EPOCH + Duration::from_secs(secs) }

fn write_lines(path: &Path, lines: &[Value], mtime: SystemTime) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, lines.iter().map(line).collect::<String>()).unwrap();
    set_mtime(path, mtime);
}

fn user(uuid: &str, text: &str, cwd: &str) -> Value {
    json!({"type": "user", "uuid": uuid, "cwd": cwd, "message": {"role": "user", "content": text}})
}

/// O que o Claude Code grava antes da 1ª mensagem: só `attachment`, com `"user"` citado no texto.
fn attachments(cwd: &str) -> Vec<Value> {
    (0..3).map(|i| json!({"parentUuid": null, "isSidechain": false, "type": "attachment", "uuid": format!("a{i}"), "cwd": cwd,
        "timestamp": "2026-01-01T00:00:00Z", "attachment": {"type": "hook_success", "hookName": "SessionStart:startup",
        "content": "contexto do hook: \"user\" e \"type\""}})).collect()
}

const HANGAR_CWD: &str = "/home/jefferson/Projetos/hangar";

/// ARQ-09, 11 (`test_linha_de_usuario_sem_previa_continua_listada`, `test_pasta_so_com_reserva_nao_aparece`):
/// linha `user` com `isMeta`, sem prévia, mantém a conversa; `"user"` dentro de `attachment` não conta,
/// e a pasta só com essa reserva não aparece.
#[tokio::test]
async fn arq11_meta_user_line_lists_and_a_reserve_only_folder_does_not() {
    fn edit(home: &Path) {
        let projects = home.join(".claude-a/projects");
        let recent = SystemTime::now() - Duration::from_secs(60);
        write_lines(&projects.join("-home-u-proj/55555555-5555-4555-8555-555555555555.jsonl"), &attachments("/home/u/proj"), recent);
        let mut lines = attachments("/home/u/meta");
        lines.push(json!({"type": "user", "uuid": "m1", "isMeta": true, "cwd": "/home/u/meta",
            "message": {"role": "user", "content": "Caveat: meta"}}));
        write_lines(&projects.join("-home-u-meta/66666666-6666-4666-8666-666666666666.jsonl"), &lines, recent);
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (_, folders) = h.get("/api/archive").await;
        let count = |p: &str| folders.as_array().unwrap().iter().find(|f| f["project"] == p).map(|f| f["count"].clone());
        assert_eq!((count("-home-u-meta"), count("-home-u-proj")), (Some(json!(1)), None));
        assert_eq!(h.get("/api/archive/-home-u-proj").await, (200, json!([])));
        let (_, body) = h.get("/api/archive/-home-u-meta").await;
        assert_eq!(sids(&body), ["66666666"]);
    }
}

/// ARQ-13: transcript que o stat não alcança (link quebrado) sai; conta com `projects` ilegível sai com
/// uma linha no diário e as outras seguem.
#[cfg(unix)]
#[tokio::test]
async fn arq13_dangling_transcript_and_unreadable_account_are_skipped() {
    use std::os::unix::fs::PermissionsExt;
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, |home: &Path| std::os::unix::fs::symlink("/nao/existe.jsonl",
            home.join(".claude-a/projects").join(HANGAR).join("77777777-7777-4777-8777-777777777777.jsonl")).unwrap()).await;
        let (status, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
        assert_eq!(status, 200, "{body}");
        assert!(!sids(&body).contains(&"77777777"), "{body}");
    }
    let h = Harness::new(Mode::NoIndex).await;
    let projects = h.home.join(".claude-b/projects");
    std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read_dir(&projects).is_ok(); // root lê mesmo assim
    let (status, body) = h.get("/api/archive").await;
    std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable { return; }
    assert_eq!(status, 200, "{body}");
    let folders: Vec<&str> = body.as_array().unwrap().iter().map(|f| f["project"].as_str().unwrap()).collect();
    assert!(folders.contains(&HANGAR) && !folders.contains(&"-tmp-cx-probe-work"), "{folders:?}");
    assert_eq!(h.reported("arquivo.pasta_ilegivel"), 1);
}

/// ARQ-17: o cabeçalho é lido nas 60 primeiras linhas (prévia e cwd depois delas ficam de fora, com e sem
/// índice); arquivo que não abre sai com prévia e cwd vazios.
#[tokio::test]
async fn arq17_header_is_read_in_60_lines_and_an_unreadable_file_is_empty() {
    fn edit(home: &Path) {
        let mut lines: Vec<Value> = (0..60).map(|i| json!({"type": "progress", "uuid": format!("p{i}")})).collect();
        lines.push(user("u1", "tarde demais", "/home/u/longo"));
        write_lines(&home.join(".claude-a/projects/-home-u-longo/88888888-8888-4888-8888-888888888888.jsonl"), &lines, at(T0 + 5));
        write_lines(&home.join(".claude-a/projects/-home-u-fechado/99999999-9999-4999-8999-999999999999.jsonl"),
            &[user("u1", "segredo", "/home/u/fechado")], at(T0 + 6));
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (_, body) = h.get("/api/archive/-home-u-longo").await;
        assert_eq!((sids(&body), &body[0]["preview"], &body[0]["cwd"], &body[0]["ultima"]),
            (vec!["88888888"], &json!(""), &Value::Null, &json!("tarde demais")), "{body}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let h = Harness::with(Mode::NoIndex, edit).await;
        let path = h.home.join(".claude-a/projects/-home-u-fechado/99999999-9999-4999-8999-999999999999.jsonl");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::File::open(&path).is_ok();
        let (status, body) = h.get("/api/archive/-home-u-fechado").await;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        if readable { return; }
        assert_eq!(status, 200, "{body}");
        assert_eq!((sids(&body), &body[0]["preview"], &body[0]["cwd"], &body[0]["ultima"]),
            (vec!["99999999"], &json!(""), &Value::Null, &json!("")), "{body}");
    }
}

/// ARQ-24, 34 (`test_teto_corta_as_mais_VELHAS_dos_outros_providers`): o teto 100 vale sobre o total de
/// todos os agentes, mais novas primeiro; corta o Codex mais velho e mantém o Kimi mais novo. Os
/// recentes também param em 100.
#[tokio::test]
async fn arq24_cap_100_cuts_the_oldest_of_any_agent() {
    fn edit(home: &Path) {
        for i in 0..100u64 {
            let sid = format!("{:08x}-0000-4000-8000-{i:012x}", 0xc000_0000u64 + i);
            write_lines(&home.join(".claude-a/projects").join(HANGAR).join(format!("{sid}.jsonl")),
                &[user("u1", &format!("conversa {i}"), HANGAR_CWD)], at(T0 + 150 + i));
        }
    }
    for (mode, oldest) in [(Mode::Index, T0 + 153), (Mode::NoIndex, T0 + 154)] {
        let h = Harness::with(mode, edit).await;
        let (_, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
        let list = body.as_array().unwrap();
        assert_eq!(list.len(), 100);
        assert!(!sids(&body).contains(&"01a05511"), "o Codex mais velho fica fora");
        assert!(sids(&body).contains(&"session_"), "o Kimi mais novo fica");
        assert_eq!(list.last().unwrap()["mtime"].as_f64(), Some(oldest as f64));
        let (_, recent) = h.get("/api/archive/recent?cap=500").await;
        assert_eq!(recent.as_array().unwrap().len(), 100);
    }
}

/// `session_id` na pasta: só as entradas daquela conversa, mesmo além das 100 mais novas; `provider` e
/// `codex_account` estreitam como no resto do Arquivo.
#[tokio::test]
async fn folder_with_session_id_finds_a_conversation_beyond_the_cap() {
    const OLD: &str = "0dd00000-0000-4000-8000-000000000001";
    fn edit(home: &Path) {
        for i in 0..100u64 {
            let sid = format!("{:08x}-0000-4000-8000-{i:012x}", 0xc000_0000u64 + i);
            write_lines(&home.join(".claude-a/projects").join(HANGAR).join(format!("{sid}.jsonl")),
                &[user("u1", &format!("conversa {i}"), HANGAR_CWD)], at(T0 + 150 + i));
        }
        write_lines(&home.join(".claude-a/projects").join(HANGAR).join(format!("{OLD}.jsonl")),
            &[user("u1", "a conversa antiga", HANGAR_CWD)], at(T0 + 10));
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (_, all) = h.get(&format!("/api/archive/{HANGAR}")).await;
        assert!(!sids(&all).contains(&"0dd00000"), "sem o filtro, o teto continua");
        let (status, body) = h.get(&format!("/api/archive/{HANGAR}?session_id={OLD}")).await;
        assert_eq!((status, sids(&body)), (200, vec!["0dd00000"]), "{body}");
        let (_, body) = h.get(&format!("/api/archive/{HANGAR}?session_id=01a05511-e980-71b3-93a9-befda5704b20&provider=codex&codex_account=default")).await;
        assert_eq!(sids(&body), ["01a05511"], "{body}");
        assert_eq!(body[0]["provider"], "codex");
        let (_, body) = h.get(&format!("/api/archive/{HANGAR}?session_id={OLD}&provider=codex")).await;
        assert_eq!(sids(&body), Vec::<&str>::new(), "{body}");
        // Agente desconhecido é ignorado, como antes do filtro: cliente antigo não passa a receber 400.
        let (status, body) = h.get(&format!("/api/archive/{HANGAR}?session_id={OLD}&provider=gemini")).await;
        assert_eq!((status, sids(&body)), (200, vec!["0dd00000"]), "{body}");
    }
}

/// `config_dir` na pasta: a mesma conversa em duas contas mostra a cópia daquela conta; sem ele, a mais
/// nova (F9); conta fora do catálogo é 400.
#[tokio::test]
async fn folder_with_config_dir_lists_that_account_copy() {
    const PROJECT: &str = "-home-jefferson-Projetos-hangar-computer-control-9c0b634f-t1";
    fn edit(home: &Path) {
        let from = home.join(MTIMES[13]);
        let to = home.join(".claude-b/projects").join(PROJECT).join(from.file_name().unwrap());
        std::fs::copy(&from, &to).unwrap();
        set_mtime(&to, UNIX_EPOCH + Duration::from_secs(T0 + 50));
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let pick = |body: &Value| body.as_array().unwrap().iter().filter(|e| e["session_id"] == "0cc60e6c-eafc-4915-9936-f0c7b81191d9")
            .map(|e| e["config_dir"].clone()).collect::<Vec<_>>();
        let (_, body) = h.get(&format!("/api/archive/{PROJECT}")).await;
        assert_eq!(pick(&body), [json!("{HOME}/.claude-a")], "sem a conta, a cópia mais nova");
        let (status, body) = h.get(&format!("/api/archive/{PROJECT}?config_dir={}", enc(&h.dir(".claude-b")))).await;
        assert_eq!((status, pick(&body)), (200, vec![json!("{HOME}/.claude-b")]), "{body}");
        // Outra grafia da mesma pasta: a conta e o `config_dir` devolvido são os do catálogo.
        let (status, body) = h.get(&format!("/api/archive/{PROJECT}?config_dir={}", enc(&format!("{}/", h.dir(".claude-b"))))).await;
        assert_eq!((status, pick(&body)), (200, vec![json!("{HOME}/.claude-b")]), "{body}");
        let (status, body) = h.get(&format!("/api/archive/{PROJECT}?config_dir=/nao/conta")).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (400, Some("erro_config_dir_invalido")), "{body}");
    }
}

/// ARQ-26: `live` pelo caminho real: transcript que é link simbólico continua vivo quando a lista dá
/// o caminho do arquivo de verdade.
#[cfg(unix)]
#[tokio::test]
async fn arq26_symlinked_transcript_is_live_by_its_real_path() {
    let real = |home: &Path| home.join("real/0cc60e6c-eafc-4915-9936-f0c7b81191d9.jsonl");
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, |home: &Path| {
            let path = home.join(MTIMES[13]);
            std::fs::create_dir_all(home.join("real")).unwrap();
            std::fs::rename(&path, real(home)).unwrap();
            std::os::unix::fs::symlink(real(home), &path).unwrap();
        }).await;
        h.list.seed("sessao-viva", &real(&h.home).to_string_lossy());
        let (_, body) = h.get("/api/archive/-home-jefferson-Projetos-hangar-computer-control-9c0b634f-t1").await;
        let entry = body.as_array().unwrap().iter().find(|e| e["session_id"] == "0cc60e6c-eafc-4915-9936-f0c7b81191d9").unwrap();
        assert_eq!(entry["live"], true, "{body}");
    }
}

/// ARQ-27 (`test_list_recent_le_os_nomes_uma_vez`): os nomes das sessões fechadas são lidos uma vez por
/// pedido.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn arq27_closed_names_are_read_once_per_request() {
    let h = Harness::new(Mode::NoIndex).await;
    let names = h.home.join(".claude-a/closed-sessions.json");
    for path in ["/api/archive/recent".to_owned(), format!("/api/archive/{HANGAR}")] {
        let opened = opened_during(&[h.home.join(".claude-a")], async { assert_eq!(h.get(&path).await.0, 200); }).await;
        assert_eq!(opened.iter().filter(|p| **p == names).count(), 1, "{path}");
    }
}

/// ARQ-29, 32, D11 (`test_archive_codex_filtra_a_conta_antes_do_limite`,
/// `test_archive_por_cwd_filtra_provider_antes_do_limite`): conta e agente filtram antes do teto; teto
/// negativo é 0; marcador de conta Codex inválido é 409.
#[tokio::test]
async fn arq29_account_and_agent_filter_before_the_cap() {
    let h = Harness::with(Mode::Index, |home: &Path| {
        let to = home.join(".codex-b/sessions/2026/10/01/rollout-2026-10-01T10-00-00-0b0b0b0b-1111-4222-8333-444444444444.jsonl");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(home.join(MTIMES[0]), &to).unwrap();
        set_mtime(&to, at(T0 + 2000));
    }).await;
    let by_cwd = |query: &str| format!("/api/archive-por-cwd?cwd={}&{query}", enc(HANGAR_CWD));
    for (query, want) in [("provider=codex&cap=1", vec!["0b0b0b0b"]), ("provider=codex&codex_account=default&cap=1", vec!["01a05511"]),
        ("provider=kimi&cap=1", vec!["session_"]), ("cap=-3", vec![])] {
        let (status, body) = h.get(&by_cwd(query)).await;
        assert_eq!(status, 200, "{query}: {body}");
        assert_eq!(sids(&body), want, "{query}");
    }
    std::fs::write(h.home.join(".codex-b/.hangar-codex-conta"), r#"{"version": 1, "id": "outra"}"#).unwrap();
    let (status, body) = h.get(&format!("/api/archive/{HANGAR}?codex_account=b")).await;
    assert_eq!((status, &body["detail"]["code"]), (409, &json!("codex_account_invalid_marker")), "{body}");
}

/// ARQ-33: pedido só do Claude não lê rollout; o do Codex lê (sem índice).
#[cfg(target_os = "linux")]
#[tokio::test]
async fn arq33_claude_only_request_reads_no_rollout() {
    let h = Harness::new(Mode::NoIndex).await;
    let roots = [h.home.join(".codex/sessions"), h.home.join(".codex-b/sessions")];
    let rollout = h.home.join(MTIMES[0]);
    let path = |provider: &str| format!("/api/archive-por-cwd?cwd={}&provider={provider}", enc(HANGAR_CWD));
    let claude = opened_during(&roots, async { assert_eq!(h.get(&path("claude")).await.0, 200); }).await;
    assert!(claude.is_empty(), "{claude:?}");
    let codex = opened_during(&roots, async { assert_eq!(h.get(&path("codex")).await.0, 200); }).await;
    assert!(codex.contains(&rollout), "{codex:?}");
}

/// ARQ-35 (`test_list_recent_cap_1_le_so_a_pasta_mais_nova`): `cap=1` sem índice abre só o que vem antes
/// da primeira conversa: a reserva recente (sem usuário) e a mais nova.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn arq35_recent_cap_1_without_index_opens_only_the_newest() {
    let h = Harness::new(Mode::NoIndex).await;
    let roots = [h.home.join(".claude-a/projects"), h.home.join(".claude-b/projects")];
    let opened = opened_during(&roots, async {
        let (_, body) = h.get("/api/archive/recent?cap=1").await;
        assert_eq!(sids(&body), ["0cc60e6c"]);
    }).await;
    let opened: std::collections::HashSet<PathBuf> = opened.into_iter().collect();
    assert_eq!(opened, [RESERVE, MTIMES[13]].iter().map(|rel| h.home.join(rel)).collect());
}

/// ARQ-06: a conta do processo fora do catálogo entra por último, sem pasta de conta nem rótulo.
#[tokio::test]
async fn arq06_server_account_outside_the_catalog_has_no_label() {
    let h = Harness::build(Mode::NoIndex, |_| {}, &[("CP_CLAUDE_CONFIG_DIRS", "B:{HOME}/.claude-b")]).await;
    let (status, body) = h.get(&format!("/api/archive/{HANGAR}")).await;
    assert_eq!(status, 200, "{body}");
    let entry = |sid: &str| body.as_array().unwrap().iter().find(|e| e["session_id"].as_str().unwrap().starts_with(sid)).unwrap().clone();
    let (a, b) = (entry("75fea57d"), entry("db401d8f"));
    assert_eq!((&a["config_dir"], &a["conta"]), (&Value::Null, &json!("")));
    assert_eq!((&b["config_dir"], &b["conta"]), (&json!("{HOME}/.claude-b"), &json!("B")));
}

fn pi_lines(junk: usize, cwd: &str, sid: &str) -> Vec<Value> {
    let mut lines: Vec<Value> = (0..junk).map(|i| json!({"type": "thinking_level_change", "id": format!("t{i}")})).collect();
    lines.push(json!({"type": "session", "version": 3, "id": sid, "timestamp": "2026-10-01T10:00:00.000Z", "cwd": cwd}));
    lines.push(json!({"type": "message", "id": "m1", "parentId": null, "timestamp": "2026-10-01T10:00:01.000Z",
        "message": {"role": "user", "content": [{"type": "text", "text": "oi"}], "timestamp": 1_790_000_000_000u64}}));
    lines
}

/// PRV-04: o cwd do Pi vem das 5 primeiras linhas (depois delas a conversa sai); arquivo que não abre sai.
#[tokio::test]
async fn prv04_agent_cwd_comes_from_the_first_5_lines() {
    const SIX: &str = "aaaaaaaa-0000-4000-8000-000000000006";
    const FIVE: &str = "aaaaaaaa-0000-4000-8000-000000000005";
    fn edit(home: &Path) {
        let root = home.join(".pi/agent/sessions");
        write_lines(&root.join(format!("--repo-seis--/2026-10-01T10-00-00-000Z_{SIX}.jsonl")), &pi_lines(5, "/repo-seis", SIX), at(T0 + 7));
        write_lines(&root.join(format!("--repo-cinco--/2026-10-01T10-00-00-000Z_{FIVE}.jsonl")), &pi_lines(4, "/repo-cinco", FIVE), at(T0 + 8));
    }
    let pi = |cwd: &str| format!("/api/archive-por-cwd?cwd={cwd}&provider=pi");
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        assert_eq!(h.get(&pi("/repo-seis")).await, (200, json!([])));
        let (_, body) = h.get(&pi("/repo-cinco")).await;
        assert_eq!(sids(&body), ["aaaaaaaa"]);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let h = Harness::with(Mode::NoIndex, edit).await;
        let path = h.home.join(format!(".pi/agent/sessions/--repo-cinco--/2026-10-01T10-00-00-000Z_{FIVE}.jsonl"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::File::open(&path).is_ok();
        let got = h.get(&pi("/repo-cinco")).await;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable { assert_eq!(got, (200, json!([]))); }
    }
}

/// PRV-11: sessão repetida no índice do Kimi: a entrada mais recente (a última) vence.
#[tokio::test]
async fn prv11_kimi_repeated_session_takes_the_last_entry() {
    fn edit(home: &Path) {
        let sid = "session_ab697d05-66da-4b2a-8e80-3d769951e752";
        let index = home.join(".kimi-code/session_index.jsonl");
        let mut text = std::fs::read_to_string(&index).unwrap();
        text.push_str(&line(&json!({"sessionId": sid, "sessionDir": home.join(".kimi-code/sessions/wd_hangar_5112ff7a84e0").join(sid),
            "workDir": "/repo-kimi-novo"})));
        std::fs::write(&index, text).unwrap();
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (_, body) = h.get("/api/archive-por-cwd?cwd=/repo-kimi-novo&provider=kimi").await;
        assert_eq!(sids(&body), ["session_"]);
        assert_eq!(h.get(&format!("/api/archive-por-cwd?cwd={}&provider=kimi", enc(HANGAR_CWD))).await, (200, json!([])));
    }
}

/// PRV-13: rollout em `archived_sessions` entra; o mesmo arquivo pelas duas pastas (link) entra uma vez.
#[cfg(unix)]
#[tokio::test]
async fn prv13_archived_rollouts_enter_once() {
    fn edit(home: &Path) {
        let moved = home.join(MTIMES[4]);
        let archived = home.join(".codex-b/archived_sessions").join(moved.file_name().unwrap());
        std::fs::create_dir_all(archived.parent().unwrap()).unwrap();
        std::fs::rename(&moved, &archived).unwrap();
        let original = home.join(MTIMES[0]);
        let link = home.join(".codex/archived_sessions").join(original.file_name().unwrap());
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&original, link).unwrap();
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (_, body) = h.get("/api/archive-por-cwd?cwd=/tmp/hangar-native-task4-fixture-jf&provider=codex").await;
        assert_eq!(sids(&body), ["01a0d000"]);
        let (_, body) = h.get(&format!("/api/archive-por-cwd?cwd={}&provider=codex", enc(HANGAR_CWD))).await;
        assert_eq!(sids(&body), ["01a05511"]);
    }
}

/// PRV-10 (limitação reproduzida): sessão do omp num perfil (`~/.omp/profiles/<p>/agent`) não entra no
/// Arquivo; só a raiz sem perfil é lida.
#[tokio::test]
async fn prv10_omp_profile_sessions_stay_out() {
    let h = Harness::with(Mode::NoIndex, |home: &Path| {
        let from = home.join(MTIMES[2]);
        let to = home.join(".omp/profiles/x/agent/sessions").join(from.parent().unwrap().file_name().unwrap())
            .join("2026-10-01T10-00-00-000Z_bbbbbbbb-0000-4000-8000-000000000001.jsonl");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(&from, &to).unwrap();
    }).await;
    let cwd = "/tmp/claude-1000/-home-jefferson-Projetos-hangar/ac1a7b0f-d0a7-4e66-8f05-f53ea5d4b4da/scratchpad/omp-teste";
    let (_, body) = h.get(&format!("/api/archive-por-cwd?cwd={}&provider=omp", enc(cwd))).await;
    assert_eq!(sids(&body), ["01a06932"]);
}

/// Uma conversa do agy na conta `account` (`None` = a padrão, no `.gemini`); `workspace` vai ao `history.jsonl` dela.
fn agy_conversation(home: &Path, account: Option<&str>, sid: &str, workspace: Option<&str>, reply: &str, mtime: u64) {
    let dir = match account {
        None => home.join(".gemini"),
        Some(name) => {
            let dir = home.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(".hangar-antigravity-conta"), r#"{"version":1,"id":"x"}"#).unwrap();
            dir
        }
    };
    let data = dir.join("antigravity-cli");
    let transcript = data.join("brain").join(sid).join(".system_generated/logs/transcript_full.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, format!("{}{}",
        line(&json!({"step_index":0,"type":"USER_INPUT","status":"DONE","created_at":"2026-11-23T11:59:12Z",
            "content":"<USER_REQUEST>\nok prova\n</USER_REQUEST>"})),
        line(&json!({"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-11-23T11:59:14Z","content":reply})))).unwrap();
    set_mtime(&transcript, UNIX_EPOCH + Duration::from_secs(mtime));
    if let Some(workspace) = workspace {
        let history = data.join("history.jsonl");
        let before = std::fs::read_to_string(&history).unwrap_or_default();
        std::fs::write(&history, before + &line(&json!({"display":"ok prova","workspace":workspace,"conversationId":sid}))).unwrap();
    }
}

/// As conversas do Antigravity de todas as contas entram no Arquivo pela pasta do `history.jsonl`; sem ela, ficam fora.
#[tokio::test]
async fn antigravity_conversations_of_every_account_enter_by_the_history_folder() {
    fn edit(home: &Path) {
        agy_conversation(home, None, "11111111-1111-1111-1111-111111111111", Some("/tmp/agy-prova"), "resposta padrão", T0 + 5000);
        agy_conversation(home, Some(".antigravity-trabalho"), "22222222-2222-2222-2222-222222222222", Some("/tmp/agy-prova"), "resposta adicional", T0 + 6000);
        agy_conversation(home, None, "33333333-3333-3333-3333-333333333333", None, "sem pasta", T0 + 7000);
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (status, body) = h.get("/api/archive-por-cwd?cwd=/tmp/agy-prova&provider=antigravity").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(sids(&body), ["22222222", "11111111"]);
        let entries = body.as_array().unwrap();
        assert!(entries.iter().all(|e| e["provider"] == "antigravity" && e["project"] == "-tmp-agy-prova" && e["config_dir"].is_null()), "{body}");
        assert_eq!(entries[0]["ultima"], "resposta adicional");
        let (status, folder) = h.get("/api/archive/-tmp-agy-prova?provider=antigravity").await;
        assert_eq!(status, 200, "{folder}");
        assert_eq!(sids(&folder), ["22222222", "11111111"]);
        let (_, folders) = h.get("/api/archive").await;
        let agy = folders.as_array().unwrap().iter().find(|f| f["project"] == "-tmp-agy-prova").cloned();
        assert_eq!(agy.map(|f| (f["count"].clone(), f["cwd"].clone())), Some((json!(2), json!("/tmp/agy-prova"))));
    }
}

/// A conversa do OpenCode entra no Arquivo pelo espelho, na pasta gravada em cada linha; arquivo de outro nome fica fora.
#[tokio::test]
async fn opencode_conversations_enter_by_their_mirror() {
    fn edit(home: &Path) {
        let dir = home.join(".hangar/opencode-transcripts");
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!("{}{}",
            line(&json!({"type":"user","uuid":"msg_1","timestamp":"2026-12-01T10:00:00.000Z","sessionId":"ses_a1","cwd":"/tmp/oc-prova","message":{"role":"user","content":"ok prova"}})),
            line(&json!({"type":"assistant","uuid":"msg_2:0","timestamp":"2026-12-01T10:00:01.000Z","sessionId":"ses_a1","cwd":"/tmp/oc-prova",
                "message":{"role":"assistant","content":[{"type":"text","text":"resposta do OpenCode"}]}})));
        std::fs::write(dir.join("ses_a1.jsonl"), &text).unwrap();
        std::fs::write(dir.join("outra.jsonl"), &text).unwrap();
    }
    for mode in [Mode::Index, Mode::NoIndex] {
        let h = Harness::with(mode, edit).await;
        let (status, body) = h.get("/api/archive-por-cwd?cwd=/tmp/oc-prova&provider=opencode").await;
        assert_eq!(status, 200, "{body}");
        let entries = body.as_array().unwrap();
        assert_eq!(entries.iter().map(|e| (e["session_id"].as_str(), e["ultima"].as_str())).collect::<Vec<_>>(), [(Some("ses_a1"), Some("resposta do OpenCode"))]);
    }
}

#[tokio::test]
async fn transferred_claude_without_a_snapshot_remains_listed_without_injected_preview() {
    let project="-transfer-unreadable";let sid="11111111-1111-4111-8111-111111111111";
    let h=Harness::with(Mode::NoIndex,|home| {
        use hangar_conversation_transfer::{ConversationSource,ImportBoundary,Store,TransferPhase,TransferRecord,digest};
        let source=home.join("source.jsonl");let raw=b"{\"uuid\":\"u\",\"parentUuid\":null,\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Pedido original\"}}\n";
        std::fs::write(&source,raw).unwrap();
        let context=hangar_conversation_transfer::portable_context(raw,&source.to_string_lossy(),16000).unwrap();
        let prefix=hangar_conversation_transfer::claude_history(&context,sid,"/project","opus","2026-11-29T10:00:00Z").unwrap();
        let path=home.join(".claude-a/projects").join(project).join(format!("{sid}.jsonl"));std::fs::create_dir_all(path.parent().unwrap()).unwrap();std::fs::write(&path,&prefix).unwrap();
        Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {id:sid.into(),name:"transferred".into(),source_life:"k:key".into(),phase:TransferPhase::Complete,
            source:Some(ConversationSource {path:source.to_string_lossy().into_owned(),provider:"claude".into(),digest:digest(raw),selected_uuids:vec!["u".into()]}),
            origin_meta:json!({"provider":"antigravity","key":"key","cwd":"/project"}),destination_meta:Some(json!({"provider":"claude","session_id":sid,"jsonl":path})),
            boundary:Some(ImportBoundary {thread_id:sid.into(),rollout_path:path.to_string_lossy().into_owned(),min_offset:prefix.len() as u64,imported_item_ids:Vec::new(),prefix_digest:Some(digest(&prefix))}),error_code:None,inline_pending:None}).unwrap();
        std::fs::remove_file(source).unwrap();
    }).await;
    let (status,folders)=h.get("/api/archive").await;assert_eq!(status,200);
    assert_eq!(folders.as_array().unwrap().iter().find(|folder|folder["project"] == project).unwrap()["count"],1);
    let (status,items)=h.get(&format!("/api/archive/{project}")).await;assert_eq!(status,200);assert_eq!(items.as_array().unwrap().len(),1);
    assert_eq!(items[0]["preview"],"");assert_eq!(items[0]["ultima"],"");
}

/// A conversa pedida pelo convidado é conferida sozinha: fora do índice, nenhum outro transcript abre.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn guest_history_opens_only_the_conversation_asked() {
    let h = Harness::new(Mode::NoIndex).await;
    let token = h.guest(NORMAL_CWD);
    let roots = [h.home.join(".claude-a/projects"), h.home.join(".claude-b/projects")];
    let opened = opened_during(&roots, async {
        let (status, body) = h.get_as(token, &format!("/api/archive/{NORMAL_PROJECT}/{NORMAL_SID}/history")).await;
        assert_eq!(status, 200, "{body}");
    }).await;
    let opened: std::collections::HashSet<PathBuf> = opened.into_iter().collect();
    assert_eq!(opened, std::collections::HashSet::from([h.home.join(MTIMES[13])]));
}

/// A mesma conversa em duas contas: a cópia mais nova, dentro da pasta do convidado, é a que o Arquivo
/// dele mostra; a mais velha, de fora, nunca é a lida, venha a conta dela antes ou depois no catálogo.
#[tokio::test]
async fn guest_reads_only_the_copy_its_archive_authorized() {
    const SID: &str = "0dd0dd0d-0000-4000-8000-000000000001";
    for (inside, outside) in [(".claude-a", ".claude-b"), (".claude-b", ".claude-a")] {
        for mode in [Mode::Index, Mode::NoIndex] {
            let h = Harness::with(mode, |home| {
                let copy = |account: &str, cwd: &str, word: &str, mtime: u64| {
                    let dir = home.join(account).join("projects").join(NORMAL_PROJECT);
                    std::fs::create_dir_all(&dir).unwrap();
                    let path = dir.join(format!("{SID}.jsonl"));
                    std::fs::write(&path, format!("{}\n", json!({"type": "user", "uuid": format!("{word}-0"), "cwd": cwd, "sessionId": SID,
                        "message": {"role": "user", "content": format!("segredo-{word}")}}))).unwrap();
                    set_mtime(&path, UNIX_EPOCH + Duration::from_secs(mtime));
                };
                copy(inside, NORMAL_CWD, "dentro", T0 + 5000);
                copy(outside, "/home/jefferson/Projetos/hangar", "fora", T0 + 4000);
            }).await;
            let token = h.guest(NORMAL_CWD);
            let case = format!("dentro em {inside}, {}", if mode == Mode::Index { "com índice" } else { "sem índice" });
            let read = |path: String| { let h = &h; async move {
                let response = h.client.get(h.url(&path)).bearer_auth(token).send().await.unwrap();
                (response.status().as_u16(), response.text().await.unwrap())
            } };
            let (status, body) = read(format!("/api/archive/{NORMAL_PROJECT}/{SID}/history")).await;
            assert!(!body.contains("segredo-fora"), "{case}: {body}");
            assert!(status == 404 || (status == 200 && body.contains("segredo-dentro")), "{case}: {status} {body}");
            for event in ["fora-0", "dentro-0"] {
                let (status, body) = read(format!("/api/search/context?project={NORMAL_PROJECT}&session_id={SID}&event_id={event}")).await;
                assert!(!body.contains("segredo-fora"), "{case}: {body}");
                assert!(status == 404 || body.contains("segredo-dentro"), "{case}: {status} {body}");
            }
        }
    }
}
