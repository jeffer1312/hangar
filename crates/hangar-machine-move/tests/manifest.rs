use hangar_machine_move::manifest::{AgentProvider as Provider, Conversation, ConversationFile, Manifest, SessionManifest, SourceManifest, Surface, FORMAT};

fn sample(conversation: Conversation) -> Manifest {
    Manifest {
        format: FORMAT,
        id: "t3-move".into(),
        session: SessionManifest {
            name: "work".into(), provider: Provider::Codex, surface: Surface::Headless, model: Some("gpt".into()),
            effort: Some("high".into()), permission: Some("Full Access".into()), engine: None,
        },
        git: hangar_machine_move::git::GitManifest {
            id: "mv1".into(), branch: Some("feat".into()), tip: "a".repeat(40), index: "b".repeat(40),
            worktree: "c".repeat(40), origin: "https://host/r.git".into(), bundle_sha256: "d".repeat(64), bytes: 10, state: None,
        },
        conversation,
        queue: vec![serde_json::json!({"id": "q1", "text": "next"})],
        files: Vec::new(),
        items: Vec::new(), there: Vec::new(),
        source: SourceManifest { machine: "a".into(), os: "linux".into(), cwd: "/src/work".into() },
    }
}

#[test]
fn manifest_round_trips_native_and_summary() {
    let native = sample(Conversation::Native {
        session_id: "sid".into(),
        files: vec![ConversationFile { path: "conversation/sid.jsonl".into(), sha256: "00".repeat(32), bytes: 12 }],
    });
    let summary = sample(Conversation::Summary { text: "resumo".into() });
    for manifest in [native, summary] {
        assert_eq!(Manifest::parse(&manifest.to_json()).unwrap(), manifest);
    }
    let json: serde_json::Value = serde_json::from_slice(&sample(Conversation::Summary { text: "x".into() }).to_json()).unwrap();
    assert_eq!(json["format"], 1);
    assert_eq!(json["conversation"]["mode"], "summary");
    assert_eq!(json["session"]["provider"], "codex");
}

#[test]
fn other_format_or_garbage_is_refused_with_code() {
    let mut json: serde_json::Value = serde_json::from_slice(&sample(Conversation::Summary { text: "x".into() }).to_json()).unwrap();
    json["format"] = 99.into();
    assert_eq!(Manifest::parse(&serde_json::to_vec(&json).unwrap()).unwrap_err().code(), "machine_move_manifest_version");
    assert_eq!(Manifest::parse(b"{\"format\": 1}").unwrap_err().code(), "machine_move_manifest_invalid");
}
