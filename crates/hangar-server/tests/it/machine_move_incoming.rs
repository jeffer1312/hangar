//! Mudança de máquina, lado que recebe (B): oferta, pacote, abertura que desfaz, estado, commit, abort e
//! recuperação. B é um servidor no processo com a casa num temporário; A é só o pacote montado aqui.
#![cfg(unix)]
use std::{net::SocketAddr, os::unix::fs::PermissionsExt, path::{Path, PathBuf}, process::Command, sync::Arc};

use hangar_machine_move::{archive, git, manifest::*};
use hangar_server::{accounts::{AccountService, environment::AccountEnvironment}, routes::AppState, session_open::AgentProvider};
use serde_json::{Value, json};

const OWNER: &str = crate::fake::OWNER;
const ID: &str = "t6move1";
const NAME: &str = "t6-mm-sessao";
const SID: &str = "0b7a3c1e-6f4d-4a2b-9c8d-1e2f3a4b5c6d";

fn git_cmd(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null"])
        .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap()
}

fn sh(dir: &Path, args: &[&str]) -> String {
    let out = git_cmd(dir, args);
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct B {
    base: tempfile::TempDir,
    home: PathBuf,
    addr: SocketAddr,
    state: Arc<AppState>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for B { fn drop(&mut self) { self.task.abort(); } }

impl B {
    async fn start() -> Self { Self::start_with(|_| {}).await }

    async fn start_with(adjust: impl FnOnce(&mut AppState)) -> Self {
        let base = tempfile::Builder::new().prefix("t6-").tempdir().unwrap();
        let (home, bin) = (base.path().join("home"), base.path().join("bin"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        // O agente só precisa existir no PATH de B para a oferta; nada aqui o lança.
        let claude = bin.join("claude");
        std::fs::write(&claude, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut cfg = crate::fake::config("127.0.0.1");
        cfg.listen = addr;
        let mut state = AppState::new(cfg);
        state.accounts = AccountService::new(AccountEnvironment::from_map([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("USERPROFILE".into(), home.to_string_lossy().into_owned()),
            ("PATH".into(), bin.to_string_lossy().into_owned()),
        ].into()));
        adjust(&mut state);
        let state = Arc::new(state);
        let router = hangar_server::routes::router(state.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
        });
        Self { base, home, addr, state, task }
    }

    fn url(&self, path: &str) -> String { format!("http://{}/api/machine-moves/incoming{path}", self.addr) }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new().request(method, self.url(path)).bearer_auth(OWNER);
        if let Some(body) = body { request = request.header("content-type", "application/json").body(body.to_string()); }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn put_package(&self, id: &str, sha: &str, bytes: Vec<u8>) -> (u16, Value) {
        let response = reqwest::Client::new().put(self.url(&format!("/{id}/package"))).bearer_auth(OWNER)
            .header("x-hangar-sha256", sha).body(bytes).send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn put_part(&self, id: &str, part: u32, sha: &str, bytes: &[u8]) -> (u16, Value) {
        let response = reqwest::Client::new().put(self.url(&format!("/{id}/package/{part}?sha256={sha}"))).bearer_auth(OWNER)
            .body(bytes.to_vec()).send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    fn record_path(&self, id: &str) -> PathBuf { self.home.join(".hangar/machine-moves/incoming").join(format!("{id}.json")) }

    /// Muda o registro em disco por fora, como ficaria depois de uma fase que o teste não roda.
    fn edit_record(&self, id: &str, change: impl FnOnce(&mut Value)) {
        let path = self.record_path(id);
        let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        change(&mut record);
        std::fs::write(&path, record.to_string()).unwrap();
    }

    /// `remote.git` com um commit em `main`, o clone de A com trabalho não publicado na branch `feat/t6`, e o
    /// clone de B em `~/pessoal/proj` (raiz varrida por padrão).
    fn repos(&self) -> (PathBuf, PathBuf) {
        let root = self.base.path();
        sh(root, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        sh(root, &["clone", "-q", "remote.git", "a"]);
        let a = root.join("a");
        std::fs::write(a.join("README.md"), "oi\n").unwrap();
        sh(&a, &["add", "README.md"]);
        sh(&a, &["commit", "-q", "-m", "um"]);
        sh(&a, &["push", "-q", "origin", "HEAD:main"]);
        let b = self.home.join("pessoal/proj");
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        sh(root, &["clone", "-q", &root.join("remote.git").to_string_lossy(), &b.to_string_lossy()]);
        sh(&a, &["checkout", "-q", "-b", "feat/t6"]);
        std::fs::write(a.join("local.txt"), "commit local\n").unwrap();
        sh(&a, &["add", "local.txt"]);
        sh(&a, &["commit", "-q", "-m", "local"]);
        std::fs::write(a.join("README.md"), "oi\nem stage\n").unwrap();
        sh(&a, &["add", "README.md"]);
        std::fs::write(a.join("novo.txt"), "novo\n").unwrap();
        (a, b)
    }

    fn offer_body(&self, id: &str, a: &Path) -> Value {
        json!({"id": id, "session": NAME, "source": "casa", "provider": "claude", "surface": "terminal",
            "origin": self.base.path().join("remote.git").to_string_lossy(), "branch": "feat/t6", "bytes": 1024})
    }

    /// O pacote que A mandaria: bundle, manifesto e a conversa do Claude, num `tar`.
    fn package(&self, id: &str, a: &Path) -> (PathBuf, String) { self.package_with(id, a, archive::pack) }

    fn package_with(&self, id: &str, a: &Path, pack: fn(&Path, &[(&str, &Path)]) -> Result<archive::Packed, archive::ArchiveError>) -> (PathBuf, String) {
        let work = self.base.path().join(format!("pkg-{id}"));
        std::fs::create_dir_all(&work).unwrap();
        let export = git::export(a, id, &work, git::MAX_PACKAGE_BYTES, &[]).unwrap();
        let transcript = self.base.path().join("a-claude/projects/-a").join(format!("{SID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, format!("{}\n", json!({"type": "user", "cwd": a, "sessionId": SID,
            "message": {"role": "user", "content": "oi"}}))).unwrap();
        let collected = hangar_archive_resume::portable::collect(AgentProvider::Claude, &transcript, &work.join("staging")).unwrap();
        let files: Vec<ConversationFile> = collected.iter().map(|(name, path)| ConversationFile {
            path: format!("conversation/{name}"), sha256: String::new(), bytes: std::fs::metadata(path).unwrap().len(),
        }).collect();
        let manifest = Manifest {
            format: FORMAT, id: id.into(),
            session: SessionManifest { name: NAME.into(), provider: AgentProvider::Claude, surface: Surface::Terminal,
                model: None, effort: None, permission: None, engine: None },
            git: export.manifest,
            conversation: Conversation::Native { session_id: SID.into(), files },
            queue: Vec::new(), files: Vec::new(), items: Vec::new(), there: Vec::new(),
            source: SourceManifest { machine: "casa".into(), os: "linux".into(), cwd: a.to_string_lossy().into_owned() },
        };
        let manifest_path = work.join("manifest.json");
        std::fs::write(&manifest_path, manifest.to_json()).unwrap();
        let mut entries: Vec<(String, PathBuf)> = vec![("manifest.json".into(), manifest_path), ("repo.bundle".into(), export.bundle)];
        entries.extend(collected.into_iter().map(|(name, path)| (format!("conversation/{name}"), path)));
        let refs: Vec<(&str, &Path)> = entries.iter().map(|(name, path)| (name.as_str(), path.as_path())).collect();
        let tar = work.join("package.tar");
        let packed = pack(&tar, &refs).unwrap();
        (tar, packed.sha256)
    }

    /// Espera o registro em disco chegar a uma das fases e devolve o estado pela rota.
    async fn wait_phase(&self, id: &str, done: &[&str]) -> Value {
        let path = self.record_path(id);
        let phase = move || std::fs::read(&path).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .and_then(|r| r["record"]["phase"].as_str().map(str::to_owned));
        crate::fake::wait_until(|| phase().is_some_and(|p| done.contains(&p.as_str()))).await;
        let (status, body) = self.call(reqwest::Method::GET, &format!("/{id}"), None).await;
        assert_eq!(status, 200, "{body}");
        body
    }
}

fn code(body: &Value) -> &str { body["detail"]["code"].as_str().unwrap_or_default() }

#[tokio::test(flavor = "multi_thread")]
async fn machine_move_offer_plans_the_folder_and_the_real_one_reserves_the_name() {
    let b = B::start().await;
    let (a, root) = b.repos();
    let mut dry = b.offer_body(ID, &a);
    dry["dry_run"] = json!(true);
    let (status, plan) = b.call(reqwest::Method::POST, "", Some(dry)).await;
    assert_eq!(status, 200, "{plan}");
    let cwd = b.home.join(".hangar/worktrees/proj/feat-t6");
    assert_eq!(plan["cwd"], json!(cwd.to_string_lossy()));
    assert_eq!(plan["repo"]["root"].as_str().map(|r| std::fs::canonicalize(r).unwrap()), Some(std::fs::canonicalize(&root).unwrap()));
    assert!(plan["phase"].is_null() && !b.record_path(ID).exists(), "a prévia não reserva nada");

    let (status, offered) = b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await;
    assert_eq!((status, offered["phase"].as_str()), (200, Some("offered")), "{offered}");
    assert!(b.record_path(ID).exists());
    // Repetida, a oferta devolve a mesma reserva.
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.1["phase"], "offered");
    // Outra mudança para o mesmo nome esbarra na reserva.
    let (status, taken) = b.call(reqwest::Method::POST, "", Some(b.offer_body("t6move2", &a))).await;
    assert_eq!((status, code(&taken)), (409, "machine_move_name_taken"), "{taken}");

    let mut no_agent = b.offer_body("t6move3", &a);
    no_agent["provider"] = json!("kimi");
    no_agent["session"] = json!("t6-mm-outra");
    let (status, missing) = b.call(reqwest::Method::POST, "", Some(no_agent)).await;
    assert_eq!((status, code(&missing)), (409, "machine_move_provider_missing"), "{missing}");
    let mut engine = b.offer_body("t6move4", &a);
    engine["engine"] = json!("nao-existe");
    engine["session"] = json!("t6-mm-outra");
    let (status, missing) = b.call(reqwest::Method::POST, "", Some(engine)).await;
    assert_eq!((status, code(&missing)), (409, "machine_move_engine_missing"), "{missing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn machine_move_offer_is_only_for_the_owner() {
    let b = B::start().await;
    let response = reqwest::Client::new().post(b.url("")).header("content-type", "application/json").body("{}").send().await.unwrap();
    assert_eq!(response.status().as_u16(), 401);
    let (status, body) = b.call(reqwest::Method::POST, "", Some(json!({"id": "x"}))).await;
    assert_eq!((status, code(&body)), (422, "erro_corpo_invalido"));
}

#[tokio::test(flavor = "multi_thread")]
async fn machine_move_package_checks_the_hash_repeats_and_refuses_above_the_ceiling() {
    let b = B::start().await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    let (tar, sha) = b.package(ID, &a);
    let bytes = std::fs::read(&tar).unwrap();
    let wrong = "0".repeat(64);
    let (status, body) = b.put_package(ID, &wrong, bytes.clone()).await;
    assert_eq!((status, code(&body)), (422, "machine_move_package_hash_mismatch"), "{body}");
    assert_eq!(b.wait_phase(ID, &["offered"]).await["phase"], "offered");
    let (status, body) = b.put_package(ID, &sha, bytes.clone()).await;
    assert_eq!((status, body["phase"].as_str()), (200, Some("received")), "{body}");
    let (status, body) = b.put_package(ID, &sha, bytes).await;
    assert_eq!((status, body["phase"].as_str()), (200, Some("received")), "o mesmo pacote de novo é 200: {body}");
    assert_eq!(std::fs::read_dir(b.home.join(".cache/hangar/machine-moves").join(ID)).unwrap().count(), 1, "só o pacote fica");

    // Corpo declarado acima de 100 MiB: recusado antes de ler.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(b.addr).await.unwrap();
    let head = format!("PUT /api/machine-moves/incoming/{ID}/package HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {OWNER}\r\n\
        x-hangar-sha256: {sha}\r\nContent-Length: {}\r\n\r\n", 100 * 1024 * 1024 + 1);
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut reply = vec![0u8; 64];
    let read = stream.read(&mut reply).await.unwrap();
    assert!(String::from_utf8_lossy(&reply[..read]).starts_with("HTTP/1.1 413"), "{}", String::from_utf8_lossy(&reply[..read]));
}

/// O pacote compactado chega em partes: cada uma conferida e repetível, e só com todas a mudança passa a recebida e abre.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_package_in_parts_is_checked_repeated_and_opened() {
    let b = B::start().await;
    let (a, _) = b.repos();
    let (status, offered) = b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await;
    assert_eq!(status, 200, "{offered}");
    assert!(offered["package"]["part_bytes"].as_u64().is_some_and(|n| n > 0) && offered["package"]["max_bytes"].as_u64() > Some(git::MAX_PACKAGE_BYTES), "{offered}");
    let (tar, sha) = b.package_with(ID, &a, archive::pack_compressed);
    let raw = std::fs::read(&tar).unwrap();
    let chunks: Vec<&[u8]> = raw.chunks(raw.len() / 2 + 1).collect();
    let hash = hangar_core::ids::sha256_hex;
    let end = json!({"sha256": sha, "bytes": raw.len(), "parts": chunks.len()});

    let (status, body) = b.put_part(ID, 0, &"0".repeat(64), chunks[0]).await;
    assert_eq!((status, code(&body)), (422, "machine_move_package_hash_mismatch"), "{body}");
    assert_eq!(b.put_part("naoexiste", 0, &hash(chunks[0]), chunks[0]).await.0, 404);
    assert_eq!(b.put_part(ID, 4096, &hash(chunks[0]), chunks[0]).await.0, 413, "acima do teto");
    // Sem tamanho declarado, o corpo que passa de uma parte é recusado pelo que chega.
    let over = vec![0u8; offered["package"]["part_bytes"].as_u64().unwrap() as usize + 1];
    let url = b.url(&format!("/{ID}/package/0?sha256={}", hash(&over)));
    let body = reqwest::Body::wrap_stream(futures_util::stream::once(async move { Ok::<_, std::io::Error>(over) }));
    assert_eq!(reqwest::Client::new().put(url).bearer_auth(OWNER).body(body).send().await.unwrap().status(), 413);
    assert_eq!(b.put_part(ID, 0, &hash(chunks[0]), chunks[0]).await.0, 200);
    let (status, body) = b.call(reqwest::Method::POST, &format!("/{ID}/package"), Some(end.clone())).await;
    assert_eq!((status, code(&body)), (409, "machine_move_package_missing"), "{body}");
    assert_eq!(b.put_part(ID, 0, &hash(chunks[0]), chunks[0]).await.0, 200, "a mesma parte de novo");
    assert_eq!(b.put_part(ID, 1, &hash(chunks[1]), chunks[1]).await.0, 200);
    for _ in 0..2 {
        let (status, body) = b.call(reqwest::Method::POST, &format!("/{ID}/package"), Some(end.clone())).await;
        assert_eq!((status, body["phase"].as_str()), (200, Some("received")), "{body}");
    }

    // A conversa daqui com o mesmo id para a abertura depois de o pacote ser lido: ele chegou inteiro.
    let other = b.home.join(".claude/projects/-outra").join(format!("{SID}.jsonl"));
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, "outra conversa\n").unwrap();
    assert_eq!(b.call(reqwest::Method::POST, &format!("/{ID}/open"), None).await.0, 202);
    let done = b.wait_phase(ID, &["opened", "undone"]).await;
    assert_eq!((done["error"]["stage"].as_str(), done["error"]["code"].as_str()), (Some("conversation"), Some("machine_move_conversation_diverged")), "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn machine_move_open_that_fails_undoes_the_worktree_and_the_branch() {
    let b = B::start().await;
    let (a, root) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    let (status, early) = b.call(reqwest::Method::POST, &format!("/{ID}/open"), None).await;
    assert_eq!((status, code(&early)), (409, "machine_move_package_missing"), "{early}");
    let (tar, sha) = b.package(ID, &a);
    assert_eq!(b.put_package(ID, &sha, std::fs::read(&tar).unwrap()).await.0, 200);
    // A conta de B já tem outra conversa com o mesmo id: pôr a de A recusa, depois do import do git.
    let other = b.home.join(".claude/projects/-outra").join(format!("{SID}.jsonl"));
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, "outra conversa\n").unwrap();

    let (status, opening) = b.call(reqwest::Method::POST, &format!("/{ID}/open"), None).await;
    assert_eq!(status, 202, "{opening}");
    let done = b.wait_phase(ID, &["opened", "undone"]).await;
    assert_eq!(done["phase"], "undone", "{done}");
    assert_eq!(done["error"]["stage"], "conversation", "{done}");
    assert_eq!(done["error"]["code"], "machine_move_conversation_diverged", "{done}");
    assert_eq!(done["error"]["not_undone"], json!([]), "{done}");
    assert!(!b.home.join(".hangar/worktrees/proj/feat-t6").exists(), "a worktree criada saiu");
    assert!(!git_cmd(&root, &["rev-parse", "-q", "--verify", "refs/heads/feat/t6"]).status.success(), "a branch criada saiu");
    assert_eq!(sh(&root, &["for-each-ref", "refs/hangar/"]), "", "nenhuma ref privada fica");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "outra conversa\n", "a conversa de B não foi tocada");
    // Repetida, a abertura devolve o estado.
    let (status, again) = b.call(reqwest::Method::POST, &format!("/{ID}/open"), None).await;
    assert_eq!((status, again["phase"].as_str()), (200, Some("undone")), "{again}");
}

#[tokio::test(flavor = "multi_thread")]
async fn machine_move_commit_and_abort_follow_the_phase() {
    let b = B::start().await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    let (status, body) = b.call(reqwest::Method::POST, &format!("/{ID}/commit"), None).await;
    assert_eq!((status, code(&body)), (409, "machine_move_not_opened"), "{body}");
    let (status, body) = b.call(reqwest::Method::POST, &format!("/{ID}/abort"), None).await;
    assert_eq!((status, body["phase"].as_str()), (200, Some("undone")), "{body}");
    assert_eq!(b.call(reqwest::Method::POST, &format!("/{ID}/abort"), None).await.1["phase"], "undone", "abort repetido devolve o estado");
    // Desfeita, a reserva do nome acabou.
    let (status, body) = b.call(reqwest::Method::POST, "", Some(b.offer_body("t6move2", &a))).await;
    assert_eq!(status, 200, "{body}");

    // Aberta lá (fase gravada por fora), só se anda para a frente.
    b.edit_record("t6move2", |r| r["record"]["phase"] = json!("opened"));
    let (status, body) = b.call(reqwest::Method::POST, "/t6move2/abort", None).await;
    assert_eq!((status, code(&body)), (409, "machine_move_already_opened"), "{body}");
    let (status, body) = b.call(reqwest::Method::POST, "/t6move2/commit", None).await;
    assert_eq!((status, body["phase"].as_str()), (200, Some("committed")), "{body}");
    assert_eq!(b.call(reqwest::Method::POST, "/t6move2/commit", None).await.1["phase"], "committed");
    let (status, body) = b.call(reqwest::Method::GET, "/naoexiste", None).await;
    assert_eq!((status, code(&body)), (404, "machine_move_unknown"), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn machine_move_recovery_undoes_an_open_in_flight_and_drops_expired_offers() {
    let b = B::start().await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    b.edit_record(ID, |r| r["record"]["phase"] = json!("opening"));
    let mut other = b.offer_body("t6move2", &a);
    other["session"] = json!("t6-mm-outra");
    assert_eq!(b.call(reqwest::Method::POST, "", Some(other)).await.0, 200);
    b.edit_record("t6move2", |r| r["record"]["phase_at"] = json!(1.0));

    hangar_server::machine_move::incoming::recover(&b.state).await;
    let state = b.wait_phase(ID, &["undone"]).await;
    assert_eq!((state["error"]["stage"].as_str(), state["error"]["code"].as_str()), (Some("recovery"), Some("machine_move_interrupted")), "{state}");
    assert!(!b.record_path("t6move2").exists(), "a oferta vencida sai na subida");
}

/// O pedido de mudança que vem de uma sessão (hangar-send ou MCP), mesmo sem dizer quem é, passa pela guarda da
/// sessão compartilhada; o do dono pelo app não.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_a_request_from_hangar_send_gets_the_sharing_guard() {
    let b = B::start_with(|state| { state.share = None; state.share_unavailable = true; }).await;
    let ask = |agent: Option<&'static str>| {
        let mut request = reqwest::Client::new().post(format!("http://{}/api/sessions/s1/move", b.addr)).bearer_auth(OWNER)
            .header("content-type", "application/json").body(json!({"machine": "lab"}).to_string());
        if let Some(agent) = agent { request = request.header("user-agent", agent); }
        async move {
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            (status, serde_json::from_slice::<Value>(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
        }
    };
    let (status, body) = ask(Some("hangar-send")).await;
    assert_eq!((status, code(&body)), (503, "machine_move_shared_session"), "{body}");
    let (_, body) = ask(None).await;
    assert_ne!(code(&body), "machine_move_shared_session", "o dono pelo app não passa pela guarda: {body}");
}

/// A abertura incerta não reserva o nome para sempre: o abort forçado de A a dá por desfeita sem apagar nada.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_a_forced_abort_lets_an_uncertain_open_go() {
    let b = B::start().await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    b.edit_record(ID, |r| { r["record"]["phase"] = json!("opening"); r["uncertain"] = json!(true); });
    let (status, body) = b.call(reqwest::Method::POST, &format!("/{ID}/abort"), None).await;
    assert_eq!((status, code(&body)), (409, "machine_move_opening"), "sem força, segue segurando: {body}");
    let (status, body) = b.call(reqwest::Method::POST, &format!("/{ID}/abort"), Some(json!({"force": true}))).await;
    assert_eq!((status, body["phase"].as_str()), (200, Some("undone")), "{body}");
    assert!(body["detail"].as_str().is_some_and(|d| !d.is_empty()), "o aviso do que ficou: {body}");
    let (status, body) = b.call(reqwest::Method::POST, "", Some(b.offer_body("t6move2", &a))).await;
    assert_eq!(status, 200, "o nome foi solto: {body}");
}

/// Abertura incerta cuja sessão não existe aqui: a subida a conclui desfeita.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_recovery_ends_an_uncertain_open_with_no_session() {
    let b = B::start().await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    b.edit_record(ID, |r| { r["record"]["phase"] = json!("opening"); r["uncertain"] = json!(true); });
    hangar_server::machine_move::incoming::recover(&b.state).await;
    let (_, state) = b.call(reqwest::Method::GET, &format!("/{ID}"), None).await;
    assert_eq!(state["phase"].as_str(), Some("undone"), "{state}");
}

/// Aberta aqui e sem o `commit` de A há mais de 7 dias: vale como concluída, e o pacote e o desfazer saem.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_an_opened_move_never_committed_is_closed_after_a_week() {
    let b = B::start().await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    let package = b.home.join(".cache/hangar/machine-moves").join(ID);
    std::fs::create_dir_all(package.join("unpacked")).unwrap();
    std::fs::write(package.join("package.tar"), b"x").unwrap();
    b.edit_record(ID, |r| {
        r["record"]["phase"] = json!("opened");
        r["record"]["phase_at"] = json!(1.0);
        r["undo"]["session"] = json!({"key": "ab".repeat(16), "launched": true, "life": null});
    });
    hangar_server::machine_move::incoming::recover(&b.state).await;
    let (_, state) = b.call(reqwest::Method::GET, &format!("/{ID}"), None).await;
    assert_eq!(state["phase"].as_str(), Some("committed"), "{state}");
    assert!(!package.exists(), "o pacote saiu");
    let record: Value = serde_json::from_slice(&std::fs::read(b.record_path(ID)).unwrap()).unwrap();
    assert!(record["undo"]["session"].is_null(), "o desfazer saiu: {record}");
}

/// Sem a vida da sessão lançada (sem o verificador de vidas) e sem fechá-la pelo nome, a subida não desfaz a
/// pasta nem a conversa: a abertura fica incerta, e A nunca a lê como desfeita.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_recovery_keeps_a_launched_session_it_could_not_close() {
    let b = B::start_with(|state| state.share = None).await;
    let (a, _) = b.repos();
    assert_eq!(b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await.0, 200);
    let key = "ab".repeat(16);
    let spec = b.home.join(".hangar/session-specs").join(format!("{key}.json"));
    std::fs::create_dir_all(spec.parent().unwrap()).unwrap();
    std::fs::write(&spec, "{}").unwrap();
    b.edit_record(ID, |r| {
        r["record"]["phase"] = json!("opening");
        r["undo"]["session"] = json!({"key": key, "launched": true, "life": null});
    });
    hangar_server::machine_move::incoming::recover(&b.state).await;
    let (_, state) = b.call(reqwest::Method::GET, &format!("/{ID}"), None).await;
    assert_eq!((state["phase"].as_str(), state["uncertain"].as_bool()), (Some("opening"), Some(true)), "{state}");
    assert!(spec.exists(), "o spec da sessão que pode estar viva fica");
}

/// A oferta repetida pelo mesmo id (A renova antes de parar) recomeça o prazo da reserva.
#[tokio::test(flavor = "multi_thread")]
async fn machine_move_a_repeated_offer_renews_the_reservation() {
    let b = B::start().await;
    let (a, _) = b.repos();
    let (status, first) = b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await;
    assert_eq!(status, 200, "{first}");
    // Perto de vencer, ainda reservada.
    let almost = first["phase_at"].as_f64().unwrap() - 3500.0;
    b.edit_record(ID, |r| r["record"]["phase_at"] = json!(almost));
    let (status, body) = b.call(reqwest::Method::POST, "", Some(b.offer_body(ID, &a))).await;
    assert_eq!((status, body["phase"].as_str()), (200, Some("offered")), "{body}");
    assert!(body["phase_at"].as_f64().unwrap() > almost + 3000.0, "o prazo conta do último contato: {body}");
}
