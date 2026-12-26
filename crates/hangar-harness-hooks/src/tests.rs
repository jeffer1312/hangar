use std::path::Path;

use serde_json::{Value, json};

use crate as hooks;

#[test]
#[cfg(unix)]
fn hook_tokens_keep_shell_escapes_and_unbalanced_quotes() {
    for command in [
        r"python /opt/Hangar\ App/backend/hooks/kimi_state_hook.py",
        "python '/broken quote /opt/kimi_state_hook.py",
    ] {
        assert!(
            hooks::refers_platform(
                &json!(command),
                if command.contains("broken") {
                    "/opt/kimi_state_hook.py"
                } else {
                    "/opt/Hangar App/backend/hooks/kimi_state_hook.py"
                },
                false,
                cfg!(windows)
            ),
            "{command}"
        );
    }
}

#[test]
fn old_format_and_duplicates_collapse_into_one_entry_in_place() {
    let new = "\"/venv/bin/python\" \"/repo/backend/hooks/state_hook.py\" || exit 0";
    let mut data = json!({"hooks": {"Stop": [
        {"hooks": [{"type": "command", "command": "echo a"}, {"type": "command", "command": "python3 /old/checkout/backend/hooks/state_hook.py"}]},
        {"hooks": [{"type": "command", "command": "echo b"}]},
        {"hooks": [{"type": "command", "command": new}]},
    ]}});
    assert!(hooks::sync_hook_any(
        &mut data,
        "Stop",
        Some(new),
        None,
        &["state_hook.py"],
        cfg!(windows)
    ));
    assert_eq!(
        data["hooks"]["Stop"],
        json!([
            {"hooks": [{"type": "command", "command": "echo a"}, {"type": "command", "command": new}]},
            {"hooks": [{"type": "command", "command": "echo b"}]},
        ])
    );
    assert!(!hooks::sync_hook_any(
        &mut data,
        "Stop",
        Some(new),
        None,
        &["state_hook.py"],
        cfg!(windows)
    ));
}

/// Filtro novo chega à conta já instalada: o hook sai do bloco de filtro antigo, mesmo dividido com outro.
#[test]
fn a_changed_matcher_moves_the_hook_to_its_own_block() {
    let guard = "\"/x/hangar-server\" guard-tmux";
    let mut data = json!({"hooks": {"PreToolUse": [
        {"matcher": "Bash", "hooks": [{"type": "command", "command": "personal --check"}, {"type": "command", "command": guard}]},
    ]}});
    assert!(hooks::sync_hook_any(
        &mut data,
        "PreToolUse",
        Some(guard),
        Some("Bash|Read|Grep"),
        &["guard-tmux"],
        cfg!(windows)
    ));
    assert_eq!(
        data["hooks"]["PreToolUse"],
        json!([
            {"matcher": "Bash", "hooks": [{"type": "command", "command": "personal --check"}]},
            {"matcher": "Bash|Read|Grep", "hooks": [{"type": "command", "command": guard}]},
        ])
    );
    assert!(!hooks::sync_hook_any(
        &mut data,
        "PreToolUse",
        Some(guard),
        Some("Bash|Read|Grep"),
        &["guard-tmux"],
        cfg!(windows)
    ));
}

/// O comando novo mantém o aviso ao modelo quando falha de verdade (aqui, programa ausente).
#[test]
#[cfg(unix)]
fn missing_hook_program_exits_zero_and_tells_the_model() {
    let mut data = json!({"hooks": {}});
    let program = Path::new("/nonexistent/.hangar/bin/hangar-launcher");
    hooks::reconcile(
        &mut data,
        program,
        Path::new("/x/.hangar-pair"),
        &|key: &str| key == "state_hook.py",
        false,
    );
    for (event, warns) in [("UserPromptSubmit", true), ("Stop", false)] {
        let [command] = commands(&data, event).try_into().unwrap();
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &command])
            .env_clear()
            .env("PATH", "")
            .output()
            .unwrap();
        assert!(out.status.success(), "{event}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).contains("O hook state-hook do Hangar falhou"),
            warns,
            "{event}"
        );
    }
}

fn commands(data: &Value, event: &str) -> Vec<String> {
    data["hooks"][event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|block| block["hooks"].as_array().cloned().unwrap_or_default())
        .filter_map(|hook| hook["command"].as_str().map(str::to_owned))
        .collect()
}

/// Argumento homônimo de hook pessoal não identifica uma entrada do Hangar.
#[test]
fn personal_commands_with_our_subcommand_names_stay() {
    let viewer = "\"/opt/x/pair-context-viewer\" pair-context";
    let mine = "my-tool state-hook --log";
    let guard = "\"/opt/audit\" guard-tmux";
    let mut data = json!({"hooks": {
        "SessionStart": [{"hooks": [{"type": "command", "command": viewer}, {"type": "command", "command": viewer}]}],
        "Stop": [{"hooks": [{"type": "command", "command": mine}]}, {"hooks": [{"type": "command", "command": mine}]}],
        "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": guard}]}],
    }});
    hooks::reconcile(
        &mut data,
        Path::new("/h/hangar-launcher"),
        Path::new("/h/.claude/.hangar-pair"),
        &|_: &str| true,
        false,
    );
    assert_eq!(
        commands(&data, "SessionStart")[..2],
        [viewer.to_owned(), viewer.to_owned()]
    );
    assert_eq!(
        commands(&data, "SessionStart")
            .iter()
            .filter(|c| c.contains("pair-context"))
            .count(),
        3,
        "o nosso entra num bloco próprio"
    );
    assert_eq!(
        commands(&data, "Stop")[..2],
        [mine.to_owned(), mine.to_owned()]
    );
    assert!(commands(&data, "PreToolUse").contains(&guard.to_owned()));
}

