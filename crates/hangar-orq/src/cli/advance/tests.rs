use std::path::{Path, PathBuf};

use serde_json::json;

use super::merge::{additive_files, prove_additive};
use super::open::{model_matches, open_flags, role_row, session_name};
use super::*;

#[test]
fn the_union_proof_refuses_a_changed_value_and_a_lost_line() {
    assert!(prove_additive("m.json", b"", br#"{"a": "1"}"#, br#"{"a": "2"}"#, br#"{"a": "1", "a": "2"}"#).is_some());
    assert!(prove_additive("m.txt", b"x\n", b"x\ny\n", b"x\nz\n", b"x\ny\n").is_some());
    assert_eq!(prove_additive("m.json", b"{}", br#"{"a": "1"}"#, br#"{"b": "2"}"#, br#"{"a": "1", "b": "2"}"#), None);
    assert_eq!(prove_additive("m.txt", b"a\nb\n", b"a\nX\nb\n", b"a\nY\nb\n", b"a\nX\nY\nb\n"), None);
}

#[test]
fn the_union_proof_refuses_an_old_line_kept_beside_its_edit() {
    // ours trocou X por X2, theirs inseriu Y depois de X: a união mantém o X que ours tirou.
    let why = prove_additive("m.txt", b"a\nX\nb\n", b"a\nX2\nb\n", b"a\nX\nY\nb\n", b"a\nX2\nX\nY\nb\n");
    assert_eq!(why.as_deref(), Some("m.txt: the union holds 1 line(s) too many and misses 0"));
    // Chave que um lado apagou não volta pela cópia do outro.
    let why = prove_additive(
        "m.json",
        br#"{"a": 1, "z": 1}"#,
        br#"{"a": 1, "b": 1}"#,
        br#"{"a": 1, "c": 1, "z": 1}"#,
        br#"{"a": 1, "b": 1, "c": 1, "z": 1}"#,
    );
    assert_eq!(why.as_deref(), Some("m.json: keys ['z'] differ from both sides' changes"));
    assert_eq!(prove_additive("m.json", b"", b"[]", b"{}", b"{}").as_deref(), Some("m.json: not a JSON object"));
    assert!(prove_additive("m.json", b"", b"{}", b"{}", b"{,").unwrap().starts_with("m.json: the union is not valid JSON ("));
}

#[test]
fn additive_globs_come_from_the_project_section() {
    let plan = "## Projeto\nChecagens: —\nAditivos: `messages/*.json` `docs/novidades/*`\n\n## Tasks\nAditivos: `x`\n";
    assert_eq!(additive_files(plan), ["messages/*.json", "docs/novidades/*"]);
    assert!(additive_files("## Projeto\nChecagens: —\n").is_empty());
}

fn rows(table: &[(&str, &str, &str)]) -> Vec<Value> {
    table.iter().map(|(papel, vez, sessao)| json!({"papel": papel, "vez": vez, "sessao": sessao})).collect()
}

#[test]
fn role_rows_rotate_by_number_or_follow_the_risk() {
    let n = |k: i32| Integer(k.into());
    let numbered = rows(&[("executor", "1", "a"), ("**Executor**", "2", "b"), ("revisor", "", "r")]);
    let picked: Vec<Value> = [1, 2, 3].iter().map(|k| role_row(&numbered, "executor", &n(*k), "").unwrap()["sessao"].clone()).collect();
    assert_eq!(picked, [json!("a"), json!("b"), json!("a")]);
    assert_eq!(role_row(&numbered, "revisor", &n(7), "").unwrap()["sessao"], json!("r"));
    let by_risk = rows(&[("executor", "low", "a"), ("executor", "high", "b")]);
    assert_eq!(role_row(&by_risk, "executor", &n(5), "high").unwrap()["sessao"], json!("b"));
    let Err(Failure::Orq(why)) = role_row(&by_risk, "executor", &n(5), "") else { panic!("sem Risk não há linha") };
    assert_eq!(why, "cannot pick the executor row for Task 5 (vez ['low', 'high'], Risk none)");
    assert!(matches!(role_row(&by_risk, "revisor", &n(1), ""), Err(Failure::Orq(m)) if m == "no 'revisor' row in ## Quem é quem"));
}

#[test]
fn session_names_are_the_ones_the_backend_gives() {
    assert_eq!(session_name("w-t*", "4").unwrap(), "w-t4");
    assert_eq!(session_name("w-review", "4").unwrap(), "w-review-t4");
    assert_eq!(session_name("revisão-t*", "4").unwrap(), "revisao-t4");
    assert_eq!(session_name("rev x", "4").unwrap(), "rev-x-t4");
    assert!(session_name("", "4").is_err());
}

#[test]
fn open_flags_keep_the_read_only_protection_and_the_abertura_last() {
    let flags = |row: Value, read_only: bool, jev: bool| open_flags(&row, read_only, jev).unwrap();
    assert_eq!(flags(json!({"provider": "claude"}), false, false), ["--provider", "claude"]);
    assert_eq!(flags(json!({"provider": "claude"}), true, false), ["--provider", "claude", "--read-only", "--terminal"]);
    assert_eq!(flags(json!({"provider": "claude", "abertura": "--terminal"}), false, false), ["--provider", "claude", "--terminal"]);
    assert_eq!(flags(json!({"provider": "claude", "abertura": "--headless"}), false, false), ["--provider", "claude", "--headless"]);
    assert_eq!(
        flags(json!({"provider": "Codex", "conta": "openai-codex", "modelo": "gpt-6-sol", "esforco": "high", "abertura": "--headless"}), false, true),
        ["--provider", "codex", "--conta", "openai-codex", "--model", "gpt-6-sol", "--effort", "high", "--jev", "--headless"]
    );
    assert_eq!(
        flags(json!({"provider": "kimi", "conta": "x", "esforco": "high", "abertura": "--sem-jev"}), false, true),
        ["--provider", "kimi", "--sem-jev"]
    );
    for (abertura, read_only) in [("--headless", true), ("--headless --read-only", false)] {
        let row = json!({"provider": "claude", "sessao": "rev-t*", "abertura": abertura});
        let Err(Failure::Orq(why)) = open_flags(&row, read_only, false) else { panic!("{abertura}: recusa esperada") };
        assert!(why.contains("read-only session cannot open with --headless"), "{why}");
    }
}

#[test]
fn a_model_matches_by_its_base_name_on_either_side() {
    assert!(model_matches("opus[1m]", Some("claude-opus-5-5")));
    assert!(model_matches("opus[1m]", Some("opus")));
    assert!(model_matches("gpt-6-sol", Some("gpt-6-sol")));
    assert!(!model_matches("opus[1m]", Some("sonnet")));
    assert!(!model_matches("opus", None));
    assert!(!model_matches("opus", Some("")));
}

#[test]
fn a_held_lock_leaves_a_mark_and_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let held = fs::OpenOptions::new().create(true).write(true).truncate(false).open(dir.path().join("advance.lock")).unwrap();
    held.try_lock().unwrap();
    assert!(passes(dir.path(), &json!({"auto": true})).unwrap().is_empty());
    // Quem segura a trava roda mais uma passada por esta marca.
    assert!(dir.path().join("advance.again").exists());
}

#[test]
fn a_failed_wake_retries_twice_then_counts_as_failed() {
    let dir = tempfile::tempdir().unwrap();
    assert!(send_retry(dir.path(), "final").unwrap());
    assert!(send_retry(dir.path(), "final").unwrap());
    assert!(!send_retry(dir.path(), "final").unwrap());
    assert!(!dir.path().join("send-tries-final").exists());
    assert!(send_retry(dir.path(), "final").unwrap());
    forget_tries(dir.path(), "final").map_err(|e| e.message().to_owned()).unwrap();
    assert!(!dir.path().join("send-tries-final").exists());
}

#[test]
fn a_failure_counts_for_its_step_and_task_since_the_last_close() {
    let evs = [
        json!({"ts": "2026-12-01T10:00:00-03:00", "tipo": "advance_falhou", "passo": "open", "task": 2, "motivo": "x"}),
        json!({"ts": "2026-12-01T10:00:00-03:00", "tipo": "advance_falhou", "passo": "final", "motivo": "x"}),
    ];
    assert!(failed_since(&evs, "open", &json!(2), &Value::Null));
    assert!(!failed_since(&evs, "open", &Value::Null, &Value::Null));
    assert!(failed_since(&evs, "final", &Value::Null, &json!("2026-12-01T09:59:59-03:00")));
    assert!(!failed_since(&evs, "final", &Value::Null, &json!("2026-12-01T10:00:01-03:00")));
}

#[test]
fn a_notice_is_written_once_per_episode() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("orq.json"), json!({"arbiter": "arb", "auto": true}).to_string()).unwrap();
    for text in ["espera a árvore limpa", "espera a árvore limpa", "outra", "espera a árvore limpa"] {
        notice_once(dir.path(), text, &Value::Null).unwrap();
    }
    let lines = fs::read_to_string(crate::runs::timeline_path(dir.path())).unwrap();
    assert_eq!(lines.lines().count(), 3, "{lines}");
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(repo).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// Uma execução auto com o repositório em `main` e duas Tasks de worktree que mexem no mesmo
/// arquivo aditivo; a `Integração:` roda em sh e em cmd.
struct Run {
    _root: tempfile::TempDir,
    repo: PathBuf,
    d: PathBuf,
}

fn auto_run() -> Run {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    fs::create_dir_all(repo.join("messages")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@t"]);
    git(&repo, &["config", "user.name", "t"]);
    // Hooks globais da máquina ficam fora do teste.
    git(&repo, &["config", "core.hooksPath", repo.join(".git").join("hooks").to_str().unwrap()]);
    fs::write(repo.join("a.txt"), "1\n").unwrap();
    fs::write(repo.join("messages").join("pt.json"), "{\n  \"a\": \"A\",\n  \"z\": \"Z\"\n}\n").unwrap();
    git(&repo, &["add", "a.txt", "messages/pt.json"]);
    git(&repo, &["commit", "-qm", "base"]);
    let plan = root.path().join("plan.orq.md");
    let tasks = "| # | What it is | Files | Verification | Wave | Roteiro |\n|---|---|---|---|---|---|\n| 1 | a | `messages/pt.json` | `true` | 1 | — |\n| 2 | b | `messages/pt.json` | `true` | 1 | — |\n";
    let projeto = "## Projeto\nChecagens: —\nIntegração: `git rev-parse HEAD`\nProva: por-task\nParalelo: até 2\nRevisão: sessão\nCorreção pelo revisor: até 0 linhas\nAditivos: `messages/*.json`\n";
    fs::write(&plan, format!("# P\n\n{projeto}\n## Tasks\n{tasks}")).unwrap();
    let d = root.path().join("run");
    fs::create_dir(&d).unwrap();
    let config = json!({"arbiter": "arb", "repo": repo, "contract": root.path().join("regras.md"), "plan": plan, "auto": true});
    fs::write(d.join("orq.json"), config.to_string()).unwrap();
    Run { _root: root, repo, d }
}

fn branch_commit(repo: &Path, name: &str, content: &str) -> String {
    git(repo, &["checkout", "-q", "-b", name, "main"]);
    fs::write(repo.join("messages").join("pt.json"), content).unwrap();
    git(repo, &["add", "messages/pt.json"]);
    git(repo, &["commit", "-qm", name]);
    let hash = git(repo, &["rev-parse", "HEAD"]);
    git(repo, &["checkout", "-q", "main"]);
    hash
}

fn close(d: &Path, task: i32, hash: &str) {
    run::append_line(&d.join("closed.jsonl"), &json!({"ts": run::now(), "task": task, "hash": hash}).to_string()).unwrap();
}

fn kinds(d: &Path) -> Vec<String> {
    run::events(d).unwrap().iter().map(|e| crate::kind(e).to_owned()).collect()
}

#[test]
fn worktree_tasks_merge_no_ff_and_an_additive_conflict_is_a_proven_union() {
    let run = auto_run();
    let h1 = branch_commit(&run.repo, "main-t1", "{\n  \"a\": \"A\",\n  \"b\": \"B\",\n  \"z\": \"Z\"\n}\n");
    let h2 = branch_commit(&run.repo, "main-t2", "{\n  \"a\": \"A\",\n  \"c\": \"C\",\n  \"z\": \"Z\"\n}\n");
    close(&run.d, 1, &h1);
    close(&run.d, 2, &h2);
    let config = run::config(&run.d).unwrap();
    let mut acts = Vec::new();
    assert!(integrate::integrate_all(&run.d, &config, &mut acts).unwrap(), "{acts:?}");
    let head = git(&run.repo, &["rev-parse", "HEAD"]);
    assert_eq!(acts.len(), 2, "{acts:?}");
    assert!(acts[0].starts_with("integrated T1 ") && acts[1] == format!("integrated T2 {}", &head[..12]), "{acts:?}");
    let merged: Value = serde_json::from_str(&fs::read_to_string(run.repo.join("messages").join("pt.json")).unwrap()).unwrap();
    assert_eq!(merged, json!({"a": "A", "b": "B", "c": "C", "z": "Z"}));
    assert_eq!(git(&run.repo, &["status", "--porcelain"]), "");
    // Merge --no-ff do commit conferido: o segundo pai é ele.
    assert_eq!(git(&run.repo, &["rev-parse", "HEAD^2"]), h2);
    assert_eq!(kinds(&run.d), ["integrada", "integrada"]);
    let journal = fs::read_to_string(run.d.join("registro.md")).unwrap();
    assert!(journal.contains("T2: additive conflict in messages/pt.json resolved by union, proven by content"), "{journal}");
    let mut again = Vec::new();
    assert!(integrate::integrate_all(&run.d, &config, &mut again).unwrap());
    assert!(again.is_empty() && git(&run.repo, &["rev-parse", "HEAD"]) == head, "{again:?}");
}

#[test]
fn a_dirty_main_line_waits_without_an_event() {
    let run = auto_run();
    close(&run.d, 1, &branch_commit(&run.repo, "main-t1", "{}\n"));
    fs::write(run.repo.join("a.txt"), "suja\n").unwrap();
    let config = run::config(&run.d).unwrap();
    let mut acts = Vec::new();
    assert!(!integrate::integrate_all(&run.d, &config, &mut acts).unwrap());
    assert!(acts.is_empty() && kinds(&run.d).is_empty(), "{acts:?}");
    let timeline = fs::read_to_string(crate::runs::timeline_path(&run.d)).unwrap();
    assert!(timeline.contains("a integração espera a árvore limpa"), "{timeline}");
}

#[cfg(unix)]
#[test]
fn a_merge_that_hangs_is_killed_and_never_left_half_done() {
    use std::os::unix::fs::PermissionsExt;
    let run = auto_run();
    let hash = branch_commit(&run.repo, "main-t1", "{}\n");
    let hook = run.repo.join(".git").join("hooks").join("pre-merge-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    // O neto do hook segura a saída: só matar o grupo inteiro solta a espera.
    fs::write(&hook, "#!/bin/sh\n(sleep 60) &\nsleep 60\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let failure = merge::merge(&run.d, run.repo.to_str().unwrap(), &Integer(1.into()), &hash, std::time::Duration::from_secs(1));
    let Err(Failure::Orq(why)) = failure else { panic!("esperava o prazo estourado") };
    assert!(why.contains("timed out"), "{why}");
    assert!(!run.repo.join(".git").join("MERGE_HEAD").exists());
    assert_eq!(git(&run.repo, &["status", "--porcelain"]), "");
}

/// Execução auto cujo registro é uma pasta: o aviso ao árbitro para no registro, antes de chamar o
/// hangar-send de verdade.
fn crashing_run(repo: &Path) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("orq.json"), json!({"arbiter": "arb", "repo": repo, "auto": true}).to_string()).unwrap();
    fs::create_dir(dir.path().join("registro.md")).unwrap();
    dir
}

/// `[passo, task]` de cada `advance_falhou`.
fn failures(d: &Path) -> Vec<Value> {
    run::events(d)
        .unwrap()
        .into_iter()
        .filter(|e| crate::kind(e) == "advance_falhou")
        .map(|e| json!([e["passo"], e.get("task").cloned().unwrap_or(Value::Null)]))
        .collect()
}

#[test]
fn a_crashing_pass_is_reported_once_and_held_until_a_newer_close() {
    let gone = tempfile::tempdir().unwrap();
    let dir = crashing_run(&gone.path().join("nada"));
    let d = dir.path();
    let cfg = run::config(d).unwrap();
    let first = passes(d, &cfg).unwrap();
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(first[0].starts_with("failed advance: OrqError: git branch --show-current"), "{first:?}");
    // O árbitro soube que ela não se repete: a passada seguinte nem roda.
    assert!(passes(d, &cfg).unwrap().is_empty());
    assert_eq!(failures(d), [json!(["advance", null])]);
    let newer = json!({"ts": "2999-01-01T00:00:00+00:00", "task": 1, "hash": "abc"});
    run::append_line(&d.join("closed.jsonl"), &newer.to_string()).unwrap();
    assert_eq!(passes(d, &cfg).unwrap().len(), 1);
    assert_eq!(failures(d).len(), 2);
}

#[test]
fn a_crash_outside_the_step_itself_is_still_a_failed_pass() {
    let repo = tempfile::tempdir().unwrap();
    let dir = crashing_run(repo.path());
    fs::create_dir(dir.path().join("closed.jsonl")).unwrap();
    let acts = passes(dir.path(), &run::config(dir.path()).unwrap()).unwrap();
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert!(acts[0].starts_with("failed advance: "), "{acts:?}");
    assert_eq!(failures(dir.path()), [json!(["advance", null])]);
}

#[test]
fn a_crash_before_the_pass_is_reported_by_the_command() {
    let repo = tempfile::tempdir().unwrap();
    let dir = crashing_run(repo.path());
    fs::create_dir(dir.path().join("advance.lock")).unwrap();
    let none: [String; 0] = [];
    let parsed = crate::cli::args::parse(&none, &[crate::cli::args::Opt::Flag("detach")], Some(&[])).unwrap().unwrap();
    let report = advance(Some(dir.path().to_str().unwrap()), &parsed).unwrap();
    assert_eq!(report.code, 1, "{}{}", report.out, report.err);
    assert!(report.out.starts_with("failed advance: Error: "), "{}", report.out);
    assert_eq!(failures(dir.path()), [json!(["advance", null])]);
}

/// A abertura leva `--jev` quando a tela do Jev gravou a chave no runtime-config da conta; o
/// `open_task` decide por `!jev::config(true).key.is_empty()`.
#[test]
fn the_jev_key_the_settings_screen_wrote_opens_with_jev() {
    let home = tempfile::tempdir().unwrap();
    let account = home.path().join("cfg");
    fs::create_dir(&account).unwrap();
    fs::write(account.join("runtime-config.json"), r#"{"jev_api_key": "k"}"#).unwrap();
    let with_jev = !crate::cli::jev::config_in(home.path(), Some(account), true, |_| None).key.is_empty();
    let flags = open_flags(&json!({"provider": "claude"}), false, with_jev).unwrap();
    assert!(flags.iter().any(|f| f == "--jev"), "{flags:?}");
}
