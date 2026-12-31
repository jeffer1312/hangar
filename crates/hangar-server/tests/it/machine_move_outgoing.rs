//! Mudança de máquina, lado que manda (A): as fases com um B falso que cai em cada etapa, a recuperação de
//! cada fase na subida, o "Voltar aqui" e a trava que impede reviver a sessão enquanto ela pode estar em B.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_machine_move::manifest::{AgentProvider as Provider, Surface};
use hangar_machine_move::record::OutgoingPhase;
use hangar_server::machine_move::{guard, outgoing::*};
use serde_json::{Value, json};

const NAME: &str = "t7-sessao";

fn home() -> tempfile::TempDir { tempfile::Builder::new().prefix("t7-").tempdir().unwrap() }

fn timing() -> Timing {
    Timing { poll: Duration::from_millis(5), open_deadline: Duration::from_millis(300), retry: Duration::from_millis(5),
        retry_cap: Duration::from_millis(10), retry_for: Some(Duration::from_millis(30)) }
}

fn record(id: &str, phase: OutgoingPhase) -> Outgoing {
    let origin = Origin { provider: Provider::Claude, surface: Surface::Terminal, key: "k1".into(), cwd: "/a/repo".into(),
        git_cwd: "/a/repo".into(), repo: None, managed_worktree: false };
    let mut out = Outgoing::new(id, NAME, "casa", origin, "/b/repo", 1.0);
    out.record.phase = phase;
    out.offer = Some(json!({"id": id, "session": NAME}));
    out
}

/// Como B termina a abertura.
#[derive(Clone, Copy, PartialEq)]
enum Opens { Opened, Undone, Mute, Uncertain, Received }

/// Como B responde ao `abort`.
#[derive(Clone, Copy, PartialEq)]
enum Aborts { Undone, AlreadyOpened, Opening, Mute }

/// `mute_gets`, `mute_inputs`, `mute_commits`: quantas consultas do estado, repasses e `commit` ficam sem resposta
/// antes de B responder.
struct FakeB { upload_fails: bool, offer_mute: bool, opens: Opens, aborts: Aborts, mute_gets: AtomicUsize, mute_inputs: AtomicUsize,
    mute_commits: AtomicUsize, mute_aborts: AtomicUsize, package: Value, calls: Mutex<Vec<String>> }

/// Gasta uma das respostas mudas que sobram.
fn spend(left: &AtomicUsize) -> bool { left.try_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() }

impl FakeB {
    fn new() -> Self {
        Self { upload_fails: false, offer_mute: false, opens: Opens::Opened, aborts: Aborts::Undone, mute_gets: AtomicUsize::new(0),
            mute_inputs: AtomicUsize::new(0), mute_commits: AtomicUsize::new(0), mute_aborts: AtomicUsize::new(0), package: Value::Null, calls: Mutex::default() }
    }
    fn calls(&self) -> Vec<String> { self.calls.lock().unwrap().clone() }
    fn called(&self, what: &str) -> bool { self.calls().iter().any(|c| c.contains(what)) }
}

fn mute() -> Remote { Remote::Unreachable("casa inacessível".into()) }

