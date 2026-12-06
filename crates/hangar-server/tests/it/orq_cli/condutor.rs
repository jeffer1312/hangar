//! Provas CLI do condutor: contrato, commits verificados, fases `codigo`/`prova`,
//! `notify`, triagem Jev/regex e linha do tempo de `orquestrar-auto`.
//! Portadas de `backend/tests/test_orq_condutor.py` (pulando os 2 casos de `read contract`
//! já cobertos em `crates/hangar-orq/src/cli/`).

use super::harness::*;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

const PLANO: &str = "# Orchestration plan — t\n\n\
## Projeto\n\
Checagens: —\n\
Integração: —\n\
Prova: por-task\n\
Paralelo: até 4\n\
Revisão: sessão\n\
Correção pelo revisor: até 0 linhas\n\n\
## Tasks\n\
| # | What it is | Where in their plan | Files | Verification | Wave | Roteiro |\n\
|---|---|---|---|---|---|---|\n\
| 1 | t | §1 | `a.txt` | `true` | 1 | — |\n";

fn ensure_plan(root: &Path, env: &EnvMap) -> String {
    let p = root.join("orq-plano.md");
    if !p.exists() {
        std::fs::write(&p, PLANO).unwrap();
        run_orq_ok(env, &["plan-check", &p.display().to_string(), "--repo", &root.display().to_string(), "--stamp"]);
    }
    p.display().to_string()
}

