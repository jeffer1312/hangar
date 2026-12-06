//! Mudança de máquina, lado que manda (A): as fases com um B falso que cai em cada etapa, a recuperação de
//! cada fase na subida, o "Voltar aqui" e a trava que impede reviver a sessão enquanto ela pode estar em B.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_machine_move::manifest::{Provider, Surface};
use hangar_machine_move::record::OutgoingPhase;
use hangar_server::machine_move::{guard, outgoing::*};
use serde_json::{Value, json};

const NAME: &str = "t7-sessao";

fn home() -> tempfile::TempDir { tempfile::Builder::new().prefix("t7-").tempdir().unwrap() }

fn timing() -> Timing { Timing { poll: Duration::from_millis(5), open_deadline: Duration::from_millis(300) } }

fn record(id: &str, phase: OutgoingPhase) -> Outgoing {
    let origin = Origin { provider: Provider::Claude, surface: Surface::Terminal, key: "k1".into(), cwd: "/a/repo".into(),
        git_cwd: "/a/repo".into(), repo: None, managed_worktree: false };
    let mut out = Outgoing::new(id, NAME, "casa", origin, "/b/repo", 1.0);
    out.record.phase = phase;
    out
}

/// Como B termina a abertura.
#[derive(Clone, Copy, PartialEq)]
enum Opens { Opened, Undone, Mute }

/// Como B responde ao `abort`.
#[derive(Clone, Copy, PartialEq)]
enum Aborts { Undone, AlreadyOpened, Mute }

struct FakeB { upload_fails: bool, opens: Opens, aborts: Aborts, calls: Mutex<Vec<String>> }

impl FakeB {
    fn new() -> Self { Self { upload_fails: false, opens: Opens::Opened, aborts: Aborts::Undone, calls: Mutex::default() } }
    fn calls(&self) -> Vec<String> { self.calls.lock().unwrap().clone() }
    fn called(&self, what: &str) -> bool { self.calls().iter().any(|c| c.contains(what)) }
}

fn mute() -> Remote { Remote::Unreachable("casa inacessível".into()) }

impl Target for FakeB {
    fn call<'a>(&'a self, _machine: &'a str, method: &'a str, path: String, _body: Option<Value>) -> BoxFuture<'a, Result<Value, Remote>> {
        self.calls.lock().unwrap().push(format!("{method} {path}"));
        Box::pin(async move {
            if path.ends_with("/abort") {
                return match self.aborts {
                    Aborts::Undone => Ok(json!({"phase": "undone"})),
                    Aborts::AlreadyOpened => Err(Remote::Refused { status: 409, code: Some("machine_move_already_opened".into()), detail: "já abriu".into() }),
                    Aborts::Mute => Err(mute()),
                };
            }
            if path.ends_with("/open") || method == "GET" {
                return match self.opens {
                    Opens::Opened => Ok(json!({"phase": "opened", "target": {"session": NAME}})),
                    Opens::Undone => Ok(json!({"phase": "undone", "error": {"stage": "git", "code": "machine_move_git_branch_diverged", "not_undone": []}})),
                    Opens::Mute => Err(mute()),
                };
            }
            Ok(json!({"phase": "committed"}))
        })
    }

    fn upload<'a>(&'a self, _machine: &'a str, id: &'a str, _tar: &'a Path, _sha256: &'a str, _bytes: u64) -> BoxFuture<'a, Result<(), Remote>> {
        self.calls.lock().unwrap().push(format!("PUT {id}/package"));
        Box::pin(async move { if self.upload_fails { Err(mute()) } else { Ok(()) } })
    }
}

struct FakeA { home: PathBuf, park: Option<Stopped>, waits: Result<bool, String>, calls: Mutex<Vec<String>>, blocked_while_closing: Mutex<Option<bool>> }

impl FakeA {
    fn new(home: &Path) -> Self {
        Self { home: home.to_owned(), park: None, waits: Ok(true), calls: Mutex::default(), blocked_while_closing: Mutex::default() }
    }
    fn count(&self, what: &str) -> usize { self.calls.lock().unwrap().iter().filter(|c| *c == what).count() }
}

