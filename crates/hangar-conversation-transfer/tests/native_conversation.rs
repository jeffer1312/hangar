use hangar_conversation_transfer::{
    ConversationSource, DossierHeader, ImportBoundary, Store, TransferPhase, TransferRecord, digest,
};
use serde_json::json;

#[test]
fn native_conversation_is_found_without_a_sidecar_or_the_original_account_path() {
    let home = tempfile::tempdir().unwrap();
    let store = Store::new(home.path().join("transfers"));
    let source = home.path().join("source.jsonl");
    let raw = b"{\"uuid\":\"u\",\"type\":\"user\",\"parentUuid\":null,\"message\":{\"role\":\"user\",\"content\":\"Pedido\"}}\n";
    std::fs::write(&source, raw).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    let thread = "22222222-2222-4222-8222-222222222222";
    let record = TransferRecord {
        id: id.into(),
        name: "conversation".into(),
        source_life: "k:key".into(),
        phase: TransferPhase::Complete,
        source: Some(ConversationSource {
            path: source.to_string_lossy().into_owned(),
            provider: "claude".into(),
            digest: digest(raw),
            selected_uuids: vec!["u".into()],
        }),
        origin_meta: json!({"provider":"antigravity","key":"key"}),
        destination_meta: Some(
            json!({"provider":"claude","key":"key","session_id":thread,"config_dir":"/old-account","jsonl":"/old-account/conversation.jsonl","lifecycle_id":"k:key"}),
        ),
        boundary: Some(ImportBoundary {
            thread_id: thread.into(),
            rollout_path: "/old-account/conversation.jsonl".into(),
            min_offset: 100,
            imported_item_ids: Vec::new(),
            prefix_digest: Some(digest(b"prefix\n")),
        }),
        error_code: None,
        inline_pending: None,
    };
    store.save(&record).unwrap();
    assert_eq!(
        store
            .for_conversation("claude", thread)
            .unwrap()
            .map(|r| r.id),
        Some(id.into())
    );
    assert_eq!(
        store
            .for_conversation("claude", thread)
            .unwrap()
            .unwrap()
            .name,
        "conversation"
    );
    assert!(store.for_conversation("codex", thread).unwrap().is_none());
    assert!(
        store
            .for_conversation("claude", "33333333-3333-4333-8333-333333333333")
            .unwrap()
            .is_none()
    );
}

#[test]
fn composed_history_survives_a_second_provider_switch_without_the_first_injected_copy() {
    let rows = [
        json!({"uuid":"agy-user","type":"user","parentUuid":null,"message":{"role":"user","content":"Pedido original do Antigravity que não coube na primeira seleção"}}),
        json!({"uuid":"agy-answer","type":"assistant","parentUuid":"agy-user","message":{"role":"assistant","content":[{"type":"text","text":"Resposta original do Antigravity"}]}}),
        json!({"uuid":"claude-user","type":"user","parentUuid":"injected-copy","message":{"role":"user","content":"Pedido novo no Claude"}}),
        json!({"uuid":"claude-answer","type":"assistant","parentUuid":"claude-user","message":{"role":"assistant","content":[{"type":"text","text":"Continuação no Claude"}]}}),
    ].iter().map(|row|format!("{row}\n")).collect::<Vec<_>>();
    let raw = hangar_conversation_transfer::compose_snapshot(&rows).unwrap();
    let header = DossierHeader { source_path: "/archive/second-switch.jsonl".into(), ..DossierHeader::default() };
    let context = hangar_conversation_transfer::portable_dossier(&raw, &header, 16000).unwrap();
    let encoded = serde_json::to_string(&context.items).unwrap();
    assert!(encoded.contains("Pedido original do Antigravity que não coube na primeira seleção"));
    assert!(encoded.contains("Resposta original do Antigravity"));
    assert!(encoded.contains("Pedido novo no Claude") && encoded.contains("Continuação no Claude"));
    assert!(!encoded.contains("injected-copy"));
    assert_eq!(context.selected_uuids.len(), 4);
}
