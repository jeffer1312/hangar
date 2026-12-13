use std::sync::Barrier;

use super::{Draft, Store};
use crate::Error;

fn draft(id: &str, revision: u64, body: &str) -> Draft {
    Draft {
        id: Some(id.into()),
        expected_revision: revision,
        title: "Decisão".into(),
        body: body.into(),
        ..Default::default()
    }
}

#[test]
fn concurrent_edits_preserve_the_original_and_accept_one_writer() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let original = "Primeira escolha.\n---\n\n# Referências\n";
    assert!(store.save(draft("rota", 0, original)).is_ok());

    let start = Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let workers = ["Segunda", "Terceira"].map(|body| {
            let start = &start;
            let store = &store;
            scope.spawn(move || {
                start.wait();
                store.save(draft("rota", 1, body))
            })
        });
        workers.map(|worker| worker.join().unwrap())
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(Error::Conflict)))
            .count(),
        1
    );

    let history = Store::new(dir.path()).history("rota").unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].revision, 2);
    assert_eq!(
        history[0].body,
        results.into_iter().find_map(Result::ok).unwrap().body
    );
    assert_eq!(history[1].revision, 1);
    assert_eq!(history[1].body, original);
}

#[test]
fn private_markdown_rejects_invalid_paths_and_scrubs_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let secret = "segredo-sintético";
    let draft_with_evidence = Draft {
        id: None,
        title: format!("Rota com password={secret}"),
        body: format!("Passo com token={secret}"),
        evidence: Some(format!("Fonte com api_key={secret}")),
        ..Default::default()
    };
    let note = store.save(draft_with_evidence).unwrap();
    let stored = &store.history(&note.id).unwrap()[0];
    assert_eq!(stored.title, "Rota com password=***");
    assert_eq!(stored.body, "Passo com token=***");
    assert_eq!(stored.evidence.as_deref(), Some("Fonte com api_key=***"));
    let path = dir.path().join(format!("note-{}/1.md", note.id));
    assert!(!std::fs::read_to_string(path).unwrap().contains(secret));

    for id in ["", "../fora", "fora\\arquivo", "C:arquivo", "a.b", "a/b"] {
        assert!(matches!(
            store.save(draft(id, 0, "Texto")),
            Err(Error::Invalid)
        ));
    }
    assert!(matches!(
        store.save(draft("grande", 0, &"á".repeat(32769))),
        Err(Error::Invalid)
    ));
    assert!(matches!(
        store.save(draft("vazia", 0, " \n")),
        Err(Error::Invalid)
    ));
}

#[cfg(unix)]
#[test]
fn private_store_rejects_redirected_directory() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(other.path(), dir.path().join("note-rota")).unwrap();
    let store = Store::new(dir.path());
    assert!(store.save(draft("rota", 0, "Texto")).is_err());
    assert_eq!(other.path().read_dir().unwrap().count(), 0);
}

#[test]
fn memory_scope_and_recovery_preserves_deletion_even_without_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let original = store.save(draft("rota", 0, "Primeiro ajuste")).unwrap();
    store.save(draft("cache", 0, "Outro ajuste")).unwrap();
    assert_eq!(store.search("ajuste", 10).unwrap().len(), 2);
    assert!(matches!(store.delete("rota", 2), Err(Error::Conflict)));
    assert_eq!(store.get("rota").unwrap().body, original.body);
    store.delete("rota", original.revision).unwrap();

    let db = dir.path().join("index.sqlite3");
    std::fs::write(&db, b"interrompido").unwrap();
    let recovered = Store::new(dir.path());
    let hits = recovered.search("ajuste", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "cache");
    std::fs::remove_file(&db).unwrap();
    recovered.rebuild().unwrap();
    assert_eq!(recovered.get("cache").unwrap().body, "Outro ajuste");
    assert!(matches!(recovered.get("rota"), Err(Error::NotFound)));
    assert!(matches!(recovered.history("rota"), Err(Error::NotFound)));
    assert!(matches!(
        recovered.save(draft("rota", 0, "Duplicada")),
        Err(Error::Conflict)
    ));
    assert!(recovered.search("primeiro", 10).unwrap().is_empty());
}

#[test]
fn memory_rank_current_evidence_tracks_renames_and_live_links() {
    use super::Validity;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(draft("api_42", 0, "Solução descartada"))
        .unwrap();
    let mut source = draft("fonte", 0, "Solução [[api_42]] [[api_42]] [[../fora]]");
    source.evidence = Some("handler::listar_itens".into());
    source.pinned = true;
    let saved = store.save(source).unwrap();
    assert_eq!(saved.links, ["api_42"]);
    let mut renamed = draft("api_42", 1, "Solução atual");
    renamed.title = "Outra rota".into();
    store.save(renamed).unwrap();
    for validity in [
        Validity::Superseded,
        Validity::Invalid,
        Validity::Conflicted,
    ] {
        store
            .save(Draft {
                validity,
                ..draft(&format!("{validity:?}").to_lowercase(), 0, "Solução antiga")
            })
            .unwrap();
    }
    store.rebuild().unwrap();

    let hits = store.search("solucao", 10).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].id, "fonte");
    assert_eq!(hits[1].id, "api_42");
    assert_eq!(hits[1].title, "Outra rota");
    assert_eq!(hits[1].backlinks, ["fonte"]);
    assert_eq!(store.get("api_42").unwrap().backlinks, ["fonte"]);
    assert_eq!(
        store.search("handler::listar_itens", 1).unwrap()[0].id,
        "fonte"
    );
    assert!(store.search("descartada", 4).unwrap().is_empty());
    assert_eq!(
        store.history("api_42").unwrap()[1].body,
        "Solução descartada"
    );
    assert_eq!(store.search("", 1).unwrap()[0].id, "fonte");
    assert!(store.search("() * -", 10).unwrap().is_empty());
    store.delete("fonte", 1).unwrap();
    assert!(store.get("api_42").unwrap().backlinks.is_empty());
    assert_eq!(store.search("api_42", 1).unwrap()[0].id, "api_42");
}

