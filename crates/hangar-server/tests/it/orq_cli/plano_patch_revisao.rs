//! Provas CLI de plano (`plan-check`, `init --plan`, `check`, lotes de prova),
//! correção pelo revisor (`corrige`, `apply-patch`) e revisão como subagente (`review-package`).
//! Portadas de `backend/tests/{test_orq_plano,test_orq_patch,test_orq_revisao}.py`.

use super::harness::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

const PROJETO: &str = "## Projeto\n\
Checagens: `true`\n\
Integração: —\n\
Prova: lote(2)\n\
Paralelo: até 2\n\
Revisão: subagente\n\
Correção pelo revisor: até 20 linhas\n";

const TASKS: &str = "## Tasks\n\
| # | What it is | Where in their plan | Files | Verification | Wave | Roteiro |\n\
|---|---|---|---|---|---|---|\n\
| 1 | a | §1 | `a.txt` | `true` | 1 | — |\n\
| 2 | b | §2 | `b.txt` | `true` | 1 | `roteiro-2.md` |\n";

fn write_plan(root: &Path, projeto: &str, tasks: &str) -> PathBuf {
    std::fs::write(root.join("roteiro-2.md"), "abrir e conferir\n").unwrap();
    let p = root.join("orq-plano.md");
    std::fs::write(&p, format!("# Orchestration plan — x\nUser's plan: /x\n\n{projeto}\n{tasks}")).unwrap();
    p
}

fn make_repo(root: &Path) -> PathBuf {
    let r = root.join("repo");
    init_git_repo(&r, None);
    std::fs::write(r.join("a.txt"), "1\n").unwrap();
    std::fs::write(r.join("b.txt"), "1\n").unwrap();
    git(&r, &["add", "a.txt", "b.txt"]);
    git(&r, &["commit", "-qm", "base"]);
    r
}

