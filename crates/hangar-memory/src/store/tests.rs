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
    assert!(!note.id.contains("segredo"));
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
        "a/b/c",
        "/a",
        "a/",
        "decisions/index",
        "decisions/log",
        "decisions/rev",
        "index",
        "log",
        "con",
    ] {
        assert!(matches!(
            store.save(draft(id, 0, "Texto")),
            Err(Error::Invalid)
        ));
    }
    // IDs planos aceitos antes das pastas continuam válidos.
    for id in ["rev", "undone", "deleted"] {
        store.save(draft(id, 0, "Texto")).unwrap();
        assert_eq!(store.get(id).unwrap().body, "Texto");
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

#[cfg(unix)]
#[test]
fn a_linked_folder_above_the_store_works_and_a_link_inside_it_is_still_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    let linked = dir.path().join("linked");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let store = Store::new(&linked.join("project"));
    store.save(draft("rota", 0, "Texto do ajuste")).unwrap();
    assert_eq!(store.search("ajuste", 10).unwrap().len(), 1);

    let database = real.join("project/.hangar/index.sqlite3");
    super::open_database(&database, false).unwrap();
    let file = real.join("project/.hangar/file.sqlite3");
    std::os::unix::fs::symlink(&database, &file).unwrap();
    std::os::unix::fs::symlink(real.join("project/.hangar"), real.join("project/runtime")).unwrap();
    std::os::unix::fs::symlink(real.join("project"), real.join("other")).unwrap();
    for linked in [
        file,
        real.join("project/runtime/index.sqlite3"),
        real.join("other/.hangar/index.sqlite3"),
    ] {
        assert!(matches!(
            super::open_database(&linked, false),
            Err(Error::Unavailable)
        ));
    }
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

    let db = dir.path().join(".hangar/index.sqlite3");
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

    let db = rusqlite::Connection::open(dir.path().join(".hangar/index.sqlite3")).unwrap();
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
    let index = std::fs::read(dir.path().join(".hangar/index.sqlite3")).unwrap();
    let secret = b"credencialexterna";
    assert!(!index.windows(secret.len()).any(|bytes| bytes == secret));
    assert_eq!(store.get("nota").unwrap().body, "Arquivo\npassword=***");
}

#[test]
fn read_meta_doc_scrubs_a_credential_added_outside_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("nota", 0, "Arquivo")).unwrap();
    let path = dir.path().join("log.md");
    let log = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{log}\npassword=credencialexterna\n")).unwrap();
    let doc = store.read_meta_doc("log").unwrap().unwrap();
    assert!(!doc.body.contains("credencialexterna"));
    assert!(doc.body.contains("password=***"));
}

#[test]
fn search_finds_a_term_whose_accent_only_the_index_folds() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            title: "Větve".into(),
            ..draft("vetve", 0, "Ramos do repositório")
        })
        .unwrap();
    assert_eq!(store.search("větve", 5).unwrap()[0].id, "vetve");
}

#[test]
fn inbox_directory_named_like_a_note_does_not_block_ingestion() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join("arquivo.md")).unwrap();
    std::fs::write(inbox.join("rascunho.md"), "# Rascunho\n\nTexto solto.\n").unwrap();
    let store = Store::new(dir.path());
    assert_eq!(store.ingest_inbox().unwrap().len(), 1);
    store.rebuild().unwrap();
    assert_eq!(store.search("solto", 5).unwrap()[0].id, "inbox/rascunho");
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
fn search_hit_preserves_navigable_ids_in_both_directions() {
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
    store.save(draft("nova", 1, "Referência removida")).unwrap();
    assert_eq!(
        store.read_hit("base").unwrap().note.backlinks,
        Vec::<String>::new()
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
    std::fs::write(dir.path().join(".hangar/git.pending"), pending.to_string()).unwrap();

    let recovered = Store::new(dir.path());
    assert_eq!(recovered.get("nota").unwrap().revision, 2);
    assert_eq!(recovered.get("nota").unwrap().body, "Versão 2");
    assert!(!dir.path().join(".hangar/git.pending").exists());
    assert_eq!(recovered.history("nota").unwrap().len(), 2);

    // Simula queda após remover nota.md durante delete, antes de gravar a ref deleted.
    std::fs::remove_file(dir.path().join("nota.md")).unwrap();
    let pending_del = serde_json::json!({ "Delete": { "id": "nota", "expected_revision": 2 } });
    std::fs::write(
        dir.path().join(".hangar/git.pending"),
        pending_del.to_string(),
    )
    .unwrap();
    assert!(recovered.is_deleted("nota").unwrap());
    assert!(!dir.path().join(".hangar/git.pending").exists());
}

/// O que a queda da máquina deixa de um arquivo que não foi para o disco.
fn emptied_by_a_crash(path: &std::path::Path) {
    std::fs::remove_file(path).unwrap();
    std::fs::write(path, "").unwrap();
}

/// Uma nota gravada, o último commit esvaziado e outra gravação parada no meio. Devolve o objeto do commit
/// e o conteúdo que ele tinha.
fn store_with_a_lost_commit(root: &std::path::Path) -> (Store, std::path::PathBuf, Vec<u8>) {
    let store = Store::new(root);
    store.save(draft("nota", 0, "Azul")).unwrap();
    let head = std::fs::read_to_string(root.join(".git/refs/heads/main")).unwrap();
    let (dir, name) = head.trim().split_at(2);
    let object = root.join(".git/objects").join(dir).join(name);
    let bytes = std::fs::read(&object).unwrap();
    emptied_by_a_crash(&object);
    assert!(store.save(draft("outra", 0, "Verde")).is_err());
    (store, object, bytes)
}

fn retry(pending: &std::path::Path) -> super::git::Retry {
    super::git::retries().get(pending).unwrap().clone()
}

fn set_wait(pending: &std::path::Path, wait: std::time::Duration) {
    super::git::retries().get_mut(pending).unwrap().wait = wait;
}

const LONG_WAIT: std::time::Duration = std::time::Duration::from_secs(3600);

#[test]
fn a_failed_recovery_neither_repeats_on_every_read_nor_rewrites_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (store, object, bytes) = store_with_a_lost_commit(root);
    let pending = root.join(".hangar/git.pending");
    // Os catálogos são refeitos de todas as notas: se voltarem, a tentativa passou do teste barato.
    let catalogs = [root.join("index.md"), root.join("log.md")];
    for file in &catalogs {
        std::fs::remove_file(file).unwrap();
    }
    assert!(matches!(store.get("nota"), Err(Error::Unavailable)));
    let first = retry(&pending);
    assert!(first.cause.contains("cat-file"), "{}", first.cause);

    set_wait(&pending, LONG_WAIT);
    assert!(matches!(store.get("nota"), Err(Error::Unavailable)));
    assert_eq!(retry(&pending).at, first.at, "dentro da espera não há tentativa");

    set_wait(&pending, std::time::Duration::ZERO);
    assert!(matches!(store.get("nota"), Err(Error::Unavailable)));
    assert!(retry(&pending).at > first.at);
    assert!(catalogs.iter().all(|file| !file.exists()));

    // Reparado o histórico, a operação pendente se conclui.
    std::fs::write(&object, bytes).unwrap();
    set_wait(&pending, std::time::Duration::ZERO);
    assert_eq!(store.get("nota").unwrap().body, "Azul");
    assert_eq!(store.get("outra").unwrap().body, "Verde");
    assert!(!pending.exists());
    assert!(!super::git::retries().contains_key(&pending));
}

