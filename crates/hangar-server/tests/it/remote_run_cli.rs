//! O `remote-run` no modo automático, com um cargo e um Hangar de mentira: o que sai, o que fica e o que a pessoa vê.
#![cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use axum::extract::State;
use axum::routing::{get, post};
use hangar_remote_run::eligible::Tool;
use hangar_remote_run::history::{self, Entry, command_key};
use hangar_remote_run::output::{self, Channel, Log};
use hangar_remote_run::protocol::{Chunk, FailReason, Offer, RunRequest, RunState, Slot, Status};
use serde_json::json;

/// Bem acima do que o teste leva: só impede que um defeito o prenda.
const STUCK: Duration = Duration::from_secs(120);

/// A outra máquina, vista pelo servidor daqui.
struct Other {
    /// Os registros da saída.
    raw: Vec<u8>,
    end: Status,
    /// A saída para no meio e o fim não chega.
    hangs: bool,
    offers: AtomicU32,
    cancels: AtomicU32,
    /// O comando já leu toda a saída que há.
    read: tokio::sync::Notify,
}

async fn offers(State(other): State<Arc<Other>>) -> String {
    other.offers.fetch_add(1, Ordering::SeqCst);
    let offer = Offer { warm: true, slot: Slot { now: true, left_secs: Some(0.0) }, free_memory: 1, reports_writes: true, ..Offer::default() };
    json!([{"machine": "other", "offer": offer}]).to_string()
}

async fn start() -> String { json!({"left": []}).to_string() }

async fn out(State(other): State<Arc<Other>>, uri: axum::http::Uri) -> String {
    let next = other.raw.len() as u64;
    let chunk = if uri.query() == Some("from=0") {
        Chunk::new(Status { state: RunState::Running, ..other.end.clone() }, next, &other.raw)
    } else {
        other.read.notify_one();
        if other.hangs { std::future::pending::<()>().await; }
        Chunk::new(other.end.clone(), next, &[])
    };
    serde_json::to_string(&chunk).unwrap()
}

async fn cancel(State(other): State<Arc<Other>>) -> String {
    other.cancels.fetch_add(1, Ordering::SeqCst);
    "{}".into()
}

/// Uma casa com um projeto sem `origin`, onde o `cargo test` leva 400 s, e 10 s na outra máquina.
struct Home { dir: tempfile::TempDir, home: PathBuf, port: u16, other: Arc<Other>, server: tokio::task::JoinHandle<()> }

impl Drop for Home { fn drop(&mut self) { self.server.abort(); } }

