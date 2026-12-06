//! Provas CLI de `orq advance`: integração, conflitos, aditivos, hooks, abertura de ondas,
//! kick-offs, re-tentativas de finalização e spawn em segundo plano.
//! Portadas de `backend/tests/test_orq_advance.py`.

use super::harness::*;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

const ROWS: &str = "| 1 | first | §1 | `a.txt` · `messages/pt.json` | `true` | 1 | low | — |\n\
| 2 | second | §2 | `a.txt` · `messages/pt.json` | `true` | 1 | high | — |\n";

const CONTRACT: &str = "# Regras\n\n\
## Quem é quem\n\n\
| papel | vez | sessão | provider | conta | modelo | esforço | abertura |\n\
|---|---|---|---|---|---|---|---|\n\
| árbitro | - | arb | claude | padrao | opus[1m] | high | - |\n\
| executor | low | w-t* | claude | 200-01 | opus[1m] | medium | - |\n\
| executor | high | w-t* | codex | openai-codex | gpt-6-sol | high | --headless |\n\
| revisor | - | w-rev-* | claude | padrao | opus[1m] | high | - |\n";

struct AdvOpts<'a> {
    integ: &'a str,
    par: &'a str,
    rows: &'a str,
    revisao: &'a str,
    prova: &'a str,
    contract: &'a str,
}

impl Default for AdvOpts<'static> {
    fn default() -> Self {
        Self {
            integ: "`test -f a.txt`",
            par: "até 2",
            rows: ROWS,
            revisao: "sessão",
            prova: "por-task",
            contract: "",
        }
    }
}

fn start(root: &Path, opts: AdvOpts<'_>) -> (PathBuf, PathBuf, EnvMap, PathBuf) {
    let r = root.join("repo");
    init_git_repo(&r, Some("main"));
    std::fs::write(r.join("a.txt"), "1\n2\n3\n").unwrap();
    std::fs::create_dir_all(r.join("messages")).unwrap();
    std::fs::write(r.join("messages/pt.json"), "{\n  \"a\": \"A\",\n  \"z\": \"Z\"\n}\n").unwrap();
    git(&r, &["add", "a.txt", "messages/pt.json"]);
    git(&r, &["commit", "-qm", "base"]);

    let d = root.join("2026-09-28-g1");
    std::fs::create_dir_all(&d).unwrap();
    let (env, log) = base_env(root, &d);
    std::fs::write(root.join("r1.md"), "roteiro\n").unwrap();
    let plan = root.join("plan.orq.md");
    std::fs::write(
        &plan,
        format!(
            "# Orchestration plan — t\n\n\
## Projeto\n\
Checagens: —\n\
Integração: {}\n\
Prova: {}\n\
Paralelo: {}\n\
Revisão: {}\n\
Correção pelo revisor: até 0 linhas\n\
Aditivos: `messages/*.json`\n\n\
## Tasks\n\
| # | What it is | Where in their plan | Files | Verification | Wave | Risk | Roteiro |\n\
|---|---|---|---|---|---|---|---|\n\
{}",
            opts.integ, opts.prova, opts.par, opts.revisao, opts.rows
        ),
    )
    .unwrap();
    let (ps, rs) = (plan.display().to_string(), r.display().to_string());
    run_orq_ok(&env, &["plan-check", &ps, "--repo", &rs, "--stamp"]);
    let c = root.join("regras.md");
    std::fs::write(&c, opts.contract).unwrap();
    let cs = c.display().to_string();
    run_orq_ok(&env, &["init", "--arbiter", "arb", "--repo", &rs, "--contract", &cs, "--plan", &ps, "--auto"]);
    run_orq_ok(&env, &["event", "execucao_inicio", "--plano", &ps, "--branch", "main", "--gid", "g1"]);
    (d, r, env, log)
}

fn started(env: &EnvMap, tasks: &[u32]) {
    for &n in tasks {
        let ns = n.to_string();
        run_orq_ok(
            env,
            &["event", "task_inicio", "--task", &ns, "--titulo", &format!("t{n}"), "--executor", &format!("ex{n}"), "--par", &format!("rev{n}")],
        );
    }
}

fn close_task(d: &Path, task: u32, hash: &str, ts: &str) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(d.join("closed.jsonl")).unwrap();
    writeln!(f, "{}", json!({"ts": ts, "task": task, "hash": hash})).unwrap();
}

fn close_now(d: &Path, task: u32, hash: &str) {
    close_task(d, task, hash, "2026-09-28T10:00:00-03:00");
}

fn events(d: &Path) -> Vec<Value> {
    read_jsonl(&d.join("eventos.jsonl"))
}

fn with_molds(root: &Path, env: &EnvMap) -> EnvMap {
    let m = root.join("molds");
    std::fs::create_dir_all(&m).unwrap();
    for role in ["executor", "revisor"] {
        std::fs::write(
            m.join(format!("kickoff-{role}.md")),
            format!(
                "{} T{{task}} {{title}} wt={{worktree}} br={{branch}} dir={{run_dir}} plan={{plan}} \
c={{contract}} ex={{executor}} rev={{reviewer}} arb={{arbiter}} base={{base}}\n{{untouchables}}",
                role.to_uppercase()
            ),
        )
        .unwrap();
    }
    with_env(env, &[("ORQ_KICKOFF_DIR", &m.display().to_string())])
}