#[test]
fn windows_commands_keep_quoted_paths_and_recognize_only_hangar_programs() {
    let program = r"C:\Users\Ana Maria\.hangar\bin\hangar-hooks.exe";
    let command = format!("\"{program}\" state-hook || exit 0");
    assert_eq!(
        hooks::tokens(&command, true),
        [program, "state-hook", "||", "exit", "0"]
    );
    assert!(hooks::runs_subcommand(&json!(command), "state-hook", true));
    assert!(hooks::refers_platform(
        &json!(command),
        program,
        false,
        true
    ));
    assert!(!hooks::runs_subcommand(
        &json!(r#""C:\Audit\audit.exe" state-hook"#),
        "state-hook",
        true
    ));
    assert!(!hooks::refers_platform(&json!(42), program, false, true));
}

#[test]
fn a_path_suffix_preserves_personal_scripts_with_the_same_filename() {
    for (windows, ours, personal) in [
        (
            false,
            "python /old/hooks/nav_hook.py",
            "python /personal/nav_hook.py",
        ),
        (
            true,
            r"python C:\old\hooks\nav_hook.py",
            r"python C:\personal\nav_hook.py",
        ),
    ] {
        let mut data = json!({"hooks": {"Stop": [{"hooks": [
            {"command": ours}, {"command": personal}
        ]}]}});
        assert!(hooks::remove_hook(
            &mut data,
            "Stop",
            &["hooks/nav_hook.py"],
            windows
        ));
        assert_eq!(commands(&data, "Stop"), [personal]);
        assert!(!hooks::remove_hook(
            &mut data,
            "Stop",
            &["hooks/nav_hook.py"],
            windows
        ));
    }
}

#[test]
fn removal_drops_empty_owned_events_without_creating_missing_ones() {
    let mut data =
        json!({"hooks": {"Stop": [{"hooks": [{"command": "python /old/subagent_hook.py"}]}]}});
    assert!(hooks::remove_hook(
        &mut data,
        "Stop",
        &["subagent_hook.py"],
        false
    ));
    assert!(data["hooks"].as_object().unwrap().is_empty());
    assert!(!hooks::remove_hook(
        &mut data,
        "Stop",
        &["subagent_hook.py"],
        false
    ));
    assert!(data["hooks"].as_object().unwrap().is_empty());
}

#[test]
fn malformed_hook_containers_are_preserved() {
    for mut data in [
        json!([]),
        json!({"hooks": []}),
        json!({"hooks": {"Stop": {}}}),
    ] {
        let original = data.clone();
        assert!(!hooks::sync_hook_any(
            &mut data,
            "Stop",
            Some("hangar-server state-hook"),
            None,
            &["state-hook"],
            false
        ));
        assert_eq!(data, original);
    }
}

#[test]
fn selected_hooks_repair_existing_guards_and_remove_retired_entries_on_both_platforms() {
    for (windows, program, old_guard) in [
        (
            false,
            "/opt/Hangar App/hangar-launcher",
            "python /old/guard_tmux.py",
        ),
        (
            true,
            r"C:\Hangar App\hangar-launcher.exe",
            r"python C:\old\guard_tmux.py",
        ),
    ] {
        let program = Path::new(program);
        let pair_dir = Path::new("/groups");
        let mut data = json!({"keep": true, "hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"command": old_guard}, {"command": "personal --check"}]}],
            "SessionStart": [{"hooks": [{"command": "python /old/pair_hook.py"}]}],
            "SubagentStop": [{"hooks": [{"command": "python /old/subagent_hook.py"}]}]
        }});
        let enabled = |key: &str| ["pair-context", "subagent_hook.py"].contains(&key);
        assert!(hooks::reconcile(
            &mut data, program, pair_dir, &enabled, windows
        ));
        assert_eq!(data["keep"], true);
        assert_eq!(
            commands(&data, "PreToolUse"),
            [
                "personal --check".to_owned(),
                format!("\"{}\" guard-tmux", program.display())
            ]
        );
        assert_eq!(
            data["hooks"]["PreToolUse"][1]["matcher"],
            crate::GUARD_MATCHER
        );
        assert_eq!(
            commands(&data, "SessionStart"),
            [format!(
                "\"{}\" pair-context \"/groups\" || exit 0",
                program.display()
            )]
        );
        assert_eq!(
            data["hooks"]["SessionStart"][0]["matcher"],
            "startup|resume|clear|compact"
        );
        assert!(data["hooks"].get("SubagentStop").is_none());
        assert!(data["hooks"].get("UserPromptSubmit").is_none());
        assert!(!hooks::reconcile(
            &mut data, program, pair_dir, &enabled, windows
        ));
    }
}

#[test]
fn marker_selection_installs_only_requested_events_without_a_guard() {
    let mut data = json!({});
    let enabled = |key: &str| key == "state_hook.py";
    assert!(hooks::reconcile(
        &mut data,
        Path::new("/bin/hangar-launcher"),
        Path::new("/groups"),
        &enabled,
        false
    ));
    for event in [
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "Notification",
        "Stop",
        "SessionStart",
    ] {
        let entries = commands(&data, event);
        assert_eq!(entries.len(), 1, "{event}");
        assert!(entries[0].starts_with("\"/bin/hangar-launcher\" state-hook || "));
    }
    assert!(data["hooks"].get("MessageDisplay").is_none());
    assert_eq!(
        data["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "\"/bin/hangar-launcher\" state-hook || exit 0"
    );
    assert!(!hooks::reconcile(
        &mut data,
        Path::new("/bin/hangar-launcher"),
        Path::new("/groups"),
        &enabled,
        false
    ));
}