impl Target for FakeB {
    fn call<'a>(&'a self, _machine: &'a str, method: &'a str, path: String, _body: Option<Value>) -> BoxFuture<'a, Result<Value, Remote>> {
        let mut text = _body.as_ref().and_then(|b| b["text"].as_str()).map(|t| format!(" {t}")).unwrap_or_default();
        if _body.as_ref().is_some_and(|b| b["force"] == true) { text.push_str(" force"); }
        self.calls.lock().unwrap().push(format!("{method} {path}{text}"));
        Box::pin(async move {
            if path.ends_with("/abort") {
                if spend(&self.mute_aborts) { return Err(mute()); }
                return match self.aborts {
                    Aborts::Undone => Ok(json!({"phase": "undone"})),
                    Aborts::AlreadyOpened => Err(Remote::Refused { status: 409, code: Some("machine_move_already_opened".into()), detail: "já abriu".into() }),
                    Aborts::Opening => Err(Remote::Refused { status: 409, code: Some("machine_move_opening".into()), detail: "abrindo".into() }),
                    Aborts::Mute => Err(mute()),
                };
            }
            if path.ends_with("/open") || method == "GET" {
                if spend(&self.mute_gets) { return Err(mute()); }
                return match self.opens {
                    Opens::Opened => Ok(json!({"phase": "opened", "target": {"session": NAME}})),
                    Opens::Undone => Ok(json!({"phase": "undone", "error": {"stage": "git", "code": "machine_move_git_branch_diverged", "not_undone": []}})),
                    Opens::Mute => Err(mute()),
                    Opens::Uncertain => Ok(json!({"phase": "opening", "uncertain": true})),
                    Opens::Received => Ok(json!({"phase": "received"})),
                };
            }
            if path == "/api/machine-moves/incoming" {
                return if self.offer_mute { Err(mute()) } else { Ok(json!({"phase": "offered", "cwd": "/b/renovada", "package": self.package})) };
            }
            if path.ends_with("/input") && spend(&self.mute_inputs) { return Err(mute()); }
            if path.ends_with("/commit") && spend(&self.mute_commits) { return Err(mute()); }
            Ok(json!({"phase": "committed"}))
        })
    }

    fn upload<'a>(&'a self, _machine: &'a str, id: &'a str, _package: &'a Package) -> BoxFuture<'a, Result<(), Remote>> {
        self.calls.lock().unwrap().push(format!("PUT {id}/package"));
        Box::pin(async move { if self.upload_fails { Err(mute()) } else { Ok(()) } })
    }
}

/// `window`: a partir da segunda leitura, a fila traz uma linha que chegou depois da primeira.
struct FakeA { home: PathBuf, git: u64, busy_after_measure: AtomicUsize, reopens: bool, park: Option<Stopped>, waits: Result<bool, String>, begins: bool, calls: Mutex<Vec<String>>,
    blocked_while_closing: Mutex<Option<bool>>, window: bool, late_reads: AtomicUsize, moved_at_read: Mutex<Option<bool>> }

impl FakeA {
    fn new(home: &Path) -> Self {
        Self { home: home.to_owned(), git: 1, busy_after_measure: AtomicUsize::new(0), reopens: true, park: None, waits: Ok(true), begins: true, calls: Mutex::default(), blocked_while_closing: Mutex::default(),
            window: false, late_reads: AtomicUsize::new(0), moved_at_read: Mutex::default() }
    }
    fn count(&self, what: &str) -> usize { self.calls.lock().unwrap().iter().filter(|c| *c == what).count() }
}

impl Source for FakeA {
    fn wait_turn<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Result<bool, String>> {
        let measured = { let mut calls = self.calls.lock().unwrap(); let last = calls.last().is_some_and(|call| call == "measure"); calls.push("wait".into()); last };
        Box::pin(async move {
            // O agente voltou a trabalhar durante a medida: o turno só acaba bem depois.
            if measured && spend(&self.busy_after_measure) { std::future::pending::<()>().await; }
            self.waits.clone()
        })
    }
    fn begin(&self, _rec: &Outgoing) -> bool { self.begins }
    fn measure<'a>(&'a self, _rec: &'a Outgoing, _dir: &'a Path) -> BoxFuture<'a, Result<Measured, StepFailed>> {
        self.calls.lock().unwrap().push("measure".into());
        Box::pin(async { Ok(Measured { git: self.git, ..Default::default() }) })
    }
    fn park<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Result<Parked, ParkFailed>> {
        self.calls.lock().unwrap().push("park".into());
        Box::pin(async move {
            match self.park {
                None => Ok(Parked { spec: spec(), conversation: Some("c1".into()), transcript: Some("/a/c1.jsonl".into()) }),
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
            Ok(Package { tar, sha256: "0".repeat(64), bytes: 1, queue: Vec::new(), mode: "native".into(), part_bytes: None, items: Default::default(), changed: false })
        })
    }
    fn reopen<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Result<(), StepFailed>> {
        self.calls.lock().unwrap().push("reopen".into());
        Box::pin(async { if self.reopens { Ok(()) } else { Err(StepFailed { code: "machine_move_reopen_failed".into(), msg: "não reabriu".into() }) } })
    }
    fn late_lines<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>> {
        let read = self.late_reads.fetch_add(1, SeqCst);
        if read == 0 { *self.moved_at_read.lock().unwrap() = Some(guard::moved(&self.home, NAME).is_some()); }
        let mut lines = vec!["chegou depois".to_owned()];
        if self.window && read > 0 { lines.push("na janela".to_owned()); }
        Box::pin(async move { lines })
    }
    fn close<'a>(&'a self, _rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>> {
        self.calls.lock().unwrap().push("close".into());
        *self.blocked_while_closing.lock().unwrap() = Some(guard::blocks(&self.home, NAME));
        Box::pin(async { Vec::new() })
    }
    fn show(&self, _rec: &Outgoing) {}
    fn show_failure(&self, _rec: &Outgoing, _left: Duration) { self.calls.lock().unwrap().push("show failure".into()); }
}