#[test]
fn a_changed_or_removed_pending_operation_does_not_wait_for_the_previous_failure() {
    for removed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (store, object, bytes) = store_with_a_lost_commit(root);
        let pending = root.join(".hangar/git.pending");
        assert!(store.get("nota").is_err());
        set_wait(&pending, LONG_WAIT);
        std::fs::write(&object, bytes).unwrap();
        if removed {
            std::fs::remove_file(&pending).unwrap();
        } else {
            let text = std::fs::read_to_string(&pending).unwrap();
            std::fs::write(&pending, text + "\n").unwrap();
        }
        assert_eq!(store.get("nota").unwrap().body, "Azul", "{removed}");
        assert!(!super::git::retries().contains_key(&pending), "{removed}");
    }
}

#[test]
fn a_failed_recovery_keeps_the_reason_without_the_text_of_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let store = Store::new(root);
    let note = store.save(draft("nota", 0, "Azul")).unwrap();
    let pending = root.join(".hangar/git.pending");
    let whole = serde_json::json!({ "Write": { "note": note, "is_create": true } }).to_string();

    std::fs::write(&pending, &whole[..whole.len() - 4]).unwrap();
    assert!(store.get("nota").is_err());
    assert!(retry(&pending).cause.starts_with("git.pending ilegível"));
    std::fs::write(&pending, r#"{"Segredo da nota":1}"#).unwrap();
    assert!(store.get("nota").is_err());
    assert!(!retry(&pending).cause.contains("Segredo"));

    // O mesmo caminho do disco cheio: quem falha é a gravação do arquivo, não o Git.
    let log = root.join("log.md");
    std::fs::remove_file(&log).unwrap();
    std::fs::create_dir(&log).unwrap();
    let reason = std::fs::read_to_string(&log).unwrap_err().to_string();
    std::fs::write(&pending, &whole).unwrap();
    assert!(store.get("nota").is_err());
    assert_eq!(retry(&pending).cause, reason);
}

#[test]
fn a_repeated_operation_does_not_repeat_its_log_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let store = Store::new(root);
    store.save(draft("nota", 0, "Versão 1")).unwrap();
    let second = store.save(draft("nota", 1, "Versão 2")).unwrap();
    let pending = serde_json::json!({ "Write": { "note": second, "is_create": false } });
    for _ in 0..2 {
        std::fs::write(root.join(".hangar/git.pending"), pending.to_string()).unwrap();
        assert_eq!(store.get("nota").unwrap().revision, 2);
    }
    let log = std::fs::read_to_string(root.join("log.md")).unwrap();
    assert_eq!(log.matches("(rev 2)").count(), 1);
}

#[test]
fn local_search_handles_natural_phrases_plurals_typos_and_confidence() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("pbuilder".into()),
            title: "PBuilder: publicação de build no Backblaze".into(),
            body: "O pBuilder.exe em .NET envia os artefatos da build para o bucket B2.".into(),
            ..Draft::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("authentik".into()),
            title: "Authentik: formato de redirect_uris no OAuth2Provider".into(),
            body: "Usar lista com url e matching_mode ao configurar redirect_uris no Authentik."
                .into(),
            ..Draft::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("cert".into()),
            title: "Decisões do certificado do servidor PSS".into(),
            body: "Regra do certificado TLS instalado no servidor do cliente.".into(),
            ..Draft::default()
        })
        .unwrap();
    // Nota fixada genérica com a palavra "build" não deve vencer relevância real de "pbuilder".
    store
        .save(Draft {
            id: Some("pinned-ruido".into()),
            title: "Resumo geral".into(),
            body: "Anotação fixa citando build de passagem.".into(),
            pinned: true,
            ..Draft::default()
        })
        .unwrap();

    // Frase natural com stopwords e sem acento -> deve achar em #1 com alta confiança.
    let phrase = store
        .search_local("como funciona a publicacao de build no pbuilder", 5)
        .unwrap();
    assert_eq!(phrase.hits[0].note.id, "pbuilder");
    assert!(phrase.confident);

    // Plurais PT-BR ("certificados servidores pss") -> stemming resolve em #1 com alta confiança.
    let plural = store.search_local("certificados servidores pss", 5).unwrap();
    assert_eq!(plural.hits[0].note.id, "cert");
    assert!(plural.confident);

    // Typo ("authetik redirect") -> correção Damerau-Levenshtein via fts5vocab resolve em #1.
    let typo = store.search_local("authetik redirect", 5).unwrap();
    assert_eq!(typo.hits[0].note.id, "authentik");
    assert!(typo.confident);

    // Consulta puramente conceitual/sem termos literais -> baixa confiança para escalar ao Qwen.
    let semantic_only = store
        .search_local("onde armazenar copias de seguranca da nuvem", 5)
        .unwrap();
    assert!(!semantic_only.confident);
}