fn iniciar(root: &Path, repo: &Path, projeto: &str, tasks: &str) -> (PathBuf, EnvMap, PathBuf) {
    let d = root.join("orq");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(root.join("roteiro-1.md"), "x\n").unwrap();
    std::fs::write(root.join("roteiro-2.md"), "x\n").unwrap();
    let p = root.join("orq-plano.md");
    std::fs::write(&p, format!("# Orchestration plan — x\nUser's plan: /x/plano.md\n\n{projeto}\n{tasks}")).unwrap();
    let (env, log) = base_env(root, &d);
    let ps = p.display().to_string();
    let rs = repo.display().to_string();
    run_orq_ok(&env, &["plan-check", &ps, "--repo", &rs, "--stamp"]);
    let c = root.join("regras.md");
    std::fs::write(&c, "").unwrap();
    let cs = c.display().to_string();
    run_orq_ok(&env, &["init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &ps]);
    run_orq_ok(&env, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
    (d, env, log)
}

fn fechar(repo: &Path, env: &EnvMap, task: u32, arquivo: &str) {
    let ts = task.to_string();
    let ex = format!("ex{task}");
    let rev = format!("rev{task}");
    run_orq_ok(env, &["event", "task_inicio", "--task", &ts, "--titulo", "t", "--executor", &ex, "--par", &rev]);
    let h = freeze_stash(repo, arquivo, &format!("{task}0\n"));
    run_orq_ok(env, &["check", "--task", &ts, "--commit", &h]);
    run_orq_ok(env, &["event", "entrega", "--task", &ts, "--rodada", "1", "--commit", &h]);
    run_orq_ok(env, &["event", "veredito", "--task", &ts, "--rodada", "1", "--resultado", "aprova", "--sessao", &rev]);
    git(repo, &["commit", "-qm", &format!("t{task}"), "--", arquivo]);
    let head = git(repo, &["rev-parse", "HEAD"]);
    run_orq_ok(env, &["commit", "--task", &ts, "--hash", &head]);
}

fn tasks_with_waves(onda1: u32, onda2: u32, rot1: &str) -> String {
    TASKS
        .replace("| `true` | 1 | — |", &format!("| `true` | {onda1} | {rot1} |"))
        .replace("| `true` | 1 | `roteiro-2.md` |", &format!("| `true` | {onda2} | `roteiro-2.md` |"))
}

fn patch_of(repo: &Path, root: &Path, novo: &str, arquivo: &str) -> String {
    let atual = std::fs::read_to_string(repo.join(arquivo)).unwrap();
    std::fs::write(repo.join(arquivo), novo).unwrap();
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["diff", "--", arquivo])
        .output()
        .unwrap();
    std::fs::write(repo.join(arquivo), atual).unwrap();
    let p = root.join("t1-r1.patch");
    std::fs::write(&p, out.stdout).unwrap();
    p.display().to_string()
}

fn entregar_r1(repo: &Path, env: &EnvMap) -> String {
    let h = freeze_stash(repo, "a.txt", "2\n");
    run_orq_ok(env, &["check", "--task", "1", "--commit", &h]);
    run_orq_ok(env, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h]);
    h
}

fn pacote(env: &EnvMap, task: u32, rodada: u32) -> String {
    let path = run_orq_ok(env, &["review-package", "--task", &task.to_string(), "--rodada", &rodada.to_string()]);
    std::fs::read_to_string(path.trim()).unwrap()
}

// ── test_orq_plano.py ───────────────────────────────────────────────────────

#[test]
fn plan_check_validates_fields_checks_logs_and_manual_proof() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (env, _) = base_env(root, &root.join("orq"));
    let rs = root.display().to_string();

    // Missing Paralelo + bad file/verification/wave/roteiro.
    let bad_tasks = TASKS.replace(
        "| 2 | b | §2 | `b.txt` | `true` | 1 | `roteiro-2.md` |",
        "| 2 | b | §2 | `sem/pasta/b.txt` |  | x | `nao-existe.md` |",
    );
    let p = write_plan(root, &PROJETO.replace("Paralelo: até 2\n", ""), &bad_tasks);
    let r = run_orq(&env, &["plan-check", &p.display().to_string(), "--repo", &rs]);
    assert_eq!(r.code, 1);
    for expected in [
        "## Projeto: missing line 'Paralelo:'",
        "T2: neither the file nor its directory exists: sem/pasta/b.txt",
        "T2: no Verification",
        "T2: Wave is not a number: x",
        "T2: roteiro not found: nao-existe.md",
    ] {
        assert!(r.stdout.contains(expected), "faltou {expected:?} em:\n{}", r.stdout);
    }
    assert!(!std::fs::read_to_string(&p).unwrap().contains("Preparado:"));

    // Failing check + wave exceeds Paralelo.
    let p2 = write_plan(root, &PROJETO.replace("`true`", "`false`").replace("até 2", "sequencial"), TASKS);
    let r2 = run_orq(&env, &["plan-check", &p2.display().to_string(), "--repo", &rs]);
    assert!(r2.stdout.contains("check failed: `false` (rc=1)"));
    assert!(r2.stdout.contains("wave 1 has 2 Tasks, Paralelo allows 1"));

    // Commands without backticks.
    let p3 = write_plan(
        root,
        &PROJETO.replace("`true`", "npm test").replace("Integração: —", "Integração: make e2e"),
        TASKS,
    );
    let r3 = run_orq(&env, &["plan-check", &p3.display().to_string(), "--repo", &rs]);
    assert_eq!(r3.code, 1);
    assert!(r3.stdout.contains("## Projeto: Checagens has no `command`"));
    assert!(r3.stdout.contains("## Projeto: Integração has no `command`"));

    // One log file per check.
    let p4 = write_plan(root, &PROJETO.replace("`true`", "`echo primeira; exit 3` `echo segunda; exit 4`"), TASKS);
    let r4 = run_orq(&env, &["plan-check", &p4.display().to_string(), "--repo", &rs]);
    let log1 = root.join("plan-check-1.log");
    let log2 = root.join("plan-check-2.log");
    assert!(r4.stdout.contains(&format!("(rc=3), log {}", log1.display())));
    assert!(r4.stdout.contains(&format!("(rc=4), log {}", log2.display())));
    assert!(std::fs::read_to_string(&log1).unwrap().contains("primeira"));
    assert!(std::fs::read_to_string(&log2).unwrap().contains("segunda"));

    // Manual proof with roteiro is accepted.
    let p5 = write_plan(root, &PROJETO.replace("lote(2)", "manual"), TASKS);
    let ok = run_orq_ok(&env, &["plan-check", &p5.display().to_string(), "--repo", &rs]);
    assert!(ok.contains("plan-check ok"));
}