fn spec() -> hangar_server::session_open::SessionSpec {
    serde_json::from_value(json!({"version": 1, "key": "k1", "name": NAME, "cwd": "/a/repo", "provider": "claude", "surface": "terminal",
        "account": {"kind": "default"}, "account_source": "default", "jev": false, "read_only": false, "created_at": 1.0})).unwrap()
}

/// As duas partes da recuperação em seguida (a subida separa as duas).
async fn recover(home: &Path, a: &FakeA, b: &FakeB) -> Vec<String> {
    let later = recover_here(home, a, store(home).list::<Outgoing>().unwrap()).await;
    recover_there(home, a, b, later).await
}

async fn run(home: &Path, phase: OutgoingPhase, a: &FakeA, b: &FakeB) -> Outgoing {
    save(home, &record("m1", phase)).unwrap();
    drive(home, "m1", a, b, &timing()).await;
    load(home, "m1").unwrap().unwrap()
}

#[tokio::test(start_paused = true)]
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

/// As duas dividem a pasta: a primeira espera a outra parar, e uma só vai depois que a anterior terminou.
#[tokio::test(start_paused = true)]
async fn sessions_of_one_folder_leave_together_and_one_at_a_time() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    for id in ["m1", "m2"] { save(home.path(), &record(id, OutgoingPhase::WaitingIdle)).unwrap(); }
    let phase = |id: &str| load(home.path(), id).unwrap().unwrap().record.phase;
    let second = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(phase("m1"), OutgoingPhase::WaitingIdle, "a outra da pasta ainda não parou");
        drive(home.path(), "m2", &a, &b, &timing()).await;
    };
    let timing = timing();
    tokio::join!(drive(home.path(), "m1", &a, &b, &timing), second);
    assert_eq!((phase("m1"), phase("m2")), (OutgoingPhase::Complete, OutgoingPhase::Complete));
    let calls = b.calls();
    let ends = |what: &str| calls.iter().enumerate().filter(|(_, call)| call.ends_with(what)).map(|(at, _)| at).collect::<Vec<_>>();
    let (sent, done) = (ends("/package"), ends("/commit"));
    assert!(sent.len() == 2 && done.len() == 2 && done[0] < sent[1], "{calls:?}");
}

/// Quem voltou a trabalhar durante a medida devolve a vez e é medida de novo quando para.
#[tokio::test(start_paused = true)]
async fn a_session_that_went_back_to_work_while_measured_gives_the_turn_back() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    a.busy_after_measure.store(1, SeqCst);
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!((done.record.phase, a.count("measure"), a.count("park")), (OutgoingPhase::Complete, 2, 1));
}