#[test]
fn import_batch_commits_once_and_undo_batch_reverts_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let drafts = (1..=10)
        .map(|i| Draft {
            id: Some(format!("lote-{i:02}")),
            title: format!("Nota importada {i}"),
            body: format!("Conteúdo técnico número {i} do lote."),
            evidence: Some("Importação batch001".into()),
            ..Draft::default()
        })
        .collect();
    let saved = store.import_batch("batch001", drafts).unwrap();
    assert_eq!(saved.len(), 10);

    // Confere que o lote gerou um único commit Git e todas as 10 notas estão pesquisáveis.
    let commits = || {
        let count = std::process::Command::new("git")
            .current_dir(dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .args(["rev-list", "--count", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&count.stdout).trim().to_owned()
    };
    assert_eq!(commits(), "1");
    assert_eq!(store.search("número 7", 5).unwrap()[0].id, "lote-07");

    let versions: Vec<(String, u64)> = saved.into_iter().map(|n| (n.id, n.revision)).collect();
    store.undo_import("batch001", &versions).unwrap();
    assert!(store.current_notes().unwrap().is_empty());
    assert_eq!(commits(), "2");

    // Queda depois do commit do Undo: a recuperação repete a remoção sem travar o projeto.
    let pending = serde_json::json!({ "UndoBatch": { "batch": "batch001", "items": versions } });
    std::fs::write(dir.path().join(".hangar/git.pending"), pending.to_string()).unwrap();
    assert!(store.current_notes().unwrap().is_empty());
    assert!(!dir.path().join(".hangar/git.pending").exists());
}

#[test]
fn okf_subfolders_relative_links_hidden_runtime_and_inbox_ingest() {
    use super::Kind;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());

    // Salvar sem ID explícito gera `<categoria>/<slug>.md`
    let dec = store
        .save(Draft {
            title: "Não abrir PR automático".into(),
            body: "Só abrir PR quando o dono autorizar.".into(),
            kind: Kind::Decision,
            pinned: true,
            ..Draft::default()
        })
        .unwrap();
    assert_eq!(dec.id, "decisions/nao-abrir-pr-automatico");
    assert!(
        dir.path()
            .join("decisions/nao-abrir-pr-automatico.md")
            .is_file()
    );
    assert!(dir.path().join("decisions/index.md").is_file());
    assert!(dir.path().join(".hangar/store.lock").is_file());
    assert!(!dir.path().join("store.lock").exists());
    assert!(!dir.path().join("index.sqlite3").exists());

    // Link relativo entre subpastas (`sessions/` -> `../decisions/...md`)
    let link = super::relative_link("sessions/resumo-1", &dec.id);
    assert_eq!(link, "../decisions/nao-abrir-pr-automatico.md");
    let sess = store
        .save(Draft {
            id: Some("sessions/resumo-1".into()),
            title: "Resumo da sessão".into(),
            body: format!("Decisão registrada: [PR]({link})."),
            kind: Kind::Summary,
            ..Draft::default()
        })
        .unwrap();
    assert_eq!(sess.links, vec![dec.id.clone()]);
    assert_eq!(
        store.get(&dec.id).unwrap().backlinks,
        vec!["sessions/resumo-1".to_owned()]
    );

    // Arquivo solto colocado manualmente em inbox/ é ingerido com scrub e commit Git
    std::fs::create_dir_all(dir.path().join("inbox")).unwrap();
    std::fs::write(
        dir.path().join("inbox/Rascunho Livre!.md"),
        "# Ideia de cache\n\nUsar cache local sem token=segredo123.\n",
    )
    .unwrap();
    let ingested = store.ingest_inbox().unwrap();
    assert_eq!(ingested.len(), 1);
    assert_eq!(ingested[0].kind, Kind::Inbox);
    assert!(ingested[0].id.starts_with("inbox/"));
    assert!(!ingested[0].body.contains("segredo123"));
    assert!(!dir.path().join("inbox/Rascunho Livre!.md").exists());
    // Segunda chamada é idempotente
    assert!(store.ingest_inbox().unwrap().is_empty());
    // Origem que ficou na inbox porque a remoção falhou não vira uma segunda nota.
    std::fs::write(
        dir.path().join("inbox/Rascunho Livre!.md"),
        "# Ideia de cache\n\nUsar cache local sem token=segredo123.\n",
    )
    .unwrap();
    assert!(store.ingest_inbox().unwrap().is_empty());
    assert!(!dir.path().join("inbox/Rascunho Livre!.md").exists());

    // Índice da raiz lista categorias e notas fixadas
    let root_index = std::fs::read_to_string(dir.path().join("index.md")).unwrap();
    assert!(root_index.contains("okf_version: \"0.2\""));
    assert!(root_index.contains("decisions/index.md"));
    assert!(root_index.contains("inbox/index.md"));
    assert!(root_index.contains("sessions/index.md"));

    // Recibo de importação da versão anterior, na raiz, vai para `.hangar/` com a trava.
    let receipt = format!("import-{}.json", "a".repeat(32));
    std::fs::write(dir.path().join(&receipt), b"[]").unwrap();
    store.search("", 5).unwrap();
    assert!(dir.path().join(".hangar").join(&receipt).is_file());
    assert!(!dir.path().join(&receipt).exists());
}

