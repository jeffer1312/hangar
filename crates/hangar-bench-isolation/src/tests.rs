use std::path::{Path, PathBuf};

use super::*;

fn request(root: &Path, hide: Vec<PathBuf>) -> Request {
    Request { copy: root.join("work/run/e1/agent"), scratch: root.join("work/run/e1/scratch"), history: root.join("bench/runs/run/exec/e1/harness"), hide }
}

fn after(argv: &[String], pair: [&str; 2]) -> usize {
    argv.windows(2).position(|window| window[0] == pair[0] && window[1] == pair[1]).unwrap_or_else(|| panic!("{pair:?} em {argv:?}"))
}

#[test]
fn request_refuses_a_relative_path_and_a_hidden_folder_over_home() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("x");
    let home = base.join("home/u");
    assert_eq!(request(&root, vec![base.join("suite")]).check(&home), Ok(()));
    let relative = Request { copy: PathBuf::from("agent"), ..request(&root, Vec::new()) };
    assert!(relative.check(&home).unwrap_err().contains("bench_isolation.copy"));
    let over_home = request(&root, vec![base.join("home")]);
    assert!(over_home.check(&home).unwrap_err().contains("cobre a pasta do usuário"));
    let parsed: Request = serde_json::from_value(serde_json::json!({"copy": "/a", "scratch": "/b", "history": "/c"})).unwrap();
    assert!(parsed.hide.is_empty());
    assert!(serde_json::from_value::<Request>(serde_json::json!({"copy": "/a", "scratch": "/b", "history": "/c", "x": 1})).is_err());
}

#[test]
fn bwrap_hides_folders_and_files_and_gives_back_the_copy_inside_a_hidden_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for sub in ["work/run/e1/agent", "work/run/e2/agent", "suite/cases", "claude/projects/own"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    std::fs::write(root.join("claude/history.jsonl"), "x").unwrap();
    std::os::unix::fs::symlink(root.join("suite"), root.join("suite-link")).unwrap();
    let mut envelope = Envelope::new(request(&root, vec![root.join("work"), root.join("suite-link"), root.join("work/run"), root.join("missing")]));
    envelope.hide_history = vec![root.join("claude/projects"), root.join("claude/history.jsonl")];
    envelope.keep = vec![root.join("claude/projects/own")];
    envelope.env = vec![("CODEX_HOME".to_owned(), "/e".to_owned())];
    let program = ["claude".to_owned(), "-p".to_owned()];
    let argv = wrap(Mechanism::Bwrap, &envelope, &program).unwrap();
    let text = |path: PathBuf| path.to_string_lossy().into_owned();

    assert_eq!(argv[0], "bwrap");
    assert!(argv.windows(2).any(|w| w == ["--proc", "/proc"]) && argv.contains(&"--unshare-pid".to_owned()), "processos de fora somem");
    let tmp = after(&argv, ["--bind", &text(root.join("work/run/e1/scratch/tmp"))]);
    assert_eq!(argv[tmp + 2], "/tmp");
    let work = after(&argv, ["--tmpfs", &text(root.join("work"))]);
    after(&argv, ["--tmpfs", &text(root.join("suite"))]);
    assert!(!argv.contains(&text(root.join("work/run"))), "o que já está dentro de outro que some não repete");
    assert!(!argv.contains(&text(root.join("missing"))));
    let target = argv.iter().position(|arg| *arg == text(root.join("claude/history.jsonl"))).unwrap();
    let blank = PathBuf::from(&argv[target - 1]);
    assert!(blank.starts_with(root.join("work/run/e1/scratch/blank")) && argv[target - 2] == "--bind", "arquivo de histórico vira um vazio da execução: {argv:?}");
    assert_eq!(std::fs::read(blank).unwrap(), b"");
    let copy = after(&argv, ["--bind", &text(root.join("work/run/e1/agent"))]);
    assert!(copy > work, "a cópia volta depois da pasta que a cobre");
    let own = after(&argv, ["--bind", &text(root.join("claude/projects/own"))]);
    assert!(own > after(&argv, ["--tmpfs", &text(root.join("claude/projects"))]));
    after(&argv, ["--setenv", "CODEX_HOME"]);
    assert_eq!(&argv[argv.len() - 3..], ["--", "claude", "-p"]);
    assert!(root.join("work/run/e1/scratch/var-tmp").is_dir() && root.join("bench/runs/run/exec/e1/harness").is_dir());
}