#[test]
fn init_requires_stamped_unchanged_plan_and_preserves_legacy_exception() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let d = root.join("orq");
    std::fs::create_dir_all(&d).unwrap();
    let (env, _) = base_env(root, &d);
    let p = write_plan(root, PROJETO, TASKS);
    let c = root.join("regras.md");
    std::fs::write(&c, "").unwrap();
    let (ds, rs, cs, ps) = (d.display().to_string(), root.display().to_string(), c.display().to_string(), p.display().to_string());

    let r = run_orq(&env, &["--dir", &ds, "init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &ps]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("plan not prepared"));

    run_orq_ok(&env, &["plan-check", &ps, "--repo", &rs, "--stamp"]);
    let stamped = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{stamped}\nmudou depois\n")).unwrap();
    let r2 = run_orq(&env, &["--dir", &ds, "init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &ps]);
    assert_eq!(r2.code, 2);
    assert!(r2.stderr.contains("plan changed after preparation"));

    run_orq_ok(&env, &["plan-check", &ps, "--repo", &rs, "--stamp"]);
    run_orq_ok(&env, &["--dir", &ds, "init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &ps]);
    assert_eq!(read_json(&d.join("orq.json"))["plan"], p.canonicalize().unwrap().display().to_string());

    // Legacy run without plan may reinit without --plan; fresh or plan-bearing runs cannot.
    let d2 = root.join("orq2");
    std::fs::create_dir_all(&d2).unwrap();
    let d2s = d2.display().to_string();
    let r3 = run_orq(&env, &["--dir", &d2s, "init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--untouchable", "x/*"]);
    assert_eq!(r3.code, 2);
    assert!(r3.stderr.contains("plan required"));

    std::fs::write(d2.join("orq.json"), json!({"arbiter": "arb", "repo": rs, "contract": "c", "untouchables": []}).to_string()).unwrap();
    run_orq_ok(&env, &["--dir", &d2s, "init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--untouchable", "x/*"]);
    let mut cfg = read_json(&d2.join("orq.json"));
    assert!(cfg.get("plan").is_none());
    assert_eq!(cfg["untouchables"], json!(["x/*"]));

    cfg["plan"] = json!("/p.md");
    std::fs::write(d2.join("orq.json"), cfg.to_string()).unwrap();
    let r4 = run_orq(&env, &["--dir", &d2s, "init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--untouchable", "x/*"]);
    assert_eq!(r4.code, 2);
    assert!(r4.stderr.contains("plan required"));
}

#[test]
fn check_and_delivery_enforce_stash_tree_and_legacy_fallback() {
    // 1. Delivery without --commit cannot inherit check from previous round; dirty tree rejected.
    let tmp = tempfile::tempdir().unwrap();
    let repo = make_repo(tmp.path());
    let (d, env, _) = iniciar(tmp.path(), &repo, PROJETO, TASKS);
    let h = freeze_stash(&repo, "a.txt", "2\n");
    run_orq_ok(&env, &["check", "--task", "1", "--commit", &h]);
    run_orq_ok(&env, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h]);
    let res = run_orq(&env, &["event", "entrega", "--task", "1", "--rodada", "2"]);
    assert_eq!(res.code, 2);
    assert!(res.stderr.contains("--commit <stash>"));

    std::fs::write(repo.join("a.txt"), "mexido depois\n").unwrap();
    let res2 = run_orq(&env, &["check", "--task", "1", "--commit", &h]);
    assert_eq!(res2.code, 2);
    assert!(res2.stderr.contains("worktree differs from"));

    // Legacy run without plan allows delivery without prior check.
    let mut cfg = read_json(&d.join("orq.json"));
    cfg.as_object_mut().unwrap().remove("plan");
    std::fs::write(d.join("orq.json"), cfg.to_string()).unwrap();
    let h_leg = freeze_stash(&repo, "a.txt", "9\n");
    run_orq_ok(&env, &["event", "entrega", "--task", "1", "--rodada", "3", "--commit", &h_leg]);

    // 2. Failing check blocks delivery.
    let tmp2 = tempfile::tempdir().unwrap();
    let repo2 = make_repo(tmp2.path());
    std::fs::write(repo2.join("marca"), "x").unwrap();
    let (_, env2, _) = iniciar(
        tmp2.path(),
        &repo2,
        &PROJETO.replace("Checagens: `true`", "Checagens: `test -f marca`"),
        TASKS,
    );
    std::fs::remove_file(repo2.join("marca")).unwrap();
    let h2 = freeze_stash(&repo2, "a.txt", "2\n");
    let rc = run_orq(&env2, &["check", "--task", "1", "--commit", &h2]);
    assert_eq!(rc.code, 1);
    assert!(rc.stdout.contains("check failed"));
    let re = run_orq(&env2, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h2]);
    assert_eq!(re.code, 2);
    assert!(re.stderr.contains("none passed on this object"));
}

#[test]
fn proof_batch_rules_cover_waves_roteiro_por_task_manual_and_missing_plan() {
    // 1. Batch waits for same-wave task even when nothing is open.
    let t1 = tempfile::tempdir().unwrap();
    let r1 = make_repo(t1.path());
    let (_, e1, l1) = iniciar(t1.path(), &r1, PROJETO, &tasks_with_waves(1, 1, "`roteiro-1.md`"));
    fechar(&r1, &e1, 1, "a.txt");
    assert!(sent_lines(&l1).last().unwrap().ends_with("Proof queued (1/2)."));
    fechar(&r1, &e1, 2, "b.txt");
    assert!(sent_lines(&l1).last().unwrap().contains("Proof batch ready: T1, T2."));

    // 2. Batch releases at wave boundary, absolute roteiro path, no duplicate on repeat commit.
    let t2 = tempfile::tempdir().unwrap();
    let r2 = make_repo(t2.path());
    let (_, e2, l2) = iniciar(t2.path(), &r2, PROJETO, &tasks_with_waves(1, 2, "`roteiro-1.md`"));
    run_orq_ok(&e2, &["event", "task_inicio", "--task", "2", "--titulo", "t", "--executor", "ex2", "--par", "rev2"]);
    fechar(&r2, &e2, 1, "a.txt");
    assert!(sent_lines(&l2).last().unwrap().contains("Proof batch ready: T1."));
    let out = run_orq_ok(&e2, &["batch", "take"]);
    let rot1_abs = t2.path().join("roteiro-1.md").canonicalize().unwrap();
    assert!(out.starts_with(&format!("lote 1: T1 {} ", rot1_abs.display())));
    assert_eq!(run_orq_ok(&e2, &["batch", "take"]).trim(), "no pending proof");
    let head = git(&r2, &["rev-parse", "HEAD"]);
    run_orq_ok(&e2, &["commit", "--task", "1", "--hash", &head]);
    assert!(sent_lines(&l2).last().unwrap().ends_with("Release the next ready Task(s)."));
    fechar(&r2, &e2, 2, "b.txt");
    assert!(sent_lines(&l2).last().unwrap().contains("Proof batch ready: T2."));
    assert!(run_orq_ok(&e2, &["batch", "take"]).starts_with("lote 2: T2 "));

    // 3. Task without roteiro closing wave still flushes batch.
    let t3 = tempfile::tempdir().unwrap();
    let r3 = make_repo(t3.path());
    let tasks3 = format!("{}| 3 | c | §3 | `c.txt` | `true` | 1 | — |\n", tasks_with_waves(1, 2, "`roteiro-1.md`"));
    let (d3, e3, l3) = iniciar(t3.path(), &r3, &PROJETO.replace("lote(2)", "lote(8)"), &tasks3);
    fechar(&r3, &e3, 1, "a.txt");
    assert!(sent_lines(&l3).last().unwrap().ends_with("Proof queued (1/8)."));
    fechar(&r3, &e3, 3, "c.txt");
    assert!(sent_lines(&l3).last().unwrap().contains("Proof batch ready: T1."));
    let fila3: Vec<u64> = read_jsonl(&d3.join("prova-fila.jsonl")).iter().map(|v| v["task"].as_u64().unwrap()).collect();
    assert_eq!(fila3, vec![1]);

    // 4. Only tasks with roteiro enqueue, repeat commit does not duplicate.
    let t4 = tempfile::tempdir().unwrap();
    let r4 = make_repo(t4.path());
    let (d4, e4, l4) = iniciar(t4.path(), &r4, PROJETO, TASKS);
    fechar(&r4, &e4, 1, "a.txt");
    assert!(!d4.join("prova-fila.jsonl").exists());
    fechar(&r4, &e4, 2, "b.txt");
    let h4 = git(&r4, &["rev-parse", "HEAD"]);
    run_orq_ok(&e4, &["commit", "--task", "2", "--hash", &h4]);
    let fila4: Vec<u64> = read_jsonl(&d4.join("prova-fila.jsonl")).iter().map(|v| v["task"].as_u64().unwrap()).collect();
    assert_eq!(fila4, vec![2]);
    assert!(sent_lines(&l4).last().unwrap().contains("Proof batch ready: T2."));

    // 5. por-task never enqueues; manual enqueues without announcing; missing plan still closes.
    let t5 = tempfile::tempdir().unwrap();
    let r5 = make_repo(t5.path());
    let (d5, e5, _) = iniciar(t5.path(), &r5, &PROJETO.replace("lote(2)", "por-task"), TASKS);
    fechar(&r5, &e5, 2, "b.txt");
    assert!(!d5.join("prova-fila.jsonl").exists());

    let t6 = tempfile::tempdir().unwrap();
    let r6 = make_repo(t6.path());
    let (d6, e6, l6) = iniciar(t6.path(), &r6, &PROJETO.replace("lote(2)", "manual"), TASKS);
    fechar(&r6, &e6, 2, "b.txt");
    let fila6: Vec<u64> = read_jsonl(&d6.join("prova-fila.jsonl")).iter().map(|v| v["task"].as_u64().unwrap()).collect();
    assert_eq!(fila6, vec![2]);
    assert!(!sent_lines(&l6).last().unwrap().contains("Proof"));
    assert!(run_orq_ok(&e6, &["batch", "take"]).starts_with("lote 1: T2 "));

    let t7 = tempfile::tempdir().unwrap();
    let r7 = make_repo(t7.path());
    let (_, e7, l7) = iniciar(t7.path(), &r7, PROJETO, TASKS);
    let h7 = freeze_stash(&r7, "a.txt", "2\n");
    run_orq_ok(&e7, &["check", "--task", "1", "--commit", &h7]);
    run_orq_ok(&e7, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h7]);
    run_orq_ok(&e7, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev"]);
    git(&r7, &["commit", "-qm", "t1", "--", "a.txt"]);
    std::fs::remove_file(t7.path().join("orq-plano.md")).unwrap();
    let head7 = git(&r7, &["rev-parse", "HEAD"]);
    run_orq_ok(&e7, &["commit", "--task", "1", "--hash", &head7]);
    let last7 = sent_lines(&l7).pop().unwrap();
    assert!(last7.contains("Task 1 closed and checked") && last7.contains("(proof queue skipped: plan not found:"));
}

// ── test_orq_patch.py ───────────────────────────────────────────────────────

#[test]
fn corrige_applies_patch_round_and_enforces_limits_phase_and_binary_refusal() {
    // 1. Happy path + one corrige per Task + APROVA commits.
    let t1 = tempfile::tempdir().unwrap();
    let r1 = make_repo(t1.path());
    let (d1, e1, l1) = iniciar(t1.path(), &r1, PROJETO, TASKS);
    entregar_r1(&r1, &e1);
    let p = patch_of(&r1, t1.path(), "3\n", "a.txt");
    run_orq_ok(&e1, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "corrige", "--sessao", "rev", "--patch", &p]);
    assert!(sent_lines(&l1).last().unwrap().starts_with("ex CORRIGE Task 1 round 1"));
    run_orq_ok(&e1, &["apply-patch", "--task", "1", "--repo", &r1.display().to_string()]);
    assert_eq!(std::fs::read_to_string(r1.join("a.txt")).unwrap(), "3\n");
    let ent = read_jsonl(&d1.join("eventos.jsonl")).pop().unwrap();
    assert_eq!(ent["tipo"], "entrega");
    assert_eq!(ent["rodada"], 2);
    assert!(sent_lines(&l1).last().unwrap().starts_with("rev Task 1 round 2 = round 1 + your patch"));

    let dup = run_orq(&e1, &["event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "corrige", "--sessao", "rev", "--patch", &p]);
    assert_eq!(dup.code, 2);
    assert!(dup.stderr.contains("one corrige per Task"));

    run_orq_ok(&e1, &["event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "aprova", "--sessao", "rev"]);
    git(&r1, &["commit", "-qm", "t1", "--", "a.txt"]);
    let head = git(&r1, &["rev-parse", "HEAD"]);
    run_orq_ok(&e1, &["commit", "--task", "1", "--hash", &head, "--repo", &r1.display().to_string()]);

    // 2. Patch too large or touching file outside round.
    let t2 = tempfile::tempdir().unwrap();
    let r2 = make_repo(t2.path());
    let (_, e2, _) = iniciar(t2.path(), &r2, &PROJETO.replace("até 20 linhas", "até 1 linhas"), TASKS);
    entregar_r1(&r2, &e2);
    let grande = patch_of(&r2, t2.path(), "3\n4\n5\n", "a.txt");
    let r_big = run_orq(&e2, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "corrige", "--sessao", "rev", "--patch", &grande]);
    assert_eq!(r_big.code, 2);
    assert!(r_big.stderr.contains("limit is 1"));
    let fora = patch_of(&r2, t2.path(), "9\n", "b.txt");
    let r_out = run_orq(&e2, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "corrige", "--sessao", "rev", "--patch", &fora]);
    assert_eq!(r_out.code, 2);
    assert!(r_out.stderr.contains("outside the round: ['b.txt']"));

    // 3. Disabled when plan says 0 lines.
    let t3 = tempfile::tempdir().unwrap();
    let r3 = make_repo(t3.path());
    let (_, e3, _) = iniciar(t3.path(), &r3, &PROJETO.replace("até 20 linhas", "até 0 linhas"), TASKS);
    entregar_r1(&r3, &e3);
    let p3 = patch_of(&r3, t3.path(), "3\n", "a.txt");
    let r_off = run_orq(&e3, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "corrige", "--sessao", "rev", "--patch", &p3]);
    assert_eq!(r_off.code, 2);
    assert!(r_off.stderr.contains("off in the plan"));

    // 4. Keeps `codigo` phase across apply-patch.
    let t4 = tempfile::tempdir().unwrap();
    let r4 = make_repo(t4.path());
    let (d4, e4, _) = iniciar(t4.path(), &r4, PROJETO, TASKS);
    let h4 = freeze_stash(&r4, "a.txt", "2\n");
    run_orq_ok(&e4, &["check", "--task", "1", "--commit", &h4]);
    run_orq_ok(&e4, &["event", "entrega", "--task", "1", "--rodada", "1", "--fase", "codigo", "--commit", &h4]);
    let p4 = patch_of(&r4, t4.path(), "3\n", "a.txt");
    run_orq_ok(&e4, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "corrige", "--fase", "codigo", "--sessao", "rev", "--patch", &p4]);
    run_orq_ok(&e4, &["apply-patch", "--task", "1", "--repo", &r4.display().to_string()]);
    let ent4 = read_jsonl(&d4.join("eventos.jsonl")).pop().unwrap();
    assert_eq!((ent4["rodada"].as_u64(), ent4["fase"].as_str()), (Some(2), Some("codigo")));
    let no_phase = run_orq(&e4, &["event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "aprova", "--sessao", "rev"]);
    assert_eq!(no_phase.code, 2);
    assert!(no_phase.stderr.contains("verdict phase must match"));

    // 5. Binary patch refused.
    let t5 = tempfile::tempdir().unwrap();
    let r5 = make_repo(t5.path());
    let (_, e5, _) = iniciar(t5.path(), &r5, PROJETO, TASKS);
    entregar_r1(&r5, &e5);
    let orig = std::fs::read(r5.join("a.txt")).unwrap();
    std::fs::write(r5.join("a.txt"), b"\x00bin\n").unwrap();
    let diff = Command::new("git").arg("-C").arg(&r5).args(["diff", "--binary", "--", "a.txt"]).output().unwrap().stdout;
    std::fs::write(r5.join("a.txt"), orig).unwrap();
    let p5 = t5.path().join("t1-r1.patch");
    std::fs::write(&p5, diff).unwrap();
    let numstat = Command::new("git").arg("-C").arg(&r5).args(["apply", "--numstat", &p5.display().to_string()]).output().unwrap();
    assert!(String::from_utf8_lossy(&numstat.stdout).starts_with("-\t-\ta.txt"));
    let r_bin = run_orq(&e5, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "corrige", "--sessao", "rev", "--patch", &p5.display().to_string()]);
    assert_eq!(r_bin.code, 2);
    assert!(r_bin.stderr.contains("corrige does not take binary changes"));
}

// ── test_orq_revisao.py ─────────────────────────────────────────────────────

#[test]
fn subagent_review_plan_check_package_contents_phase_history_and_tree_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let (env, _) = base_env(tmp.path(), &tmp.path().join("orq"));
    let rs = tmp.path().display().to_string();

    // 1. plan-check validates Revisão.
    let p_miss = write_plan(tmp.path(), &PROJETO.replace("Revisão: subagente\n", ""), TASKS);
    assert!(run_orq(&env, &["plan-check", &p_miss.display().to_string(), "--repo", &rs]).stdout.contains("## Projeto: missing line 'Revisão:'"));
    let p_bad = write_plan(tmp.path(), &PROJETO.replace("Revisão: subagente", "Revisão: talvez"), TASKS);
    assert!(run_orq(&env, &["plan-check", &p_bad.display().to_string(), "--repo", &rs]).stdout.contains("## Projeto: Revisão must be subagente | sessão"));

    // 2. review-package bundles contract, report, object, diff, checks and verdict command.
    let t1 = tempfile::tempdir().unwrap();
    let r1 = make_repo(t1.path());
    let (d1, e1, _) = iniciar(t1.path(), &r1, PROJETO, TASKS);
    run_orq_ok(&e1, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "subagente"]);
    let contract_path = read_json(&d1.join("orq.json"))["contract"].as_str().unwrap().to_owned();
    std::fs::write(&contract_path, "comum\n## Task 1\nsó da T1\n").unwrap();
    let h = freeze_stash(&r1, "a.txt", "2\n");
    run_orq_ok(&e1, &["check", "--task", "1", "--commit", &h]);
    run_orq_ok(&e1, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h]);
    let rel = t1.path().join("rel.md");
    std::fs::write(&rel, "fiz X\n").unwrap();
    let pkg_path = run_orq_ok(&e1, &["review-package", "--task", "1", "--rodada", "1", "--report", &rel.display().to_string()]);
    let txt = std::fs::read_to_string(pkg_path.trim()).unwrap();
    for needle in ["comum", "só da T1", "fiz X", &format!("Object: {h}"), "+2", "event veredito --task 1 --rodada 1", "checks/task1-"] {
        assert!(txt.contains(needle), "faltou {needle:?} em:\n{txt}");
    }

    // 3. Verdict refused if tree changed during subagent review.
    std::fs::write(r1.join("a.txt"), "mexido durante a revisão\n").unwrap();
    let dirty = run_orq(&e1, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "revisor-orq"]);
    assert_eq!(dirty.code, 2);
    assert!(dirty.stderr.contains("worktree changed during the review"));
    std::fs::write(r1.join("a.txt"), "2\n").unwrap();
    run_orq_ok(&e1, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "revisor-orq"]);

    // 4. Phase propagates to verdict command + earlier verdicts listed + absolute roteiro.
    let t2 = tempfile::tempdir().unwrap();
    let r2 = make_repo(t2.path());
    let (_, e2, _) = iniciar(t2.path(), &r2, PROJETO, TASKS);
    run_orq_ok(&e2, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "subagente"]);
    let h1 = freeze_stash(&r2, "a.txt", "2\n");
    run_orq_ok(&e2, &["check", "--task", "1", "--commit", &h1]);
    run_orq_ok(&e2, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h1, "--fase", "codigo"]);
    let p_code = pacote(&e2, 1, 1);
    assert!(p_code.contains("Phase: codigo"));
    let cmd = p_code.trim_end().lines().last().unwrap();
    assert!(cmd.contains("event veredito --task 1 --rodada 1") && cmd.ends_with("--fase codigo"));
    assert!(p_code.contains("## Earlier verdicts\nnone"));

    run_orq_ok(&e2, &["event", "veredito", "--task", "1", "--rodada", "1", "--fase", "codigo", "--resultado", "reprova", "--sessao", "revisor-orq", "--motivo", "/x/parecer-r1.md"]);
    let h2 = freeze_stash(&r2, "a.txt", "3\n");
    run_orq_ok(&e2, &["check", "--task", "1", "--commit", &h2]);
    run_orq_ok(&e2, &["event", "entrega", "--task", "1", "--rodada", "2", "--commit", &h2]);
    let p_r2 = pacote(&e2, 1, 2);
    assert!(p_r2.contains("Phase: none"));
    assert!(p_r2.contains("- round 1: reprova, report /x/parecer-r1.md"));

    run_orq_ok(&e2, &["event", "task_inicio", "--task", "2", "--titulo", "t", "--executor", "ex", "--par", "subagente"]);
    let h_t2 = freeze_stash(&r2, "b.txt", "2\n");
    run_orq_ok(&e2, &["check", "--task", "2", "--commit", &h_t2]);
    run_orq_ok(&e2, &["event", "entrega", "--task", "2", "--rodada", "1", "--commit", &h_t2]);
    let rot2_abs = t2.path().join("roteiro-2.md").canonicalize().unwrap();
    assert!(pacote(&e2, 2, 1).contains(&format!("## Roteiro\n{}\n", rot2_abs.display())));
}
