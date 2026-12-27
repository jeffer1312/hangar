use std::path::Path;

use hangar_conversation_transfer::{
    DEFAULT_HISTORY_BUDGET, DossierHeader, ImportBoundary, ImportedContext, Store, TransferError,
    TransferPhase, TransferRecord, digest, dossier_text, portable_dossier, serialized_batches,
    verify_source,
};
use serde_json::json;

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(path).unwrap()
}
fn dossier(raw: &[u8]) -> Result<ImportedContext, TransferError> {
    portable_dossier(raw, &DossierHeader::default(), DEFAULT_HISTORY_BUDGET)
}
#[test]
fn transfer_dossier_follows_compaction_and_rejects_a_broken_chain() {
    let compact = dossier(&fixture("compacted_branch.jsonl")).unwrap();
    let history = dossier_text(&compact);
    for kept in ["original", "resposta antiga", "meta preservada", "resposta atual"] {
        assert!(history.contains(kept), "{kept} ficou de fora");
    }
    for rejected in [
        "resumo que não entra",
        "fork rejeitado",
        "duplicata posterior",
        "sidechain rejeitada",
    ] {
        assert!(!history.contains(rejected), "{rejected} entrou");
    }
    assert!(compact.selected_uuids.contains("instructions"));
    for (file, code) in [
        (
            "missing_parent.jsonl",
            "session_transfer_source_parent_missing",
        ),
        ("cycle.jsonl", "session_transfer_source_cycle"),
    ] {
        assert_eq!(dossier(&fixture(file)).unwrap_err().code, code);
    }
}

#[test]
fn transfer_dossier_rejects_partial_and_invalid_json_without_splitting_unicode() {
    for (raw, code) in [
        (b"{}".as_slice(), "session_transfer_source_partial_line"),
        (b"{broken}\n", "session_transfer_invalid_record"),
        (b"[]\n", "session_transfer_invalid_source_schema"),
    ] {
        assert_eq!(dossier(raw).unwrap_err().code, code);
    }
    for (open, close) in [("[", "]"), ("{\"nested\":", "}")] {
        let raw = format!("{}0{}\n", open.repeat(10000), close.repeat(10000));
        assert_eq!(
            dossier(raw.as_bytes()).unwrap_err().code,
            "session_transfer_invalid_record"
        );
    }
    let brackets = "[{}]\\\"".repeat(200);
    let raw = format!(
        "{}\n",
        json!({"type":"user","uuid":"brackets","parentUuid":null,"message":{"role":"user","content":brackets}})
    );
    assert!(dossier_text(&dossier(raw.as_bytes()).unwrap()).contains(&brackets));
    for separator in ['\u{2028}', '\u{2029}', '\u{85}'] {
        let content = format!("antes{separator}depois");
        let raw = format!(
            "{}\r\n",
            json!({"type":"user","uuid":"u","parentUuid":null,"message":{"role":"user","content":content}})
        );
        assert!(dossier_text(&dossier(raw.as_bytes()).unwrap()).contains(&content));
    }
}

#[test]
fn transfer_batches_keep_items_and_honor_exact_escaped_envelope() {
    use hangar_core::pycompat::pyjson;
    let item = json!({"type":"message","role":"user","content":[{"type":"input_text","text":"ação ".repeat(80)}]});
    let envelope = json!({"jsonrpc":"2.0","id":u64::MAX,"method":"thread/inject_items","params":{"threadId":"f".repeat(36),"items":[item.clone()]}});
    let exact = pyjson::dumps(&envelope, false).len() + 1;
    assert_eq!(
        serialized_batches(&[item.clone()], exact).unwrap(),
        vec![vec![item.clone()]]
    );
    assert_eq!(
        serialized_batches(&[item.clone()], exact - 1)
            .unwrap_err()
            .code,
        "session_transfer_source_item_too_large"
    );
    let items = vec![item; 8];
    let batches = serialized_batches(&items, exact).unwrap();
    assert_eq!(batches.len(), 8);
    assert_eq!(batches.concat(), items);
    assert!(serialized_batches(&[], 2048).unwrap().is_empty());
}

fn record() -> TransferRecord {
    TransferRecord {
        id: "00000000-0000-4000-8000-000000000001".into(),
        name: "session".into(),
        source_life: "k:old".into(),
        phase: TransferPhase::SourceStopped,
        source: None,
        origin_meta: json!({"key":"old","session_id":"original","jsonl":"/tmp/original.jsonl","headless":true}),
        destination_meta: Some(
            json!({"thread_id":"thread","codex_home":"/tmp/account","lifecycle_id":"k:old","key":"old"}),
        ),
        boundary: Some(ImportBoundary {
            thread_id: "thread".into(),
            rollout_path: "/tmp/rollout".into(),
            min_offset: 452,
            imported_item_ids: vec!["i0".into()],
            prefix_digest: None,
        }),
        error_code: None,
        inline_pending: None,
    }
}