impl Source for FakeA {
    fn wait_turn<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Result<bool, String>> {
        self.calls.lock().unwrap().push("wait".into());
        Box::pin(async move { self.waits.clone() })
    }
    fn park<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Result<Parked, ParkFailed>> {
        self.calls.lock().unwrap().push("park".into());
        Box::pin(async move {
            match self.park {
                None => Ok(Parked { spec: json!({"key": "k1"}), conversation: Some("c1".into()), transcript: Some("/a/c1.jsonl".into()) }),
                Some(stopped) => Err(ParkFailed { stopped, code: "reopen_kill_mux".into(), msg: "não parou".into() }),
            }
        })
    }
    fn pack<'a>(&'a self, _rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Package, StepFailed>> {
        self.calls.lock().unwrap().push("pack".into());
        Box::pin(async move {
            std::fs::create_dir_all(dir).unwrap();
            let tar = dir.join("package.tar");
            std::fs::write(&tar, b"x").unwrap();
            Ok(Package { tar, sha256: "0".repeat(64), bytes: 1, queue: Vec::new(), mode: "native".into() })
        })
    }
    fn reopen<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Result<(), StepFailed>> {
        self.calls.lock().unwrap().push("reopen".into());
        Box::pin(async { Ok(()) })
    }
    fn late_lines<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>> {
        Box::pin(async { vec!["chegou depois".to_owned()] })
    }
    fn close<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>> {
        self.calls.lock().unwrap().push("close".into());
        *self.blocked_while_closing.lock().unwrap() = Some(guard::blocks(&self.home, NAME));
        Box::pin(async { Vec::new() })
    }
    fn show(&self, _rec: &Outgoing) {}
}

async fn run(home: &Path, phase: OutgoingPhase, a: &FakeA, b: &FakeB) -> Outgoing {
    save(home, &record("m1", phase)).unwrap();
    drive(home, "m1", a, b, &timing()).await;
    load(home, "m1").unwrap().unwrap()
}

#[tokio::test]
async fn a_move_that_opens_there_closes_here_and_commits() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::Complete);
    assert_eq!(a.count("reopen"), 0, "nunca as duas vivas");
    assert_eq!(a.count("close"), 1);
    assert_eq!(*a.blocked_while_closing.lock().unwrap(), Some(true), "fechando, nada revive a sessão aqui");
    let calls = b.calls();
    let at = |what: &str| calls.iter().position(|c| c.contains(what)).unwrap_or_else(|| panic!("{what} em {calls:?}"));
    assert!(at("/package") < at("/open") && at("/open") < at("/input") && at("/input") < at("/commit"), "{calls:?}");
    assert!(!guard::blocks(home.path(), NAME), "concluída, a trava sai");
}

#[tokio::test]
async fn an_upload_that_fails_aborts_there_and_reopens_here() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    b.upload_fails = true;
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::RolledBack);
    assert_eq!(done.record.error.as_ref().map(|e| e.stage.as_str()), Some("sent"));
    assert_eq!(a.count("reopen"), 1);
    assert!(b.called("/abort") && !b.called("/open"));
}

#[tokio::test]
async fn an_open_undone_there_reopens_here_with_the_stage_of_b() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    b.opens = Opens::Undone;
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::RolledBack);
    assert_eq!(done.record.error.as_ref().map(|e| e.code.as_str()), Some("machine_move_git_branch_diverged"));
    assert_eq!(a.count("reopen"), 1);
    assert!(!b.called("/commit"));
}

#[tokio::test]
async fn a_mute_b_while_opening_leaves_it_parked_here_and_never_reopens() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    b.opens = Opens::Mute;
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::Opening);
    assert!(done.uncertain);
    assert_eq!(a.count("reopen"), 0, "desconhecido em B nunca vale como desfeito");
    assert!(guard::blocks(home.path(), NAME));
}

#[tokio::test]
async fn a_cancel_while_waiting_never_parks() {
    let home = home();
    let (mut a, b) = (FakeA::new(home.path()), FakeB::new());
    a.waits = Ok(false);
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::RolledBack);
    assert_eq!(a.count("park"), 0);
    assert!(b.called("/abort"), "a reserva do nome em B sai");
}

