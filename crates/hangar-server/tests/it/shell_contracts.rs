//! Contratos dos scripts de shell, wrappers de `codex` e ponte de skills (`scripts/`).
//! Portados de `backend/tests/{test_codex_shell_wrapper,test_skills_bridge,test_shell_scripts}.py`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    #[cfg(windows)]
    {
        let text = root.to_str().unwrap();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        return PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text));
    }
    #[cfg(not(windows))]
    root
}

fn has_program(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join(name);
        candidate.is_file() || (cfg!(windows) && dir.join(format!("{name}.exe")).is_file())
    })
}

#[cfg(target_os = "linux")]
fn write_codex_bins(root: &Path, launcher: Option<&str>) {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    crate::write_executable(&bin.join("codex"), format!("#!/bin/sh\necho \"cru $*\" > \"{}/cru\"\n", root.display()));
    if let Some(body) = launcher {
        crate::write_executable(&bin.join("hangar-codex"), body);
    }
}

#[cfg(target_os = "linux")]
fn run_interactive_codex(root: &Path, command: &str) {
    let path_env = format!("{}:/usr/bin:/bin", root.join("bin").display());
    let _ = Command::new("script")
        .args(["-qec", command, "/dev/null"])
        .env_clear()
        .env("PATH", path_env)
        .env("HOME", root)
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(target_os = "linux")]
#[test]
fn codex_posix_falls_back_to_official_when_hangar_does_not_open() {
    if !has_program("script") || !has_program("bash") {
        return;
    }
    let shell_script = repo_root().join("scripts/shell/codex.posix.sh");
    for (launcher, expected) in [
        (Some("#!/bin/sh\nexit 3\n"), Some("cru oi")),
        (None, Some("cru oi")),
        (Some("#!/bin/sh\nexit 0\n"), None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_codex_bins(dir.path(), launcher);
        run_interactive_codex(dir.path(), &format!("bash -c '. {}; codex oi'", shell_script.display()));
        let actual = std::fs::read_to_string(dir.path().join("cru")).ok().map(|s| s.trim().to_owned());
        assert_eq!(actual.as_deref(), expected, "launcher={launcher:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn codex_fish_falls_back_to_official_when_hangar_does_not_open() {
    if !has_program("script") || !has_program("fish") {
        return;
    }
    let shell_script = repo_root().join("scripts/shell/codex.fish");
    for (launcher, expected) in [
        (Some("#!/bin/sh\nexit 3\n"), Some("cru oi")),
        (None, Some("cru oi")),
        (Some("#!/bin/sh\nexit 0\n"), None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_codex_bins(dir.path(), launcher);
        run_interactive_codex(dir.path(), &format!("fish --no-config -c 'source {}; codex oi'", shell_script.display()));
        let actual = std::fs::read_to_string(dir.path().join("cru")).ok().map(|s| s.trim().to_owned());
        assert_eq!(actual.as_deref(), expected, "launcher={launcher:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn codex_powershell_falls_back_to_official_when_hangar_exits_3() {
    if !has_program("script") || !has_program("pwsh") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    write_codex_bins(dir.path(), Some("#!/bin/sh\nexit 3\n"));
    let shell_script = repo_root().join("scripts/shell/codex.ps1");
    run_interactive_codex(dir.path(), &format!("pwsh -NoProfile -Command \". '{}'; codex oi\"", shell_script.display()));
    let actual = std::fs::read_to_string(dir.path().join("cru")).unwrap();
    assert_eq!(actual.trim(), "cru oi");
}

#[cfg(unix)]
mod skills_bridge {
    use super::{has_program, repo_root};
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn write_skill(root: &Path, name: &str) {
        let dir = root.join("skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
    }

    fn fake_home(tmp: &Path) -> PathBuf {
        let home = tmp.join("home");
        let claude = home.join(".claude");
        std::fs::create_dir_all(claude.join("plugins")).unwrap();
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::fs::create_dir_all(home.join(".kimi-code")).unwrap();
        std::fs::write(claude.join("CLAUDE.md"), "Instruções compartilhadas\n").unwrap();
        std::fs::write(claude.join("settings.json"), json!({"enabledPlugins": {"p@m": true}}).to_string()).unwrap();
        let target = claude.join("plugins/cache/m/p/v1");
        write_skill(&target, "uma-skill");
        std::fs::write(
            claude.join("plugins/installed_plugins.json"),
            json!({"plugins": {"p@m": [{"installPath": target.to_string_lossy()}]}}).to_string(),
        )
        .unwrap();
        home
    }

    fn run_bridge(home: &Path) -> String {
        let script = repo_root().join("scripts/install-skills-bridge.sh");
        let output = Command::new(&script)
            .env("HOME", home)
            .env("CP_RUST_SERVER_BIN", env!("CARGO_BIN_EXE_hangar-server"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "install-skills-bridge.sh falhou:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn installer_preserves_codex_for_reconciler() {
        if !has_program("bash") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = fake_home(dir.path());
        let codex = home.join(".codex");
        let expected: BTreeMap<String, String> = [
            ("hooks.json", "{\"hooks\": {}}\n"),
            ("AGENTS.md", "Instruções próprias\n"),
            (".hangar-hooks.json", "{\"anterior\": true}\n"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        for (name, body) in &expected {
            std::fs::write(codex.join(name), body).unwrap();
        }
        run_bridge(&home);
        let actual: BTreeMap<String, String> = std::fs::read_dir(&codex)
            .unwrap()
            .map(|e| {
                let path = e.unwrap().path();
                (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap())
            })
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn skills_come_from_native_bridge_and_script_does_not_prune_third_party() {
        if !has_program("bash") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = fake_home(dir.path());
        let bridge = home.join(".pi/agent/skills-bridge");
        std::fs::create_dir_all(&bridge).unwrap();
        std::os::unix::fs::symlink(home.join("outro-lugar/skill"), bridge.join("de-terceiro")).unwrap();
        run_bridge(&home);
        let link = std::fs::read_link(bridge.join("uma-skill")).unwrap();
        assert!(link.to_string_lossy().ends_with("/cache/m/p/v1/skills/uma-skill"), "{link:?}");
        assert!(bridge.join("de-terceiro").symlink_metadata().unwrap().file_type().is_symlink());
    }

    #[test]
    fn persona_and_pi_packages_remain_idempotent() {
        if !has_program("bash") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = fake_home(dir.path());
        let installed = home.join(".claude/plugins/installed_plugins.json");
        let mut cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&installed).unwrap()).unwrap();
        let entry = cfg["plugins"]["p@m"].clone();
        let expected_pkg = PathBuf::from(entry[0]["installPath"].as_str().unwrap());
        cfg["plugins"]["superpowers@claude-plugins-official"] = entry;
        std::fs::write(&installed, cfg.to_string()).unwrap();
        run_bridge(&home);
        run_bridge(&home);
        let persona = home.join(".claude/CLAUDE.md").canonicalize().unwrap();
        assert_eq!(home.join(".pi/agent/CLAUDE.md").canonicalize().unwrap(), persona);
        assert_eq!(home.join(".kimi-code/AGENTS.md").canonicalize().unwrap(), persona);
        assert!(home.join(".kimi-code/skills-bridge/uma-skill").symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(home.join(".pi/agent/packages/superpowers").canonicalize().unwrap(), expected_pkg.canonicalize().unwrap());
        assert_eq!(std::fs::read_dir(home.join(".codex")).unwrap().count(), 0);
    }

    #[test]
    fn real_user_persona_is_preserved() {
        if !has_program("bash") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = fake_home(dir.path());
        let own = home.join(".kimi-code/AGENTS.md");
        std::fs::write(&own, "Minha persona").unwrap();
        let stdout = run_bridge(&home);
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "Minha persona");
        assert!(!own.symlink_metadata().unwrap().file_type().is_symlink());
        assert!(stdout.contains("já existe como arquivo de verdade"), "{stdout}");
    }
}

#[cfg(unix)]
#[test]
fn shell_wrappers_contract_passes() {
    if !has_program("zsh") || !has_program("fish") {
        return;
    }
    let repo = repo_root();
    let output = Command::new(repo.join("scripts/test-wrappers.sh"))
        .current_dir(&repo)
        .env("CP_RUST_SERVER_BIN", env!("CARGO_BIN_EXE_hangar-server"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "test-wrappers.sh falhou:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn shell_install_hangar_send_links_follow_the_package() {
    let repo = repo_root();
    let output = Command::new("bash")
        .arg(repo.join("scripts/test-install-hangar-send.sh"))
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "test-install-hangar-send.sh falhou:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// O servidor sobe antes do instalador e já deixa as skills em junções, que o `ln` do Git Bash não troca.
#[cfg(windows)]
#[test]
fn shell_install_hangar_send_keeps_the_junctions_the_server_made() {
    use std::os::windows::process::CommandExt;
    let junction = |link: &Path, target: &Path| {
        let out = Command::new("cmd")
            .raw_arg(format!("/c mklink /J \"{}\" \"{}\"", link.display(), target.display()))
            .output()
            .unwrap();
        assert!(out.status.success(), "junção não criada: {out:?}");
    };
    let skill = |root: &Path, name: &str, text: &str| {
        let dir = root.join("skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), text).unwrap();
        dir
    };
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let versions = home.join(".hangar/versions");
    let (version, old) = (versions.join("0.1.0.42"), versions.join("0.1.0.41"));
    let source = skill(&version, "atual", "atual");
    skill(&version, "trocada", "nova");
    let old_source = skill(&old, "trocada", "velha");
    std::fs::create_dir_all(version.join("scripts")).unwrap();
    for entry in std::fs::read_dir(repo_root().join("scripts")).unwrap().flatten() {
        if entry.path().is_file() {
            std::fs::copy(entry.path(), version.join("scripts").join(entry.file_name())).unwrap();
        }
    }
    let current = home.join(".hangar/current");
    junction(&current, &version);
    let skills = home.join(".claude/skills");
    std::fs::create_dir_all(&skills).unwrap();
    junction(&skills.join("atual"), &current.join("skills").join("atual"));
    junction(&skills.join("trocada"), &old_source);
    let server = temp.path().join("fake-hangar-server");
    std::fs::write(&server, "#!/bin/sh\nexit 0\n").unwrap();

    let output = Command::new(r"C:\Program Files\Git\bin\bash.exe")
        .arg(current.join("scripts/install-hangar-send.sh").to_str().unwrap().replace('\\', "/"))
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("CP_RUST_SERVER_BIN", server.to_str().unwrap().replace('\\', "/"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "install-hangar-send.sh falhou:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(std::fs::symlink_metadata(skills.join("atual")).unwrap().is_symlink(), "a junção certa fica");
    assert!(!source.join("atual").exists(), "a skill não é copiada para dentro dela mesma");
    assert!(std::fs::symlink_metadata(skills.join("trocada")).unwrap().is_symlink(), "a trocada também é junção, não cópia");
    assert_eq!(std::fs::read_to_string(skills.join("trocada/SKILL.md")).unwrap(), "nova");
    assert_eq!(std::fs::read_to_string(old_source.join("SKILL.md")).unwrap(), "velha", "só o link sai, nunca o destino");
}

#[test]
fn tmux_wrapper_updates_kimi_environment() {
    let installer = std::fs::read_to_string(repo_root().join("scripts/install-claude-wrapper.sh")).unwrap();
    assert!(installer.contains(r#"set -ga update-environment "KIMI_API_KEY_2""#));
}
