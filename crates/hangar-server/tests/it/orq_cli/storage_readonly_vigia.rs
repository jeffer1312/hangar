//! Provas CLI de armazenamento (`podar`, `prune-archive`, `proof` com SIGHUP),
//! proteção read-only (`provider-info read-only` + `bwrap`) e `vigia.sh`.
//! Portadas de `backend/tests/{test_orq_storage_cli,test_orq_readonly,test_orq_vigia}.py`.

use super::harness::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// ── test_orq_storage_cli.py ─────────────────────────────────────────────────

fn make_storage_run(home: &Path, name: &str, ended: bool) -> PathBuf {
    let path = home.join(".hangar/orq").join(name);
    std::fs::create_dir_all(path.join("target")).unwrap();
    std::fs::write(path.join("orq.json"), r#"{"arbiter":"arbiter"}"#).unwrap();
    let kind = if ended { "execucao_fim" } else { "execucao_inicio" };
    std::fs::write(path.join("eventos.jsonl"), format!("{}\n", json!({"tipo": kind}))).unwrap();
    std::fs::write(path.join("target/output"), b"build").unwrap();
    std::fs::write(path.join("registro.md"), b"report").unwrap();
    path
}

#[test]
fn storage_cli_podar_prune_archive_and_proof_sighup() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let (mut env, _) = base_env(&home, &home.join(".hangar/orq/finished"));
    env.remove("ORQ_DIR");

    // 1. preview / --check / --apply preserve evidence.
    let path = make_storage_run(&home, "finished", true);
    let ps = path.display().to_string();
    let prev: Value = serde_json::from_str(&run_orq_ok(&env, &["--dir", &ps, "podar"])).unwrap();
    assert_eq!(prev["report"]["paths"], json!(["target"]));
    assert!(path.join("target/output").exists());
    assert_eq!(run_orq(&env, &["--dir", &ps, "podar", "--check"]).code, 1);
    run_orq_ok(&env, &["--dir", &ps, "podar", "--apply"]);
    assert!(!path.join("target").exists());
    assert_eq!(std::fs::read(path.join("registro.md")).unwrap(), b"report");
    assert_eq!(run_orq(&env, &["--dir", &ps, "podar", "--check"]).code, 0);

    // 2. prune-archive --apply --receipt cleans old runs and records skips.
    let tmp2 = tempfile::tempdir().unwrap();
    let home2 = tmp2.path().join("home");
    std::fs::create_dir_all(&home2).unwrap();
    let (mut env2, _) = base_env(&home2, &home2.join(".hangar/orq/finished"));
    env2.remove("ORQ_DIR");
    let old = make_storage_run(&home2, "finished", true);
    let active = make_storage_run(&home2, "active", false);
    let broken = make_storage_run(&home2, "broken", true);
    std::fs::write(broken.join("eventos.jsonl"), "{broken").unwrap();
    run_orq_ok(&env2, &["prune-archive", "--apply", "--receipt"]);
    let receipt = read_json(&home2.join(".hangar/orq-pruned-v1.json"));
    assert_eq!(receipt["bytes"], 5);
    let mut skipped: Vec<String> = receipt["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r.get("skipped").is_some())
        .map(|r| r["run"].as_str().unwrap().to_owned())
        .collect();
    skipped.sort();
    assert_eq!(skipped, vec!["active", "broken"]);
    assert!(!old.join("target").exists());
    assert!(active.join("target/output").exists());
    assert!(broken.join("target/output").exists());
    run_orq_ok(&env2, &["prune-archive", "--apply", "--receipt"]);

    // 3. SIGHUP on CLI stops proof child and cleans ORQ_PROOF_ROOT (pure /bin/sh, no Python).
    let tmp3 = tempfile::tempdir().unwrap();
    let home3 = tmp3.path().join("home");
    std::fs::create_dir_all(&home3).unwrap();
    let (mut env3, _) = base_env(&home3, &home3.join(".hangar/orq/finished"));
    env3.remove("ORQ_DIR");
    let p3 = make_storage_run(&home3, "finished", false);
    let mut child = Command::new(orq_script())
        .args([
            "--dir",
            &p3.display().to_string(),
            "proof",
            "--",
            "/bin/sh",
            "-c",
            "printf '%s\\n%s\\n' \"$$\" \"$ORQ_PROOF_ROOT\"; exec sleep 60",
        ])
        .env_clear()
        .envs(&env3)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let child_pid: i32 = lines.next().unwrap().unwrap().trim().parse().unwrap();
    let proof_root = PathBuf::from(lines.next().unwrap().unwrap().trim());
    let orq_pid = child.id().to_string();
    let _ = Command::new("kill").args(["-HUP", &orq_pid]).status();
    let _ = child.wait();
    assert!(!proof_root.exists(), "ORQ_PROOF_ROOT devia ter sido apagado: {}", proof_root.display());
    // Ensure proof child is no longer alive (kill -0 fails).
    let alive = Command::new("kill")
        .args(["-0", &child_pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    if alive {
        let _ = Command::new("kill").args(["-KILL", &child_pid.to_string()]).status();
    }
    assert!(!alive, "processo filho {child_pid} sobreviveu ao SIGHUP");
}

// ── test_orq_readonly.py ────────────────────────────────────────────────────

fn prepare_readonly(cwd: &Path, home: Option<&Path>, env: Option<&EnvMap>) -> Result<Vec<String>, String> {
    let mut map = serde_json::Map::new();
    map.insert("op".into(), json!("read-only"));
    map.insert("cwd".into(), json!(cwd));
    let home_s = home
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| std::env::var("HOME").unwrap_or_default());
    map.insert("home".into(), json!(home_s));
    let env_obj: serde_json::Map<String, Value> = match env {
        Some(e) => e.iter().map(|(k, v)| (k.clone(), json!(v))).collect(),
        None => std::env::vars().map(|(k, v)| (k, json!(v))).collect(),
    };
    map.insert("env".into(), Value::Object(env_obj));

    let mut proc = Command::new(server_bin())
        .arg("provider-info")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    proc.stdin.as_mut().unwrap().write_all(Value::Object(map).to_string().as_bytes()).unwrap();
    let out = proc.wait_with_output().unwrap();
    let resp: Value = serde_json::from_slice(&out.stdout).expect("provider-info JSON inválido");
    if !resp["ok"].as_bool().unwrap_or(false) {
        return Err(resp["error"].as_str().unwrap_or("erro").to_owned());
    }
    Ok(resp["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect())
}

fn fake_bwrap_programs(root: &Path) -> (EnvMap, PathBuf) {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let marker = root.join("bwrap-called");
    crate::write_executable(&bin.join("git"), "#!/bin/sh\nexit 128\n");
    crate::write_executable(
        &bin.join("bwrap"),
        format!("#!/bin/sh\n: > '{}'\necho 'user namespaces disabled' >&2\nexit 1\n", marker.display()),
    );
    let mut env = EnvMap::new();
    env.insert("PATH".into(), bin.display().to_string());
    (env, marker)
}

#[test]
fn readonly_refuses_missing_support_and_unsafe_paths_without_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let mut empty_path = EnvMap::new();
    empty_path.insert("PATH".into(), tmp.path().display().to_string());
    let err = prepare_readonly(tmp.path(), None, Some(&empty_path)).unwrap_err();
    let expected = if cfg!(target_os = "linux") { "instale bwrap" } else { "Linux" };
    assert!(err.contains(expected), "erro inesperado: {err}");

    #[cfg(target_os = "linux")]
    {
        // Refused probe has no unprotected fallback.
        let t1 = tempfile::tempdir().unwrap();
        let (env1, m1) = fake_bwrap_programs(t1.path());
        assert!(prepare_readonly(t1.path(), None, Some(&env1)).unwrap_err().contains("user namespaces disabled"));
        assert!(m1.exists());

        // HOME is not made read-only.
        let t2 = tempfile::tempdir().unwrap();
        let (env2, m2) = fake_bwrap_programs(t2.path());
        assert!(prepare_readonly(t2.path(), Some(t2.path()), Some(&env2)).unwrap_err().contains("HOME inteira"));
        assert!(!m2.exists());

        // Runtime inside code is refused.
        let t3 = tempfile::tempdir().unwrap();
        let (mut env3, m3) = fake_bwrap_programs(t3.path());
        env3.insert("CODEX_HOME".into(), t3.path().join(".codex").display().to_string());
        assert!(prepare_readonly(t3.path(), t3.path().parent(), Some(&env3)).unwrap_err().contains("runtime"));
        assert!(!m3.exists());

        // File instead of directory refused before probe.
        let t4 = tempfile::tempdir().unwrap();
        let (env4, m4) = fake_bwrap_programs(t4.path());
        let f = t4.path().join("source.txt");
        std::fs::write(&f, "conteúdo").unwrap();
        assert!(prepare_readonly(&f, None, Some(&env4)).unwrap_err().contains("diretório de trabalho existente"));
        assert!(!m4.exists());

        // Tilde runtime inside code refused before probe.
        let t5 = tempfile::tempdir().unwrap();
        let (mut env5, m5) = fake_bwrap_programs(t5.path());
        let src = t5.path().join("repo");
        std::fs::create_dir_all(&src).unwrap();
        env5.insert("CODEX_HOME".into(), "~/repo/ausente/../.codex".into());
        assert!(prepare_readonly(&src, Some(t5.path()), Some(&env5)).unwrap_err().contains("runtime"));
        assert!(!m5.exists());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn readonly_bwrap_blocks_writes_to_worktree_and_git_while_allowing_report_and_clone() {
    let has_bwrap = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("bwrap").is_file()))
        .unwrap_or(false);
    if !has_bwrap {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let wt = tmp.path().join("worktree");
    init_git_repo(&repo, None);
    std::fs::write(repo.join("source.txt"), "base").unwrap();
    git(&repo, &["add", "source.txt"]);
    git(&repo, &["commit", "--allow-empty", "-m", "initial"]);
    git(&repo, &["worktree", "add", "--detach", &wt.display().to_string()]);
    let source = wt.join("source.txt");
    std::fs::write(&source, "original").unwrap();
    let snapshot = git(&wt, &["stash", "create"]);
    git(&wt, &["stash", "store", &snapshot]);
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(&wt, &alias).unwrap();

    let prefix = prepare_readonly(&alias, None, None).unwrap();
    let gitdir = git(&wt, &["rev-parse", "--absolute-git-dir"]);
    let report = tmp.path().join("report.txt");
    let copy = tmp.path().join("copy");

    // Pure /bin/sh probe (no Python).
    let probe = r#"
set -eu
source=$1; gitdir=$2; common=$3; report=$4; copy=$5; snap=$6
[ "$(cat "$source")" = "original" ]
for p in "$source" "$gitdir/forbidden" "$common/forbidden"; do
    if (printf changed > "$p") 2>/dev/null; then
        echo "write allowed: $p" >&2
        exit 1
    fi
done
git clone --no-hardlinks --no-checkout "$(dirname "$source")" "$copy"
git -C "$copy" checkout --detach "$snap"
[ "$(cat "$copy/source.txt")" = "original" ]
printf 'changed copy' > "$copy/source.txt"
[ "$(cat "$source")" = "original" ]
printf 'verified' > "$report"
"#;
    let mut cmd = Command::new(&prefix[0]);
    cmd.args(&prefix[1..]).args([
        "/bin/sh",
        "-c",
        probe,
        "probe",
        &alias.join("source.txt").display().to_string(),
        &gitdir,
        &repo.join(".git").display().to_string(),
        &report.display().to_string(),
        &copy.display().to_string(),
        &snapshot,
    ]);
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "bwrap probe falhou:\n{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "original");
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "verified");
}

// ── test_orq_vigia.py ───────────────────────────────────────────────────────

const VIGIA_CURL: &str = r#"#!/bin/sh
for a; do url=$a; done
case "$url" in
  */api/sessions)
    if [ -f "$VT/on-sessions" ]; then sh "$VT/on-sessions"; rm -f "$VT/on-sessions"; fi
    cat "$VT/sessions.json" ;;
  *) exit 22 ;;
esac
"#;

const VIGIA_LOG_ARGS: &str = "#!/bin/sh\nprintf \"%s %s\\n\" \"$(basename \"$0\")\" \"$*\" >> \"$VT/sent.log\"\n";

const VIGIA_PLAN: &str = "# Orchestration plan — t\n\n\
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
| 1 | t | §1 | `README.md` | `true` | 1 | — |\n\
| 2 | u | §2 | `README.md` | `true` | 1 | — |\n";

struct VigiaRun {
    _tmp: tempfile::TempDir,
    t: PathBuf,
    d: PathBuf,
    env: EnvMap,
}

impl VigiaRun {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path().to_path_buf();
        let d = t.join("2026-09-30-g1");
        std::fs::create_dir_all(&d).unwrap();
        let bin = t.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (name, body) in [
            ("curl", VIGIA_CURL),
            ("hangar-send", VIGIA_LOG_ARGS),
            ("orq-send", VIGIA_LOG_ARGS),
            ("tmux", "#!/bin/sh\nexit 1\n"),
        ] {
            crate::write_executable(&bin.join(name), body);
        }
        std::fs::write(t.join("env"), "CP_AUTH_TOKEN=x\n").unwrap();
        std::fs::write(t.join("sent.log"), "").unwrap();
        let mut env: EnvMap = std::env::vars().collect();
        let path_now = env.get("PATH").cloned().unwrap_or_default();
        env.insert("PATH".into(), format!("{}:{path_now}", bin.display()));
        env.insert("CP_RUST_SERVER_BIN".into(), server_bin().display().to_string());
        env.insert("VT".into(), t.display().to_string());
        env.insert("HOME".into(), t.display().to_string());
        env.insert("CLAUDE_CONFIG_DIR".into(), t.join("cfg").display().to_string());
        env.insert("ORQ_SEND".into(), bin.join("orq-send").display().to_string());
        env.insert("ORQ_JEV".into(), "off".into());
        env.insert("ORQ_WHOAMI".into(), "false".into());
        env.insert("CP_ENV".into(), t.join("env").display().to_string());
        env.insert("CP_VIGIA_LOG".into(), t.join("err").display().to_string());
        env.insert("CP_VIGIA_INTERVALO".into(), "0".into());

        let plan = t.join("plan.orq.md");
        std::fs::write(&plan, VIGIA_PLAN).unwrap();
        let root_s = repo_root().display().to_string();
        let plan_s = plan.display().to_string();
        let rules_s = t.join("regras.md").display().to_string();
        let ds = d.display().to_string();
        run_orq_ok(&env, &["--dir", &ds, "plan-check", &plan_s, "--repo", &root_s, "--stamp"]);
        run_orq_ok(&env, &["--dir", &ds, "init", "--arbiter", "arb", "--repo", &root_s, "--contract", &rules_s, "--plan", &plan_s]);
        Self { _tmp: tmp, t, d, env }
    }

    fn orq(&self, args: &[&str]) -> String {
        let ds = self.d.display().to_string();
        let mut full = vec!["--dir", &ds];
        full.extend_from_slice(args);
        run_orq_ok(&self.env, &full)
    }

    fn wait_session(&self, who: &str) {
        self.orq(&["event", "espera", "--sessao", who, "--ate", "2099-01-01T00:00:00+00:00", "--motivo", "external job"]);
    }

    fn start_task(&self, n: u32, executor: &str, par: &str, delivered: bool) {
        let ns = n.to_string();
        let titulo = format!("t{n}");
        self.orq(&["event", "task_inicio", "--task", &ns, "--titulo", &titulo, "--executor", executor, "--par", par]);
        if delivered {
            self.orq(&["event", "entrega", "--task", &ns, "--rodada", "1"]);
        }
    }

    fn age_trail(&self) {
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800);
        for f in ["registro.md", "eventos.jsonl"] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(self.d.join(f))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
    }

    fn sessions(&self, states: &[(&str, &str)]) {
        let items: Vec<String> = states.iter().map(|(n, s)| format!("{{\"name\":\"{n}\",\"state\":\"{s}\"}}")).collect();
        std::fs::write(self.t.join("sessions.json"), format!("[{}]", items.join(","))).unwrap();
    }

    fn vigia(&self, cycles: u32, minutes: u32) -> String {
        let env = with_env(&self.env, &[("CP_VIGIA_CICLOS", &cycles.to_string())]);
        let out = Command::new("bash")
            .args([
                &vigia_script().display().to_string(),
                "arb",
                "-e",
                &self.d.display().to_string(),
                "-m",
                &minutes.to_string(),
                "--no-housekeeping",
            ])
            .env_clear()
            .envs(&env)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "vigia.sh falhou:\n{stdout}\n{stderr}");
        stdout
    }

    fn sent(&self) -> Vec<String> {
        sent_lines(&self.t.join("sent.log"))
    }
}