#[test]
fn inbox_source_with_a_secret_in_its_name_is_recognized_after_a_failed_removal() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let source = inbox.join("token=segredo123.md");
    let text = "# Rascunho secreto\n\nTexto solto.\n";
    std::fs::write(&source, text).unwrap();
    let store = Store::new(dir.path());
    let ingested = store.ingest_inbox().unwrap();
    assert_eq!(ingested.len(), 1);
    assert!(!ingested[0].evidence.as_deref().unwrap().contains("segredo123"));
    // A origem volta como se a remoção tivesse falhado.
    std::fs::write(&source, text).unwrap();
    assert!(store.ingest_inbox().unwrap().is_empty());
    assert_eq!(store.current_notes().unwrap().len(), 1);
}

#[test]
fn inbox_sources_with_the_same_hidden_name_and_body_but_other_titles_are_both_kept() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    // Os dois nomes viram a mesma evidência e os dois títulos, o mesmo ID legível.
    for (name, title) in [("token=segredo123.md", "Avó"), ("token=segredo456.md", "Avô")] {
        std::fs::write(inbox.join(name), format!("# {title}\n\nMesma referência.\n")).unwrap();
    }
    let store = Store::new(dir.path());
    assert_eq!(store.ingest_inbox().unwrap().len(), 2);
    let mut titles: Vec<String> = store
        .current_notes()
        .unwrap()
        .into_iter()
        .map(|note| note.title)
        .collect();
    titles.sort();
    assert_eq!(titles, ["Avó", "Avô"]);
}

#[test]
fn inbox_draft_with_a_valid_name_is_ingested_without_a_previous_index() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("inbox")).unwrap();
    std::fs::write(
        dir.path().join("inbox/rascunho.md"),
        "# Rascunho\n\nParágrafo solto sem frontmatter.\n",
    )
    .unwrap();
    let store = Store::new(dir.path());
    let ingested = store.ingest_inbox().unwrap();
    assert_eq!(ingested.len(), 1);
    assert_eq!(ingested[0].id, "inbox/rascunho");
    assert_eq!(store.search("parágrafo solto", 5).unwrap()[0].id, "inbox/rascunho");
    assert!(store.ingest_inbox().unwrap().is_empty());
}

#[test]
fn okf_note_without_git_history_is_searched_and_exported_like_a_direct_read() {
    let source = tempfile::tempdir().unwrap();
    Store::new(source.path())
        .save(draft("solta", 0, "Nota copiada sem histórico"))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(source.path().join("solta.md"), dir.path().join("solta.md")).unwrap();
    let store = Store::new(dir.path());
    assert_eq!(store.get("solta").unwrap().body, "Nota copiada sem histórico");
    assert_eq!(store.search("copiada", 5).unwrap()[0].id, "solta");
    assert_eq!(store.current_notes().unwrap().len(), 1);
}

#[test]
fn search_keeps_exact_id_and_reaches_limits_above_candidate_caps() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut drafts: Vec<Draft> = (0..61)
        .map(|i| Draft {
            id: Some(format!("notes/cache-{i}")),
            title: "cache".into(),
            body: "cache".into(),
            ..Draft::default()
        })
        .collect();
    drafts.push(Draft {
        id: Some("cache".into()),
        title: "Anotação extensa".into(),
        body: format!("cache {}", "palavra ".repeat(200)),
        ..Draft::default()
    });
    store.import_batch("lote-cache", drafts).unwrap();

    let local = store.search_local("cache", 5).unwrap();
    assert_eq!(local.hits[0].note.id, "cache");
    assert_eq!(store.search("cache", 100).unwrap().len(), 62);
}

#[test]
fn read_meta_doc_and_tier_graph_ranking_follow_okf_wiki_layout() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let decision = store
        .save(Draft {
            title: "Política de retry".into(),
            body: "Usar backoff exponencial no gateway de pagamento.".into(),
            kind: super::Kind::Decision,
            ..Draft::default()
        })
        .unwrap();
    let session = store
        .save(Draft {
            title: "Política de retry".into(),
            body: "Usar backoff exponencial no gateway de pagamento.".into(),
            kind: super::Kind::Summary,
            ..Draft::default()
        })
        .unwrap();
    store
        .save(Draft {
            title: "Guia do gateway".into(),
            body: format!("Segue a regra em [Política](../{}.md).", decision.id),
            kind: super::Kind::Note,
            ..Draft::default()
        })
        .unwrap();

    // Índice raiz, índice de categoria e log são legíveis diretamente via read_meta_doc.
    let root_idx = store.read_meta_doc("index").unwrap().unwrap();
    assert!(root_idx.body.contains("decisions/index.md"));
    let dec_idx = store.read_meta_doc("decisions/index.md").unwrap().unwrap();
    assert!(dec_idx.body.contains("Política de retry"));
    let log = store.read_meta_doc("log").unwrap().unwrap();
    assert!(log.body.contains("Directory Update Log"));
    assert!(store.read_meta_doc("../index").unwrap().is_none());

    // Em empate textual, decisão consolidada e referenciada (backlink) vence resumo de sessão.
    let hits = store.search_hits("backoff exponencial gateway", 5).unwrap();
    assert_eq!(hits[0].note.id, decision.id);
    assert!(hits[0].note.backlinks.iter().any(|b| b.contains("guia-do-gateway")));
    assert!(hits.iter().any(|h| h.note.id == session.id));
}

