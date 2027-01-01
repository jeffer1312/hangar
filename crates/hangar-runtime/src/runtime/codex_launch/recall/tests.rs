use super::*;

#[test]
fn memory_recall_codex_requires_beta_and_a_session_key() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let key = "a".repeat(32);
    assert!(!enabled(home, &key));
    assert!(!home.join(".hangar").exists());
    hangar_memory::settings::set(&home.join(".hangar"), true).unwrap();
    assert!(enabled(home, &key));
    assert!(!enabled(home, &format!("{};", &key[1..])));
    assert!(!enabled(home, ""));
    hangar_memory::settings::set(&home.join(".hangar"), false).unwrap();
    assert!(!enabled(home, &key));
}

#[test]
fn memory_recall_codex_trusts_only_its_session_commands_in_both_transports() {
    let key = "a".repeat(32);
    for (windows, source, hash) in [
        (
            false,
            "/<session-flags>/config.toml",
            "sha256:bf2f6d6be8e8ce3780495f0663e14dd0149b128827541bccc59a629d51153cab",
        ),
        (
            true,
            r"C:\<session-flags>\config.toml",
            "sha256:dc3fcf3479eb555dc0c2135ffd4e1cab472d5aea34ed45f7f5c27b8fe77e6b32",
        ),
    ] {
        let flags = overrides("/bin/hangar", &key, windows);
        let state = &flags["hooks.state"];
        assert_eq!(state.as_table().unwrap().len(), EVENTS.len());
        assert_eq!(
            state[format!("{source}:post_tool_use:0:0")]["trusted_hash"].as_str(),
            Some(hash)
        );
        let other = overrides("/bin/hangar", &"b".repeat(32), windows);
        for (event, label) in EVENTS {
            let id = format!("{source}:{label}:0:0");
            assert_ne!(state[&id], other["hooks.state"][&id]);
            let name = format!("hooks.{event}");
            let via_thread = json!(&flags[&name]);
            assert!(!via_thread.to_string().contains(&key), "{name}");
            let timeout = match event { "SessionStart" => 5, "UserPromptSubmit" => 8, _ => 2 };
            assert_eq!(via_thread[0]["hooks"][0]["timeout"], timeout, "{name}");
            assert_eq!(via_thread[0]["hooks"][0]["type"], "command");
        }
        let mut argv = Vec::new();
        append_args(&mut argv, flags);
        assert_eq!(argv.len(), (EVENTS.len() + 1) * 2);
        assert!(!argv.iter().any(|arg| arg.contains(&key)), "argv");
    }
    for (program, windows) in [
        ("'/pasta com espaço/hangar'", false),
        (r"'C:\pasta com espaço\hangar.exe'", true),
    ] {
        for (_, value) in overrides(program, &key, windows) {
            let via_cli = value.to_string().parse::<toml::Value>().unwrap();
            assert_eq!(json!(via_cli), json!(value));
        }
    }
}

/// O Windows PowerShell 5.1 recusa `"exe" arg` sem `&` e o operador `||`.
#[test]
fn memory_recall_codex_windows_commands_are_powershell_5_1() {
    let key = "a".repeat(32);
    let program = hangar_terminal_launch::quote(r"C:\Zé $x\hangar.exe", true);
    let flags = overrides(&program, &key, true);
    let call = format!(r"& 'C:\Zé $x\hangar.exe' codex-recall-hook {}", session_fingerprint(&key));
    for (event, _) in EVENTS {
        let expected = if event == "UserPromptSubmit" {
            format!("{call} each-message ; if (-not $?) {{ Write-Output '{FAILURE}' }} ; exit 0")
        } else {
            format!("{call} ; exit 0")
        };
        let group = json!(&flags[&format!("hooks.{event}")]);
        assert_eq!(group[0]["hooks"][0]["command"], expected, "{event}");
    }
}

#[test]
fn memory_recall_codex_resolves_the_sidecar_only_for_the_same_key_and_thread() {
    let home = tempfile::tempdir().unwrap();
    let dir = crate::runtime::codex_sidecar::dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    for (sid, key) in [("alfa", "a".repeat(32)), ("beta", "b".repeat(32))] {
        let meta = json!({"name":sid,"key":key,"thread_id":sid});
        std::fs::write(dir.join(format!("{sid}.json")), meta.to_string()).unwrap();
    }
    let key = "a".repeat(32);
    let id = session_fingerprint(&key);
    assert!(session_key(home.path(), "alfa", &id) == Some(key));
    assert!(session_key(home.path(), "beta", &id).is_none());
    assert!(session_key(home.path(), "alfa", &session_fingerprint(&"b".repeat(32))).is_none());
    assert!(session_key(home.path(), "filha", &id).is_none());
}