/// O que a outra sessão da pasta já levou não viaja de novo enquanto está igual e B confirma a pasta; o que mudou aqui a segura.
#[test]
fn files_another_session_of_the_folder_took_do_not_travel_again() {
    let home = home();
    let mut first = record("m1", OutgoingPhase::Complete);
    (first.files, first.leave) = (vec![".env".into(), "planos/".into()], vec!["videos/".into()]);
    first.target = Some(json!({"cwd": "/b/repo"}));
    let items = |list: &[(&str, &str)]| list.iter().map(|(item, print)| ((*item).to_owned(), hangar_machine_move::extra::Item { print: (*print).into(), bytes: 1 })).collect::<hangar_machine_move::extra::Items>();
    first.package = Some(Package { tar: "/a/p.tar".into(), sha256: "ab".into(), bytes: 1, queue: Vec::new(), mode: "native".into(), part_bytes: None,
        items: items(&[(".env", "1"), ("planos/", "1")]), changed: false });
    save(home.path(), &first).unwrap();
    let mut second = record("m2", OutgoingPhase::WaitingIdle);
    second.cwd_there = "/b/repo".into();
    let there = |second: &Outgoing, now: &[(&str, &str)]| {
        let (there, changed) = files_there(home.path(), second, &items(now));
        (there.into_iter().collect::<Vec<_>>(), changed)
    };
    assert_eq!(there(&second, &[(".env", "1")]), (vec![], false), "sem a palavra de B a pasta de lá pode ter saído");
    second.joined = true;
    assert_eq!(there(&second, &[(".env", "1"), ("dados.db", "1")]), (vec![".env".to_owned()], false));
    assert_eq!(there(&second, &[(".env", "1"), ("planos/", "2")]), (vec![".env".to_owned()], true));
    second.cwd_there = "/b/outra".into();
    assert_eq!(there(&second, &[(".env", "1")]), (vec![], false));
    assert_eq!(left_before(home.path(), "casa", "/a/repo").into_iter().collect::<Vec<_>>(), ["videos/"]);
    assert!(left_before(home.path(), "outra", "/a/repo").is_empty());
}

/// O que B disse que recebe fica na mudança e decide como o pacote vai; a versão antiga não diz nada.
#[tokio::test]
async fn the_reservation_keeps_what_the_other_machine_takes() {
    let home = home();
    for (package, intake) in [(json!({"part_bytes": 1024, "max_bytes": 4096, "free_bytes": 9000}), Some((1024, 4096, Some(9000)))), (Value::Null, None)] {
        let mut b = FakeB::new();
        b.package = package;
        let mut rec = record("m1", OutgoingPhase::Checking);
        reserve(home.path(), &mut rec, &b).await.unwrap();
        assert_eq!(rec.intake.map(|i| (i.part_bytes, i.max_bytes, i.free_bytes)), intake);
    }
}

#[tokio::test(start_paused = true)]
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

/// A rede que derrubou o envio derruba também o desfazer: repetido, ele solta o nome lá para a próxima tentativa.
#[tokio::test(start_paused = true)]
async fn an_abort_the_other_machine_did_not_hear_is_sent_again() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    b.upload_fails = true;
    b.mute_aborts = AtomicUsize::new(2);
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!((done.record.phase, done.abort_pending), (OutgoingPhase::RolledBack, false));
    assert_eq!(a.count("reopen"), 1, "a volta para cá não espera o desfazer");
    assert_eq!(b.calls().iter().filter(|c| c.contains("/abort")).count(), 3);
}

/// O disco de lá encheu desde a prévia: a recusa vem com a sessão ainda aberta.
#[tokio::test(start_paused = true)]
async fn changes_that_no_longer_fit_there_refuse_before_the_session_stops() {
    let home = home();
    let (mut a, mut b) = (FakeA::new(home.path()), FakeB::new());
    (a.git, b.package) = (100, json!({"part_bytes": 1024, "max_bytes": 4096, "free_bytes": 10}));
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!((done.record.phase, done.record.error.as_ref().map(|e| e.code.as_str())), (OutgoingPhase::Failed, Some("machine_move_no_space")));
    assert_eq!(*a.calls.lock().unwrap(), ["wait", "measure", "wait"], "medida antes de parar, com o turno conferido de novo");
    assert!(b.called("/abort"), "a reserva do nome em B sai");
}