#[test]
fn seatbelt_denies_what_hides_and_allows_the_copy_after() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history.jsonl");
    std::fs::write(&file, "").unwrap();
    let profile = seatbelt::profile(&[PathBuf::from("/w"), file.clone(), PathBuf::from("/q\"x")], &[PathBuf::from("/w/e1/agent")]);
    let deny = profile.find("(deny file-read* file-write* (subpath \"/w\")").unwrap();
    let allow = profile.find("(allow file-read* file-write* (subpath \"/w/e1/agent\"))").unwrap();
    assert!(deny < allow, "{profile}");
    assert!(profile.contains(&format!("(literal \"{}\")", file.display())), "{profile}");
    assert!(profile.contains("(subpath \"/q\\\"x\")"), "{profile}");
}

#[test]
fn history_covers_every_harness_account_and_antigravity_only_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for sub in [".claude/projects/-other", ".claude/file-history", ".claude-work/todos", ".codex/sessions/2026", ".codex/skills",
        ".codex-other/archived_sessions", ".gemini/antigravity-cli/conversations", ".antigravity-x/brain", "elsewhere/claude/projects"] {
        std::fs::create_dir_all(home.join(sub)).unwrap();
    }
    std::fs::write(home.join(".claude/history.jsonl"), "").unwrap();
    std::fs::write(home.join(".claude.json"), "{}").unwrap();
    std::fs::write(home.join(".codex/state_5.sqlite"), "").unwrap();
    std::fs::write(home.join(".codex/auth.json"), "").unwrap();
    let configs = [home.join("elsewhere/claude")];
    let found = history(home, &configs, &[], true).unwrap();
    for expected in [".claude/projects", ".claude/file-history", ".claude/history.jsonl", ".claude-work/todos", ".codex/sessions",
        ".codex/state_5.sqlite", ".codex-other/archived_sessions", ".gemini/antigravity-cli/conversations", ".antigravity-x/brain",
        "elsewhere/claude/projects"] {
        assert!(found.contains(&home.join(expected)), "{expected}: {found:?}");
    }
    assert!(!found.iter().any(|path| path.ends_with(".claude.json") || path.ends_with("auth.json") || path.ends_with("skills")), "{found:?}");
    let without = history(home, &[], &[], false).unwrap();
    assert!(!without.iter().any(|path| path.starts_with(home.join(".gemini")) || path.starts_with(home.join(".antigravity-x"))), "{without:?}");
}

#[test]
fn codex_own_home_links_the_account_without_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let account = dir.path().join(".codex");
    for sub in ["sessions/2026", "skills"] {
        std::fs::create_dir_all(account.join(sub)).unwrap();
    }
    for file in ["auth.json", "config.toml", "history.jsonl", "state_5.sqlite", "state_5.sqlite-wal"] {
        std::fs::write(account.join(file), "x").unwrap();
    }
    let own = dir.path().join("bench/e1/codex-home");
    codex_own_home(&account, &own).unwrap();
    assert_eq!(std::fs::read_link(own.join("auth.json")).unwrap(), account.join("auth.json"));
    assert_eq!(std::fs::read_link(own.join("auth.lock")).unwrap(), account.join("auth.lock"), "a trava é a da conta");
    assert!(own.join("skills").symlink_metadata().unwrap().file_type().is_symlink());
    for name in ["sessions", "history.jsonl", "state_5.sqlite", "state_5.sqlite-wal"] {
        assert!(own.join(name).symlink_metadata().is_err(), "{name} não entra na pasta da execução");
    }
    codex_own_home(&account, &own).unwrap();
}

#[test]
fn claude_own_project_is_created_and_real() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("real/projects")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
    let own = claude_own_project(&dir.path().join("link/projects/-w-agent")).unwrap();
    assert_eq!(own, dir.path().canonicalize().unwrap().join("real/projects/-w-agent"));
}

#[test]
fn without_a_blank_folder_over_it_what_claude_reads_back_stays() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for sub in ["c/projects", "c/todos", "c/shell-snapshots", "suite"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    let mut envelope = Envelope::new(request(&root, vec![root.join("suite")]));
    envelope.hide_history = ["c/projects", "c/todos", "c/shell-snapshots"].iter().map(|sub| root.join(sub)).collect();
    assert_eq!(envelope.hidden(true).unwrap().len(), 4);
    assert_eq!(envelope.hidden(false).unwrap(), [root.join("c/projects"), root.join("suite")], "no macOS o Claude relê o que grava");
}
