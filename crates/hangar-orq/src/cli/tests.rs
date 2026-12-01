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
fn router_routes_every_ported_subcommand() {
    let router = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills/orquestrar/scripts/orq"),
    )
    .expect("o roteador mora em skills/orquestrar/scripts/orq");
    let line = router
        .lines()
        .find(|l| l.trim_start().starts_with("readiness|"))
        .expect("a linha do case com os subcomandos portados");
    let routed: Vec<&str> = line.trim().trim_end_matches(')').split('|').collect();
    assert_eq!(routed, PORTED);
}

#[test]
fn usage_errors_exit_2_with_the_orq_prefix() {
    let missing = report(&[]);
    assert_eq!(missing.code, 2);
    assert!(missing.err.ends_with("orq: error: the following arguments are required: command\n"), "{}", missing.err);
    let unknown = report(&["--dir", "/x", "nada"]);
    assert_eq!(unknown.code, 2);
    assert!(unknown.err.contains("orq: error: argument command: invalid choice: 'nada'"));
    let not_yet = report(&["notify", "x"]);
    assert_eq!((not_yet.code, not_yet.err.starts_with("orq: notify ainda roda no orq.py")), (2, true));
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
    assert_eq!(call(&["--dir", "/r", "podar", "--check"]), ["podar", "/r", "--check"]);
    assert_eq!(call(&["--dir", "/r", "prune-archive", "--apply", "--receipt"]), ["prune-archive", "/r", "--apply", "--receipt"]);
    assert_eq!(call(&["--dir=/r", "proof", "--", "cargo", "--dir", "x"]), ["proof", "/r", "--", "cargo", "--dir", "x"]);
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
    let projeto = "## Projeto\nChecagens: `git diff --quiet HEAD -- a.txt || true`\nIntegração: —\nProva: por-task\nParalelo: até 2\nRevisão: sessão\nCorreção pelo revisor: até 0 linhas\n";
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