#[tokio::test]
async fn a_stop_that_may_have_left_the_agent_alive_is_never_reopened_over() {
    let home = home();
    for (stopped, phase, reopens) in [(Stopped::No, OutgoingPhase::RolledBack, 0), (Stopped::Unsure, OutgoingPhase::Failed, 0),
        (Stopped::Yes, OutgoingPhase::RolledBack, 1)] {
        let (mut a, b) = (FakeA::new(home.path()), FakeB::new());
        a.park = Some(stopped);
        let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
        assert_eq!(done.record.phase, phase);
        assert_eq!(a.count("reopen"), reopens);
        assert!(!done.record.error.as_ref().unwrap().code.is_empty());
    }
}

#[tokio::test]
async fn recovery_does_what_the_table_says_for_each_phase() {
    use OutgoingPhase::*;
    for (phase, opens, end, reopens, aborts, commits) in [
        (Checking, Opens::Opened, Failed, 0, true, false),
        (WaitingIdle, Opens::Opened, RolledBack, 0, true, false),
        (Parked, Opens::Opened, RolledBack, 1, true, false),
        (Packed, Opens::Opened, RolledBack, 1, true, false),
        (Restoring, Opens::Opened, RolledBack, 1, true, false),
        (Sent, Opens::Opened, RolledBack, 1, true, false),
        (Opening, Opens::Opened, Complete, 0, false, true),
        (Opening, Opens::Undone, RolledBack, 1, false, false),
        (Opening, Opens::Mute, Opening, 0, false, false),
        (ClosingSource, Opens::Opened, Complete, 0, false, true),
    ] {
        let home = home();
        let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
        b.opens = opens;
        save(home.path(), &record("m1", phase)).unwrap();
        recover(home.path(), &a, &b, &timing()).await;
        let done = load(home.path(), "m1").unwrap().unwrap();
        assert_eq!(done.record.phase, end, "{phase:?} {:?}", b.calls());
        assert_eq!(a.count("reopen"), reopens, "{phase:?}");
        assert_eq!(b.called("/abort"), aborts, "{phase:?} {:?}", b.calls());
        assert_eq!(b.called("/commit"), commits, "{phase:?}");
        assert_eq!(a.count("park"), 0, "{phase:?}: a recuperação nunca para a sessão de novo");
    }
}

#[tokio::test]
async fn back_here_needs_the_abort_of_b_or_force() {
    for (aborts, force, ok, reopens) in [(Aborts::Mute, false, false, 0), (Aborts::Mute, true, true, 1),
        (Aborts::Undone, false, true, 1), (Aborts::AlreadyOpened, true, false, 0)] {
        let home = home();
        let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
        b.aborts = aborts;
        let mut stuck = record("m1", OutgoingPhase::Opening);
        stuck.uncertain = true;
        save(home.path(), &stuck).unwrap();
        let answer = back(home.path(), "m1", force, &a, &b).await;
        assert_eq!(answer.is_ok(), ok, "{answer:?}");
        assert_eq!(a.count("reopen"), reopens);
        let phase = load(home.path(), "m1").unwrap().unwrap().record.phase;
        assert_eq!(phase == OutgoingPhase::RolledBack, ok);
    }
}

#[test]
fn the_guard_blocks_only_the_named_session_between_parked_and_closing_source() {
    use OutgoingPhase::*;
    for phase in [Checking, WaitingIdle, Parked, Packed, Sent, Opening, ClosingSource, Complete, Restoring, RolledBack, Failed] {
        let home = home();
        save(home.path(), &record("m1", phase)).unwrap();
        assert_eq!(guard::blocks(home.path(), NAME), phase.blocks_revival(), "{phase:?}");
        assert!(!guard::blocks(home.path(), "outra"));
    }
    assert!(!guard::blocks(home().path(), NAME), "sem registro, nada trava");
}

#[test]
fn an_unreadable_record_blocks_every_revival() {
    let home = home();
    let dir = hangar_server::machine_move::records_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m1.json"), b"{torto").unwrap();
    assert!(guard::blocks(home.path(), NAME), "na dúvida, a sessão não revive");
}
