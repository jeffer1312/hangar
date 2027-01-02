//! Comando de outra máquina, lado de quem roda: quem pode pedir, o pacote conferido e a saída retomada. Abrir o
//! supervisor pede o systemd da pessoa e fica para o uso real.
#![cfg(unix)]
use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use hangar_machine_move::git::GitManifest;
use hangar_remote_run::output::{Channel, Log, decode};
use hangar_remote_run::protocol::{Chunk, FailReason, Package, RunRequest, RunState, Status};
use hangar_remote_run::runs::{Order, Run};
use hangar_server::{accounts::{AccountService, environment::AccountEnvironment}, groups::peers::{PeerBook, PeerClient}, routes::AppState};
use serde_json::{Value, json};

const OWNER: &str = crate::fake::OWNER;

struct Machine {
    _base: tempfile::TempDir,
    home: PathBuf,
    addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Machine { fn drop(&mut self) { self.task.abort(); } }

impl Machine {
    /// Conhece só a máquina `nb`.
    async fn start() -> Self {
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let peers = base.path().join("peers.json");
        std::fs::write(&peers, json!({"nb": {"base_url": "http://127.0.0.1:9", "token": "t"}}).to_string()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut cfg = crate::fake::config("127.0.0.1");
        cfg.listen = addr;
        let mut state = AppState::new(cfg);
        state.peers = Arc::new(PeerClient::new(PeerBook::new(Some(peers))));
        state.accounts = AccountService::new(AccountEnvironment::from_map([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ].into()));
        let router = hangar_server::routes::router(Arc::new(state));
        let task = tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
        });
        Self { _base: base, home, addr, task }
    }