#[test]
fn transfer_store_keeps_snapshot_private_and_rejects_corruption_or_stale_identity() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("store"));
    let original = dir.path().join("original.jsonl");
    let raw = b"original\r\n";
    std::fs::write(&original, raw).unwrap();
    let r = record();
    store.save(&r).unwrap();
    let saved = store
        .capture_snapshot_with_provider(&r, &original, "claude", vec!["u0".into()])
        .unwrap();
    let source = saved.source.as_ref().unwrap();
    assert_eq!(std::fs::read(&source.path).unwrap(), raw);
    verify_source(source).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&source.path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    assert_eq!(store.load(&r.id).unwrap(), Some(saved.clone()));
    let mut changed = saved.clone();
    changed.source_life = "k:new".into();
    assert!(store.save(&changed).is_err());
    changed = saved.clone();
    changed.origin_meta["api_key"] = json!("secret");
    assert!(store.save(&changed).is_err());
    changed = saved.clone();
    changed.phase = TransferPhase::Imported;
    store.save(&changed).unwrap();
    assert!(store.capture_snapshot_with_provider(&saved, &original, "claude", vec![]).is_err());
    std::fs::write(&source.path, b"changed").unwrap();
    assert!(verify_source(source).is_err());
    std::fs::write(store.base().join(format!("{}.json", r.id)), b"null").unwrap();
    assert!(store.load(&r.id).is_err());
    let mut healthy = r.clone();
    healthy.id = "00000000-0000-4000-8000-000000000002".into();
    healthy.name = "healthy".into();
    store.save(&healthy).unwrap();
    assert_eq!(
        store.incomplete_for_session("healthy").unwrap(),
        vec![healthy.clone()]
    );
    assert!(store.incomplete_for_session(&r.name).is_err());
    assert!(
        store
            .incomplete_for_session("unrelated")
            .unwrap()
            .is_empty()
    );
    let scan = store.scan_incomplete().unwrap();
    assert_eq!(scan.records, vec![healthy]);
    assert_eq!(scan.invalid_ids, vec![r.id.clone()]);
    let mut recovery = r.clone();
    assert!(store.begin_restore(&mut recovery).unwrap().is_none());
    assert_eq!(recovery.phase, TransferPhase::Restoring);
    assert_eq!(store.load(&r.id).unwrap(), Some(recovery.clone()));
    let preserved = store
        .base()
        .join("invalid")
        .join(format!("{}-{}.json", r.id, digest(b"null")));
    assert_eq!(std::fs::read(preserved).unwrap(), b"null");
    store.finish_restore(&mut recovery, Ok(())).unwrap();
    assert_eq!(
        store.load(&r.id).unwrap().unwrap().phase,
        TransferPhase::RolledBack
    );
    assert!(store.begin_restore(&mut recovery).unwrap().is_none());
    let failure = store
        .finish_restore(
            &mut recovery,
            Err(TransferError::new("session_transfer_source_changed")),
        )
        .unwrap_err();
    assert_eq!(failure.code, "session_transfer_restore_failed");
    assert_eq!(failure.params["phase"], "session_transfer_source_changed");
    let saved = store.load(&r.id).unwrap().unwrap();
    assert_eq!(saved.phase, TransferPhase::RestoreFailed);
    assert_eq!(
        saved.error_code.as_deref(),
        Some("session_transfer_source_changed")
    );
    let mut other = recovery.clone();
    other.origin_meta["key"] = json!("another-life");
    assert!(store.save_recovery(&other).is_err());
    assert!(store.begin_restore(&mut other).is_err());
    let record_path = store.base().join(format!("{}.json", r.id));
    std::fs::remove_file(&record_path).unwrap();
    std::fs::create_dir(&record_path).unwrap();
    assert!(store.save_recovery(&recovery).is_err());
    assert!(record_path.is_dir());
    assert_eq!(
        store.begin_restore(&mut recovery).unwrap().unwrap().code,
        "session_transfer_history_invalid"
    );
    assert_eq!(
        store
            .finish_restore(&mut recovery, Ok(()))
            .unwrap_err()
            .code,
        "session_transfer_history_invalid"
    );
    assert!(record_path.is_dir());
}

#[test]
fn transfer_store_association_survives_close_but_not_name_reuse_or_clear() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("store"));
    let mut r = record();
    store.save(&r).unwrap();
    assert!(
        store
            .for_session(&r.name, Some("k:new"), None, None, false)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .for_session(&r.name, None, None, None, true)
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .for_session(
                &r.name,
                Some("k:old"),
                None,
                Some(Path::new("/tmp/different.jsonl")),
                false
            )
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .for_session(&r.name, Some("k:new"), None, None, true)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .for_session(
                &r.name,
                None,
                Some(&json!({"session_id":"other"})),
                None,
                true
            )
            .unwrap()
            .is_none()
    );
    r.phase = TransferPhase::Complete;
    store.save(&r).unwrap();
    assert!(store.scan_incomplete().unwrap().records.is_empty());
    assert_eq!(
        store.for_thread("/tmp/account", "thread").unwrap(),
        Some(r.clone())
    );
    assert!(store.for_thread("/tmp/other", "thread").unwrap().is_none());
    let meta = json!({"provider":"codex","thread_id":"new-thread","codex_home":"/tmp/account","transfer_id":r.id});
    assert!(
        store
            .for_session(&r.name, Some("k:old"), Some(&meta), None, false)
            .unwrap()
            .is_none()
    );
}