#[test]
fn owner_listing_filters_by_kind_orders_by_reads_and_pages() {
    use std::collections::BTreeMap;

    use super::{Kind, Order, PAGE_MAX};

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let save = |id: &str, kind: Kind| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: id.into(),
                body: format!("Corpo de {id}."),
                kind,
                ..Default::default()
            })
            .unwrap();
    };
    save("decisions/fila", Kind::Decision);
    save("decisions/cache", Kind::Decision);
    save("notes/porta", Kind::Note);
    let reads = |ids: &[String]| {
        assert_eq!(ids.len(), 3, "as leituras chegam para todas as notas filtradas");
        Ok(BTreeMap::from([("decisions/cache".to_owned(), 5), ("notes/porta".to_owned(), 2)]))
    };
    let used = store.list(None, Order::Used, 0, 10, reads).unwrap();
    let ids: Vec<&str> = used.notes.iter().map(|hit| hit.note.id.as_str()).collect();
    assert_eq!(ids, ["decisions/cache", "notes/porta", "decisions/fila"]);
    assert_eq!(used.total, 3);

    let never = store.list(None, Order::Never, 0, 10, reads).unwrap();
    assert_eq!(never.total, 1);
    assert_eq!(never.notes[0].note.id, "decisions/fila");

    let unused = |_: &[String]| -> Result<BTreeMap<String, u64>, Error> { panic!("a ordem por data não lê o uso") };
    let decisions = store.list(Some(Kind::Decision), Order::Recent, 0, 10, unused).unwrap();
    assert_eq!(decisions.total, 2);
    assert!(decisions.notes.iter().all(|hit| hit.note.kind == Kind::Decision));
    assert!(decisions.notes.windows(2).all(|w| w[0].note.updated_at >= w[1].note.updated_at));

    let second = store.list(None, Order::Recent, 2, 2, unused).unwrap();
    assert_eq!((second.total, second.notes.len()), (3, 1));
    let empty = store.list(None, Order::Recent, 3, 2, unused).unwrap();
    assert_eq!((empty.total, empty.notes.len()), (3, 0));

    for n in 0..PAGE_MAX {
        save(&format!("notes/extra-{n}"), Kind::Note);
    }
    let capped = store.list(None, Order::Recent, 0, 1_000, unused).unwrap();
    assert_eq!((capped.total, capped.notes.len()), (PAGE_MAX + 3, PAGE_MAX));
}

#[test]
fn note_path_points_at_the_markdown_and_refuses_bad_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("decisions/rota", 0, "Corpo.")).unwrap();
    let path = store.note_path("decisions/rota").unwrap();
    assert_eq!(path, dir.path().join("decisions/rota.md"));
    assert!(path.is_file());
    assert!(matches!(store.note_path("../fora"), Err(Error::Invalid)));
}

fn ids(store: &Store) -> Vec<String> {
    let mut ids: Vec<String> = store.current_notes().unwrap().into_iter().map(|n| n.id).collect();
    ids.sort();
    ids
}

fn unreadable(store: &Store) -> Vec<(String, String)> {
    store.unreadable_notes().unwrap().into_iter().map(|n| (n.id, n.reason)).collect()
}

fn named(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(id, reason)| ((*id).to_owned(), (*reason).to_owned())).collect()
}

#[test]
fn an_unreadable_note_leaves_only_itself_out_and_returns_when_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Fila azul")).unwrap();
    store.save(draft("b", 0, "Fila verde")).unwrap();
    assert_eq!(ids(&store), ["a", "b"]);
    let path = dir.path().join("a.md");
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "Texto sem cabeçalho.").unwrap();

    let hits = store.search("fila", 10).unwrap();
    assert_eq!(hits.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["b"]);
    assert_eq!(unreadable(&store), named(&[("a", "no_header")]));

    // Um .md solto numa pasta também não derruba a remontagem do índice.
    std::fs::create_dir_all(dir.path().join("notes")).unwrap();
    std::fs::write(dir.path().join("notes/solto.md"), "# Solto\n").unwrap();
    store.rebuild().unwrap();
    assert_eq!(ids(&store), ["b"]);
    assert_eq!(unreadable(&store), named(&[("a", "no_header"), ("notes/solto", "no_header")]));
    let page = store.list(None, super::Order::Recent, 0, 10, |_| Ok(Default::default())).unwrap();
    assert_eq!(page.total, 1);

    store.save(draft("c", 0, "Fila nova")).unwrap();
    assert_eq!(ids(&store), ["b", "c"]);
    assert!(matches!(store.get("a"), Err(Error::Unavailable)));
    assert!(!store.is_deleted("a").unwrap());

    std::fs::write(&path, original).unwrap();
    assert_eq!(unreadable(&store), named(&[("notes/solto", "no_header")]));
    assert_eq!(ids(&store), ["a", "b", "c"]);
    assert_eq!(store.get("a").unwrap().body, "Fila azul");
}

#[test]
fn each_broken_file_tells_its_own_reason() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("boa", 0, "Inteira")).unwrap();
    store.save(draft("outra", 0, "Revisão trocada")).unwrap();
    let path = dir.path().join("outra.md");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("revision: 1", "revision: 9")).unwrap();
    std::fs::write(dir.path().join("cabecalho.md"), "---\ntype: Note\n---\n\nTexto\n").unwrap();
    std::fs::write(dir.path().join("bytes.md"), [0xff, 0xfe, 0x00]).unwrap();
    std::fs::write(dir.path().join("grande.md"), vec![b'a'; 128 * 1024 + 1]).unwrap();
    std::fs::create_dir(dir.path().join("pasta.md")).unwrap();
    store.rebuild().unwrap();
    assert_eq!(ids(&store), ["boa"]);
    assert_eq!(
        unreadable(&store),
        named(&[
            ("bytes", "not_text"),
            ("cabecalho", "bad_header"),
            ("grande", "too_large"),
            ("outra", "revision_mismatch"),
            ("pasta", "not_a_file"),
        ])
    );
}