// `skills/orquestrar/scripts/vigia.sh` usa `stat -c` (GNU/Linux).
#[cfg(target_os = "linux")]
#[test]
fn vigia_alarms_arbiter_swap_and_espera_coverage() {
    // 1. Watchdog keeps watching after 20 nobody alarms.
    let r1 = VigiaRun::new();
    r1.sessions(&[("arb", "idle")]);
    let out1 = r1.vigia(22, 1);
    assert_eq!(r1.sent().iter().filter(|m| m.contains("Nobody has had the ball")).count(), 22);
    assert!(out1.trim_end().ends_with("1440min over; last state: arb=idle"));

    // 2. New arbiter gets its own ARMED channel proof.
    let r2 = VigiaRun::new();
    r2.sessions(&[("rev1", "working"), ("arb", "idle"), ("arb2", "idle")]);
    r2.start_task(1, "exec1", "rev1", true);
    std::fs::write(
        r2.t.join("on-sessions"),
        format!("{} --dir {} event sessao_trocada --de arb --para arb2 >/dev/null\n", orq_script().display(), r2.d.display()),
    )
    .unwrap();
    r2.vigia(3, 99);
    let armed: Vec<String> = r2.sent().into_iter().filter(|m| m.contains("[vigia] ARMED")).collect();
    let targets: Vec<&str> = armed.iter().map(|m| m.split_whitespace().nth(2).unwrap()).collect();
    assert_eq!(targets, vec!["arb", "arb2"], "{armed:?}");
    assert!(armed[1].contains("ARMED over: rev1 arb2"));
    assert_eq!(std::fs::read_to_string(r2.d.join(".vigia-armado")).unwrap(), "arb2");

    // 3. Covered owner raises neither own nor collective alarm.
    let r3 = VigiaRun::new();
    r3.sessions(&[("rev1", "idle"), ("arb", "idle")]);
    r3.start_task(1, "exec1", "rev1", true);
    r3.wait_session("rev1");
    r3.vigia(3, 1);
    assert!(!r3.sent().iter().any(|m| m.contains("is stopped") || m.contains("Nobody has had the ball")));

    // 4. Trail alarm waits only while every owner and arbiter are covered.
    let r4 = VigiaRun::new();
    r4.sessions(&[("rev1", "idle"), ("exec2", "idle"), ("arb", "idle")]);
    std::fs::write(r4.d.join(".vigia-armado"), "arb").unwrap();
    r4.start_task(1, "exec1", "rev1", true);
    r4.start_task(2, "exec2", "rev2", false);
    r4.wait_session("rev1");
    r4.wait_session("arb");
    r4.age_trail();
    r4.vigia(1, 99);
    assert!(r4.sent().iter().any(|m| m.contains("The trail (")), "exec2 não coberto devia disparar alarme");
    std::fs::write(r4.t.join("sent.log"), "").unwrap();
    r4.wait_session("exec2");
    r4.age_trail();
    r4.vigia(1, 99);
    assert!(!r4.sent().iter().any(|m| m.contains("The trail (")));
}