#[test]
fn index_recovers_from_a_missing_search_table() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("escolha", 0, "Decisão")).unwrap();
    store.rebuild().unwrap();

    let db = rusqlite::Connection::open(dir.path().join("index.sqlite3")).unwrap();
    db.execute_batch("DROP TABLE notes").unwrap();
    drop(db);

    let results = store.search("decisão", 1);
    assert!(results.is_ok());
    assert_eq!(results.unwrap()[0].id, "escolha");
}

#[test]
fn index_ranks_exact_id_above_pinned_references() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("api_42", 0, "O contrato")).unwrap();
    store
        .save(Draft {
            pinned: true,
            ..draft("fonte", 0, "Referência [[api_42]]")
        })
        .unwrap();
    assert_eq!(store.search("api_42", 1).unwrap()[0].id, "api_42");
}

#[test]
fn index_never_copies_a_credential_from_an_external_markdown_edit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("nota", 0, "Arquivo")).unwrap();
    let path = dir.path().join("note-nota/1.md");
    let markdown = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, format!("{markdown}\npassword=credencialexterna")).unwrap();
    store.rebuild().unwrap();
    assert!(store.search("credencialexterna", 1).unwrap().is_empty());
    let hits = store.search_hits("arquivo", 1).unwrap();
    assert_eq!(hits[0].note.id, "nota");
    assert!(!hits[0].snippet.contains("credencialexterna"));
    let index = std::fs::read(dir.path().join("index.sqlite3")).unwrap();
    let secret = b"credencialexterna";
    assert!(!index.windows(secret.len()).any(|bytes| bytes == secret));
    assert_eq!(store.get("nota").unwrap().body, "Arquivo\npassword=***");
}

#[test]
fn batch_deletion_validates_every_note_and_survives_replay() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Uma decisão")).unwrap();
    store.save(draft("b", 0, "Outra decisão")).unwrap();
    let mut versions = [("a".to_owned(), 1), ("b".to_owned(), 2)];
    assert!(matches!(
        store.delete_batch(&versions),
        Err(Error::Conflict)
    ));
    assert_eq!(store.current_notes().unwrap().len(), 2);
    versions[1].1 = 1;
    store.delete_batch(&versions).unwrap();
    store.delete_batch(&versions).unwrap();
    assert!(store.is_deleted("a").unwrap());
    assert!(store.is_deleted("b").unwrap());
    assert!(store.current_notes().unwrap().is_empty());
}

#[test]
fn search_hit_preserves_navigable_ids_and_typed_incoming_relations() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("base", 0, "Decisão inicial")).unwrap();
    let body = "Ver [[base]] [[solves:base]] [[derived_from:base]] [[supersedes:base]] [[solves:base]] [[outro:base]] [[solves:../fora]]";
    store.save(draft("nova", 0, body)).unwrap();
    store.rebuild().unwrap();

    let source = json!(store.search_hits("ver", 1).unwrap()[0]);
    assert_eq!(source["links"], json!(["base"]));
    let target = json!(store.read_hit("base").unwrap());
    assert_eq!(target["backlinks"], json!(["nova"]));
    for (value, id) in [
        (&source["relations"], "base"),
        (&target["incoming_relations"], "nova"),
    ] {
        let relations = value.as_array().expect("relações");
        assert_eq!(relations.len(), 4);
        for kind in ["link", "solves", "supersedes", "derived_from"] {
            assert!(relations.contains(&json!({"kind":kind,"id":id})));
        }
    }
    store.save(draft("nova", 1, "Referência removida")).unwrap();
    assert_eq!(
        json!(store.read_hit("base").unwrap())["incoming_relations"],
        json!([])
    );
}

#[test]
fn search_hit_exposes_a_relevant_snippet_and_unverified_source() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let text = format!(
        "Início. {}Relação entre créditos e débitos.",
        "preâmbulo ".repeat(100)
    );
    store.save(draft("registro", 0, &text)).unwrap();
    let hit = json!(store.search_hits("creditos", 1).unwrap()[0]);
    let snippet = hit["snippet"].as_str().expect("trecho da consulta");
    assert!(snippet.contains("créditos e débitos"));
    assert!(!snippet.contains("Início"));
    assert_eq!(hit["origin"], "declared");
    assert_eq!(hit["evidence_status"], "not_provided");
    let mut with_evidence = draft("registro", 1, "Nova versão");
    with_evidence.evidence = Some("Referência escrita pelo dono".into());
    store.save(with_evidence).unwrap();
    let hit = json!(store.read_hit("registro").unwrap());
    assert_eq!(hit["origin"], "declared");
    assert_eq!(hit["evidence_status"], "unverified");

    let mut summary = draft("resumo", 0, "Versão do resumo");
    summary.kind = super::Kind::Summary;
    summary.evidence = Some(
        json!({"provider":"codex","conversation":"a","first":"1","last":"2","sources":["1"]})
            .to_string(),
    );
    store.save(summary).unwrap();
    let hit = json!(store.read_hit("resumo").unwrap());
    assert_eq!(hit["origin"], "transcript");
    assert_eq!(hit["evidence_status"], "unverified");
}