fn init_run(env: &EnvMap, root: &Path, contract: &str, extra_flags: &[&str]) {
    let c = root.join("regras.md");
    std::fs::write(&c, contract).unwrap();
    let p = ensure_plan(root, env);
    let rs = root.display().to_string();
    let cs = c.display().to_string();
    let mut args = vec!["init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &p];
    args.extend_from_slice(extra_flags);
    run_orq_ok(env, &args);
}

fn make_repo(root: &Path) -> PathBuf {
    let r = root.join("repo");
    init_git_repo(&r, None);
    std::fs::write(r.join("a.txt"), "1\n").unwrap();
    std::fs::write(r.join("plano.md"), "p\n").unwrap();
    git(&r, &["add", "a.txt", "plano.md"]);
    git(&r, &["commit", "-qm", "base"]);
    r
}

fn aprova_stage(env: &EnvMap, repo: &Path) {
    let h = git(repo, &["stash", "create"]);
    git(repo, &["stash", "store", "-m", "task-1 round 1", &h]);
    run_orq_ok(env, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
    run_orq_ok(env, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h]);
    run_orq_ok(env, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev"]);
}

fn rodada_aprovada(env: &EnvMap, repo: &Path, extra_files: &[&str]) -> String {
    std::fs::write(repo.join("a.txt"), "2\n").unwrap();
    std::fs::write(repo.join("plano.md"), "p2\n").unwrap();
    git(repo, &["add", "a.txt"]);
    aprova_stage(env, repo);
    for f in extra_files {
        let p = repo.join(f);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, "x\n").unwrap();
        git(repo, &["add", f]);
    }
    git(repo, &["commit", "-qm", "t1"]);
    git(repo, &["rev-parse", "HEAD"])
}

fn code_ok(env: &EnvMap, h: &str, rnd: u32) {
    let rs = rnd.to_string();
    run_orq_ok(env, &["event", "entrega", "--task", "1", "--rodada", &rs, "--fase", "codigo", "--commit", h]);
    run_orq_ok(env, &["event", "veredito", "--task", "1", "--rodada", &rs, "--fase", "codigo", "--resultado", "aprova", "--sessao", "rev"]);
}

fn fases_init(env: &EnvMap, repo: &Path, root: &Path) {
    let p = ensure_plan(root, env);
    let c = root.join("c.md");
    std::fs::write(&c, "").unwrap();
    run_orq_ok(env, &["init", "--arbiter", "arb", "--repo", &repo.display().to_string(), "--contract", &c.display().to_string(), "--plan", &p]);
    run_orq_ok(env, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
}

// ── Contrato & vereditos básicos ────────────────────────────────────────────

#[test]
fn contract_limits_unreadable_missing_and_verdict_routing() {
    // 1. Common part > 8000 refused; long Task section allowed.
    let t1 = tempfile::tempdir().unwrap();
    let d1 = t1.path().join("orq");
    std::fs::create_dir_all(&d1).unwrap();
    let (e1, _) = base_env(t1.path(), &d1);
    let p1 = ensure_plan(t1.path(), &e1);
    let c1 = t1.path().join("regras.md");
    let rs = t1.path().display().to_string();
    let cs = c1.display().to_string();
    std::fs::write(&c1, format!("{}\n## Task 1\nt\n", "x".repeat(8100))).unwrap();
    let r_big = run_orq(&e1, &["init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &p1]);
    assert_eq!(r_big.code, 2);
    assert!(r_big.stderr.contains("8000") && !d1.join("orq.json").exists());

    std::fs::write(&c1, format!("{}\n## Task 1\n{}\n", "x".repeat(100), "t".repeat(9000))).unwrap();
    run_orq_ok(&e1, &["init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &p1]);
    assert!(d1.join("orq.json").exists());

    // Missing contract on read exits 2 cleanly.
    std::fs::remove_file(&c1).unwrap();
    let r_miss = run_orq(&e1, &["read", "contract", "--task", "1"]);
    assert_eq!(r_miss.code, 2);
    assert!(r_miss.stderr.contains("orq: contract not found:") && !r_miss.stderr.contains("Traceback"));

    // Unreadable contract (directory or non-UTF8) exits 2 cleanly.
    for is_dir in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("orq");
        std::fs::create_dir_all(&d).unwrap();
        let (e, _) = base_env(t.path(), &d);
        let p = ensure_plan(t.path(), &e);
        let c = t.path().join("regras.md");
        if is_dir {
            std::fs::create_dir(&c).unwrap();
        } else {
            std::fs::write(&c, b"\xff\xfe\x80 not utf-8").unwrap();
        }
        let r = run_orq(&e, &["init", "--arbiter", "arb", "--repo", &t.path().display().to_string(), "--contract", &c.display().to_string(), "--plan", &p]);
        assert_eq!(r.code, 2);
        assert!(r.stderr.contains("orq: contract unreadable:") && !r.stderr.contains("Traceback") && !d.join("orq.json").exists());
    }

    // 2. reprova silent; reprova --reincide & devolvido wake current arbiter (following swap).
    let t2 = tempfile::tempdir().unwrap();
    let d2 = t2.path().join("orq");
    std::fs::create_dir_all(&d2).unwrap();
    let (e2, l2) = base_env(t2.path(), &d2);
    init_run(&e2, t2.path(), "", &[]);
    run_orq_ok(&e2, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
    run_orq_ok(&e2, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "reprova", "--sessao", "rev"]);
    assert!(sent_lines(&l2).is_empty());
    run_orq_ok(&e2, &["event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "reprova", "--sessao", "rev", "--reincide", "--motivo", "/x/parecer.md"]);
    assert!(sent_lines(&l2).last().unwrap().starts_with("arb [decisao] Task 1 round 2: reprova (reincide)"));
    run_orq_ok(&e2, &["event", "sessao_trocada", "--de", "arb", "--para", "arb2"]);
    run_orq_ok(&e2, &["event", "veredito", "--task", "1", "--rodada", "3", "--resultado", "devolvido", "--sessao", "rev"]);
    assert!(sent_lines(&l2).last().unwrap().starts_with("arb2 [decisao] Task 1 round 3: devolvido"));
}

// ── Verificação de commit ───────────────────────────────────────────────────

#[test]
fn commit_verification_happy_reopen_non_stash_content_untouchables_fix_and_worktree() {
    // 1. APROVA notifies executor (not arbiter); commit closes task, wakes arbiter once, ball clears, reopen restores ball.
    let t1 = tempfile::tempdir().unwrap();
    let d1 = t1.path().join("orq");
    std::fs::create_dir_all(&d1).unwrap();
    let (e1, l1) = base_env(t1.path(), &d1);
    let r1 = make_repo(t1.path());
    let p1 = ensure_plan(t1.path(), &e1);
    run_orq_ok(&e1, &["init", "--arbiter", "arb", "--repo", &r1.display().to_string(), "--contract", &t1.path().join("c.md").display().to_string(), "--plan", &p1]);
    let h1 = rodada_aprovada(&e1, &r1, &[]);
    assert!(sent_lines(&l1).iter().any(|m| m.starts_with("ex APROVA Task 1 round 1")));
    assert!(!sent_lines(&l1).iter().any(|m| m.starts_with("arb ")));

    let out = run_orq_ok(&e1, &["commit", "--task", "1", "--hash", &h1[..8]]);
    assert!(out.contains("ok"));
    let arb_msgs: Vec<String> = sent_lines(&l1).into_iter().filter(|m| m.starts_with("arb ")).collect();
    assert_eq!(
        arb_msgs,
        vec![format!("arb [decisao] Task 1 closed and checked: {}, 1 file(s), tip = hash, matches the approved round. Release the next ready Task(s).", &h1[..12])]
    );
    assert_eq!(read_jsonl(&d1.join("closed.jsonl"))[0]["task"], 1);
    assert_eq!(run_orq_ok(&e1, &["ball"]).trim(), "");

    // Reopen after older closed ts restores ball; legacy closed line without ts closes again.
    std::fs::write(d1.join("closed.jsonl"), format!("{}\n", json!({"ts": "2020-01-01T00:00:00+00:00", "task": 1, "hash": h1}))).unwrap();
    run_orq_ok(&e1, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex2", "--par", "rev2"]);
    assert_eq!(run_orq_ok(&e1, &["ball"]).trim(), "ex2");
    let mut f = std::fs::OpenOptions::new().append(true).open(d1.join("closed.jsonl")).unwrap();
    writeln!(f, "{}", json!({"task": 1})).unwrap();
    assert_eq!(run_orq_ok(&e1, &["ball"]).trim(), "");

    // 2. Non-stash round object refused cleanly.
    let t2 = tempfile::tempdir().unwrap();
    let d2 = t2.path().join("orq");
    std::fs::create_dir_all(&d2).unwrap();
    let (e2, l2) = base_env(t2.path(), &d2);
    let r2 = make_repo(t2.path());
    let p2 = ensure_plan(t2.path(), &e2);
    run_orq_ok(&e2, &["init", "--arbiter", "arb", "--repo", &r2.display().to_string(), "--contract", &t2.path().join("c.md").display().to_string(), "--plan", &p2]);
    run_orq_ok(&e2, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
    std::fs::write(r2.join("a.txt"), "2\n").unwrap();
    git(&r2, &["commit", "-qam", "t1"]);
    let tip2 = git(&r2, &["rev-parse", "HEAD"]);
    for (rnd, obj) in [("1", "diff-task-1-rodada1.txt sha256 2bcdbe6f"), ("2", tip2.as_str())] {
        run_orq_ok(&e2, &["event", "entrega", "--task", "1", "--rodada", rnd, "--commit", obj]);
        run_orq_ok(&e2, &["event", "veredito", "--task", "1", "--rodada", rnd, "--resultado", "aprova", "--sessao", "rev"]);
        let res = run_orq(&e2, &["commit", "--task", "1", "--hash", &tip2]);
        assert_eq!(res.code, 1);
        assert!(res.stdout.starts_with("REFUSED:"));
        assert!(res.stdout.contains(&format!("round object {obj} is not a stash commit; freeze rounds with git stash create + git stash store (executor.md step 5)")));
    }
    assert!(!d2.join("closed.jsonl").exists() && !sent_lines(&l2).iter().any(|m| m.starts_with("arb ")));

    // 3. Unstaged edit seen by reviewer missing from commit refused.
    let t3 = tempfile::tempdir().unwrap();
    let d3 = t3.path().join("orq");
    std::fs::create_dir_all(&d3).unwrap();
    let (e3, _) = base_env(t3.path(), &d3);
    let r3 = make_repo(t3.path());
    let p3 = ensure_plan(t3.path(), &e3);
    run_orq_ok(&e3, &["init", "--arbiter", "arb", "--repo", &r3.display().to_string(), "--contract", &t3.path().join("c.md").display().to_string(), "--plan", &p3]);
    std::fs::write(r3.join("a.txt"), "2\n").unwrap();
    git(&r3, &["add", "a.txt"]);
    std::fs::write(r3.join("a.txt"), "3\n").unwrap();
    aprova_stage(&e3, &r3);
    git(&r3, &["commit", "-qm", "t1"]);
    let res3 = run_orq(&e3, &["commit", "--task", "1", "--hash", &git(&r3, &["rev-parse", "HEAD"])]);
    assert_eq!(res3.code, 1);
    assert!(res3.stdout.contains("content differs from the approved round in: ['a.txt']") && !d3.join("closed.jsonl").exists());

    // 4. Untouchable file (ASCII, accented, and committed-then-reverted) refused.
    for (extra, reverted) in [("secret/k.txt", false), ("secret/decisão.txt", false), ("secret/k.txt", true)] {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("orq");
        std::fs::create_dir_all(&d).unwrap();
        let (e, l) = base_env(t.path(), &d);
        let r = make_repo(t.path());
        let p = ensure_plan(t.path(), &e);
        run_orq_ok(&e, &["init", "--arbiter", "arb", "--repo", &r.display().to_string(), "--contract", &t.path().join("c.md").display().to_string(), "--plan", &p, "--untouchable", "secret/*"]);
        let h = rodada_aprovada(&e, &r, &[extra]);
        let check_hash = if reverted {
            git(&r, &["rm", "-q", extra]);
            git(&r, &["commit", "-qm", "revert"]);
            git(&r, &["rev-parse", "HEAD"])
        } else {
            h
        };
        let res = run_orq(&e, &["commit", "--task", "1", "--hash", &check_hash]);
        assert_eq!(res.code, 1);
        assert!(res.stdout.contains(&format!("untouchable in commit history: ['{extra}']")));
        if !reverted && extra == "secret/k.txt" {
            assert!(res.stdout.contains("only in commit ['secret/k.txt']"));
        }
        assert!(!d.join("closed.jsonl").exists() && !sent_lines(&l).iter().any(|m| m.starts_with("arb ")));
    }

    // 5. Commit not at tip refused.
    let t5 = tempfile::tempdir().unwrap();
    let d5 = t5.path().join("orq");
    std::fs::create_dir_all(&d5).unwrap();
    let (e5, _) = base_env(t5.path(), &d5);
    let r5 = make_repo(t5.path());
    let p5 = ensure_plan(t5.path(), &e5);
    run_orq_ok(&e5, &["init", "--arbiter", "arb", "--repo", &r5.display().to_string(), "--contract", &t5.path().join("c.md").display().to_string(), "--plan", &p5]);
    let h5 = rodada_aprovada(&e5, &r5, &[]);
    std::fs::write(r5.join("a.txt"), "3\n").unwrap();
    git(&r5, &["commit", "-qam", "outro"]);
    let res5 = run_orq(&e5, &["commit", "--task", "1", "--hash", &h5]);
    assert_eq!(res5.code, 1);
    assert!(res5.stdout.contains("is not the tip"));

    // 6. Follow-up fix commit counts from round base; wrong content fixed by follow-up closes.
    let t6 = tempfile::tempdir().unwrap();
    let d6 = t6.path().join("orq");
    std::fs::create_dir_all(&d6).unwrap();
    let (e6, l6) = base_env(t6.path(), &d6);
    let r6 = make_repo(t6.path());
    let p6 = ensure_plan(t6.path(), &e6);
    run_orq_ok(&e6, &["init", "--arbiter", "arb", "--repo", &r6.display().to_string(), "--contract", &t6.path().join("c.md").display().to_string(), "--plan", &p6]);
    std::fs::write(r6.join("a.txt"), "2\n").unwrap();
    std::fs::write(r6.join("b.txt"), "b\n").unwrap();
    git(&r6, &["add", "a.txt", "b.txt"]);
    aprova_stage(&e6, &r6);
    git(&r6, &["commit", "-qm", "t1", "a.txt"]);
    let r_miss = run_orq(&e6, &["commit", "--task", "1", "--hash", &git(&r6, &["rev-parse", "HEAD"])]);
    assert_eq!(r_miss.code, 1);
    assert!(r_miss.stdout.contains("only in round ['b.txt']"));
    git(&r6, &["commit", "-qm", "t1 fix", "b.txt"]);
    let tip6 = git(&r6, &["rev-parse", "HEAD"]);
    run_orq_ok(&e6, &["commit", "--task", "1", "--hash", &tip6]);
    assert_eq!(
        sent_lines(&l6).into_iter().filter(|m| m.starts_with("arb ")).collect::<Vec<_>>(),
        vec![format!("arb [decisao] Task 1 closed and checked: {}, 2 file(s), tip = hash, matches the approved round. Release the next ready Task(s).", &tip6[..12])]
    );

    let t7 = tempfile::tempdir().unwrap();
    let d7 = t7.path().join("orq");
    std::fs::create_dir_all(&d7).unwrap();
    let (e7, _) = base_env(t7.path(), &d7);
    let r7 = make_repo(t7.path());
    let p7 = ensure_plan(t7.path(), &e7);
    run_orq_ok(&e7, &["init", "--arbiter", "arb", "--repo", &r7.display().to_string(), "--contract", &t7.path().join("c.md").display().to_string(), "--plan", &p7]);
    std::fs::write(r7.join("a.txt"), "2\n").unwrap();
    git(&r7, &["add", "a.txt"]);
    aprova_stage(&e7, &r7);
    std::fs::write(r7.join("a.txt"), "3\n").unwrap();
    git(&r7, &["commit", "-qam", "t1"]);
    let r_diff = run_orq(&e7, &["commit", "--task", "1", "--hash", &git(&r7, &["rev-parse", "HEAD"])]);
    assert_eq!(r_diff.code, 1);
    assert!(r_diff.stdout.contains("content differs from the approved round in: ['a.txt']"));
    std::fs::write(r7.join("a.txt"), "2\n").unwrap();
    git(&r7, &["commit", "-qam", "t1 fix"]);
    run_orq_ok(&e7, &["commit", "--task", "1", "--hash", &git(&r7, &["rev-parse", "HEAD"])]);
    assert_eq!(read_jsonl(&d7.join("closed.jsonl"))[0]["task"], 1);

    // 7. --repo checks against worktree.
    let t8 = tempfile::tempdir().unwrap();
    let d8 = t8.path().join("orq");
    std::fs::create_dir_all(&d8).unwrap();
    let (e8, _) = base_env(t8.path(), &d8);
    let r8 = make_repo(t8.path());
    let p8 = ensure_plan(t8.path(), &e8);
    run_orq_ok(&e8, &["init", "--arbiter", "arb", "--repo", &r8.display().to_string(), "--contract", &t8.path().join("c.md").display().to_string(), "--plan", &p8]);
    let wt = t8.path().join("wt");
    git(&r8, &["worktree", "add", "-q", "-b", "t1", &wt.display().to_string()]);
    let hw = rodada_aprovada(&e8, &wt, &[]);
    assert_eq!(run_orq(&e8, &["commit", "--task", "1", "--hash", &hw]).code, 1);
    run_orq_ok(&e8, &["commit", "--task", "1", "--hash", &hw, "--repo", &wt.display().to_string()]);
    assert_eq!(read_jsonl(&d8.join("closed.jsonl"))[0]["hash"], hw);
}

// ── Fases codigo / prova ────────────────────────────────────────────────────

#[test]
fn code_and_proof_phases_enforce_stash_match_latest_approval_and_verdict_phase() {
    // 1. CODE OK tells executor to prove (not commit); proof requires matching approved stash and stores full hash.
    let t1 = tempfile::tempdir().unwrap();
    let d1 = t1.path().join("orq");
    std::fs::create_dir_all(&d1).unwrap();
    let (e1, l1) = base_env(t1.path(), &d1);
    let r1 = make_repo(t1.path());
    fases_init(&e1, &r1, t1.path());

    let h1 = freeze_stash(&r1, "a.txt", "2\n");
    let before = std::fs::read_to_string(d1.join("eventos.jsonl")).unwrap();
    let bad = run_orq(&e1, &["event", "entrega", "--task", "1", "--rodada", "1", "--fase", "prova", "--commit", &h1]);
    assert_ne!(bad.code, 0);
    assert!(bad.stderr.contains("the proof must run on the approved code"));
    assert_eq!(std::fs::read_to_string(d1.join("eventos.jsonl")).unwrap(), before);

    code_ok(&e1, &h1, 1);
    let msg = sent_lines(&l1).pop().unwrap();
    assert!(msg.starts_with("ex CODE OK Task 1 round 1") && msg.contains(&format!("--fase prova --commit {h1}")) && msg.contains("Do not commit yet"));
    assert!(!sent_lines(&l1).iter().any(|m| m.starts_with("arb ")));
    assert_eq!(run_orq_ok(&e1, &["ball"]).trim(), "ex");

    // Wrong stash refused; short prefix accepted & expanded to full hash.
    let outro = freeze_stash(&r1, "a.txt", "3\n");
    let bad2 = run_orq(&e1, &["event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova", "--commit", &outro]);
    assert_ne!(bad2.code, 0);
    assert!(bad2.stderr.contains("the proof must run on the approved code"));
    run_orq_ok(&e1, &["event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova", "--commit", &h1[..6]]);
    assert_eq!(run_orq_ok(&e1, &["ball"]).trim(), "rev");
    let ev = read_jsonl(&d1.join("eventos.jsonl")).pop().unwrap();
    assert_eq!((ev["fase"].as_str(), ev["commit"].as_str()), (Some("prova"), Some(h1.as_str())));

    // 2. Proof reprova -> new code approval -> old stash refused, new stash accepted; commit only after proof APROVA.
    let n_before = sent_lines(&l1).len();
    run_orq_ok(&e1, &["event", "veredito", "--task", "1", "--rodada", "2", "--fase", "prova", "--resultado", "reprova", "--sessao", "rev"]);
    assert_eq!(sent_lines(&l1).len(), n_before);
    assert_eq!(run_orq_ok(&e1, &["ball"]).trim(), "ex");

    let h3 = freeze_stash(&r1, "a.txt", "4\n");
    code_ok(&e1, &h3, 3);
    assert_ne!(run_orq(&e1, &["event", "entrega", "--task", "1", "--rodada", "4", "--fase", "prova", "--commit", &h1]).code, 0);
    git(&r1, &["commit", "-qm", "t1"]);
    let head = git(&r1, &["rev-parse", "HEAD"]);
    let premature = run_orq(&e1, &["commit", "--task", "1", "--hash", &head]);
    assert_eq!(premature.code, 1);
    assert!(premature.stdout.contains("no APROVA for Task 1"));

    run_orq_ok(&e1, &["event", "entrega", "--task", "1", "--rodada", "4", "--fase", "prova", "--commit", &h3]);
    run_orq_ok(&e1, &["event", "veredito", "--task", "1", "--rodada", "4", "--fase", "prova", "--resultado", "aprova", "--sessao", "rev"]);
    assert!(sent_lines(&l1).last().unwrap().starts_with("ex APROVA Task 1 round 4"));
    assert!(run_orq_ok(&e1, &["commit", "--task", "1", "--hash", &head]).contains("ok"));

    // 3. Verdict missing delivery phase refused.
    let t2 = tempfile::tempdir().unwrap();
    let d2 = t2.path().join("orq");
    std::fs::create_dir_all(&d2).unwrap();
    let (e2, l2) = base_env(t2.path(), &d2);
    let r2 = make_repo(t2.path());
    fases_init(&e2, &r2, t2.path());
    let h = freeze_stash(&r2, "a.txt", "2\n");
    run_orq_ok(&e2, &["event", "entrega", "--task", "1", "--rodada", "1", "--fase", "codigo", "--commit", &h]);
    let before2 = std::fs::read_to_string(d2.join("eventos.jsonl")).unwrap();
    let bad3 = run_orq(&e2, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev"]);
    assert_ne!(bad3.code, 0);
    assert!(bad3.stderr.contains("verdict phase must match the delivered round: round 1 was delivered with --fase codigo"));
    assert_eq!(std::fs::read_to_string(d2.join("eventos.jsonl")).unwrap(), before2);
    assert!(sent_lines(&l2).is_empty());
    run_orq_ok(&e2, &["event", "veredito", "--task", "1", "--rodada", "1", "--fase", "codigo", "--resultado", "aprova", "--sessao", "rev"]);
    assert!(sent_lines(&l2).last().unwrap().starts_with("ex CODE OK Task 1 round 1"));
}

// ── Notify, Jev, registro e eventos com envio falho ─────────────────────────

#[test]
fn notify_jev_triage_settings_key_errors_registro_and_resend_hints() {
    let jev = FakeJev::start();

    // 1. aviso -> registro only; decisao/unmarked -> arbiter; --alarm -> --tmux; registro prefixes; failed notify logged.
    let t1 = tempfile::tempdir().unwrap();
    let d1 = t1.path().join("orq");
    std::fs::create_dir_all(&d1).unwrap();
    let (e1, l1) = base_env(t1.path(), &d1);
    init_run(&e1, t1.path(), "", &[]);
    run_orq_ok(&e1, &["notify", "[aviso] binário congelado"]);
    assert!(sent_lines(&l1).is_empty());
    run_orq_ok(&e1, &["notify", "--alarm", "[vigia] rev parado"]);
    run_orq_ok(&e1, &["notify", "[decisao] preciso da tela"]);
    run_orq_ok(&e1, &["notify", "texto sem marca"]);
    assert_eq!(sent_lines(&l1), vec!["--tmux arb [vigia] rev parado", "arb [decisao] preciso da tela", "arb texto sem marca"]);

    jev.set_resp(jev_answers("nothing", 0.9, 0.1, &[]));
    run_orq_ok(&jev.env(&e1, "on"), &["notify", "ok, recebido"]);
    assert_eq!(sent_lines(&l1).len(), 3);
    let corpo = registro_bodies(&d1);
    for needle in ["aviso: [aviso] binário congelado", "alarm: [vigia] rev parado", "notify → arbiter: [decisao] preciso da tela", "(jev: no action) ok, recebido"] {
        assert!(corpo.iter().any(|c| c == needle), "faltou {needle:?} em {corpo:?}");
    }

    let falho = write_failing_send(t1.path(), Some("sem rota"));
    let rf = run_orq(&with_env(&e1, &[("ORQ_SEND", &falho)]), &["notify", "--alarm", "[vigia] x parado"]);
    assert_eq!(rf.code, 2);
    let corpo2 = registro_bodies(&d1);
    assert_eq!(corpo2[corpo2.len() - 2], "alarm: [vigia] x parado");
    assert_eq!(corpo2[corpo2.len() - 1], "notify FAILED: hangar-send arb failed (rc=3): sem rota");

    // 2. Shadow logs veto and wakes anyway; alarm skips Jev; settings.json key works; non-object settings falls back.
    let t2 = tempfile::tempdir().unwrap();
    let d2 = t2.path().join("orq");
    std::fs::create_dir_all(&d2).unwrap();
    let (e2, l2) = base_env(t2.path(), &d2);
    init_run(&e2, t2.path(), "", &[]);
    jev.set_resp(jev_answers("nothing", 0.99, 0.0, &[]));
    jev.state.lock().unwrap().body = None;
    run_orq_ok(&jev.env(&e2, "on"), &["notify", "--alarm", "[vigia] rev parado"]);
    assert_eq!(sent_lines(&l2), vec!["--tmux arb [vigia] rev parado"]);
    assert!(jev.last_body().is_none() && !d2.join("jev-shadow.jsonl").exists());

    jev.set_resp(jev_answers("nothing", 0.97, 0.1, &[("user", 0.2)]));
    run_orq_ok(&jev.env(&e2, "shadow"), &["notify", "tela fechada, 41 de 60 ações"]);
    assert_eq!(sent_lines(&l2).last().unwrap(), "arb tela fechada, 41 de 60 ações");
    let sh = read_jsonl(&d2.join("jev-shadow.jsonl")).pop().unwrap();
    assert_eq!((sh["would_drop"].as_bool(), sh["mode"].as_str(), sh["choice"].as_str(), sh["p"].as_f64()), (Some(true), Some("shadow"), Some("nothing"), Some(0.97)));
    assert_eq!(sh["veto"], json!({"context": 0.1, "user": 0.2, "problem": 0.1, "deviation": 0.1}));
    assert_eq!(jev.last_body().unwrap()["model"], "jev-latest");
    assert_eq!(jev.last_auth().as_deref(), Some("Bearer k"));

    // settings.json provides TYPESAFE_API_KEY; non-object settings.json produces "no key".
    std::fs::create_dir_all(t2.path().join(".claude")).unwrap();
    std::fs::write(t2.path().join(".claude/settings.json"), r#"{"env":{"TYPESAFE_API_KEY":"s"}}"#).unwrap();
    jev.set_resp(jev_answers("act", 0.9, 0.1, &[]));
    run_orq_ok(&with_env(&jev.env(&e2, "shadow"), &[("TYPESAFE_API_KEY", "")]), &["notify", "x"]);
    assert_eq!(jev.last_auth().as_deref(), Some("Bearer s"));

    std::fs::write(t2.path().join(".claude/settings.json"), "[]").unwrap();
    run_orq_ok(&with_env(&jev.env(&e2, "shadow"), &[("TYPESAFE_API_KEY", "")]), &["notify", "y"]);
    assert_eq!(read_jsonl(&d2.join("jev-shadow.jsonl")).pop().unwrap()["error"], "no key");

    // 3. Jev errors (HTTP 529, bad JSON, missing key, truncated body) all wake arbiter.
    let t3 = tempfile::tempdir().unwrap();
    let d3 = t3.path().join("orq");
    std::fs::create_dir_all(&d3).unwrap();
    let (e3, l3) = base_env(t3.path(), &d3);
    init_run(&e3, t3.path(), "", &[]);
    jev.set_status(529);
    run_orq_ok(&jev.env(&e3, "on"), &["notify", "um"]);
    jev.set_status(200);
    jev.set_resp(json!("torto"));
    run_orq_ok(&jev.env(&e3, "on"), &["notify", "dois"]);
    run_orq_ok(&with_env(&jev.env(&e3, "on"), &[("TYPESAFE_API_KEY", "")]), &["notify", "três"]);
    jev.set_resp(jev_answers("nothing", 0.9, 0.1, &[]));
    jev.set_cut(true);
    run_orq_ok(&jev.env(&e3, "on"), &["notify", "quatro"]);
    jev.set_cut(false);
    assert_eq!(sent_lines(&l3), vec!["arb um", "arb dois", "arb três", "arb quatro"]);
    let errs: Vec<String> = read_jsonl(&d3.join("jev-shadow.jsonl")).iter().map(|v| v["error"].as_str().unwrap_or("").to_owned()).collect();
    assert!(errs[0].starts_with("HTTPError") && !errs[1].is_empty() && errs[2] == "no key" && errs[3].starts_with("IncompleteRead"), "{errs:?}");

    // 4. Unwritable jev-shadow.jsonl still wakes arbiter and warns on stderr.
    let t4 = tempfile::tempdir().unwrap();
    let d4 = t4.path().join("orq");
    std::fs::create_dir_all(&d4).unwrap();
    let (e4, l4) = base_env(t4.path(), &d4);
    init_run(&e4, t4.path(), "", &[]);
    std::fs::create_dir(d4.join("jev-shadow.jsonl")).unwrap();
    jev.set_resp(jev_answers("nothing", 0.9, 0.1, &[]));
    let r4 = run_orq(&jev.env(&e4, "shadow"), &["notify", "ok"]);
    assert_eq!(r4.code, 0);
    assert_eq!(sent_lines(&l4), vec!["arb ok"]);
    assert!(r4.stderr.contains("jev-shadow.jsonl not written"));

    // 5. Recorded event with failed send prints resend hint.
    let t5 = tempfile::tempdir().unwrap();
    let d5 = t5.path().join("orq");
    std::fs::create_dir_all(&d5).unwrap();
    let (e5, _) = base_env(t5.path(), &d5);
    init_run(&e5, t5.path(), "", &[]);
    run_orq_ok(&e5, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
    let f5 = write_failing_send(t5.path(), None);
    let e5_fail = with_env(&e5, &[("ORQ_SEND", &f5)]);
    let ra = run_orq(&e5_fail, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev"]);
    assert_eq!(ra.code, 2);
    assert!(ra.stderr.contains("The event IS recorded: do not run `orq event` again"));
    assert!(ra.stderr.contains("Resend with: hangar-send ex 'APROVA Task 1 round 1:"));
    assert_eq!(read_jsonl(&d5.join("eventos.jsonl")).pop().unwrap()["resultado"], "aprova");
    let rd = run_orq(&e5_fail, &["event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "devolvido", "--sessao", "rev", "--motivo", "m"]);
    assert!(rd.stderr.contains("Resend with: orq notify '[decisao] Task 1 round 2: devolvido. Report: m'"));
}

// ── orquestrar-auto: init --auto, linha do tempo e triagem ──────────────────

#[test]
fn auto_mode_init_timeline_sender_regex_jev_and_failures() {
    let jev = FakeJev::start();

    // 1. init --auto sets modes; --regex without --auto refused; plain run creates no timeline.
    let t1 = tempfile::tempdir().unwrap();
    let d1 = t1.path().join("orq");
    std::fs::create_dir_all(&d1).unwrap();
    let (e1, l1) = base_env(t1.path(), &d1);
    init_run(&e1, t1.path(), "", &[]);
    let bad = run_orq(&e1, &["init", "--arbiter", "arb", "--repo", &t1.path().display().to_string(), "--contract", &t1.path().join("regras.md").display().to_string(), "--plan", &ensure_plan(t1.path(), &e1), "--regex", "on"]);
    assert_eq!(bad.code, 2);
    assert!(bad.stderr.contains("only apply with --auto"));
    let keys: Vec<String> = read_json(&d1.join("orq.json")).as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys.len(), 5);
    run_orq_ok(&e1, &["notify", "janela de prova fechada"]);
    assert_eq!(sent_lines(&l1), vec!["arb janela de prova fechada"]);
    assert!(!d1.join("timeline-orq.jsonl").exists());

    init_run(&e1, t1.path(), "", &["--auto"]);
    let cfg = read_json(&d1.join("orq.json"));
    assert_eq!((cfg["auto"].as_bool(), cfg["jev"].as_str(), cfg["regex"].as_str()), (Some(true), Some("on"), Some("shadow")));
    init_run(&e1, t1.path(), "", &["--auto", "--jev", "on", "--regex", "on"]);
    let cfg2 = read_json(&d1.join("orq.json"));
    assert_eq!((cfg2["jev"].as_str(), cfg2["regex"].as_str()), (Some("on"), Some("on")));
    assert!(std::fs::read_to_string(d1.join("registro.md")).unwrap().contains("auto jev=on regex=on"));

    // 2. Shadow regex marks would_drop; sender recorded from whoami; entrega writes timeline.
    let t2 = tempfile::tempdir().unwrap();
    let d2 = t2.path().join("orq");
    std::fs::create_dir_all(&d2).unwrap();
    let (e2, l2) = base_env(t2.path(), &d2);
    init_run(&e2, t2.path(), "", &["--auto"]);
    run_orq_ok(&e2, &["notify", "janela de prova fechada"]);
    assert_eq!(sent_lines(&l2), vec!["arb janela de prova fechada"]);
    let tl0 = &timeline_lines(&d2)[0];
    assert_eq!((tl0["kind"].as_str(), tl0["task"].is_null()), (Some("would_drop"), true));
    assert_eq!(tl0["text"], "teria descartado (regex: janela); acordou o árbitro: janela de prova fechada");

    let w_t4 = write_whoami(t2.path(), "w-t4", false);
    let w_cli = write_whoami(t2.path(), "cli", false);
    let w_warn = write_whoami(t2.path(), "outra", true);
    run_orq_ok(&with_env(&e2, &[("ORQ_WHOAMI", &w_t4)]), &["notify", "[decisao] T4: pode?"]);
    run_orq_ok(&with_env(&e2, &[("ORQ_WHOAMI", &w_t4)]), &["notify", "--alarm", "[vigia] x parado"]);
    run_orq_ok(&with_env(&e2, &[("ORQ_WHOAMI", &w_cli)]), &["notify", "[decisao] T4: e agora?"]);
    run_orq_ok(&with_env(&e2, &[("ORQ_WHOAMI", &w_warn)]), &["notify", "[decisao] T4: e isto?"]);
    let tl2 = timeline_lines(&d2);
    let froms: Vec<Option<&str>> = tl2[1..5].iter().map(|v| v["from"].as_str()).collect();
    assert_eq!(froms, vec![Some("w-t4"), Some("vigia"), None, None]);

    std::fs::create_dir_all(d2.join("advance.log")).unwrap();
    run_orq_ok(&e2, &["event", "task_inicio", "--task", "4", "--titulo", "t", "--executor", "ex", "--par", "rev"]);
    run_orq_ok(&e2, &["event", "entrega", "--task", "4", "--rodada", "2", "--commit", "3b799e6665ba59f7801a11e5836d9f5f62772c46"]);
    let deliv = timeline_lines(&d2).into_iter().find(|v| v["text"].as_str().unwrap_or("").starts_with("T4 entregou")).unwrap();
    assert_eq!((deliv["kind"].as_str(), deliv["task"].as_u64(), deliv["text"].as_str()), (Some("advance"), Some(4), Some("T4 entregou a rodada 2 · 3b799e6")));

    // 3. regex=on drops & logs; tagged [decisao]/--alarm bypass triage.
    let t3 = tempfile::tempdir().unwrap();
    let d3 = t3.path().join("orq");
    std::fs::create_dir_all(&d3).unwrap();
    let (e3, l3) = base_env(t3.path(), &d3);
    init_run(&e3, t3.path(), "", &["--auto", "--regex", "on"]);
    run_orq_ok(&e3, &["notify", "T4 rodada 2 entregue ao revisor"]);
    run_orq_ok(&e3, &["notify", "Peço a tela"]);
    assert_eq!(sent_lines(&l3), vec!["arb Peço a tela"]);
    assert!(registro_bodies(&d3).iter().any(|c| c == "(regex: no action) T4 rodada 2 entregue ao revisor"));
    let pairs3: Vec<(String, String)> = timeline_lines(&d3).iter().map(|v| (v["kind"].as_str().unwrap().to_owned(), v["text"].as_str().unwrap().to_owned())).collect();
    assert_eq!(
        pairs3,
        vec![
            ("dropped".into(), "recado registrado sem acordar o árbitro (regex: entrega): T4 rodada 2 entregue ao revisor".into()),
            ("woke".into(), "acordou o árbitro: Peço a tela".into()),
        ]
    );
    run_orq_ok(&e3, &["notify", "[decisao] janela de prova fechada"]);
    run_orq_ok(&e3, &["notify", "--alarm", "[vigia] janela de prova fechada"]);
    assert_eq!(sent_lines(&l3)[1..], vec!["arb [decisao] janela de prova fechada", "--tmux arb [vigia] janela de prova fechada"]);
    let tl3 = timeline_lines(&d3);
    assert_eq!((tl3[2]["kind"].as_str(), tl3[3]["kind"].as_str()), (Some("woke"), Some("woke")));

    // 4. Auto uses orq.json jev mode (env only turns off); Jev error falls back to regex; send fail -> failed timeline.
    let t4 = tempfile::tempdir().unwrap();
    let d4 = t4.path().join("orq");
    std::fs::create_dir_all(&d4).unwrap();
    let (e4, l4) = base_env(t4.path(), &d4);
    init_run(&e4, t4.path(), "", &["--auto", "--jev", "on"]);
    jev.set_resp(jev_answers("nothing", 0.9, 0.1, &[]));
    run_orq_ok(&jev.env(&e4, "shadow"), &["notify", "Peço a tela"]);
    assert!(sent_lines(&l4).is_empty());
    assert!(registro_bodies(&d4).iter().any(|c| c == "(jev: no action) Peço a tela"));
    assert_eq!(timeline_lines(&d4).last().unwrap()["text"], "recado registrado sem acordar o árbitro (jev): Peço a tela");

    init_run(&e4, t4.path(), "", &["--auto", "--jev", "shadow"]);
    run_orq_ok(&jev.env(&e4, "on"), &["notify", "ok"]);
    assert_eq!(sent_lines(&l4), vec!["arb ok"]);
    assert_eq!(timeline_lines(&d4).last().unwrap()["text"], "teria descartado (jev); acordou o árbitro: ok");

    let t5 = tempfile::tempdir().unwrap();
    let d5 = t5.path().join("orq");
    std::fs::create_dir_all(&d5).unwrap();
    let (e5, l5) = base_env(t5.path(), &d5);
    init_run(&e5, t5.path(), "", &["--auto", "--jev", "on", "--regex", "on"]);
    jev.set_status(529);
    run_orq_ok(&jev.env(&e5, "on"), &["notify", "janela de prova fechada"]);
    jev.set_status(200);
    assert!(sent_lines(&l5).is_empty());
    assert!(timeline_lines(&d5).last().unwrap()["text"].as_str().unwrap().starts_with("recado registrado sem acordar o árbitro (regex: janela)"));
    assert!(read_jsonl(&d5.join("jev-shadow.jsonl"))[0]["error"].as_str().unwrap().starts_with("HTTPError"));

    let t6 = tempfile::tempdir().unwrap();
    let d6 = t6.path().join("orq");
    std::fs::create_dir_all(&d6).unwrap();
    let (e6, _) = base_env(t6.path(), &d6);
    init_run(&e6, t6.path(), "", &["--auto"]);
    let f6 = write_failing_send(t6.path(), None);
    let r6 = run_orq(&with_env(&e6, &[("ORQ_SEND", &f6)]), &["notify", "Peço a tela"]);
    assert_eq!(r6.code, 2);
    let tl6 = timeline_lines(&d6);
    assert_eq!(tl6.len(), 1);
    assert_eq!(tl6[0]["kind"], "failed");
    assert!(tl6[0]["text"].as_str().unwrap().ends_with(": Peço a tela"));
}
