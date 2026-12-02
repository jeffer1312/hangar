use super::*;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

fn report(args: &[&str]) -> Report {
    match dispatch(&strings(args)) {
        Ok(Command::Done(report)) => report,
        Ok(Command::Storage(storage)) => panic!("esperava saída própria, veio armazenamento {storage:?}"),
        Err(failure) => failed(failure),
    }
}

#[test]
fn usage_errors_exit_2_with_the_orq_prefix() {
    let missing = report(&[]);
    assert_eq!(missing.code, 2);
    assert!(missing.err.ends_with("orq: error: the following arguments are required: command\n"), "{}", missing.err);
    let unknown = report(&["--dir", "/x", "nada"]);
    assert_eq!(unknown.code, 2);
    assert!(unknown.err.contains("orq: error: argument command: invalid choice: 'nada'"));
    assert_eq!(report(&["read", "tudo"]).code, 2);
    assert_eq!(report(&["ball", "-h"]).code, 0);
}

#[test]
fn a_missing_directory_is_an_orq_error() {
    let gone = report(&["--dir", "/nao/existe/orq-t9", "log", "x"]);
    let shown = run::normalize(std::path::Path::new("/nao/existe/orq-t9"));
    assert_eq!(gone.code, 2);
    assert_eq!(gone.err, format!("orq: directory does not exist: {}\n", shown.display()));
}

#[test]
fn storage_commands_keep_the_storage_cli_arguments() {
    let call = |args: &[&str]| match dispatch(&strings(args)) {
        Ok(Command::Storage(storage)) => storage,
        _ => panic!("esperava armazenamento"),
    };
    let shown = run::normalize(std::path::Path::new("/r")).display().to_string();
    let r = shown.as_str();
    assert_eq!(call(&["--dir", "/r", "podar", "--check"]), ["podar", r, "--check"]);
    assert_eq!(call(&["--dir", "/r", "prune-archive", "--apply", "--receipt"]), ["prune-archive", r, "--apply", "--receipt"]);
    assert_eq!(call(&["--dir=/r", "proof", "--", "cargo", "--dir", "x"]), ["proof", r, "--", "cargo", "--dir", "x"]);
    assert_eq!(report(&["--dir", "/r", "podar", "--apply", "--check"]).code, 2);
}

#[test]
fn log_read_journal_and_contract_through_the_dispatcher() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    let contract = dir.path().join("regras.md");
    std::fs::write(&contract, "# Contrato\ncomum\n\n## Task 1\nparte 1\n\n## Task 2\nparte 2\n").unwrap();
    let config = serde_json::json!({"arbiter": "arb", "contract": contract});
    std::fs::write(dir.path().join("orq.json"), config.to_string()).unwrap();
    assert_eq!(report(&["--dir", d, "log", "--task", "3", "decidi"]).out, "ok\n");
    for n in 0..20 {
        report(&["--dir", d, "log", format!("linha {n}").as_str()]);
    }
    let tail = report(&["--dir", d, "read", "journal", "--last", "2", "--task", "3"]).out;
    let lines: Vec<&str> = tail.lines().collect();
    assert_eq!(lines.len(), 3, "{tail}");
    assert!(lines[0].ends_with(" · T3 decidi") && lines[2].ends_with(" · linha 19"));
    let own = report(&["--dir", d, "read", "contract", "--task", "2"]);
    assert_eq!((own.out.as_str(), own.code), ("# Contrato\ncomum\n\n## Task 2\nparte 2\n", 0));
    let none = report(&["--dir", d, "read", "contract", "--task", "9"]);
    assert_eq!(none.out, "# Contrato\ncomum\n\n(no '## Task 9' section in the contract)\n");
    std::fs::write(&contract, format!("{}\n## Task 1\nx\n", "c".repeat(8_001))).unwrap();
    let big = report(&["--dir", d, "read", "contract", "--task", "1"]);
    assert_eq!(big.code, 3);
    assert!(big.out.starts_with("WARNING: the contract's common part has 8002 characters (cap 8000)"));
}