/// O desfazer sem resposta sobrevive à subida, e só o que já teve resposta sai da lista de quem repetir.
#[tokio::test(start_paused = true)]
async fn an_unanswered_abort_is_taken_up_again_after_a_restart() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    (b.offer_mute, b.aborts) = (true, Aborts::Mute);
    let mut rec = record("m1", OutgoingPhase::Checking);
    assert!(reserve(home.path(), &mut rec, &b).await.is_err());
    assert!(load(home.path(), "m1").unwrap().unwrap().abort_pending, "gravado com a falha");
    assert_eq!(recover(home.path(), &a, &b).await, ["m1"], "muda ainda, segue em segundo plano");
    b.aborts = Aborts::Undone;
    assert!(recover(home.path(), &a, &b).await.is_empty());
    assert!(!load(home.path(), "m1").unwrap().unwrap().abort_pending);
    assert_eq!(a.count("show failure"), 0, "quem pediu já recebeu a recusa na resposta");
}

/// A falha volta à linha depois da subida até a pessoa a ver; a volta pedida que não reabriu também é falha.
#[tokio::test(start_paused = true)]
async fn a_failure_nobody_saw_comes_back_after_a_restart() {
    let home = home();
    let (mut a, b) = (FakeA::new(home.path()), FakeB::new());
    a.reopens = false;
    let mut rec = record("m1", OutgoingPhase::Opening);
    rec.uncertain = true;
    save(home.path(), &rec).unwrap();
    back(home.path(), "m1", false, &a, &b).await.unwrap();
    let failed = load(home.path(), "m1").unwrap().unwrap();
    assert_eq!((failed.record.phase, failed.brought_back()), (OutgoingPhase::Failed, false));
    recover(home.path(), &a, &b).await;
    assert_eq!(a.count("show failure"), 1);
    note_failure_seen(home.path(), "m1");
    recover(home.path(), &a, &b).await;
    assert_eq!(a.count("show failure"), 1, "vista, não volta");
}

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
async fn a_cancel_while_waiting_never_parks() {
    let home = home();
    let (mut a, b) = (FakeA::new(home.path()), FakeB::new());
    a.waits = Ok(false);
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::RolledBack);
    assert_eq!(a.count("park"), 0);
    assert!(b.called("/abort"), "a reserva do nome em B sai");
}

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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
        recover(home.path(), &a, &b).await;
        let done = load(home.path(), "m1").unwrap().unwrap();
        assert_eq!(done.record.phase, end, "{phase:?} {:?}", b.calls());
        assert_eq!(a.count("reopen"), reopens, "{phase:?}");
        assert_eq!(b.called("/abort"), aborts, "{phase:?} {:?}", b.calls());
        assert_eq!(b.called("/commit"), commits, "{phase:?}");
        assert_eq!(a.count("park"), 0, "{phase:?}: a recuperação nunca para a sessão de novo");
    }
}

#[tokio::test(start_paused = true)]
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
        assert_eq!(guard::moving(home.path()).contains(&NAME.to_owned()), !phase.is_final(), "o grupo espera a mudança: {phase:?}");
    }
    assert!(!guard::blocks(home().path(), NAME), "sem registro, nada trava");
}

#[test]
fn an_unreadable_record_blocks_only_its_own_session() {
    let home = home();
    let dir = hangar_server::machine_move::records_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m1.json"), json!({"record": {"session": NAME, "phase": "torta"}}).to_string()).unwrap();
    std::fs::write(dir.join("m2.json"), b"{torto").unwrap();
    assert!(guard::blocks(home.path(), NAME), "na dúvida, a sessão do registro não revive");
    assert!(!guard::blocks(home.path(), "outra"), "registro sem sessão legível não trava a máquina inteira");
}