impl Home {
    async fn new(code: i32, wrote: &[&str], hangs: bool) -> Self {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        assert!(!status.lines().any(|line| line.starts_with("NoNewPrivs:") && line.ends_with('1')),
            "este teste roda com NoNewPrivs ligado (um sandbox): o remote-run deixaria todo comando aqui. Rode fora dele");
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let app = home.join("app");
        for folder in ["app/src", "bin"] { std::fs::create_dir_all(home.join(folder)).unwrap(); }
        for (path, text) in [("Cargo.toml", "[package]"), ("src/lib.rs", "")] { std::fs::write(app.join(path), text).unwrap(); }
        for args in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "base"]] {
            let out = std::process::Command::new("git").arg("-C").arg(&app)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        let metadata = json!({"packages": [], "workspace_root": app, "target_directory": app.join("target")});
        let cargo = home.join("bin/cargo");
        crate::write_executable(&cargo, format!("#!/bin/sh\ncase \"$1\" in\n-vV) printf 'cargo 1.0.0\\nhost: x\\n' ;;\nmetadata) echo x >> \"$HOME/looked\"; echo '{metadata}' ;;\n*) echo \"daqui [${{HANGAR_REMOTE_RUN_AUTO-}}]\" ;;\nesac\n"));

        let output = home.join("output");
        let log = Log::create(&output).unwrap();
        log.write(Channel::Out, b"de la em /copia/src\n").unwrap();
        log.write(Channel::Err, b"aviso de la\n").unwrap();
        let end = Status {
            state: RunState::Exited { code }, copy: "/copia".into(), installed: Vec::new(), measured: None,
            wrote: Some(wrote.iter().map(|path| (*path).to_owned()).collect()),
        };
        let other = Arc::new(Other {
            raw: output::read(&output, 0, usize::MAX).unwrap().0, end, hangs,
            offers: AtomicU32::new(0), cancels: AtomicU32::new(0), read: tokio::sync::Notify::new(),
        });
        let router = axum::Router::new()
            .route("/api/remote-runs/outgoing/offers", post(offers))
            .route("/api/remote-runs/outgoing", post(start))
            .route("/api/remote-runs/outgoing/{machine}/{id}/output", get(out))
            .route("/api/remote-runs/outgoing/{machine}/{id}/cancel", post(cancel))
            .with_state(other.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); });

        let case = Self { dir, home, port, other, server };
        let request = RunRequest {
            id: String::new(), from: String::new(), origin: String::new(), project: Some(app.to_str().unwrap().into()), checkout: String::new(),
            argv: vec!["cargo".into(), "test".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), channel: None, max_wait_secs: None,
        };
        // A medida precisa ser recente para o comando: a data de uma pasta criada agora serve.
        let at = std::fs::metadata(&app).unwrap().modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
        let here = Entry { at, command: command_key(&request, Tool::Cargo), waited_secs: Some(0.0), ran_secs: 400.0, here: Some(0), ..Entry::default() };
        let there = Entry { machine: "other".into(), sent_secs: 1.0, ran_secs: 10.0, there: Some(0), here: None, ..here.clone() };
        for entry in [&here, &there] { history::append(&case.home, entry).unwrap(); }
        case
    }

    /// O `cargo test` de um agente: um shell no meio, e a saída num cano. O pid do comando fica em `pid`.
    fn command(&self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", r#"sh -c 'echo $$ > "$HOME/pid"; exec "$0" "$@"' "$0" "$@"; exit $?"#])
            .arg(env!("CARGO_BIN_EXE_hangar-server")).args(["remote-run", "--", "cargo", "test"])
            .current_dir(self.home.join("app")).env_clear().env("HOME", &self.home)
            .env("PATH", format!("{}:{}", self.home.join("bin").display(), std::env::var("PATH").unwrap()))
            .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HANGAR_BUILD_LOCK", self.home.join("build.lock")).env("CP_PORT", self.port.to_string()).env("CP_AUTH_TOKEN", "t").env("HANGAR_REMOTE_RUN_AUTO", "1")
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        command
    }

    async fn run(&self) -> Output { tokio::time::timeout(STUCK, self.command().output()).await.unwrap().unwrap() }
    fn last(&self) -> Entry { history::read(&self.home).unwrap().pop().unwrap() }
    fn measured(&self) -> usize { history::read(&self.home).unwrap().len() }
    /// Quantas vezes o projeto foi olhado para decidir.
    fn looked(&self) -> usize { std::fs::read_to_string(self.home.join("looked")).map_or(0, |text| text.lines().count()) }
    /// O código passa a citar um arquivo que o git ignora.
    fn cite_ignored(&self) {
        for (path, text) in [(".gitignore", ".env\n"), (".env", "A=1"), ("src/lib.rs", "const ENV: &str = \".env\";")] { std::fs::write(self.home.join("app").join(path), text).unwrap(); }
    }
    fn offers(&self) -> u32 { self.other.offers.load(Ordering::SeqCst) }
}