#[test]
fn notify_warning_goes_only_to_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    std::fs::write(dir.path().join("orq.json"), serde_json::json!({"arbiter": "arb"}).to_string()).unwrap();
    // Sem envio: `[aviso]` nunca chama o hangar-send, nem com --alarm.
    let warned = report(&["--dir", d, "notify", "--alarm", "[aviso] binário congelado abc"]);
    assert_eq!((warned.out.as_str(), warned.code), ("journal\n", 0), "{}", warned.err);
    let journal = std::fs::read_to_string(dir.path().join("registro.md")).unwrap();
    assert!(journal.ends_with(" · aviso: [aviso] binário congelado abc\n"), "{journal}");
    assert_eq!(report(&["--dir", d, "notify"]).code, 2);
}

/// Execução com só o árbitro no `orq.json` e os eventos dados, em ordem.
fn run_with(events: &[serde_json::Value]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("orq.json"), serde_json::json!({"arbiter": "arb"}).to_string()).unwrap();
    let lines: String = events.iter().map(|e| format!("{e}\n")).collect();
    std::fs::write(dir.path().join("eventos.jsonl"), lines).unwrap();
    dir
}

fn task_start(task: u32, executor: &str, par: &str, ts: &str) -> serde_json::Value {
    serde_json::json!({"ts": ts, "tipo": "task_inicio", "task": task, "titulo": "t", "executor": executor, "par": par})
}

fn delivery(task: u32) -> serde_json::Value {
    serde_json::json!({"ts": "2026-12-01T10:01:00-03:00", "tipo": "entrega", "task": task, "rodada": 1})
}

/// A espera recusada sai 2, diz o motivo e não grava nada.
fn wait_refused(dir: &tempfile::TempDir, args: &[&str], reason: &str) {
    let d = dir.path().to_str().unwrap();
    let mut call = vec!["--dir", d, "event", "espera"];
    call.extend_from_slice(args);
    let refused = report(&call);
    assert_eq!(refused.code, 2, "{args:?}: {}{}", refused.out, refused.err);
    assert!(refused.err.contains(reason), "{args:?}: {}", refused.err);
    let events = std::fs::read_to_string(dir.path().join("eventos.jsonl")).unwrap();
    assert!(!events.contains("\"espera\""), "{args:?}: {events}");
}

#[test]
fn an_invalid_wait_is_refused_and_nothing_is_written() {
    const T0: &str = "2026-12-01T10:00:00-03:00";
    let cases: [(&[&str], &str); 5] = [
        (&["--sessao", "rev1", "--ate", "2099-01-01T10:00:00+00:00", "--task", "9"], "Task 9 has no task_inicio"),
        (&["--sessao", "stranger", "--ate", "2099-01-01T10:00:00+00:00"], "neither the arbiter nor a session"),
        (&["--sessao", "rev1", "--ate", "2020-01-01T10:00:00+00:00"], "future ISO-8601"),
        (&["--sessao", "rev1", "--ate", "tomorrow"], "future ISO-8601"),
        (&["--sessao", "rev1", "--ate", "2099-01-01T10:00:00"], "future ISO-8601"),
    ];
    for (args, reason) in cases {
        let dir = run_with(&[task_start(1, "exec1", "rev1", T0), delivery(1)]);
        wait_refused(&dir, args, reason);
    }
    let ended = run_with(&[
        task_start(1, "exec1", "rev1", T0),
        delivery(1),
        serde_json::json!({"ts": "2026-12-01T10:02:00-03:00", "tipo": "execucao_fim", "resultado": "done"}),
    ]);
    wait_refused(&ended, &["--sessao", "arb", "--ate", "2099-01-01T10:00:00+00:00", "--task", "1"], "the run has ended");
    let other = run_with(&[task_start(1, "exec1", "rev1", T0), delivery(1), task_start(2, "exec2", "rev2", T0)]);
    wait_refused(&other, &["--sessao", "exec2", "--ate", "2099-01-01T10:00:00+00:00", "--task", "1"], "executor or reviewer of Task 1");
    // Entrega sem task_inicio não dá dono à Task.
    let orphan = run_with(&[delivery(9)]);
    wait_refused(&orphan, &["--sessao", "arb", "--ate", "2099-01-01T10:00:00+00:00", "--task", "9"], "Task 9 has no task_inicio");
}