    async fn call(&self, token: &str, method: reqwest::Method, path: &str, body: Vec<u8>) -> (u16, Value) {
        let response = reqwest::Client::new().request(method, format!("http://{}/api/remote-runs{path}", self.addr)).bearer_auth(token)
            .header("content-type", "application/json").body(body).send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn ask(&self, token: &str, request: &RunRequest) -> (u16, Value) {
        self.call(token, reqwest::Method::POST, "", serde_json::to_vec(request).unwrap()).await
    }

    async fn read(&self, id: &str, from: u64) -> Chunk {
        let (status, body) = self.call(OWNER, reqwest::Method::GET, &format!("/{id}/output?from={from}"), Vec::new()).await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_value(body).unwrap()
    }
}

fn request(from: &str) -> RunRequest {
    RunRequest {
        id: "c".repeat(32), from: from.into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
        argv: vec!["cargo".into(), "test".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: "cargo 1".into(), max_wait_secs: None, channel: None, project: None,
    }
}

fn accepted(machine: &Machine) -> Run {
    Run::create(&machine.home, &Order { request: request("nb"), source: Some("/h/b".into()) }).unwrap().unwrap()
}

fn code(body: &Value) -> &str { body["detail"]["code"].as_str().unwrap_or_default() }

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_machine_of_the_owner_and_only_where_the_person_allowed() {
    let machine = Machine::start().await;
    assert_eq!(machine.ask("errado", &request("nb")).await.0, 401);
    // O token do dono num aparelho não é outra máquina.
    let (status, body) = machine.ask(OWNER, &request("celular")).await;
    assert_eq!((status, code(&body)), (403, "remote_run_stranger"));
    let (status, body) = machine.ask(OWNER, &request("nb")).await;
    assert_eq!((status, code(&body)), (409, "remote_run_off"));
    let (status, body) = machine.ask(OWNER, &RunRequest { argv: vec!["sh".into(), "-c".into(), "id".into()], ..request("nb") }).await;
    assert_eq!((status, code(&body)), (422, "remote_run_invalid"));

    assert_eq!(machine.call("errado", reqwest::Method::PUT, "/config", br#"{"role":"sandbox"}"#.to_vec()).await.0, 401);
    let (status, body) = machine.call(OWNER, reqwest::Method::PUT, "/config", br#"{"role":"help"}"#.to_vec()).await;
    assert_eq!((status, body["role"].as_str()), (200, Some("help")));
    // Ligada, a recusa passa a ser outra: aqui não existe o repositório.
    let (status, body) = machine.ask(OWNER, &request("nb")).await;
    assert_eq!((status, code(&body)), (409, "remote_run_no_repo"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_offer_says_why_not_and_leaves_nothing_behind() {
    let machine = Machine::start().await;
    let offer = async |token: &str, request: &RunRequest| machine.call(token, reqwest::Method::POST, "/offer", serde_json::to_vec(request).unwrap()).await;
    assert_eq!(offer("errado", &request("nb")).await.0, 401);
    let (status, body) = offer(OWNER, &request("celular")).await;
    assert_eq!((status, code(&body)), (403, "remote_run_stranger"));
    let (status, body) = offer(OWNER, &RunRequest { argv: vec!["cargo".into(), "build".into()], ..request("nb") }).await;
    assert_eq!((status, code(&body)), (422, "remote_run_invalid"));
    let (status, body) = offer(OWNER, &request("nb")).await;
    assert_eq!((status, body["refused"].as_str()), (200, Some("off")));

    machine.call(OWNER, reqwest::Method::PUT, "/config", br#"{"role":"help"}"#.to_vec()).await;
    let (status, body) = offer(OWNER, &request("nb")).await;
    assert_eq!((status, body["refused"].as_str()), (200, Some(if cfg!(target_os = "linux") { "no_repo" } else { "system" })));
    // Com o nome do projeto, o código pode vir por lista de arquivos, e o repositório deixa de fazer falta.
    let (status, body) = offer(OWNER, &RunRequest { origin: String::new(), project: Some("/h/b".into()), ..request("nb") }).await;
    assert_eq!(status, 200);
    assert_ne!(body["refused"].as_str(), Some("no_repo"));
    assert!(!hangar_remote_run::base_dir(&machine.home).exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_and_the_parts_of_its_files_are_kept_only_when_they_arrive_whole() {
    let machine = Machine::start().await;
    let run = accepted(&machine);
    let id = request("nb").id;
    let sha = |bytes: &[u8]| hangar_core::ids::sha256_hex(bytes);
    let put = async |path: String, body: &[u8]| machine.call(OWNER, reqwest::Method::PUT, &format!("/{id}/{path}"), body.to_vec()).await.0;
    let list = format!(r#"{{"src/a.rs":{{"file":"{}"}}}}"#, sha(b"a")).into_bytes();
    assert_eq!(machine.call("errado", reqwest::Method::PUT, &format!("/{id}/list?sha256={}", sha(&list)), list.clone()).await.0, 401);
    assert_eq!((put(format!("list?sha256={}", sha(b"x")), &list).await, put("list".into(), &list).await), (422, 422));
    assert!(run.list().unwrap().is_none());
    assert_eq!(put(format!("list?sha256={}", sha(&list)), &list).await, 200);
    assert_eq!(run.list().unwrap().unwrap().keys().collect::<Vec<_>>(), ["src/a.rs"]);

    let end = async |parts: u32| {
        let body = json!({"sha256": "x", "bytes": 6, "parts": parts}).to_string().into_bytes();
        machine.call(OWNER, reqwest::Method::POST, &format!("/{id}/files"), body).await.0
    };
    assert_eq!(put(format!("files/0?sha256={}", sha(b"abc")), b"abc").await, 200);
    assert_eq!((end(0).await, end(1).await, end(2).await), (409, 409, 409));
    assert!(run.sent().unwrap().is_none());
    assert_eq!(put(format!("files/1?sha256={}", sha(b"def")), b"def").await, 200);
    assert_eq!((end(2).await, end(2).await), (200, 200));
    assert_eq!(run.sent().unwrap().unwrap().parts, 2);
    assert_eq!(put(format!("files/99999?sha256={}", sha(b"a")), b"a").await, 413);

    // Acabado o trabalho, nada que chega atrasado fica no disco, e a repetição do fim do envio ainda responde.
    run.set_status(&Status { state: RunState::Exited { code: 0 }, copy: String::new(), installed: Vec::new(), measured: None, wrote: None }).unwrap();
    assert_eq!((put(format!("list?sha256={}", sha(&list)), &list).await, put(format!("files/2?sha256={}", sha(b"x")), b"x").await), (409, 409));
    assert!(!run.parts().exists());
    assert_eq!(end(2).await, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_does_not_answer_is_told_apart() {
    let machine = Machine::start().await;
    let (status, body) = machine.call(OWNER, reqwest::Method::POST, "/outgoing/offers", serde_json::to_vec(&request("")).unwrap()).await;
    assert_eq!((status, body), (200, json!([{"machine": "nb", "offer": null}])));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_output_continues_from_where_it_stopped_and_ends_with_the_code() {
    let machine = Machine::start().await;
    let run = accepted(&machine);
    let id = request("nb").id;
    let _alive = run.supervise().unwrap().unwrap();
    let status = |state: RunState| Status { state, copy: "/c/b".into(), installed: Vec::new(), measured: None, wrote: None };
    run.set_status(&status(RunState::Running)).unwrap();
    let log = Log::create(&run.output()).unwrap();
    log.write(Channel::Out, b"um\n").unwrap();
    let first = machine.read(&id, 0).await;
    assert_eq!(decode(&first.raw().unwrap()).0, [(Channel::Out, &b"um\n"[..])]);

    log.write(Channel::Err, b"dois\n").unwrap();
    run.set_status(&status(RunState::Exited { code: 101 })).unwrap();
    let second = machine.read(&id, first.next).await;
    assert_eq!(decode(&second.raw().unwrap()).0, [(Channel::Err, &b"dois\n"[..])]);
    let last = machine.read(&id, second.next).await;
    assert!(last.raw().unwrap().is_empty());
    assert_eq!(last.status.state, RunState::Exited { code: 101 });

    let (code, _) = machine.call(OWNER, reqwest::Method::POST, &format!("/{id}/cancel"), Vec::new()).await;
    assert_eq!((code, run.stop_reason(0.0)), (200, Some(FailReason::Cancelled)));
    assert_eq!(machine.call(OWNER, reqwest::Method::GET, &format!("/{}/output", "d".repeat(32)), Vec::new()).await.0, 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_package_is_refused_and_the_right_one_is_kept() {
    let machine = Machine::start().await;
    let run = accepted(&machine);
    let bytes = b"pacote".to_vec();
    let manifest = GitManifest {
        id: request("nb").id, branch: None, tip: "a".repeat(40), index: "a".repeat(40), worktree: "a".repeat(40),
        origin: "https://example.com/a/b".into(), bundle_sha256: String::new(), bytes: bytes.len() as u64, state: None,
    };
    let package = Package { manifest, sha256: hangar_core::ids::sha256_hex(&bytes), disk: String::new() };
    let path = format!("/{}/package?package={}", request("nb").id, package.to_param().unwrap());
    assert_eq!(machine.call(OWNER, reqwest::Method::PUT, &path, b"outro".to_vec()).await.0, 422);
    assert!(run.package().unwrap().is_none());
    assert_eq!(machine.call(OWNER, reqwest::Method::PUT, &path, bytes.clone()).await.0, 200);
    assert_eq!(run.package().unwrap().unwrap().sha256, package.sha256);
    assert_eq!(std::fs::read(run.bundle()).unwrap(), bytes);
}