/// O nome que voltou a ter sessão aqui (sidecar vivo) não é recusado como "foi para a outra máquina".
#[test]
fn a_session_living_here_again_is_not_said_to_have_moved() {
    let home = home();
    let mut done = record("m1", OutgoingPhase::Complete);
    done.record.phase_at = 4_000_000_000.0;
    save(home.path(), &done).unwrap();
    assert_eq!(guard::moved(home.path(), NAME).as_deref(), Some("casa::t7-sessao"));
    let sidecars = home.path().join(".hangar/codex-sessions");
    std::fs::create_dir_all(&sidecars).unwrap();
    std::fs::write(sidecars.join(format!("{NAME}.json")), json!({"name": NAME, "key": "ab".repeat(16), "cwd": "/b"}).to_string()).unwrap();
    assert_eq!(guard::moved(home.path(), NAME), None);
}

/// Sessão nova com o nome (criada aqui ou vinda de outra máquina) desliga a recusa da mudança antiga.
#[test]
fn a_new_session_with_the_name_releases_the_old_move() {
    let home = home();
    let mut done = record("m1", OutgoingPhase::Complete);
    done.record.phase_at = 4_000_000_000.0;
    save(home.path(), &done).unwrap();
    release_name(home.path(), NAME);
    assert_eq!(guard::moved(home.path(), NAME), None);
    assert!(load(home.path(), "m1").unwrap().unwrap().name_reused, "gravado: vale depois da subida");
}

/// B abriu enquanto A o tinha por mudo: o "Voltar aqui" recebe já-aberta e termina a mudança aqui.
#[tokio::test(start_paused = true)]
async fn back_after_b_opened_finishes_the_move_here() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    (b.opens, b.aborts) = (Opens::Opened, Aborts::AlreadyOpened);
    let mut rec = record("m1", OutgoingPhase::Opening);
    rec.uncertain = true;
    save(home.path(), &rec).unwrap();
    let error = back(home.path(), "m1", false, &a, &b).await.unwrap_err();
    assert_eq!(error.code, Some("machine_move_already_opened"));
    assert_eq!(load(home.path(), "m1").unwrap().unwrap().record.phase, OutgoingPhase::Complete);
    assert_eq!((a.count("close"), a.count("reopen")), (1, 0));
}

/// B mudo além do prazo que depois responde: o reteste em segundo plano acha a sessão aberta lá.
#[tokio::test(start_paused = true)]
async fn a_mute_b_is_asked_again_until_it_answers() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    b.mute_gets.store(20, SeqCst);
    let slow = Timing { poll: Duration::from_millis(1), open_deadline: Duration::from_millis(3), retry: Duration::from_millis(2),
        retry_cap: Duration::from_millis(8), retry_for: Some(Duration::from_secs(5)) };
    save(home.path(), &record("m1", OutgoingPhase::Opening)).unwrap();
    drive(home.path(), "m1", &a, &b, &slow).await;
    assert_eq!(load(home.path(), "m1").unwrap().unwrap().record.phase, OutgoingPhase::Complete);
}

/// A oferta que ficou sem resposta é desfeita lá: a reserva do nome não fica uma hora presa.
#[tokio::test(start_paused = true)]
async fn an_offer_with_no_answer_is_withdrawn_there() {
    let home = home();
    let mut b = FakeB::new();
    b.offer_mute = true;
    let mut rec = record("m1", OutgoingPhase::Checking);
    assert!(reserve(home.path(), &mut rec, &b).await.is_err());
    assert!(b.called("/abort"), "{:?}", b.calls());
    assert_eq!(load(home.path(), "m1").unwrap().unwrap().record.phase, OutgoingPhase::Failed);
}

/// A escrita que chega enquanto A lê a fila no fechamento vai para B: a recusa com o destino vale antes da
/// leitura, e a fila é relida antes de fechar.
#[tokio::test(start_paused = true)]
async fn a_write_that_lands_while_closing_still_reaches_b() {
    let home = home();
    let (mut a, b) = (FakeA::new(home.path()), FakeB::new());
    a.window = true;
    run(home.path(), OutgoingPhase::Opening, &a, &b).await;
    let inputs: Vec<String> = b.calls().into_iter().filter(|c| c.contains("/input")).collect();
    assert_eq!(inputs, vec![format!("POST /api/sessions/{NAME}/input chegou depois"), format!("POST /api/sessions/{NAME}/input na janela")]);
    assert_eq!(*a.moved_at_read.lock().unwrap(), Some(true), "a fila só é lida com a recusa já valendo");
}