#[test]
fn a_wait_on_a_closed_task_is_refused_until_it_reopens() {
    // Datas passadas: o `task_inicio` que reabre leva a hora de agora e precisa vir depois do fechamento.
    let dir = run_with(&[
        task_start(1, "exec1", "rev1", "2020-01-01T10:00:00-03:00"),
        serde_json::json!({"ts": "2020-01-01T10:01:00-03:00", "tipo": "entrega", "task": 1, "rodada": 1}),
        task_start(2, "exec1", "rev2", "2020-01-01T10:06:00-03:00"),
    ]);
    let closed = serde_json::json!({"ts": "2020-01-01T10:05:00-03:00", "task": 1, "hash": "abc"});
    std::fs::write(dir.path().join("closed.jsonl"), format!("{closed}\n")).unwrap();
    let args = ["--sessao", "exec1", "--ate", "2099-01-01T10:00:00+00:00", "--task", "1"];
    wait_refused(&dir, &args, "Task 1 is not open");
    let d = dir.path().to_str().unwrap();
    let reopened = report(&["--dir", d, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "exec1", "--par", "rev1"]);
    assert_eq!(reopened.code, 0, "{}", reopened.err);
    let mut call = vec!["--dir", d, "event", "espera"];
    call.extend_from_slice(&args);
    let accepted = report(&call);
    assert_eq!((accepted.out.as_str(), accepted.code), ("ok\n", 0), "{}", accepted.err);
    let journal = std::fs::read_to_string(dir.path().join("registro.md")).unwrap();
    assert!(journal.contains("espera T1 sessao=exec1 ate=2099-01-01T10:00:00+00:00"), "{journal}");
}

#[test]
fn log_never_ends_a_wait() {
    let dir = run_with(&[
        task_start(1, "exec1", "rev1", "2026-12-01T10:00:00-03:00"),
        serde_json::json!({"ts": "2026-12-01T10:01:00-03:00", "tipo": "espera", "sessao": "exec1", "ate": "2099-01-01T10:00:00+00:00"}),
    ]);
    let d = dir.path().to_str().unwrap();
    assert_eq!(report(&["--dir", d, "log", "back from the user, nothing recorded yet"]).code, 0);
    assert_eq!(crate::state::read(dir.path()).unwrap()["waiting"], serde_json::json!(["exec1"]));
}

#[test]
fn readiness_prints_the_plan_finder_as_python_json() {
    let dir = tempfile::tempdir().unwrap();
    let out = report(&["readiness", "--repo", dir.path().to_str().unwrap()]);
    assert_eq!(out.code, 0);
    let value: serde_json::Value = serde_json::from_str(&out.out).unwrap();
    assert!(value.is_object());
}

fn git(repo: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(repo).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn plan_check_init_event_and_check_through_the_dispatcher() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "t@t"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("a.txt"), "1\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-qm", "base"]);
    let plan = root.path().join("orq-plano.md");
    let projeto = "## Projeto\nChecagens: `git --version`\nIntegração: —\nProva: por-task\nParalelo: até 2\nRevisão: sessão\nCorreção pelo revisor: até 0 linhas\n";
    let tasks = "## Tasks\n| # | What it is | Files | Verification | Wave | Roteiro |\n|---|---|---|---|---|---|\n| 1 | a | `a.txt` | `true` | 1 | — |\n";
    std::fs::write(&plan, format!("# Plano\n\n{projeto}\n{tasks}")).unwrap();
    let (plan_s, repo_s) = (plan.to_str().unwrap(), repo.to_str().unwrap());
    let checked = report(&["plan-check", plan_s, "--repo", repo_s, "--stamp"]);
    assert_eq!(checked.code, 0, "{}{}", checked.out, checked.err);
    assert!(checked.out.starts_with("plan-check ok\nPreparado: "), "{}", checked.out);
    let d = root.path().join("orq");
    std::fs::create_dir(&d).unwrap();
    let d_s = d.to_str().unwrap();
    let contract = root.path().join("regras.md");
    let init = report(&["--dir", d_s, "init", "--arbiter", "arb", "--repo", repo_s, "--contract", contract.to_str().unwrap(), "--plan", plan_s, "--untouchable", "x/*"]);
    assert_eq!((init.out.as_str(), init.code), ("ok\n", 0), "{}", init.err);
    let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join("orq.json")).unwrap()).unwrap();
    assert_eq!(config["untouchables"], serde_json::json!(["x/*"]));
    assert_eq!(std::fs::read_to_string(d.join("plan.snapshot.md")).unwrap(), std::fs::read_to_string(&plan).unwrap());
    let started = report(&["--dir", d_s, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "subagente", "--par", "subagente"]);
    assert_eq!(started.out, "ok\n", "{}", started.err);
    std::fs::write(repo.join("a.txt"), "2\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    let stash = git(&repo, &["stash", "create"]);
    git(&repo, &["stash", "store", "-m", "round", &stash]);
    let refused = report(&["--dir", d_s, "event", "entrega", "--task", "1", "--rodada", "1", "--commit", &stash]);
    assert_eq!(refused.code, 2);
    assert!(refused.err.contains(&format!("run `orq check --task 1 --commit {stash}` first")), "{}", refused.err);
    let check = report(&["--dir", d_s, "check", "--task", "1", "--commit", &stash]);
    assert!(check.out.starts_with("check T1 ok 1/1, log "), "{}{}", check.out, check.err);
    let delivered = report(&["--dir", d_s, "event", "entrega", "--task", "1", "--rodada", "1", "--commit", &stash]);
    assert_eq!(delivered.out, "ok\n", "{}", delivered.err);
    let journal = std::fs::read_to_string(d.join("registro.md")).unwrap();
    assert!(journal.contains(" · task_inicio T1 executor=subagente par=subagente\n"), "{journal}");
    assert!(journal.contains(&format!(" · entrega T1 r1 commit={stash}\n")), "{journal}");
}