#[test]
fn memory_recall_codex_only_returns_context_after_a_tool_in_the_original_turn() {
    let home = tempfile::tempdir().unwrap();
    let input = |name, turn| {
        json!({"session_id":"codex-id","turn_id":turn,"hook_event_name":name,"prompt":"Pedido inicial"})
            .to_string()
    };
    let submit = input("UserPromptSubmit", "turno-1");
    let take = input("PostToolUse", "turno-1");
    let other = input("PostToolUse", "turno-2");
    let reject = |_: &str, _: Value| panic!("consulta fora do turno");
    assert!(
        handle(home.path(), submit.as_bytes(), true, |sid, body| {
            assert_eq!(sid, "codex-id");
            assert_eq!(
                body,
                json!({"action":"recall_start","turn_id":"turno-1","query":"Pedido inicial"})
            );
            Some(json!({"accepted":true}))
        })
        .is_none()
    );
    assert!(handle(home.path(), other.as_bytes(), true, reject).is_none());
    let output = handle(home.path(), take.as_bytes(), true, |_, body| {
        assert_eq!(body, json!({"action":"recall_take","turn_id":"turno-1"}));
        Some(json!({"context":"Histórico disponível","pending":false}))
    });
    assert_eq!(
        output,
        Some(json!({"hookSpecificOutput":{
            "hookEventName":"PostToolUse","additionalContext":"Histórico disponível"
        }}))
    );
    assert!(handle(home.path(), take.as_bytes(), true, reject).is_none());
}

#[test]
fn memory_recall_codex_returns_the_notes_together_with_the_message() {
    let home = tempfile::tempdir().unwrap();
    hangar_memory::settings::set(&home.path().join(".hangar"), true).unwrap();
    hangar_memory::settings::set_each_message(&home.path().join(".hangar"), true).unwrap();
    let submit = json!({"session_id":"codex-id","turn_id":"turno-1","hook_event_name":"UserPromptSubmit","prompt":"E a loja?"});
    let mut answers = vec![json!({"active":true,"context":""}), json!({"active":true,"context":"Saiu no dia 28"})];
    let mut say = || {
        handle(home.path(), submit.to_string().as_bytes(), true, |_, body| {
            assert_eq!(body, json!({"action":"recall_message","query":"E a loja?"}));
            answers.pop()
        })
    };
    let output = say().unwrap();
    assert_eq!(output["hookSpecificOutput"], json!({"hookEventName":"UserPromptSubmit","additionalContext":"Saiu no dia 28"}));
    assert!(say().is_none());
    // O turno interrompido deixou uma busca aberta: a mensagem nova a cancela.
    let dir = marker_base(home.path()).join(MARKERS);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("codex-id.json"), "\"turno-0\"").unwrap();
    let mut asked = Vec::new();
    handle(home.path(), submit.to_string().as_bytes(), true, |_, body| {
        asked.push(body["action"].as_str().unwrap().to_owned());
        Some(json!({"active":true,"context":""}))
    });
    assert_eq!(asked, ["recall_message", "recall_stop"]);
}

#[test]
fn memory_recall_codex_ignores_subagents_and_cancels_on_interrupt() {
    let home = tempfile::tempdir().unwrap();
    let mut event = json!({"session_id":"id","turn_id":"turno","hook_event_name":"UserPromptSubmit","prompt":"Pedido"});
    let reject = |_: &str, _: Value| panic!("consulta indevida");
    for field in ["agent_id", "parent_thread_id"] {
        let mut child = event.clone();
        child[field] = json!("filha");
        assert!(handle(home.path(), child.to_string().as_bytes(), true, reject).is_none());
    }
    assert!(!home.path().join(".claude").exists());
    handle(home.path(), event.to_string().as_bytes(), true, |_, _| {
        Some(json!({"accepted":true}))
    });
    event["hook_event_name"] = json!("Interrupt");
    let mut stopped = false;
    let output = handle(home.path(), event.to_string().as_bytes(), true, |_, body| {
        assert_eq!(body, json!({"action":"recall_stop","turn_id":"turno"}));
        stopped = true;
        Some(json!({"accepted":true}))
    });
    assert!(stopped && output.is_none());
    event["hook_event_name"] = json!("PostToolUse");
    assert!(handle(home.path(), event.to_string().as_bytes(), true, reject).is_none());
}

#[test]
fn memory_brief_codex_opens_every_source_with_the_brief() {
    let home = tempfile::tempdir().unwrap();
    let input = |source: &str| {
        json!({
            "cwd":"/projeto","hook_event_name":"SessionStart","model":"gpt-5.5",
            "permission_mode":"default","session_id":"codex-id","source":source,
            "transcript_path":"/codex/sessions/rollout.jsonl"
        })
        .to_string()
    };
    for source in ["startup", "resume", "clear", "compact", "fork"] {
        let output = handle(home.path(), input(source).as_bytes(), true, |sid, body| {
            assert_eq!(sid, "codex-id");
            assert_eq!(body, json!({"action":"brief"}));
            Some(json!({"context":"Memória do Hangar"}))
        });
        assert_eq!(
            output,
            Some(json!({"hookSpecificOutput":{
                "hookEventName":"SessionStart","additionalContext":"Memória do Hangar"
            }})),
            "{source}"
        );
    }
    let empty = handle(home.path(), input("startup").as_bytes(), true, |_, _| {
        Some(json!({"context":"  "}))
    });
    assert!(empty.is_none());
    assert!(!home.path().join(".claude").exists());
}