#[tokio::test(start_paused = true)]
async fn the_offer_is_renewed_right_before_parking_and_the_planned_folder_follows_it() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert!(b.called("POST /api/machine-moves/incoming"), "{:?}", b.calls());
    assert_eq!(done.cwd_there, "/b/renovada");
}

#[tokio::test(start_paused = true)]
async fn a_cancel_that_lands_after_the_turn_ended_still_wins_over_parking() {
    let home = home();
    let (mut a, b) = (FakeA::new(home.path()), FakeB::new());
    a.begins = false;
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!(done.record.phase, OutgoingPhase::RolledBack);
    assert_eq!(a.count("park"), 0);
}

#[tokio::test(start_paused = true)]
async fn an_uncertain_open_there_is_as_unknown_as_a_mute_b() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    b.opens = Opens::Uncertain;
    let done = run(home.path(), OutgoingPhase::WaitingIdle, &a, &b).await;
    assert_eq!((done.record.phase, done.uncertain), (OutgoingPhase::Opening, true));
    assert_eq!(a.count("reopen"), 0);
    b.aborts = Aborts::AlreadyOpened;
    let definitive = back(home.path(), "m1", false, &a, &b).await.unwrap_err();
    assert_eq!((definitive.code, definitive.params["force"].as_bool()), (Some("machine_move_already_opened"), None), "aberta lá: nada a forçar");
    b.aborts = Aborts::Mute;
    assert_eq!(back(home.path(), "m1", false, &a, &b).await.unwrap_err().params["force"], true, "B mudo: oferece a volta forçada");
    b.aborts = Aborts::Opening;
    let unsure = back(home.path(), "m1", false, &a, &b).await.unwrap_err();
    assert_eq!(unsure.params["force"], true, "abertura incerta lá: oferece a volta forçada");
    assert!(back(home.path(), "m1", true, &a, &b).await.is_ok(), "com força, volta e avisa");
    assert_eq!(a.count("reopen"), 1);
}

#[tokio::test(start_paused = true)]
async fn an_open_that_did_not_start_there_reopens_here_only_with_the_abort_confirmed() {
    for (aborts, reopens) in [(Aborts::Undone, 1), (Aborts::Opening, 0), (Aborts::AlreadyOpened, 0), (Aborts::Mute, 0)] {
        let home = home();
        let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
        (b.opens, b.aborts) = (Opens::Received, aborts);
        save(home.path(), &record("m1", OutgoingPhase::Opening)).unwrap();
        recover(home.path(), &a, &b).await;
        assert_eq!(a.count("reopen"), reopens);
        let phase = load(home.path(), "m1").unwrap().unwrap().record.phase;
        assert_eq!(phase == OutgoingPhase::Opening, reopens == 0, "sem o desfazer de B a sessão fica parada aqui");
    }
}

#[tokio::test(start_paused = true)]
async fn late_lines_saved_before_the_close_are_sent_again_after_a_restart() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    let mut closing = record("m1", OutgoingPhase::ClosingSource);
    (closing.late, closing.forwarded) = (Some(vec!["já foi".into(), "guardada".into()]), 1);
    save(home.path(), &closing).unwrap();
    recover(home.path(), &a, &b).await;
    let inputs: Vec<String> = b.calls().into_iter().filter(|c| c.contains("/input")).collect();
    assert_eq!(inputs, vec![format!("POST /api/sessions/{NAME}/input guardada")], "a do registro, sem repetir a enviada");
    assert_eq!(load(home.path(), "m1").unwrap().unwrap().record.phase, OutgoingPhase::Complete);
}

