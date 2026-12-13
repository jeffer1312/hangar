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
    let flags = overrides(&format!("/bin/hangar {MODE} {}", "a".repeat(32)));
    let state = &flags["hooks.state"];
    assert_eq!(state.as_table().unwrap().len(), EVENTS.len());
    assert_eq!(
        state["/<session-flags>/config.toml:post_tool_use:0:0"]["trusted_hash"].as_str(),
        Some("sha256:b9145f7c17064eaca25bfd89f56ba07dd22bdf7969a72f77563602b5aba7f36f")
    );
    let other = overrides(&format!("/bin/hangar {MODE} {}", "b".repeat(32)));
    for (event, label) in EVENTS {
        let key = format!("/<session-flags>/config.toml:{label}:0:0");
        assert_ne!(state[&key], other["hooks.state"][&key]);
        let key = format!("hooks.{event}");
        let via_thread = json!(&flags[&key]);
        assert_eq!(via_thread[0]["hooks"][0]["timeout"], 2);
        assert_eq!(via_thread[0]["hooks"][0]["type"], "command");
    }
    let with_spaces = overrides(r#"'/pasta com espaço/hangar' codex-recall-hook abc"#);
    for (_, value) in with_spaces {
        let via_cli = value.to_string().parse::<toml::Value>().unwrap();
        assert_eq!(json!(via_cli), json!(value));
    }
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
        handle(home.path(), submit.as_bytes(), |sid, body| {
            assert_eq!(sid, "codex-id");
            assert_eq!(
                body,
                json!({"action":"recall_start","turn_id":"turno-1","query":"Pedido inicial"})
            );
            Some(json!({"accepted":true}))
        })
        .is_none()
    );
    assert!(handle(home.path(), other.as_bytes(), reject).is_none());
    let output = handle(home.path(), take.as_bytes(), |_, body| {
        assert_eq!(body, json!({"action":"recall_take","turn_id":"turno-1"}));
        Some(json!({"context":"Histórico disponível","pending":false}))
    });
    assert_eq!(
        output,
        Some(json!({"hookSpecificOutput":{
            "hookEventName":"PostToolUse","additionalContext":"Histórico disponível"
        }}))
    );
    assert!(handle(home.path(), take.as_bytes(), reject).is_none());
}

#[test]
fn memory_recall_codex_ignores_subagents_and_cancels_on_interrupt() {
    let home = tempfile::tempdir().unwrap();
    let mut event = json!({"session_id":"id","turn_id":"turno","hook_event_name":"UserPromptSubmit","prompt":"Pedido"});
    let reject = |_: &str, _: Value| panic!("consulta indevida");
    for field in ["agent_id", "parent_thread_id"] {
        let mut child = event.clone();
        child[field] = json!("filha");
        assert!(handle(home.path(), child.to_string().as_bytes(), reject).is_none());
    }
    assert!(!home.path().join(".claude").exists());
    handle(home.path(), event.to_string().as_bytes(), |_, _| {
        Some(json!({"accepted":true}))
    });
    event["hook_event_name"] = json!("Interrupt");
    let mut stopped = false;
    let output = handle(home.path(), event.to_string().as_bytes(), |_, body| {
        assert_eq!(body, json!({"action":"recall_stop","turn_id":"turno"}));
        stopped = true;
        Some(json!({"accepted":true}))
    });
    assert!(stopped && output.is_none());
    event["hook_event_name"] = json!("PostToolUse");
    assert!(handle(home.path(), event.to_string().as_bytes(), reject).is_none());
}