/// Uma execução com a rodada 1 da Task 1 entregue (`a.txt` de 1 para 2), revisada por subagente.
struct Delivered {
    root: tempfile::TempDir,
    repo: std::path::PathBuf,
    d: std::path::PathBuf,
}

fn delivered_round(checagens: &str) -> Delivered {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "t@t"]);
    git(&repo, &["config", "user.name", "t"]);
    // Sem isto o Git for Windows grava o patch aplicado em CRLF.
    git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join("a.txt"), "1\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-qm", "base"]);
    let plan = root.path().join("orq-plano.md");
    let projeto = format!("## Projeto\nChecagens: `{checagens}`\nIntegração: —\nProva: por-task\nParalelo: até 2\nRevisão: subagente\nCorreção pelo revisor: até 20 linhas\n");
    let tasks = "## Tasks\n| # | What it is | Where in their plan | Files | Verification | Wave | Roteiro |\n|---|---|---|---|---|---|---|\n| 1 | a | §1 | `a.txt` | `true` | 1 | — |\n";
    std::fs::write(&plan, format!("# Plano\nUser's plan: /x/plano.md\n\n{projeto}\n{tasks}")).unwrap();
    let (plan_s, repo_s) = (plan.to_str().unwrap(), repo.to_str().unwrap());
    let checked = report(&["plan-check", plan_s, "--repo", repo_s, "--stamp"]);
    assert_eq!(checked.code, 0, "{}{}", checked.out, checked.err);
    let d = root.path().join("orq");
    std::fs::create_dir(&d).unwrap();
    let d_s = d.to_str().unwrap();
    let contract = root.path().join("regras.md");
    std::fs::write(&contract, "comum\n## Task 1\nsó da T1\n").unwrap();
    let init = report(&["--dir", d_s, "init", "--arbiter", "arb", "--repo", repo_s, "--contract", contract.to_str().unwrap(), "--plan", plan_s]);
    assert_eq!(init.code, 0, "{}", init.err);
    let started = report(&["--dir", d_s, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "subagente", "--par", "subagente"]);
    assert_eq!(started.out, "ok\n", "{}", started.err);
    std::fs::write(repo.join("a.txt"), "2\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    let stash = git(&repo, &["stash", "create"]);
    git(&repo, &["stash", "store", "-m", "round", &stash]);
    let check = report(&["--dir", d_s, "check", "--task", "1", "--commit", &stash]);
    assert_eq!(check.code, 0, "{}{}", check.out, check.err);
    let delivered = report(&["--dir", d_s, "event", "entrega", "--task", "1", "--rodada", "1", "--commit", &stash]);
    assert_eq!(delivered.out, "ok\n", "{}", delivered.err);
    Delivered { root, repo, d }
}