#[test]
fn transfer_store_accepts_all_supported_source_providers_and_rejects_unknown() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let store = Store::new(dir.path().join("store"));
    let original = dir.path().join("original.jsonl");
    std::fs::write(&original, b"linha\n").expect("gravar snapshot");

    for (idx, provider) in ["claude", "antigravity", "codex", "kimi"]
        .into_iter()
        .enumerate()
    {
        let mut r = record();
        r.id = format!("00000000-0000-4000-8000-00000000001{idx}");
        store.save(&r).expect("salvar registro inicial");
        let captured = store
            .capture_snapshot_with_provider(&r, &original, provider, vec!["u0".into()])
            .expect("provedor suportado deve ser aceito");
        assert_eq!(
            captured.source.as_ref().expect("source gravado").provider,
            provider
        );
        assert_eq!(store.load(&r.id).expect("carregar registro"), Some(captured));
    }

    let mut invalid_rec = record();
    invalid_rec.id = "00000000-0000-4000-8000-000000000099".into();
    store.save(&invalid_rec).expect("salvar registro");
    let err = store
        .capture_snapshot_with_provider(&invalid_rec, &original, "desconhecido", vec!["u0".into()])
        .unwrap_err();
    assert_eq!(err.code, "session_transfer_invalid_record");

    // Provedor inválido não deve gravar snapshot órfão no disco.
    let isolated = Store::new(dir.path().join("isolated-store"));
    isolated.save(&invalid_rec).expect("salvar registro isolado");
    let orphan_err = isolated
        .capture_snapshot_with_provider(&invalid_rec, &original, "desconhecido", vec!["u0".into()])
        .unwrap_err();
    assert_eq!(orphan_err.code, "session_transfer_invalid_record");
    assert!(
        !isolated.base().join("snapshots").exists(),
        "provedor inválido não pode gravar snapshot órfão"
    );
}

#[test]
fn transfer_store_roundtrips_legacy_nine_field_and_inline_pending_records() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let store = Store::new(dir.path().join("store"));
    let r = record();
    store.save(&r).expect("salvar registro");

    // Simula arquivo legado com exatamente os 9 campos obrigatórios (sem inline_pending).
    let legacy_json = json!({
        "id": r.id,
        "name": r.name,
        "source_life": r.source_life,
        "phase": "source_stopped",
        "source": null,
        "origin_meta": r.origin_meta,
        "destination_meta": r.destination_meta,
        "boundary": r.boundary,
        "error_code": null
    });
    let record_path = store.base().join(format!("{}.json", r.id));
    std::fs::write(
        &record_path,
        serde_json::to_vec(&legacy_json).expect("serializar legado"),
    )
    .expect("gravar legado");
    let loaded = store
        .load(&r.id)
        .expect("registro legado de 9 campos deve carregar")
        .expect("registro existe");
    assert_eq!(loaded.inline_pending, None);

    // Grava inline_pending (10 campos) e verifica leitura, limpeza e consumo atômico.
    let dossier = "<hangar-handoff-context transfer_id=\"1\">\nResumo\n</hangar-handoff-context>";
    assert!(
        store
            .set_inline_pending(&r.id, dossier.to_owned())
            .expect("gravar inline_pending")
    );
    let with_inline = store
        .load(&r.id)
        .expect("registro com 10 campos deve carregar")
        .expect("registro existe");
    assert_eq!(with_inline.inline_pending.as_deref(), Some(dossier));

    assert!(
        store
            .clear_inline_pending(&r.id)
            .expect("limpar inline_pending")
    );
    assert!(
        !store
            .clear_inline_pending(&r.id)
            .expect("segunda limpeza retorna false")
    );
    assert_eq!(
        store
            .load(&r.id)
            .expect("recarregar após limpeza")
            .expect("registro existe")
            .inline_pending,
        None
    );

    assert!(
        store
            .set_inline_pending(&r.id, dossier.to_owned())
            .expect("regravar inline_pending")
    );
    assert_eq!(
        store
            .take_inline_pending(&r.id)
            .expect("consumir inline_pending")
            .as_deref(),
        Some(dossier)
    );
    assert_eq!(
        store
            .take_inline_pending(&r.id)
            .expect("segundo consumo retorna None"),
        None
    );

    // Campo desconhecido extra continua sendo recusado.
    let mut extra_field = legacy_json;
    extra_field["unknown_field"] = json!("nope");
    std::fs::write(
        &record_path,
        serde_json::to_vec(&extra_field).expect("serializar inválido"),
    )
    .expect("gravar inválido");
    assert_eq!(
        store.load(&r.id).unwrap_err().code,
        "session_transfer_invalid_record"
    );
}

proptest::proptest! {
    #[test]
    fn transfer_arbitrary_input_is_a_result_not_a_panic(raw in proptest::collection::vec(proptest::prelude::any::<u8>(),0..4096)) {let _=dossier(&raw);}
}