#[cfg(unix)]
#[test]
fn a_redirected_file_is_left_out_without_following_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("boa", 0, "Inteira")).unwrap();
    std::os::unix::fs::symlink(other.path().join("fora.md"), dir.path().join("atalho.md")).unwrap();
    store.rebuild().unwrap();
    assert_eq!(ids(&store), ["boa"]);
    assert_eq!(unreadable(&store), named(&[("atalho", "not_a_file")]));
}

#[test]
fn a_permanently_broken_note_does_not_rewrite_the_index_on_every_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Azul")).unwrap();
    store.save(draft("b", 0, "Verde")).unwrap();
    std::fs::write(dir.path().join("a.md"), "Sem cabeçalho.").unwrap();
    assert_eq!(ids(&store), ["b"]);
    let stamp = store.notes_stamp();
    assert!(stamp.1.is_some());
    for _ in 0..3 {
        assert_eq!(ids(&store), ["b"]);
        assert_eq!(unreadable(&store).len(), 1);
    }
    assert_eq!(store.notes_stamp(), stamp);
}

#[test]
fn a_note_of_another_revision_waits_for_the_file_or_the_revision_to_change() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Azul")).unwrap();
    let path = dir.path().join("a.md");
    let text = std::fs::read_to_string(&path).unwrap();
    // O tamanho também muda: duas gravações no mesmo instante têm o mesmo mtime.
    let newer = text.replace("revision: 1", "revision: 2") + "\nMais uma linha.\n";
    let marked = |published: u64| {
        std::fs::write(&path, &newer).unwrap();
        assert!(ids(&store).is_empty());
        assert_eq!(unreadable(&store), named(&[("a", "revision_mismatch")]));
        let super::Reading::Unreadable(fault) = store.inspect("a").unwrap() else {
            panic!("a nota deveria estar ilegível");
        };
        assert!(fault.stamp.as_deref().unwrap().ends_with(&format!("@{published}")));
        // O mesmo carimbo é o que a abertura do índice compara antes de reler.
        assert_eq!(store.fault_stamp("a", fault.reason), fault.stamp);
    };
    marked(1);
    std::fs::write(&path, &text).unwrap();
    assert_eq!(ids(&store), ["a"]);

    marked(1);
    // A revisão que faltava chega ao Git sem mexer no arquivo.
    let refs = dir.path().join(".git/refs/hangar/notes/a/rev");
    std::fs::copy(refs.join("1"), refs.join("2")).unwrap();
    assert_eq!(ids(&store), ["a"]);
    assert!(unreadable(&store).is_empty());
}

#[test]
fn a_file_taken_away_and_put_back_returns_to_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Azul")).unwrap();
    store.save(draft("b", 0, "Verde")).unwrap();
    assert_eq!(ids(&store), ["a", "b"]);
    let path = dir.path().join("a.md");
    let original = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(ids(&store), ["b"]);
    assert!(unreadable(&store).is_empty());
    std::fs::write(&path, original).unwrap();
    assert_eq!(ids(&store), ["a", "b"]);
}

#[test]
fn an_unreadable_file_is_never_overwritten_nor_left_out_of_an_export() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Azul")).unwrap();
    store.save(draft("b", 0, "Verde")).unwrap();
    let path = dir.path().join("a.md");
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "Edição só daqui.").unwrap();
    assert!(matches!(store.save(draft("a", 1, "Nova")), Err(Error::Unavailable)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Edição só daqui.");
    assert!(matches!(crate::portable::export(&store), Err(Error::Unreadable(id)) if id == "a"));
    assert!(matches!(crate::portable::export_okf(&store), Err(Error::Unreadable(id)) if id == "a"));

    std::fs::write(&path, original).unwrap();
    assert!(crate::portable::export(&store).unwrap().contains("Azul"));
    assert_eq!(store.save(draft("a", 1, "Nova")).unwrap().revision, 2);
}

#[test]
fn an_export_takes_a_note_without_a_file_from_git_or_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Azul")).unwrap();
    store.save(draft("b", 0, "Verde")).unwrap();
    store.save(draft("c", 0, "Roxo")).unwrap();
    store.delete("c", 1).unwrap();
    std::fs::remove_file(dir.path().join("b.md")).unwrap();
    let mut exported: Vec<_> =
        store.complete_notes().unwrap().into_iter().map(|note| (note.id, note.body)).collect();
    exported.sort();
    assert_eq!(exported, [("a".to_owned(), "Azul".to_owned()), ("b".to_owned(), "Verde".to_owned())]);
    assert!(crate::portable::export(&store).unwrap().contains("Verde"));
    assert!(crate::portable::export_okf(&store).is_ok());

    // Consertada depois da leitura, a nota entra na cópia em vez de faltar sem aviso.
    let mut late: Vec<_> = store.completed(Vec::new()).unwrap().into_iter().map(|note| note.id).collect();
    late.sort();
    assert_eq!(late, ["a", "b"]);

    // A revisão publicada passa a apontar para um commit sem o arquivo da nota.
    let refs = dir.path().join(".git/refs/hangar/notes");
    std::fs::copy(refs.join("a/rev/1"), refs.join("b/rev/2")).unwrap();
    assert!(matches!(crate::portable::export(&store), Err(Error::Unreadable(id)) if id == "b"));
}

#[test]
fn the_shown_history_marks_the_version_that_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for (revision, body) in ["Azul", "Verde", "Roxo"].into_iter().enumerate() {
        store.save(draft("a", revision as u64, body)).unwrap();
    }
    let refs = dir.path().join(".git/refs/hangar/notes/a/rev");
    // A versão 2 aponta para um commit que não existe mais; a 3 perde só o arquivo de trabalho.
    std::fs::write(refs.join("2"), "1".repeat(40)).unwrap();
    std::fs::write(dir.path().join("a.md"), [0xff, 0xfe]).unwrap();
    let shown = |view: &super::HistoryView| -> Vec<(u64, String)> {
        view.notes.iter().map(|note| (note.revision, note.body.clone())).collect()
    };
    let view = store.history_view("a").unwrap();
    assert_eq!(shown(&view), [(3, "Roxo".to_owned()), (1, "Azul".to_owned())]);
    assert_eq!(view.unreadable, [2]);
    assert!(store.history("a").is_err(), "quem grava ainda recebe a falha");
    assert_eq!(std::fs::read(dir.path().join("a.md")).unwrap(), [0xff, 0xfe]);

    for revision in ["1", "3"] {
        std::fs::write(refs.join(revision), "1".repeat(40)).unwrap();
    }
    assert!(matches!(store.history_view("a"), Err(Error::Unreadable(id)) if id == "a"));
}