/// O diff de `a.txt` para `novo` num arquivo, sem mexer na árvore.
fn patch_to(round: &Delivered, novo: &str) -> std::path::PathBuf {
    let current = std::fs::read(round.repo.join("a.txt")).unwrap();
    std::fs::write(round.repo.join("a.txt"), novo).unwrap();
    let diff = std::process::Command::new("git").arg("-C").arg(&round.repo).args(["diff", "--", "a.txt"]).output().unwrap();
    std::fs::write(round.repo.join("a.txt"), current).unwrap();
    let path = round.root.path().join("t1-r1.patch");
    std::fs::write(&path, diff.stdout).unwrap();
    path
}

/// O veredito CORRIGE gravado direto: pelo `orq event` ele acordaria o executor pelo hangar-send.
fn record_corrige(round: &Delivered, patch: &std::path::Path) {
    let ev = serde_json::json!({"ts": "x", "tipo": "veredito", "task": 1, "rodada": 1, "resultado": "corrige", "sessao": "revisor-orq", "patch": patch});
    run::append_line(&round.d.join("eventos.jsonl"), &ev.to_string()).unwrap();
}

fn last_event(d: &std::path::Path) -> serde_json::Value {
    let text = std::fs::read_to_string(d.join("eventos.jsonl")).unwrap();
    serde_json::from_str(text.lines().last().unwrap()).unwrap()
}

#[test]
fn apply_patch_freezes_the_next_round_and_the_package_cites_the_router() {
    let round = delivered_round("git --version");
    let (d_s, repo_s) = (round.d.to_str().unwrap(), round.repo.to_str().unwrap());
    let patch = patch_to(&round, "3\n");
    let good = std::fs::read(&patch).unwrap();
    record_corrige(&round, &patch);
    // Patch que não aplica: a árvore fica na rodada 1 e a sessão leva a receita.
    std::fs::write(&patch, "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-9\n+3\n").unwrap();
    let refused = report(&["--dir", d_s, "apply-patch", "--task", "1", "--repo", repo_s]);
    assert_eq!(refused.code, 1);
    assert!(refused.out.starts_with("patch does not apply: "), "{}", refused.out);
    assert!(refused.out.ends_with("; the patch is your recipe now: fix it yourself and deliver round 2 as usual.\n"), "{}", refused.out);
    assert_eq!(std::fs::read_to_string(round.repo.join("a.txt")).unwrap(), "2\n");
    std::fs::write(&patch, good).unwrap();
    let applied = report(&["--dir", d_s, "apply-patch", "--task", "1", "--repo", repo_s]);
    assert_eq!(applied.code, 0, "{}{}", applied.out, applied.err);
    assert!(applied.out.contains("Now run `orq review-package --task 1 --rodada 2` and dispatch a NEW revisor-orq"), "{}", applied.out);
    assert_eq!(std::fs::read_to_string(round.repo.join("a.txt")).unwrap(), "3\n");
    let ev = last_event(&round.d);
    let frozen = ev["commit"].as_str().unwrap().to_owned();
    assert_eq!((&ev["tipo"], &ev["rodada"], ev.get("fase")), (&serde_json::json!("entrega"), &serde_json::json!(2), None));
    assert_eq!(ev["motivo"], serde_json::json!(format!("round 1 + reviewer patch {}", patch.display())));
    assert!(git(&round.repo, &["stash", "list"]).lines().next().unwrap().ends_with("task-1 round 2 (reviewer patch)"));
    assert!(check::check_ok(&round.d, &serde_json::json!(1), &frozen).unwrap());
    let again = report(&["--dir", d_s, "apply-patch", "--task", "1", "--repo", repo_s]);
    assert_eq!((again.code, again.err.as_str()), (2, "orq: round 2 of Task 1 already delivered\n"));

    let missing = report(&["--dir", d_s, "review-package", "--task", "1"]);
    assert!(missing.err.ends_with("orq: error: the following arguments are required: --rodada\n"), "{}", missing.err);
    let rel = round.root.path().join("rel.md");
    std::fs::write(&rel, "fiz X\n").unwrap();
    let config = run::config(&round.d).unwrap();
    let router = std::path::Path::new("/skill/scripts/orq");
    let one = hangar_core::orq_codec::integers::Integer(1.into());
    let two = hangar_core::orq_codec::integers::Integer(2.into());
    let out = review::write(&round.d, &config, repo_s, &one, &two, Some(rel.to_str().unwrap()), router).unwrap();
    assert_eq!(out, round.d.join("review").join("task1-r2.md"));
    let text = std::fs::read_to_string(&out).unwrap();
    let d = round.d.display();
    for part in [
        format!("Object: {frozen}  Base: {frozen}^1  Repo: {repo_s}  Durable dir: {d}\nPhase: none\nThis round is round 1 + reviewer patch {}.\n", patch.display()),
        "## Contract\ncomum\n## Task 1\nsó da T1\n## Plan row\nUser's plan: /x/plano.md\n| # | What it is | Where in their plan |".to_owned(),
        "| 1 | a | §1 | `a.txt` | `true` | 1 | — |\n## Roteiro\nnone\n## Check log\n".to_owned(),
        format!("## Earlier verdicts\n- round 1: corrige, report none, patch {}\n## Round report\nfiz X\n", patch.display()),
        // A base da rodada é a ponta do repositório, não a rodada 1.
        "-1\n+3\n```\n".to_owned(),
    ] {
        assert!(text.contains(&part), "{part}\n---\n{text}");
    }
    let verdict = text.lines().last().unwrap();
    assert_eq!(verdict, format!("{} --dir {d} event veredito --task 1 --rodada 2 --resultado <aprova|reprova|devolvido|corrige> --sessao revisor-orq --motivo {d}/pareceres/task1-r2.md --repo {repo_s}", router.display()));
}