fn said(out: &Output) -> (Option<i32>, String, String) {
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

const ONLY_HERE: &str = "daqui []\n";

fn silent(out: &Output) { assert_eq!(said(out), (Some(0), ONLY_HERE.into(), String::new())); }

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_green_from_there_is_the_only_output_and_one_line_says_where_it_ran() {
    let home = Home::new(0, &[], false).await;
    let app = home.home.join("app");
    assert_eq!(said(&home.run().await), (Some(0), format!("de la em {}/src\n", app.display()), "hangar: rodando em other\naviso de la\n".into()));
    assert_eq!((home.last().there, home.last().here), (Some(0), None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_red_from_there_shows_only_what_ran_here() {
    let home = Home::new(101, &[], false).await;
    assert_eq!(said(&home.run().await), (Some(0), ONLY_HERE.into(), "hangar: rodando em other\nhangar: falhou em other (código 101); repetindo aqui para confirmar\n".into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_writes_runs_here_and_never_asks_again() {
    let home = Home::new(0, &["src/made.ts"], false).await;
    assert_eq!(said(&home.run().await), (Some(0), ONLY_HERE.into(), "hangar: rodando em other\nhangar: o comando gravou src/made.ts em other, e isso não volta; rodando aqui\n".into()));
    assert_eq!((home.last().reason, home.last().here), (Some(FailReason::WroteFiles), Some(0)));
    silent(&home.run().await);
    assert_eq!((home.offers(), home.last().reason), (1, None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_ended_by_a_signal_shows_what_had_arrived() {
    for (signal, code) in [("-HUP", 129), ("-INT", 130), ("-TERM", 143)] {
        let home = Home::new(0, &[], true).await;
        let child = home.command().spawn().unwrap();
        tokio::time::timeout(STUCK, home.other.read.notified()).await.unwrap();
        let pid = std::fs::read_to_string(home.home.join("pid")).unwrap();
        assert!(std::process::Command::new("kill").args([signal, pid.trim()]).status().unwrap().success());
        let out = tokio::time::timeout(STUCK, child.wait_with_output()).await.unwrap().unwrap();
        let (ended, stdout, stderr) = said(&out);
        assert_eq!((ended, stdout), (Some(code), format!("de la em {}/app/src\n", home.home.display())), "{signal}");
        assert_eq!(stderr, "hangar: rodando em other\naviso de la\nhangar: interrompido; a saída que veio de other é parcial\n");
        assert_eq!((home.other.cancels.load(Ordering::SeqCst), home.last().reason), (1, Some(FailReason::Cancelled)));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whatever_stays_says_nothing_and_no_defect_stops_it() {
    let home = Home::new(0, &[], false).await;
    for off in [r#"{"send":false}"#, "{"] {
        std::fs::write(home.home.join(".hangar/remote-runs-origin.json"), off).unwrap();
        silent(&home.run().await);
    }
    std::fs::remove_file(home.home.join(".hangar/remote-runs-origin.json")).unwrap();

    let sandboxed = home.command().env("CODEX_SANDBOX_NETWORK_DISABLED", "1").output();
    silent(&tokio::time::timeout(STUCK, sandboxed).await.unwrap().unwrap());

    assert_eq!((home.offers(), home.looked(), home.measured()), (0, 0, 2), "desligado ou preso, nem se mede");

    let past = hangar_remote_run::base_dir(&home.home).join("history.jsonl");
    std::fs::remove_file(&past).unwrap();
    std::fs::create_dir(&past).unwrap();
    silent(&home.run().await);
    assert_eq!(home.offers(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_hangar_leaves_the_command_here() {
    let home = Home::new(0, &[], false).await;
    // Ninguém escuta na porta 9.
    let out = tokio::time::timeout(STUCK, home.command().env("CP_PORT", "9").output()).await.unwrap().unwrap();
    silent(&out);
    assert_eq!(home.last().here, Some(0));
    assert!(home.dir.path().join("app").is_dir());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_command_asks_nobody_and_stays_measured() {
    let home = Home::new(0, &[], false).await;
    let first = history::read(&home.home).unwrap().remove(0);
    for _ in 0..2 { history::append(&home.home, &Entry { ran_secs: 1.0, ..first.clone() }).unwrap(); }
    silent(&home.run().await);
    assert_eq!((home.offers(), history::read(&home.home).unwrap().len()), (0, 5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_cannot_leave_is_measured_and_a_short_one_stops_paying_for_the_look() {
    let home = Home::new(0, &[], false).await;
    let command = home.last().command;
    std::fs::remove_file(hangar_remote_run::base_dir(&home.home).join("history.jsonl")).unwrap();
    home.cite_ignored();
    silent(&home.run().await);
    let last = home.last();
    assert_eq!((last.command, last.machine, last.here, last.reason), (command, String::new(), Some(0), None));
    assert_eq!((home.looked(), home.measured()), (1, 1));
    silent(&home.run().await);
    assert_eq!((home.looked(), home.measured(), home.offers()), (1, 2, 0));
    // À mão, ele continua no lugar do processo e sem anotação.
    let out = tokio::time::timeout(STUCK, home.command().env_remove("HANGAR_REMOTE_RUN_AUTO").stdin(std::fs::File::open(home.home.join("app/Cargo.toml")).unwrap()).output()).await.unwrap().unwrap();
    assert_eq!((said(&out).1, home.measured()), (ONLY_HERE.into(), 2));
}

/// Só o modo automático guarda a saída: à mão, quem chamou vê as duas.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn called_by_hand_it_explains_itself_and_shows_both_outputs() {
    let home = Home::new(0, &["src/made.ts"], false).await;
    let out = tokio::time::timeout(STUCK, home.command().env_remove("HANGAR_REMOTE_RUN_AUTO").output()).await.unwrap().unwrap();
    let (code, stdout, stderr) = said(&out);
    assert_eq!((code, stdout), (Some(0), format!("de la em {}/src\n{ONLY_HERE}", Path::new(&home.home).join("app").display())));
    assert!(stderr.contains("aqui; rodando em other\n") && stderr.contains("o comando gravou src/made.ts em other, e isso não volta; rodando aqui\n"), "{stderr}");
}