#[test]
fn a_failure_of_the_whole_store_is_still_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "Azul")).unwrap();
    let refs = dir.path().join(".git/packed-refs");
    std::fs::write(&refs, [0xff, 0xfe]).unwrap();
    assert!(store.current_notes().is_err());
    assert!(store.rebuild().is_err());
    std::fs::remove_file(&refs).unwrap();
    assert_eq!(ids(&store), ["a"]);
    assert!(unreadable(&store).is_empty());
}


#[test]
fn memory_packed_refs_are_read_again_when_git_replaces_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let pack = || {
        let root = dir.path().to_str().unwrap();
        let done = std::process::Command::new("git").args(["-C", root, "pack-refs", "--all", "--prune"]).status().unwrap();
        assert!(done.success());
        assert!(!dir.path().join(".git/refs/hangar/notes/rota/rev/1").exists());
    };
    let save = |revision: u64, body: &str| {
        store.save(Draft {
            id: Some("rota".into()),
            expected_revision: revision,
            title: "Rota".into(),
            body: body.into(),
            ..Default::default()
        })
    };
    save(0, "primeira").unwrap();
    pack();
    assert_eq!(store.get("rota").unwrap().revision, 1);
    save(1, "segunda").unwrap();
    pack();
    assert_eq!(store.get("rota").unwrap().revision, 2);
    assert_eq!(store.history("rota").unwrap().len(), 2);
    store.delete("rota", 2).unwrap();
    pack();
    assert!(matches!(store.get("rota"), Err(Error::NotFound)));
}

#[test]
fn named_links_count_like_markdown_ones() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(Draft { title: "Prazo de entrega".into(), ..draft("decisions/prazo", 0, "Dois dias.") }).unwrap();
    let cited = [("notes/id", "[[decisions/prazo]]"), ("notes/nome", "[[prazo#Regra|o prazo]]"), ("notes/titulo", "[[Prazo de entrega]]")];
    for (id, body) in cited {
        store.save(draft(id, 0, body)).unwrap();
        assert_eq!(store.read_hit(id).unwrap().note.links, ["decisions/prazo"], "{body}");
    }
    let mut incoming = store.read_hit("decisions/prazo").unwrap().note.backlinks;
    incoming.sort();
    assert_eq!(incoming, cited.map(|(id, _)| id));
    // Editada para não citar mais, ou apagada, a nota deixa de contar.
    store.save(draft("notes/nome", 1, "Sem citação.")).unwrap();
    store.delete("notes/id", 1).unwrap();
    assert_eq!(store.read_hit("decisions/prazo").unwrap().note.backlinks, ["notes/titulo"]);
}

#[test]
fn a_batch_delete_removes_every_note_and_keeps_their_history() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for id in ["notes/a", "notes/b", "notes/fica"] {
        store.save(draft(id, 0, id)).unwrap();
    }
    store.save(draft("notes/b", 1, "Segunda.")).unwrap();
    // Uma revisão que não é a vigente recusa o lote inteiro.
    assert!(matches!(store.delete_batch(&[("notes/a".into(), 1), ("notes/b".into(), 1)]), Err(Error::Conflict)));
    assert!(store.get("notes/a").is_ok());

    store.delete_batch(&[("notes/a".into(), 1), ("notes/b".into(), 2)]).unwrap();
    let left: Vec<String> = store.current_notes().unwrap().into_iter().map(|n| n.id).collect();
    assert_eq!(left, ["notes/fica"]);
    assert!(store.is_deleted("notes/a").unwrap() && store.is_deleted("notes/b").unwrap());
    let kept: Vec<String> = store.deleted_history("notes/b").unwrap().notes.into_iter().map(|n| n.body).collect();
    assert_eq!(kept, ["Segunda.", "notes/b"]);
}

#[test]
fn links_to_a_note_that_left_follow_its_replacement_or_become_text() {
    let mut moved = super::Moved::default();
    moved.insert("notes/velha", "Prazo antigo", Some("notes/meio".into()));
    moved.insert("notes/meio", "Meio", Some("decisions/nova".into()));
    moved.insert("notes/fim", "Encerrada", None);
    let cases = [
        ("Ver [x](velha.md#parte) e [y](/notes/velha.md \"t\").", "Ver [x](../decisions/nova.md) e [y](../decisions/nova.md)."),
        ("[[velha]], [[Prazo antigo|o prazo]]", "[velha](../decisions/nova.md), [o prazo](../decisions/nova.md)"),
        ("Era [z](./fim.md) e [[fim]].", "Era z e fim."),
        ("Regra.\nRelacionado: [z](fim.md)", "Regra."),
        ("[fica](outra.md) [[outra]] [site](https://velha.md)", "[fica](outra.md) [[outra]] [site](https://velha.md)"),
    ];
    for (body, want) in cases {
        assert_eq!(moved.retarget("notes/a", body), want);
    }
    // Com a pasta no nome vale o ID inteiro, e o nome que também é de uma nota que ficou não muda.
    assert_eq!(moved.retarget("notes/a", "[[decisions/velha]]"), "[[decisions/velha]]");
    let dir = tempfile::tempdir().unwrap();
    moved.spare([&Store::new(dir.path()).save(draft("decisions/velha", 0, "Fica.")).unwrap()]);
    assert_eq!(moved.retarget("notes/a", "[[velha]] [[notes/velha]]"), "[[velha]] [notes/velha](../decisions/nova.md)");
    // A substituta não ganha link para ela mesma.
    assert_eq!(moved.retarget("decisions/nova", "Veio de [velha](../notes/velha.md)."), "Veio de velha.");
}