fn commit_task_1(r: &Path, env: &EnvMap) {
    run_orq_ok(env, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex1", "--par", "rev1"]);
    let h = freeze_stash(r, "a.txt", "x\n");
    run_orq_ok(env, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h]);
    run_orq_ok(env, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev1"]);
    git(r, &["commit", "-qm", "t1"]);
    let head = git(r, &["rev-parse", "HEAD"]);
    run_orq_ok(env, &["commit", "--task", "1", "--hash", &head]);
}

#[test]
fn reinit_preserves_arbiter_identity_and_auto_flags_and_skips_when_non_auto() {
    // 1. Reinit preserves original arbiter_identity with or without swap.
    for swap in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join(".hangar/claude-headless");
        std::fs::create_dir_all(&sidecars).unwrap();
        std::fs::write(sidecars.join("arb.json"), r#"{"key":"original"}"#).unwrap();
        std::fs::write(sidecars.join("arb2.json"), r#"{"key":"successor"}"#).unwrap();
        let (d, r, env, _) = start(tmp.path(), AdvOpts::default());
        let cfg = read_json(&d.join("orq.json"));
        assert_eq!(cfg["arbiter_identity"], "claude:original");
        if swap {
            run_orq_ok(&env, &["event", "sessao_trocada", "--de", "arb", "--para", "arb2"]);
        }
        std::fs::write(sidecars.join("arb.json"), r#"{"key":"unrelated-new-session"}"#).unwrap();
        run_orq_ok(
            &env,
            &[
                "init", "--arbiter", "arb", "--repo", &r.display().to_string(),
                "--contract", cfg["contract"].as_str().unwrap(),
                "--plan", cfg["plan"].as_str().unwrap(), "--auto",
            ],
        );
        assert_eq!(read_json(&d.join("orq.json"))["arbiter_identity"], "claude:original");
    }

    // 2. init without --auto keeps an auto run auto.
    let tmp = tempfile::tempdir().unwrap();
    let (d, r, env, _) = start(tmp.path(), AdvOpts::default());
    let (rs, cs, ps) = (
        r.display().to_string(),
        tmp.path().join("regras.md").display().to_string(),
        tmp.path().join("plan.orq.md").display().to_string(),
    );
    run_orq_ok(&env, &["init", "--arbiter", "arb2", "--repo", &rs, "--contract", &cs, "--plan", &ps, "--auto", "--jev", "shadow", "--regex", "on"]);
    run_orq_ok(&env, &["init", "--arbiter", "arb2", "--repo", &rs, "--contract", &cs, "--plan", &ps]);
    let cfg = read_json(&d.join("orq.json"));
    assert_eq!((cfg["auto"].as_bool(), cfg["jev"].as_str(), cfg["regex"].as_str(), cfg["arbiter"].as_str()), (Some(true), Some("shadow"), Some("on"), Some("arb2")));
    run_orq_ok(&env, &["init", "--arbiter", "arb2", "--repo", &rs, "--contract", &cs, "--plan", &ps, "--regex", "shadow"]);
    let cfg2 = read_json(&d.join("orq.json"));
    assert_eq!((cfg2["auto"].as_bool(), cfg2["jev"].as_str(), cfg2["regex"].as_str()), (Some(true), Some("shadow"), Some("shadow")));

    // 3. advance does nothing in a run without auto.
    let tmp2 = tempfile::tempdir().unwrap();
    let (d2, r2, env2, _) = start(tmp2.path(), AdvOpts::default());
    let mut cfg = read_json(&d2.join("orq.json"));
    cfg.as_object_mut().unwrap().remove("auto");
    std::fs::write(d2.join("orq.json"), cfg.to_string()).unwrap();
    started(&env2, &[1, 2]);
    close_now(&d2, 1, &git(&r2, &["rev-parse", "HEAD"]));
    assert_eq!(run_orq_ok(&env2, &["advance"]), "");
    assert!(!events(&d2).iter().any(|x| x["tipo"] == "integrada"));
    assert!(!d2.join("advance.lock").exists() && !d2.join("advance.again").exists());
}

#[test]
fn advance_merges_no_ff_sequential_and_handles_red_integration_and_jev_retry() {
    // 1. Worktree task merged --no-ff once.
    let t1 = tempfile::tempdir().unwrap();
    let (d1, r1, e1, _) = start(t1.path(), AdvOpts { integ: "`test -f b.txt`", ..Default::default() });
    started(&e1, &[1, 2]);
    let h = branch_commit(&r1, "main-t1", "b.txt", "b\n");
    close_now(&d1, 1, &h);
    let out = run_orq_ok(&e1, &["advance"]);
    let head = git(&r1, &["rev-parse", "HEAD"]);
    assert_eq!(out.lines().next().unwrap(), format!("integrated T1 {}", &head[..12]));
    let parents = git(&r1, &["rev-list", "--parents", "-n1", "HEAD"]);
    assert_eq!(parents.split_whitespace().nth(2).unwrap(), h);
    let integ: Vec<(u64, String)> = events(&d1).iter().filter(|x| x["tipo"] == "integrada").map(|x| (x["task"].as_u64().unwrap(), x["commit"].as_str().unwrap().to_owned())).collect();
    assert_eq!(integ, vec![(1, head.clone())]);
    assert!(timeline_lines(&d1).iter().any(|x| x["kind"] == "advance" && x["task"] == 1 && x["text"].as_str().unwrap().contains("merge")));
    run_orq_ok(&e1, &["advance"]);
    assert_eq!(git(&r1, &["rev-parse", "HEAD"]), head);
    assert_eq!(events(&d1).iter().filter(|x| x["tipo"] == "integrada").count(), 1);

    // 2. Commit already on main line is not merged.
    let t2 = tempfile::tempdir().unwrap();
    let seq_rows = ROWS.replace("| 1 | high |", "| 2 | high |");
    let (d2, r2, e2, _) = start(t2.path(), AdvOpts { par: "sequencial", rows: &seq_rows, ..Default::default() });
    started(&e2, &[1, 2]);
    std::fs::write(r2.join("a.txt"), "x\n").unwrap();
    git(&r2, &["commit", "-qam", "t1"]);
    let h2 = git(&r2, &["rev-parse", "HEAD"]);
    close_now(&d2, 1, &h2);
    run_orq_ok(&e2, &["advance"]);
    assert_eq!(git(&r2, &["rev-parse", "HEAD"]), h2);
    assert_eq!(events(&d2).iter().filter(|x| x["tipo"] == "integrada").count(), 1);

    // 3. Red integration without Jev goes back to executor once and waits.
    let t3 = tempfile::tempdir().unwrap();
    let counter = t3.path().join("ran");
    let integ3 = format!("`echo x >> {}; exit 1`", counter.display());
    let (d3, r3, e3, l3) = start(t3.path(), AdvOpts { integ: &integ3, ..Default::default() });
    started(&e3, &[1, 2]);
    close_now(&d3, 1, &branch_commit(&r3, "main-t1", "b.txt", "b\n"));
    assert!(run_orq_ok(&e3, &["advance"]).contains("red T1: back to its executor"));
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "x\n");
    let tipos: Vec<&str> = events(&d3).iter().map(|x| x["tipo"].as_str().unwrap().to_owned()).collect::<Vec<_>>().iter().map(|_| "").collect();
    let _ = tipos;
    let evs3 = events(&d3);
    let last2: Vec<&str> = evs3[evs3.len() - 2..].iter().map(|x| x["tipo"].as_str().unwrap()).collect();
    assert_eq!(last2, vec!["integracao_vermelha", "task_inicio"]);
    assert!(run_orq_ok(&e3, &["ball"]).split_whitespace().any(|w| w == "ex1"));
    assert!(sent_lines(&l3).iter().any(|m| m.starts_with("ex1 [painel: orquestrador g1] [decisao] Integration red after Task 1")));
    let before_sent = sent_lines(&l3);
    run_orq_ok(&e3, &["advance"]);
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "x\n");
    assert_eq!(sent_lines(&l3), before_sent);

    // 4. Red integration Jev retry applies only when jev=on (shadow logs notice).
    let jev = FakeJev::start();
    jev.set_resp(json!({"red": {"choice": "retry", "probabilities": {"retry": 0.95}}}));
    for (mode, green) in [("on", true), ("shadow", false)] {
        let t4 = tempfile::tempdir().unwrap();
        let flaky = t4.path().join("flaky");
        let integ4 = format!("`mkdir {} 2>/dev/null && exit 1 || true`", flaky.display());
        let (d4, r4, e4, _) = start(t4.path(), AdvOpts { integ: &integ4, ..Default::default() });
        let mut cfg = read_json(&d4.join("orq.json"));
        cfg["jev"] = json!(mode);
        std::fs::write(d4.join("orq.json"), cfg.to_string()).unwrap();
        let e4 = with_env(&e4, &[("TYPESAFE_API_KEY", "k"), ("ORQ_JEV_URL", &jev.url)]);
        started(&e4, &[1, 2]);
        close_now(&d4, 1, &branch_commit(&r4, "main-t1", "b.txt", "b\n"));
        run_orq_ok(&e4, &["advance"]);
        let body = jev.last_body().unwrap();
        let crit = body["questions"]["red"]["criteria"].as_object().unwrap();
        for k in ["back", "retry", "wake"] {
            assert!(crit.contains_key(k));
        }
        let tipos: Vec<String> = events(&d4).iter().map(|x| x["tipo"].as_str().unwrap().to_owned()).collect();
        assert_eq!(tipos.iter().any(|t| t == "integrada"), green);
        assert_eq!(tipos.iter().any(|t| t == "integracao_vermelha"), !green);
        if mode == "shadow" {
            assert!(timeline_lines(&d4).iter().any(|x| x["kind"] == "notice" && x["text"].as_str().unwrap().contains("rodar de novo")));
        }
    }
}

#[test]
fn advance_conflicts_hooks_dirty_tree_and_wrong_branch_guards() {
    // 1. Plain conflict aborts merge and wakes arbiter once.
    let t1 = tempfile::tempdir().unwrap();
    let (d1, r1, e1, l1) = start(t1.path(), AdvOpts::default());
    started(&e1, &[1, 2]);
    close_now(&d1, 1, &branch_commit(&r1, "main-t1", "a.txt", "one\n2\n3\n"));
    close_now(&d1, 2, &branch_commit(&r1, "main-t2", "a.txt", "two\n2\n3\n"));
    run_orq_ok(&e1, &["advance"]);
    let head1 = git(&r1, &["rev-parse", "HEAD"]);
    assert!(!r1.join(".git/MERGE_HEAD").exists());
    assert_eq!(std::fs::read_to_string(r1.join("a.txt")).unwrap(), "one\n2\n3\n");
    let woke: Vec<String> = sent_lines(&l1).into_iter().filter(|m| m.contains("conflicted")).collect();
    assert_eq!(woke, vec!["arb [painel: orquestrador g1] [decisao] T2 conflicted with T1 in a.txt. Merge aborted: the main line is as before."]);
    let motivos: Vec<String> = events(&d1).iter().filter(|x| x["tipo"] == "conflito").map(|x| x["motivo"].as_str().unwrap().to_owned()).collect();
    assert_eq!(motivos, vec!["a.txt with T1"]);
    run_orq_ok(&e1, &["advance"]);
    assert_eq!(git(&r1, &["rev-parse", "HEAD"]), head1);
    assert_eq!(sent_lines(&l1).into_iter().filter(|m| m.contains("conflicted")).collect::<Vec<_>>(), woke);

    // 2. Failed step (invalid hash) wakes arbiter once, not retried.
    let t2 = tempfile::tempdir().unwrap();
    let (d2, _, e2, l2) = start(t2.path(), AdvOpts::default());
    started(&e2, &[1, 2]);
    close_now(&d2, 1, &"deadbeef".repeat(5));
    assert!(run_orq_ok(&e2, &["advance"]).starts_with("failed integrate T1: git merge"));
    run_orq_ok(&e2, &["advance"]);
    let fails: Vec<(String, u64)> = events(&d2).iter().filter(|x| x["tipo"] == "advance_falhou").map(|x| (x["passo"].as_str().unwrap().to_owned(), x["task"].as_u64().unwrap())).collect();
    assert_eq!(fails, vec![("integrate".into(), 1)]);
    assert_eq!(sent_lines(&l2).iter().filter(|m| m.contains("orq advance failed at integrate T1")).count(), 1);
    let kinds: Vec<String> = timeline_lines(&d2).iter().filter(|x| x["task"] == 1).map(|x| x["kind"].as_str().unwrap().to_owned()).collect();
    assert_eq!(kinds, vec!["failed"]);

    // 3. Edit beside insertion in additive file is conflict; modify/delete in additive is conflict.
    let t3 = tempfile::tempdir().unwrap();
    let (d3, r3, e3, _) = start(t3.path(), AdvOpts::default());
    started(&e3, &[1, 2]);
    let base = "{\n  \"a\": \"A\",\n  \"z\": \"Z\"\n}\n";
    close_now(&d3, 1, &branch_commit(&r3, "main-t1", "messages/pt.json", &base.replace("\"A\"", "\"A2\"")));
    close_now(&d3, 2, &branch_commit(&r3, "main-t2", "messages/pt.json", &base.replace("\"A\",", "\"A\",\n  \"c\": \"C\",")));
    run_orq_ok(&e3, &["advance"]);
    assert_eq!(events(&d3).iter().filter(|x| x["tipo"] == "conflito").map(|x| x["task"].as_u64().unwrap()).collect::<Vec<_>>(), vec![2]);
    assert_eq!(read_json(&r3.join("messages/pt.json")), json!({"a": "A2", "z": "Z"}));
    assert_eq!(git(&r3, &["status", "--porcelain"]), "");

    let t3b = tempfile::tempdir().unwrap();
    let (d3b, r3b, e3b, _) = start(t3b.path(), AdvOpts::default());
    started(&e3b, &[1, 2]);
    let h1b = branch_commit(&r3b, "main-t1", "messages/pt.json", "{\n  \"a\": \"A\",\n  \"b\": \"B\",\n  \"z\": \"Z\"\n}\n");
    git(&r3b, &["checkout", "-q", "-b", "main-t2", "main"]);
    git(&r3b, &["rm", "-q", "messages/pt.json"]);
    git(&r3b, &["commit", "-qm", "t2"]);
    let h2b = git(&r3b, &["rev-parse", "HEAD"]);
    git(&r3b, &["checkout", "-q", "main"]);
    close_now(&d3b, 1, &h1b);
    close_now(&d3b, 2, &h2b);
    run_orq_ok(&e3b, &["advance"]);
    assert_eq!(events(&d3b).iter().filter(|x| x["tipo"] == "conflito").map(|x| x["task"].as_u64().unwrap()).collect::<Vec<_>>(), vec![2]);
    assert!(r3b.join("messages/pt.json").exists() && git(&r3b, &["status", "--porcelain"]).is_empty());

    // 4. Hooks: commit-msg aborts merge; pre-commit aborts union commit.
    let t4 = tempfile::tempdir().unwrap();
    let (d4, r4, e4, _) = start(t4.path(), AdvOpts { integ: "`test -f b.txt`", ..Default::default() });
    started(&e4, &[1, 2]);
    close_now(&d4, 1, &branch_commit(&r4, "main-t1", "b.txt", "b\n"));
    let before4 = git(&r4, &["rev-parse", "HEAD"]);
    install_failing_hook(&r4, "commit-msg");
    assert!(run_orq_ok(&e4, &["advance"]).starts_with("failed integrate T1"));
    assert!(!r4.join(".git/MERGE_HEAD").exists() && git(&r4, &["status", "--porcelain"]).is_empty() && git(&r4, &["rev-parse", "HEAD"]) == before4);

    let t5 = tempfile::tempdir().unwrap();
    let (d5, r5, e5, _) = start(t5.path(), AdvOpts::default());
    started(&e5, &[1, 2]);
    close_now(&d5, 1, &branch_commit(&r5, "main-t1", "messages/pt.json", "{\n  \"a\": \"A\",\n  \"b\": \"B\",\n  \"z\": \"Z\"\n}\n"));
    close_now(&d5, 2, &branch_commit(&r5, "main-t2", "messages/pt.json", "{\n  \"a\": \"A\",\n  \"c\": \"C\",\n  \"z\": \"Z\"\n}\n"));
    install_failing_hook(&r5, "pre-commit");
    let out5 = run_orq_ok(&e5, &["advance"]);
    assert!(out5.contains("integrated T1") && out5.contains("failed integrate T2"));
    assert!(!r5.join(".git/MERGE_HEAD").exists() && git(&r5, &["status", "--porcelain"]).is_empty());

    // 5. Dirty main line (unstaged & staged) waits without event or wake.
    for staged in [false, true] {
        let t6 = tempfile::tempdir().unwrap();
        let counter = t6.path().join("ran");
        let integ6 = format!("`echo x >> {}`", counter.display());
        let (d6, r6, e6, l6) = start(t6.path(), AdvOpts { integ: &integ6, ..Default::default() });
        started(&e6, &[1, 2]);
        close_now(&d6, 1, &branch_commit(&r6, "main-t1", "b.txt", "b\n"));
        let before = git(&r6, &["rev-parse", "HEAD"]);
        let n_events = events(&d6).len();
        std::fs::write(r6.join("messages/pt.json"), "{}\n").unwrap();
        if staged {
            git(&r6, &["add", "messages/pt.json"]);
        }
        run_orq_ok(&e6, &["advance"]);
        run_orq_ok(&e6, &["advance"]);
        assert_eq!(git(&r6, &["rev-parse", "HEAD"]), before);
        assert!(!counter.exists() && events(&d6).len() == n_events && sent_lines(&l6).is_empty());
        let waits: Vec<Value> = timeline_lines(&d6).into_iter().filter(|x| x["kind"] == "notice").collect();
        assert_eq!(waits.len(), 1);
        assert!(waits[0]["text"].as_str().unwrap().contains("árvore limpa"));
        git(&r6, &["checkout", "HEAD", "--", "messages/pt.json"]);
        assert!(run_orq_ok(&e6, &["advance"]).contains("integrated T1"));
    }

    // 6. Conflict whose wake fails is not recorded as advance_falhou.
    let t7 = tempfile::tempdir().unwrap();
    let (d7, r7, e7, _) = start(t7.path(), AdvOpts::default());
    started(&e7, &[1, 2]);
    close_now(&d7, 1, &branch_commit(&r7, "main-t1", "a.txt", "one\n2\n3\n"));
    close_now(&d7, 2, &branch_commit(&r7, "main-t2", "a.txt", "two\n2\n3\n"));
    let e7_fail = with_env(&e7, &[("FAKE_LOG", &t7.path().join("missing/sent.log").display().to_string())]);
    run_orq_ok(&e7_fail, &["advance"]);
    let tipos7: Vec<String> = events(&d7).iter().map(|x| x["tipo"].as_str().unwrap().to_owned()).collect();
    assert!(tipos7.iter().any(|t| t == "conflito") && !tipos7.iter().any(|t| t == "advance_falhou"));

    // 7. Main checkout off run branch (other branch & detached) waits once per episode.
    for move_kind in ["branch", "detached"] {
        let t8 = tempfile::tempdir().unwrap();
        let (d8, r8, e8, l8) = start(t8.path(), AdvOpts { integ: "`test -f b.txt`", contract: CONTRACT, ..Default::default() });
        let e8 = with_molds(t8.path(), &e8);
        started(&e8, &[1]);
        close_now(&d8, 1, &branch_commit(&r8, "main-t1", "b.txt", "b\n"));
        if move_kind == "branch" {
            git(&r8, &["checkout", "-q", "-b", "other"]);
        } else {
            git(&r8, &["checkout", "-q", "--detach"]);
        }
        let before = git(&r8, &["rev-parse", "HEAD"]);
        let n_events = events(&d8).len();
        assert_eq!(run_orq_ok(&e8, &["advance"]), "");
        run_orq_ok(&e8, &["advance"]);
        assert_eq!(git(&r8, &["rev-parse", "HEAD"]), before);
        assert_eq!(events(&d8).len(), n_events);
        assert!(sent_lines(&l8).is_empty());
        let waits: Vec<Value> = timeline_lines(&d8).into_iter().filter(|x| x["kind"] == "notice").collect();
        assert_eq!(waits.len(), 1);
        assert!(waits[0]["text"].as_str().unwrap().contains("main"));
        git(&r8, &["checkout", "-q", "main"]);
        let out8 = run_orq_ok(&e8, &["advance"]);
        assert!(out8.contains("integrated T1") && out8.contains("opened T2"));
    }
}

#[test]
fn advance_opening_waves_sequential_subagent_wrong_model_accented_and_slot_hold() {
    let rows3 = format!("{ROWS}| 3 | third | §3 | `c.txt` | `true` | 2 | low | — |\n");
    let one_none = "| 1 | first | §1 | `a.txt` | `true` | 1 | low | — |\n";

    // 1. Opens wave up to Paralelo with worktrees, rows, kickoffs and sessions.jsonl.
    let t1 = tempfile::tempdir().unwrap();
    let root1 = t1.path().canonicalize().unwrap();
    let (d1, r1, e1, l1) = start(&root1, AdvOpts { rows: &rows3, contract: CONTRACT, ..Default::default() });
    let e1 = with_molds(&root1, &e1);
    let mut cfg = read_json(&d1.join("orq.json"));
    cfg["untouchables"] = json!(["CLAUDE.md", "docs/*"]);
    std::fs::write(d1.join("orq.json"), cfg.to_string()).unwrap();
    let base = git(&r1, &["rev-parse", "HEAD"]);
    let out1: Vec<String> = run_orq_ok(&e1, &["advance"]).lines().map(str::to_owned).collect();
    assert_eq!(out1, vec!["opened T1: w-t1 + w-rev-1", "opened T2: w-t2 + w-rev-2"]);
    let wt1 = root1.join("repo-g1-t1");
    let wt2 = root1.join("repo-g1-t2");
    assert_eq!(git(&wt1, &["branch", "--show-current"]), "main-g1-t1");
    assert_eq!(git(&wt2, &["rev-parse", "HEAD"]), git(&r1, &["rev-parse", "HEAD"]));
    let news: Vec<String> = sent_lines(&l1).into_iter().filter(|m| m.starts_with("--new ")).collect();
    assert_eq!(
        news,
        vec![
            format!("--new w-t1 {} --provider claude --conta 200-01 --model opus[1m] --effort medium", wt1.display()),
            format!("--new w-rev-1 {} --provider claude --model opus[1m] --effort high --read-only --terminal", wt1.display()),
            format!("--new w-t2 {} --provider codex --conta openai-codex --model gpt-6-sol --effort high --headless", wt2.display()),
            format!("--new w-rev-2 {} --provider claude --model opus[1m] --effort high --read-only --terminal", wt2.display()),
        ]
    );
    let head = format!(
        "EXECUTOR T1 first wt={} br=main-g1-t1 dir={} plan={} c={} ex=w-t1 rev=w-rev-1 arb=arb base={base}",
        wt1.display(), d1.display(), root1.join("plan.orq.md").display(), root1.join("regras.md").display()
    );
    let w_t1: Vec<String> = sent_lines(&l1).into_iter().filter(|m| m.starts_with("w-t1 ")).collect();
    assert_eq!(w_t1, vec![format!("w-t1 [painel: orquestrador g1] {head}")]);
    assert_eq!(std::fs::read_to_string(d1.join("kickoffs/task1-executor.md")).unwrap(), format!("{head}\n- CLAUDE.md\n- docs/*"));
    assert!(std::fs::read_to_string(d1.join("kickoffs/task1-revisor.md")).unwrap().starts_with("REVISOR T1 first"));
    assert!(timeline_lines(&d1).iter().any(|x| x["kind"] == "advance" && x["task"] == 1 && x["text"].as_str().unwrap().contains("abriu w-t1")));
    let seen = read_jsonl(&d1.join("sessions.jsonl"));
    assert_eq!((seen[0]["name"].as_str(), seen[0]["role"].as_str(), seen[0]["task"].is_null()), (Some("arb"), Some("arbitro"), true));
    let task_rows: Vec<(String, String, u64, String)> = seen
        .iter()
        .filter(|x| !x["task"].is_null())
        .map(|x| (x["name"].as_str().unwrap().to_owned(), x["role"].as_str().unwrap().to_owned(), x["task"].as_u64().unwrap(), x["provider"].as_str().unwrap().to_owned()))
        .collect();
    assert_eq!(
        task_rows,
        vec![
            ("w-t1".into(), "executor".into(), 1, "claude".into()),
            ("w-rev-1".into(), "revisor".into(), 1, "claude".into()),
            ("w-t2".into(), "executor".into(), 2, "codex".into()),
            ("w-rev-2".into(), "revisor".into(), 2, "claude".into()),
        ]
    );
    assert_eq!(run_orq_ok(&e1, &["advance"]), "");

    // 2. Sequential opens on main line after previous is integrated.
    let t2 = tempfile::tempdir().unwrap();
    let root2 = t2.path().canonicalize().unwrap();
    let seq_rows = format!("{one_none}| 2 | second | §2 | `b.txt` | `true` | 2 | low | — |\n");
    let (d2, r2, e2, l2) = start(&root2, AdvOpts { par: "sequencial", rows: &seq_rows, contract: CONTRACT, ..Default::default() });
    let e2 = with_molds(&root2, &e2);
    assert_eq!(run_orq_ok(&e2, &["advance"]).trim(), "opened T1: w-t1 + w-rev-1");
    assert!(sent_lines(&l2).join("\n").contains(&format!("--new w-t1 {} --provider claude", root2.join("repo").display())));
    assert_eq!(run_orq_ok(&e2, &["advance"]), "");
    std::fs::write(r2.join("a.txt"), "x\n").unwrap();
    git(&r2, &["commit", "-qam", "t1"]);
    let h2 = git(&r2, &["rev-parse", "HEAD"]);
    close_now(&d2, 1, &h2);
    let out2: Vec<String> = run_orq_ok(&e2, &["advance"]).lines().map(str::to_owned).collect();
    assert_eq!(out2, vec![format!("integrated T1 {}", &h2[..12]), "opened T2: w-t2 + w-rev-2".into()]);

    // 3. Subagent review opens only executor.
    let t3 = tempfile::tempdir().unwrap();
    let (d3, r3, e3, l3) = start(t3.path(), AdvOpts { par: "sequencial", rows: one_none, revisao: "subagente", contract: CONTRACT, ..Default::default() });
    let e3 = with_molds(t3.path(), &e3);
    assert_eq!(run_orq_ok(&e3, &["advance"]).trim(), "opened T1: w-t1 + subagente");
    let opened3: Vec<String> = sent_lines(&l3).into_iter().filter(|m| m.starts_with("--new ")).map(|m| m.split_whitespace().nth(1).unwrap().to_owned()).collect();
    assert_eq!(opened3, vec!["w-t1"]);
    assert!(!d3.join("kickoffs/task1-revisor.md").exists());
    let kick3 = std::fs::read_to_string(d3.join("kickoffs/task1-executor.md")).unwrap();
    assert!(kick3.contains("rev=subagente") && kick3.contains("br=main "));
    assert!(kick3.ends_with(&format!("base={}\n- none", git(&r3, &["rev-parse", "HEAD"]))));

    // 4. Born on wrong model fails once and is not retried.
    let t4 = tempfile::tempdir().unwrap();
    let root4 = t4.path().canonicalize().unwrap();
    let (d4, _, e4, l4) = start(&root4, AdvOpts { par: "sequencial", rows: one_none, contract: CONTRACT, ..Default::default() });
    let e4 = with_env(&with_molds(&root4, &e4), &[("FAKE_BORN_MODEL", "sonnet")]);
    assert_eq!(
        run_orq_ok(&e4, &["advance"]).trim(),
        format!(
            "failed open T1: born wrong: w-t1: born on model sonnet, row says opus[1m]. \
Left behind (finish or clean by hand): session w-t1 in {}; task_inicio NOT recorded; no kick-off written",
            root4.join("repo").display()
        )
    );
    run_orq_ok(&e4, &["advance"]);
    assert_eq!(sent_lines(&l4).iter().filter(|m| m.starts_with("--new ")).count(), 1);
    assert!(!events(&d4).iter().any(|x| x["tipo"] == "task_inicio"));
    assert_eq!(sent_lines(&l4).iter().filter(|m| m.contains("orq advance failed at open T1")).count(), 1);

    // 5. Accented session pattern normalized to backend name.
    let t5 = tempfile::tempdir().unwrap();
    let contract5 = CONTRACT.replace("w-rev-*", "revisão-t*");
    let (d5, _, e5, l5) = start(t5.path(), AdvOpts { par: "sequencial", rows: one_none, contract: &contract5, ..Default::default() });
    let e5 = with_molds(t5.path(), &e5);
    assert_eq!(run_orq_ok(&e5, &["advance"]).trim(), "opened T1: w-t1 + revisao-t1");
    let opened5: Vec<String> = sent_lines(&l5).into_iter().filter(|m| m.starts_with("--new ")).map(|m| m.split_whitespace().nth(1).unwrap().to_owned()).collect();
    assert_eq!(opened5, vec!["w-t1", "revisao-t1"]);
    assert!(sent_lines(&l5).iter().any(|m| m.starts_with("revisao-t1 [painel: orquestrador g1] REVISOR T1")));
    assert_eq!(events(&d5).iter().filter(|x| x["tipo"] == "task_inicio").map(|x| x["par"].as_str().unwrap()).collect::<Vec<_>>(), vec!["revisao-t1"]);

    // 6. Task whose opening failed still holds its Paralelo slot.
    let t6 = tempfile::tempdir().unwrap();
    let (d6, _, e6, _) = start(t6.path(), AdvOpts { contract: CONTRACT, ..Default::default() });
    let e6 = with_molds(t6.path(), &e6);
    let plan6 = t6.path().join("plan.orq.md");
    let mut f = std::fs::OpenOptions::new().append(true).open(&plan6).unwrap();
    writeln!(f, "| 3 | third | §3 | `c.txt` | `true` | 1 | low | — |").unwrap();
    let mut ef = std::fs::OpenOptions::new().append(true).open(d6.join("eventos.jsonl")).unwrap();
    writeln!(ef, "{}", json!({"ts": "2026-09-28T10:00:00-03:00", "tipo": "advance_falhou", "passo": "open", "task": 1, "motivo": "x"})).unwrap();
    assert_eq!(run_orq_ok(&e6, &["advance"]).trim(), "opened T2: w-t2 + w-rev-2");
}

#[test]
fn advance_final_review_batches_detach_spawn_failure_and_panel_flag() {
    let one_none = "| 1 | first | §1 | `a.txt` | `true` | 1 | low | — |\n";
    let one_rot = "| 1 | first | §1 | `a.txt` | `true` | 1 | low | r1.md |\n";

    // 1. Last task integrated wakes arbiter once; a later integration wakes again.
    let t1 = tempfile::tempdir().unwrap();
    let (d1, r1, e1, l1) = start(t1.path(), AdvOpts { par: "sequencial", rows: one_none, ..Default::default() });
    started(&e1, &[1]);
    close_task(&d1, 1, &git(&r1, &["rev-parse", "HEAD"]), "2026-09-28T10:00:00-03:00");
    assert_eq!(run_orq_ok(&e1, &["advance"]).lines().last().unwrap(), "all integrated: arbiter woken for the final review");
    run_orq_ok(&e1, &["advance"]);
    assert_eq!(events(&d1).iter().filter(|x| x["tipo"] == "tudo_integrado").count(), 1);
    assert_eq!(sent_lines(&l1).iter().filter(|m| m.contains("Every Task of the plan is integrated")).count(), 1);

    // Later integration: rewind earlier events' ts (second precision, no sleep needed!).
    let rewound: String = events(&d1)
        .into_iter()
        .map(|mut ev| {
            ev["ts"] = json!("2026-09-28T10:01:00-03:00");
            format!("{ev}\n")
        })
        .collect();
    std::fs::write(d1.join("eventos.jsonl"), rewound).unwrap();
    std::fs::write(r1.join("a.txt"), "fixed\n").unwrap();
    git(&r1, &["commit", "-qam", "fix after the final review"]);
    close_task(&d1, 1, &git(&r1, &["rev-parse", "HEAD"]), "2026-09-28T10:02:00-03:00");
    assert_eq!(run_orq_ok(&e1, &["advance"]).lines().last().unwrap(), "all integrated: arbiter woken for the final review");
    run_orq_ok(&e1, &["advance"]);
    let seq: Vec<String> = events(&d1)
        .iter()
        .filter(|x| matches!(x["tipo"].as_str(), Some("integrada" | "tudo_integrado")))
        .map(|x| x["tipo"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(seq, vec!["integrada", "tudo_integrado", "integrada", "tudo_integrado"]);
    assert_eq!(sent_lines(&l1).iter().filter(|m| m.contains("Every Task of the plan is integrated")).count(), 2);

    // 2. Full proof batch announced once integrated; failed batch wake leaves queue pending.
    let t2 = tempfile::tempdir().unwrap();
    let root2 = t2.path().canonicalize().unwrap();
    let (d2, r2, e2, l2) = start(&root2, AdvOpts { par: "sequencial", rows: one_rot, prova: "lote(1)", ..Default::default() });
    started(&e2, &[1]);
    let h2 = git(&r2, &["rev-parse", "HEAD"]);
    close_now(&d2, 1, &h2);
    std::fs::write(d2.join("prova-fila.jsonl"), format!("{}\n", json!({"ts": "2026-09-28T10:00:00-03:00", "task": 1, "roteiro": "r1.md", "hash": h2}))).unwrap();
    let out2: Vec<String> = run_orq_ok(&e2, &["advance"]).lines().map(str::to_owned).collect();
    assert_eq!(out2[1], format!("batch: lote 1: T1 {} {}", root2.join("r1.md").display(), &h2[..12]));
    assert_eq!(read_jsonl(&d2.join("prova-lotes.jsonl"))[0]["tasks"], json!([1]));
    assert!(sent_lines(&l2).iter().any(|m| m.contains("[painel: orquestrador g1] [decisao] Proof batch ready — lote 1: T1")));

    let t2b = tempfile::tempdir().unwrap();
    let (d2b, r2b, e2b, _) = start(t2b.path(), AdvOpts { par: "sequencial", rows: one_rot, prova: "lote(1)", ..Default::default() });
    started(&e2b, &[1]);
    let h2b = git(&r2b, &["rev-parse", "HEAD"]);
    close_now(&d2b, 1, &h2b);
    std::fs::write(d2b.join("prova-fila.jsonl"), format!("{}\n", json!({"ts": "2026-09-28T10:00:00-03:00", "task": 1, "roteiro": "r1.md", "hash": h2b}))).unwrap();
    run_orq_ok(&with_env(&e2b, &[("FAKE_FAIL", "arb")]), &["advance"]);
    assert!(!d2b.join("prova-lotes.jsonl").exists());
    assert_eq!(read_jsonl(&d2b.join("prova-fila.jsonl"))[0]["task"], 1);

    // 3. Final review wake failures: 1x retries, 2x then ok succeeds once, 3x becomes advance_falhou.
    let t3 = tempfile::tempdir().unwrap();
    let (d3, r3, e3, _) = start(t3.path(), AdvOpts { par: "sequencial", rows: one_none, ..Default::default() });
    started(&e3, &[1]);
    close_now(&d3, 1, &git(&r3, &["rev-parse", "HEAD"]));
    let e3_fail = with_env(&e3, &[("FAKE_FAIL", "arb")]);
    run_orq_ok(&e3_fail, &["advance"]);
    assert!(!events(&d3).iter().any(|x| x["tipo"] == "tudo_integrado" || x["tipo"] == "advance_falhou"));
    run_orq_ok(&e3_fail, &["advance"]);
    assert_eq!(run_orq_ok(&e3, &["advance"]).lines().last().unwrap(), "all integrated: arbiter woken for the final review");
    run_orq_ok(&e3, &["advance"]);
    assert_eq!(events(&d3).iter().filter(|x| x["tipo"] == "tudo_integrado").count(), 1);
    assert!(!events(&d3).iter().any(|x| x["tipo"] == "advance_falhou"));
    assert_eq!(sent_lines(&t3.path().join("sent.log.painel")), vec!["arb"]);

    let t3b = tempfile::tempdir().unwrap();
    let (d3b, r3b, e3b, _) = start(t3b.path(), AdvOpts { par: "sequencial", rows: one_none, ..Default::default() });
    started(&e3b, &[1]);
    close_now(&d3b, 1, &git(&r3b, &["rev-parse", "HEAD"]));
    let e3b_fail = with_env(&e3b, &[("FAKE_FAIL", "arb")]);
    for _ in 0..4 {
        run_orq_ok(&e3b_fail, &["advance"]);
    }
    assert_eq!(events(&d3b).iter().filter(|x| x["tipo"] == "advance_falhou").map(|x| x["passo"].as_str().unwrap()).collect::<Vec<_>>(), vec!["final"]);
    assert!(!events(&d3b).iter().any(|x| x["tipo"] == "tudo_integrado"));

    // 4. Only orchestrator sends as panel notice.
    let t4 = tempfile::tempdir().unwrap();
    let (d4, _, e4, l4) = start(t4.path(), AdvOpts::default());
    started(&e4, &[1, 2]);
    run_orq_ok(&e4, &["notify", "[decisao] waiting for the arbiter"]);
    close_now(&d4, 1, &"deadbeef".repeat(5));
    run_orq_ok(&e4, &["advance"]);
    assert_eq!(sent_lines(&l4).iter().filter(|m| m.starts_with("arb ")).count(), 2);
    assert_eq!(sent_lines(&t4.path().join("sent.log.painel")), vec!["arb"]);

    // 5. Auto commit spawns detached advance instead of waking arbiter; non-auto wakes arbiter.
    let t5 = tempfile::tempdir().unwrap();
    let (d5, r5, e5, l5) = start(t5.path(), AdvOpts { par: "sequencial", rows: one_none, ..Default::default() });
    commit_task_1(&r5, &e5);
    assert!(
        wait_until(|| events(&d5).iter().any(|x| x["tipo"] == "integrada")),
        "advance não integrou: {:?}",
        std::fs::read_to_string(d5.join("advance.log")).ok()
    );
    assert!(!sent_lines(&l5).iter().any(|m| m.contains("Release the next ready Task")));
    assert!(std::fs::read_to_string(d5.join("registro.md")).unwrap().contains("orq advance started"));

    let t6 = tempfile::tempdir().unwrap();
    let (d6, r6, e6, l6) = start(t6.path(), AdvOpts { par: "sequencial", rows: one_none, ..Default::default() });
    let mut cfg6 = read_json(&d6.join("orq.json"));
    cfg6.as_object_mut().unwrap().remove("auto");
    std::fs::write(d6.join("orq.json"), cfg6.to_string()).unwrap();
    commit_task_1(&r6, &e6);
    assert!(sent_lines(&l6).iter().any(|m| m.starts_with("arb [decisao] Task 1 closed and checked") && m.ends_with("Release the next ready Task(s).")));
    assert_eq!(run_orq_ok(&e6, &["advance", "--detach"]), "");
    assert!(!d6.join("advance.log").exists() && !d6.join("advance.lock").exists());

    // 6. Spawn failure is journaled cleanly without traceback and wakes arbiter each time.
    let t7 = tempfile::tempdir().unwrap();
    let (d7, r7, e7, l7) = start(t7.path(), AdvOpts { par: "sequencial", rows: one_none, ..Default::default() });
    std::fs::create_dir_all(d7.join("advance.log")).unwrap();
    run_orq_ok(&e7, &["event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex1", "--par", "rev1"]);
    let h7 = freeze_stash(&r7, "a.txt", "x\n");
    let ev7 = run_orq(&e7, &["event", "entrega", "--task", "1", "--rodada", "1", "--commit", &h7]);
    assert_eq!((ev7.code, ev7.stdout.as_str()), (0, "ok\n"));
    assert!(!ev7.stderr.contains("Traceback") && ev7.stderr.contains("orq advance"));
    let v7 = run_orq(&e7, &["event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev1"]);
    assert_eq!((v7.code, v7.stdout.as_str()), (0, "ok\n"));
    assert!(!v7.stderr.contains("Traceback"));
    assert!(sent_lines(&l7).iter().any(|m| m.starts_with("ex1 APROVA Task 1")));
    git(&r7, &["commit", "-qm", "t1"]);
    let head7 = git(&r7, &["rev-parse", "HEAD"]);
    let c7 = run_orq(&e7, &["commit", "--task", "1", "--hash", &head7]);
    assert_eq!((c7.code, c7.stdout.as_str()), (0, "ok\n"));
    assert!(!c7.stderr.contains("Traceback") && c7.stderr.contains("orq advance"));
    let reg7 = std::fs::read_to_string(d7.join("registro.md")).unwrap();
    assert!(!reg7.contains("orq advance started") && reg7.contains("commit T1: orq advance not started"));
    let woke7 = sent_lines(&l7).iter().filter(|m| m.starts_with("arb [painel: orquestrador g1] [decisao]") && m.contains("orq advance did not start")).count();
    assert_eq!(woke7, 3);
    let tl_fail7 = timeline_lines(&d7).iter().filter(|x| x["kind"] == "failed" && x["text"].as_str().unwrap().contains("orq advance")).count();
    assert_eq!(tl_fail7, 3);
}
