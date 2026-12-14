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
    let path = dir.path().join(format!("{}.md", note.id));
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains(secret));
    assert!(raw.starts_with("---\ntype: Note\n"));
    assert!(dir.path().join(".git").is_dir());
    let index_md = std::fs::read_to_string(dir.path().join("index.md")).unwrap();
    assert!(index_md.contains("okf_version: \"0.2\""));
    let log_md = std::fs::read_to_string(dir.path().join("log.md")).unwrap();
    assert!(log_md.starts_with("# Directory Update Log\n"));

    for id in [
        "",
        "../fora",
        "fora\\arquivo",
        "C:arquivo",
        "a.b",
        "a/b",
        "index",
        "log",
        "con",
    ] {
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
fn private_store_rejects_redirected_file() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let target = other.path().join("externo.md");
    std::fs::write(&target, "").unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join("rota.md")).unwrap();
    let store = Store::new(dir.path());
    assert!(store.save(draft("rota", 0, "Texto")).is_err());
    assert_eq!(std::fs::metadata(target).unwrap().len(), 0);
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
    let mut source = draft(
        "fonte",
        0,
        "Solução [API](/api_42.md) [API](./api_42.md) [Fora](../fora.md)",
    );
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
            ..draft("fonte", 0, "Referência [API](/api_42.md)")
        })
        .unwrap();
    assert_eq!(store.search("api_42", 1).unwrap()[0].id, "api_42");
}

#[test]
fn index_never_copies_a_credential_from_an_external_markdown_edit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("nota", 0, "Arquivo")).unwrap();
    let path = dir.path().join("nota.md");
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
    let body = "Ver [Base](/base.md) [Base](./base.md#sec \"Fonte\") [Base](/base.md 'Ref') [Outro](https://example.com/base.md) [Fora](../fora.md) [Eu](/nova.md)";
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
        assert_eq!(relations.len(), 1);
        assert!(relations.contains(&json!({"kind":"link","id":id})));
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

#[test]
fn okf_bundle_keeps_one_file_per_note_clean_git_tree_and_survives_git_gc() {
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("decisao".into()),
            title: "Decisão inicial".into(),
            body: "Usar OKF v0.2 nativamente.".into(),
            kind: super::Kind::Decision,
            evidence: Some("RFC-01".into()),
            pinned: true,
            ..Default::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("decisao".into()),
            expected_revision: 1,
            title: "Decisão atualizada".into(),
            body: "Usar OKF v0.2 com Git local.".into(),
            kind: super::Kind::Decision,
            evidence: Some("RFC-02".into()),
            pinned: true,
            ..Default::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("descartar".into()),
            title: "Temporária".into(),
            body: "Será removida.".into(),
            ..Default::default()
        })
        .unwrap();
    store.delete("descartar", 1).unwrap();

    // Apenas um .md por conceito ativo + index.md + log.md (sem duplicação nem note-*).
    let mut md_files: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            name.ends_with(".md").then_some(name)
        })
        .collect();
    md_files.sort();
    assert_eq!(md_files, ["decisao.md", "index.md", "log.md"]);

    let raw = std::fs::read_to_string(dir.path().join("decisao.md")).unwrap();
    assert!(raw.contains("type: Decision"));
    assert!(raw.contains("status: stable"));
    assert!(raw.contains("resource: RFC-02"));
    assert!(raw.contains("revision: 2"));

    let index_md = std::fs::read_to_string(dir.path().join("index.md")).unwrap();
    assert!(index_md.contains("okf_version: \"0.2\""));
    assert!(index_md.contains("[Decisão atualizada](decisao.md)"));
    assert!(!index_md.contains("descartar.md"));

    let log_md = std::fs::read_to_string(dir.path().join("log.md")).unwrap();
    assert!(log_md.contains("**Deletion**"));
    assert!(log_md.contains("**Update**: Updated [Decisão atualizada](/decisao.md) (rev 2)."));
    assert!(log_md.contains("**Creation**: Created [Decisão inicial](/decisao.md)."));

    let git = |args: &[&str]| {
        Command::new("git")
            .current_dir(dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .args(args)
            .output()
            .unwrap()
    };
    let status = git(&["status", "--porcelain"]);
    assert!(status.status.success());
    assert!(
        status.stdout.is_empty(),
        "working tree deve ficar limpo: {}",
        String::from_utf8_lossy(&status.stdout)
    );

    // Compacta refs em packed-refs para confirmar que leitura/histórico/delete continuam íntegros.
    assert!(git(&["pack-refs", "--all", "--prune"]).status.success());
    assert!(dir.path().join(".git/packed-refs").is_file());
    assert!(store.is_deleted("descartar").unwrap());
    let history = store.history("decisao").unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].body, "Usar OKF v0.2 com Git local.");
    assert_eq!(history[1].body, "Usar OKF v0.2 nativamente.");
}

#[test]
fn git_recovery_completes_interrupted_writes_deletes_and_ignores_ref_locks() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let first = store.save(draft("nota", 0, "Versão 1")).unwrap();

    // Simula arquivo .lock deixado por SIGKILL durante update-ref.
    std::fs::write(
        dir.path().join(".git/refs/hangar/notes/nota/rev/2.lock"),
        b"lock",
    )
    .unwrap();
    assert_eq!(super::revisions(&store, "nota").unwrap(), [1]);
    assert_eq!(store.get("nota").unwrap().body, "Versão 1");

    // Simula queda depois de sobrescrever nota.md para r2, mas antes de publicar a ref r2.
    let mut second = first.clone();
    second.revision = 2;
    second.body = "Versão 2".into();
    let rendered = super::okf::render_note(&second).unwrap();
    std::fs::write(dir.path().join("nota.md"), rendered).unwrap();
    let pending = serde_json::json!({ "Write": { "note": second, "is_create": false } });
    std::fs::write(dir.path().join("git.pending"), pending.to_string()).unwrap();

    let recovered = Store::new(dir.path());
    assert_eq!(recovered.get("nota").unwrap().revision, 2);
    assert_eq!(recovered.get("nota").unwrap().body, "Versão 2");
    assert!(!dir.path().join("git.pending").exists());
    assert_eq!(recovered.history("nota").unwrap().len(), 2);

    // Simula queda após remover nota.md durante delete, antes de gravar a ref deleted.
    std::fs::remove_file(dir.path().join("nota.md")).unwrap();
    let pending_del = serde_json::json!({ "Delete": { "id": "nota", "expected_revision": 2 } });
    std::fs::write(dir.path().join("git.pending"), pending_del.to_string()).unwrap();
    assert!(recovered.is_deleted("nota").unwrap());
    assert!(!dir.path().join("git.pending").exists());
}