#[test]
fn a_folder_in_the_name_picks_that_note_and_a_name_without_letters_picks_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for id in ["decisions/prazo", "notes/prazo"] {
        store.save(draft(id, 0, "Dois dias.")).unwrap();
    }
    store.save(Draft { title: "Привет".into(), ..draft("notes/outra", 0, "Nada.") }).unwrap();
    store.save(draft("notes/cita", 0, "[[notes/prazo]] e [[Другая]]")).unwrap();
    assert_eq!(store.read_hit("notes/cita").unwrap().note.links, ["notes/prazo"]);
    assert_eq!(store.read_hit("notes/prazo").unwrap().note.backlinks, ["notes/cita"]);
    let mut moved = super::Moved::default();
    moved.insert("notes/outra", "Привет", Some("notes/prazo".into()));
    assert_eq!(moved.retarget("notes/cita", "[[Другая]]"), "[[Другая]]");
}

#[test]
fn the_opening_leaves_dream_reports_out() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("notes/regra", 0, "Regra.")).unwrap();
    let report = Draft { kind: super::Kind::Summary, evidence: Some("Sonho r1".into()), ..draft("sessions/dream-a1", 0, "Relatório.") };
    store.save(report).unwrap();
    let ids: Vec<String> = store.newest(8).unwrap().into_iter().map(|n| n.id).collect();
    assert_eq!(ids, ["notes/regra"]);
}

#[test]
fn a_new_inbox_file_enters_even_with_the_name_of_a_deleted_one() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let drop_file = |text: &str| {
        std::fs::create_dir_all(dir.path().join("inbox")).unwrap();
        std::fs::write(dir.path().join("inbox/ideias.md"), text).unwrap();
        store.ingest_inbox().unwrap()
    };
    let first = drop_file("# Ideias\n\nPrimeira.\n");
    store.delete_batch(&[(first[0].id.clone(), 1)]).unwrap();
    let second = drop_file("# Ideias\n\nSegunda.\n");
    assert_eq!((second.len(), second[0].body.as_str()), (1, "Segunda."));
    assert_ne!(second[0].id, first[0].id);
    assert!(store.ingest_inbox().unwrap().is_empty());
}

#[test]
fn only_what_the_dream_archived_before_the_limit_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let note = |id: &str, pinned: bool, validity: super::Validity| {
        store.save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: "x".into(), pinned, validity, ..Draft::default() }).unwrap();
    };
    note("sonho", false, super::Validity::Current);
    note("fixada", true, super::Validity::Current);
    note("vigente", false, super::Validity::Current);
    note("pessoa", false, super::Validity::Superseded);
    store.archive_batch(&[("notes/sonho".into(), 1), ("notes/fixada".into(), 1)]).unwrap();
    assert!(store.archived_before(chrono::DateTime::UNIX_EPOCH).unwrap().is_empty());
    assert_eq!(store.archived_before(chrono::DateTime::<chrono::Utc>::MAX_UTC).unwrap(), [("notes/sonho".to_owned(), 2)]);
}

#[test]
fn archiving_keeps_the_text_and_leaves_search_and_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for id in ["notes/a", "notes/b"] {
        store.save(Draft { id: Some(id.into()), title: id.into(), body: "Passos.".into(), evidence: Some("conversa".into()), ..Draft::default() }).unwrap();
    }
    assert!(matches!(store.archive_batch(&[("notes/a".into(), 1), ("notes/b".into(), 7)]), Err(Error::Conflict)));
    assert_eq!(store.current_notes().unwrap().len(), 2);
    store.archive_batch(&[("notes/a".into(), 1)]).unwrap();
    let note = store.get("notes/a").unwrap();
    assert_eq!((note.revision, note.validity, note.body.as_str(), note.evidence.as_deref()), (2, super::Validity::Superseded, "Passos.", Some("conversa")));
    assert_eq!(store.current_notes().unwrap().iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["notes/b"]);
}

#[test]
fn a_disputed_name_goes_to_the_note_the_index_would_pick() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let note = |id: &str, title: &str| store.save(Draft { id: Some(id.into()), title: title.into(), body: "x".into(), ..Draft::default() }).unwrap();
    let mut moved = super::Moved::default();
    // O nome do arquivo de uma vale antes do título da outra, em qualquer ordem.
    moved.insert("notes/fila", "Outra coisa", Some("notes/x".into()));
    moved.insert("notes/z", "Fila", Some("notes/y".into()));
    assert_eq!(moved.retarget("notes/cita", "[[fila]]"), "[fila](./x.md)");
    // Uma que ficou só pelo título não toma o nome da que saiu; pelo arquivo, sim.
    moved.spare([&note("notes/titulo", "Fila")]);
    assert_eq!(moved.retarget("notes/cita", "[[fila]]"), "[fila](./x.md)");
    moved.spare([&note("decisions/fila", "Nada")]);
    assert_eq!(moved.retarget("notes/cita", "[[fila]]"), "[[fila]]");
}

#[test]
fn a_related_line_with_more_text_keeps_it() {
    let mut moved = super::Moved::default();
    moved.insert("notes/velha", "Velha", None);
    let body = "Regra.\n\nRelacionado: [velha](velha.md). Rode o rollback antes.\n\nRelacionado: [velha](velha.md)";
    assert_eq!(moved.retarget("notes/a", body), "Regra.\n\nRelacionado: velha. Rode o rollback antes.\n");
}