#[test]
fn a_patch_back_to_head_freezes_nothing_and_leaves_the_round_as_it_was() {
    let round = delivered_round("git --version");
    let (d_s, repo_s) = (round.d.to_str().unwrap(), round.repo.to_str().unwrap());
    record_corrige(&round, &patch_to(&round, "1\n"));
    let res = report(&["--dir", d_s, "apply-patch", "--task", "1", "--repo", repo_s]);
    assert_eq!(res.code, 2);
    assert_eq!(
        res.err,
        "orq: round 1 + the patch changes nothing against HEAD: no round 2 to freeze; patch undone, worktree back to round 1\n"
    );
    assert_eq!(std::fs::read_to_string(round.repo.join("a.txt")).unwrap(), "2\n");
    assert_eq!(last_event(&round.d)["tipo"], serde_json::json!("veredito"));
}

#[cfg(unix)]
#[test]
fn a_patch_that_breaks_a_check_is_undone_and_a_failed_undo_is_said() {
    let round = delivered_round("! grep -q 3 a.txt || { echo x >> a.txt; false; }");
    let (d_s, repo_s) = (round.d.to_str().unwrap(), round.repo.to_str().unwrap());
    record_corrige(&round, &patch_to(&round, "3\n"));
    let res = report(&["--dir", d_s, "apply-patch", "--task", "1", "--repo", repo_s]);
    assert_eq!(res.code, 1);
    assert!(res.out.contains(". Worktree NOT restored to round 1: "), "{}", res.out);
    // Congelada antes da checagem: o que ela escreveu não entra na rodada.
    assert!(git(&round.repo, &["stash", "list"]).lines().next().unwrap().ends_with("task-1 round 2 (reviewer patch)"));
    assert_eq!(git(&round.repo, &["show", "stash@{0}:a.txt"]), "3");
    assert_eq!(last_event(&round.d)["tipo"], serde_json::json!("veredito"));
}

#[cfg(unix)]
#[test]
fn a_patch_that_breaks_a_check_goes_back_to_the_round() {
    let round = delivered_round("! grep -q 3 a.txt");
    let (d_s, repo_s) = (round.d.to_str().unwrap(), round.repo.to_str().unwrap());
    record_corrige(&round, &patch_to(&round, "3\n"));
    let res = report(&["--dir", d_s, "apply-patch", "--task", "1", "--repo", repo_s]);
    assert_eq!(res.code, 1);
    assert!(res.out.starts_with("check failed: `! grep -q 3 a.txt` (rc=1), log "), "{}", res.out);
    assert!(res.out.ends_with(". Worktree back to round 1; the patch is your recipe now: fix it yourself and deliver round 2 as usual.\n"), "{}", res.out);
    assert_eq!(std::fs::read_to_string(round.repo.join("a.txt")).unwrap(), "2\n");
    assert_eq!(git(&round.repo, &["diff", "--cached", "--name-only"]), "a.txt");
}