#[tokio::test(start_paused = true)]
async fn the_startup_reopens_here_before_talking_to_b() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    save(home.path(), &record("m1", OutgoingPhase::Packed)).unwrap();
    let later = recover_here(home.path(), &a, store(home.path()).list::<Outgoing>().unwrap()).await;
    assert_eq!(a.count("reopen"), 1);
    assert!(b.calls().is_empty(), "o abort a B fica para depois");
    recover_there(home.path(), &a, &b, later).await;
    assert!(b.called("/abort"));
}

/// B fora do ar na subida, com a mudança abrindo lá: ela volta à consulta em segundo plano, não fica esquecida.
#[tokio::test(start_paused = true)]
async fn a_mute_b_after_a_restart_is_asked_again() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    b.opens = Opens::Mute;
    save(home.path(), &record("m1", OutgoingPhase::Opening)).unwrap();
    assert_eq!(recover(home.path(), &a, &b).await, vec!["m1".to_owned()]);
    assert!(load(home.path(), "m1").unwrap().unwrap().uncertain);
}

/// "Voltar aqui" forçado com a abertura incerta lá: B é avisado e solta o nome, sem apagar o que ficou.
#[tokio::test(start_paused = true)]
async fn a_forced_back_over_an_uncertain_open_asks_b_to_let_go() {
    let home = home();
    let (a, mut b) = (FakeA::new(home.path()), FakeB::new());
    (b.opens, b.aborts) = (Opens::Uncertain, Aborts::Opening);
    let mut rec = record("m1", OutgoingPhase::Opening);
    rec.uncertain = true;
    save(home.path(), &rec).unwrap();
    assert!(back(home.path(), "m1", true, &a, &b).await.is_ok());
    assert!(b.called("/abort force"), "{:?}", b.calls());
    assert_eq!(a.count("reopen"), 1);
}

/// omp e Kimi só levam a conversa inteira para a mesma pasta: a pasta de lá que mudou recusa antes de parar.
#[tokio::test(start_paused = true)]
async fn an_omp_whose_folder_there_changed_fails_before_parking() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    let mut rec = record("m1", OutgoingPhase::WaitingIdle);
    (rec.origin.provider, rec.origin.cwd, rec.cwd_there) = (Provider::Omp, "/b/repo".into(), "/b/repo".into());
    save(home.path(), &rec).unwrap();
    drive(home.path(), "m1", &a, &b, &timing()).await;
    let done = load(home.path(), "m1").unwrap().unwrap();
    assert_eq!((done.record.phase, done.record.error.map(|e| e.code)), (OutgoingPhase::Failed, Some("machine_move_folder_taken".to_owned())));
    assert_eq!(a.count("park"), 0);
}

/// Repasse do que chegou depois que não chegou a B: a mudança segue fechando e repete até entregar.
#[tokio::test(start_paused = true)]
async fn a_late_line_that_did_not_reach_b_is_sent_again() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    b.mute_inputs.store(2, SeqCst);
    let done = run(home.path(), OutgoingPhase::Opening, &a, &b).await;
    assert_eq!((done.record.phase, done.forwarded, done.left.clone()), (OutgoingPhase::Complete, 1, Vec::<String>::new()));
    assert_eq!(b.calls().iter().filter(|c| c.contains("/input")).count(), 3, "{:?}", b.calls());
    assert_eq!(a.count("close"), 1, "fechada uma vez só");
}

/// O `commit` que B não confirmou é repetido: B não fica aberto com o pacote e o desfazer para sempre.
#[tokio::test(start_paused = true)]
async fn a_commit_b_did_not_confirm_is_sent_again() {
    let home = home();
    let (a, b) = (FakeA::new(home.path()), FakeB::new());
    b.mute_commits.store(1, SeqCst);
    let done = run(home.path(), OutgoingPhase::Opening, &a, &b).await;
    assert_eq!((done.record.phase, done.left.clone()), (OutgoingPhase::Complete, Vec::<String>::new()));
    assert_eq!(b.calls().iter().filter(|c| c.ends_with("/commit")).count(), 2, "{:?}", b.calls());
    assert_eq!(a.count("close"), 1);
}
