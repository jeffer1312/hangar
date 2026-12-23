use super::*;
use crate::store::{Draft, Validity};

fn draft(id: &str, revision: u64, body: &str) -> Draft {
    Draft {
        id: Some(id.into()),
        expected_revision: revision,
        title: "Nota".into(),
        body: body.into(),
        ..Default::default()
    }
}

fn vector(x: f32, y: f32) -> Vec<f32> {
    let mut values = vec![0.; 4096];
    values[..2].copy_from_slice(&[x, y]);
    values
}

#[test]
fn memory_embedding_normalizes_only_valid_vectors() {
    let unit = normalize(vector(3., 4.)).unwrap();
    assert!((unit[0] - 0.6).abs() < 1e-6 && (unit[1] - 0.8).abs() < 1e-6);
    for invalid in [
        vec![1.; 4095],
        vector(0., 0.),
        vector(f32::NAN, 1.),
        vector(1., f32::INFINITY),
    ] {
        assert!(matches!(normalize(invalid), Err(Error::Invalid)));
    }
}

#[test]
fn memory_embedding_sends_distinct_current_text_without_secrets_or_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for id in ["rota", "copia"] {
        store
            .save(Draft {
                evidence: Some("fonte privada".into()),
                ..draft(id, 0, "token=privado")
            })
            .unwrap();
    }
    store
        .save(Draft {
            validity: Validity::Invalid,
            ..draft("antiga", 0, "oculta")
        })
        .unwrap();
    let work = plan(&store).unwrap();
    assert_eq!(work.batch.len(), 1);
    assert_eq!(work.pending_bytes, "# Nota\ntoken=***".len());
    assert_eq!(work.batch[0].text, "# Nota\ntoken=***");
    apply(&store, &work, vec![vector(1., 0.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    store
        .save(Draft {
            pinned: true,
            ..draft("rota", 1, "token=privado")
        })
        .unwrap();
    let new = plan(&store).unwrap();
    assert!(new.ready && new.batch.is_empty());
    assert_eq!(
        rank(&store, &vector(1., 0.), 10).unwrap(),
        ["copia", "rota"]
    );
}

#[test]
fn memory_embedding_rechecks_changes_and_deletions_during_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "original")).unwrap();
    let first = plan(&store).unwrap();
    assert_eq!(first.total, 1);
    apply(&store, &first, vec![vector(1., 1.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    store.save(draft("b", 0, "outra")).unwrap();
    let second = plan(&store).unwrap();
    assert_eq!((second.total, second.indexed), (2, 1));
    assert!(rank(&store, &vector(1., 0.), 1).is_err());
    store.save(draft("b", 1, "nova")).unwrap();
    assert!(matches!(
        apply(&store, &second, vec![vector(1., 0.)]),
        Err(Error::Conflict)
    ));
    let next = plan(&store).unwrap();
    apply(&store, &next, vec![vector(3., 0.)]).unwrap();
    store.delete("a", 1).unwrap();
    assert!(plan(&store).unwrap().ready);
    assert_eq!(rank(&store, &vector(1., 0.), 2).unwrap(), ["b"]);
    store.delete("b", 2).unwrap();
    assert!(rank(&store, &vector(1., 0.), 1).is_err());
    assert!(plan(&store).unwrap().ready);
    assert!(rank(&store, &vector(1., 0.), 1).unwrap().is_empty());
}

#[test]
fn memory_embedding_stages_bounded_batches_without_replacing_active_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("primeira", 0, "já aprovada")).unwrap();
    let initial = plan(&store).unwrap();
    assert_eq!(initial.batch.len(), 1);
    apply(&store, &initial, vec![vector(10., 10.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    for id in 0..33 {
        store
            .save(draft(&format!("n{id:02}"), 0, &format!("corpo {id:02}")))
            .unwrap();
    }
    let pending = plan(&store).unwrap();
    assert_eq!(pending.batch.len(), 32);
    let mut invalid = vec![vector(0., 1.); 32];
    invalid[31].clear();
    assert!(apply(&store, &pending, invalid).is_err());
    assert_eq!(plan(&store).unwrap().indexed, 1);
    apply(&store, &pending, vec![vector(0., 1.); 32]).unwrap();
    assert_eq!(plan(&store).unwrap().indexed, 33);
    clear_pending(&store).unwrap();
    assert_eq!(plan(&store).unwrap().indexed, 1);
    let work = plan(&store).unwrap();
    apply(&store, &work, vec![vector(0., 1.); 32]).unwrap();
    let last = plan(&store).unwrap();
    let best = last.batch[0].text.rsplit_once(' ').unwrap().1.to_owned();
    apply(&store, &last, vec![vector(1., 0.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    assert_eq!(
        rank(&store, &vector(5., 0.), 2).unwrap(),
        [format!("n{best}"), "primeira".into()]
    );
}

#[test]
fn memory_embedding_skips_only_the_refused_note_until_it_is_edited() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "recusada")).unwrap();
    store.save(draft("b", 0, "aceita")).unwrap();
    let work = plan(&store).unwrap();
    assert_eq!(work.batch[0].text, "# Nota\nrecusada");
    assert_eq!(skip(&store, &work.batch[0], 400).unwrap(), [("a".to_owned(), 1)]);
    let rest = plan(&store).unwrap();
    assert_eq!((rest.total, rest.batch.len()), (1, 1));
    apply(&store, &rest, vec![vector(1., 0.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    assert_eq!(rank(&store, &vector(1., 0.), 5).unwrap(), ["b"]);
    let db = rusqlite::Connection::open(dir.path().join(".hangar/vectors.sqlite3")).unwrap();
    let rows = || -> Vec<(String, i64, i64)> {
        db.prepare("SELECT id,revision,status FROM skipped")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(rows(), [("a".to_owned(), 1, 400)]);

    // Outra nota nova não traz a recusada de volta; a edição dela traz.
    store.save(draft("c", 0, "nova")).unwrap();
    assert_eq!(plan(&store).unwrap().batch.len(), 1);
    store.save(draft("a", 1, "corrigida")).unwrap();
    let edited = plan(&store).unwrap();
    assert!(edited.batch.iter().any(|unit| unit.text == "# Nota\ncorrigida"));
    assert!(rows().is_empty());
    assert!(matches!(skip(&store, &work.batch[0], 400), Err(Error::Conflict)));
}

#[test]
fn memory_embedding_keeps_tail_and_utf8_boundaries_in_long_notes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(draft("longa", 0, &format!("{}fim", "ação".repeat(4500))))
        .unwrap();
    let first = plan(&store).unwrap();
    assert_eq!((first.total, first.batch.len()), (2, 2));
    assert!((21_990..=22_000).contains(&first.batch[0].text.len()));
    assert!(first.batch[1].text.ends_with("fim"));
    assert!(first.batch[0].text.len() + first.batch[1].text.len() > 27010);
    apply(&store, &first, vec![vector(-1., 0.), vector(1., 0.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    assert_eq!(rank(&store, &vector(1., 0.), 5).unwrap(), ["longa"]);
}

#[test]
fn memory_embedding_rejects_another_profile_and_rebuilds_only_damaged_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "alfa")).unwrap();
    store.save(draft("b", 0, "beta")).unwrap();
    let initial = plan(&store).unwrap();
    let query = vector(1., 0.);
    apply(&store, &initial, vec![query.clone(), vector(0., 1.)]).unwrap();
    assert!(plan(&store).unwrap().ready);

    let db = rusqlite::Connection::open(dir.path().join(".hangar/vectors.sqlite3")).unwrap();
    db.execute(
        "UPDATE vectors SET profile='outro' WHERE hash=?",
        [&initial.batch[0].hash],
    )
    .unwrap();
    assert!(rank(&store, &query, 2).is_err());
    let changed = plan(&store).unwrap();
    assert_eq!((changed.indexed, changed.batch.len()), (1, 1));
    assert_eq!(changed.batch[0].text, "# Nota\nalfa");
    apply(&store, &changed, vec![query.clone()]).unwrap();
    assert!(plan(&store).unwrap().ready);
    db.execute(
        "UPDATE vectors SET value=zeroblob(16384) WHERE hash=?",
        [&initial.batch[1].hash],
    )
    .unwrap();
    assert!(rank(&store, &query, 2).is_err());
    let repair = plan(&store).unwrap();
    assert_eq!((repair.indexed, repair.batch.len()), (1, 1));
    assert_eq!(repair.batch[0].text, "# Nota\nbeta");
    assert_eq!(store.search("beta", 1).unwrap()[0].id, "b");
}

#[test]
fn memory_embedding_leaves_out_a_note_with_changed_revision_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "alfa")).unwrap();
    let pending = plan(&store).unwrap();
    store.save(draft("b", 0, "beta")).unwrap();
    let revision = dir.path().join("a.md");
    let markdown = std::fs::read_to_string(&revision).unwrap();
    std::fs::write(&revision, markdown.replace("revision: 1", "revision: 100")).unwrap();
    assert!(matches!(
        apply(&store, &pending, vec![vector(1., 0.)]),
        Err(Error::Conflict)
    ));
    let rest = plan(&store).unwrap();
    assert_eq!((rest.total, rest.batch.len()), (1, 1));
    assert_eq!(rest.batch[0].text, "# Nota\nbeta");

    std::fs::write(&revision, markdown).unwrap();
    assert_eq!(plan(&store).unwrap().total, 2);
}

#[cfg(unix)]
#[test]
fn memory_embedding_refuses_redirected_vector_database() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "alfa")).unwrap();
    let target = other.path().join("externo");
    std::fs::write(&target, []).unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join(".hangar/vectors.sqlite3")).unwrap();
    assert!(plan(&store).is_err());
    assert_eq!(std::fs::metadata(target).unwrap().len(), 0);
}

#[test]
fn memory_embedding_markdown_sections_match_evaluation_and_keep_fenced_code() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(draft(
            "a",
            0,
            "Introdução.\n\n## Empréstimos\nAté três livros.\n\n## Multas\nPor dia.\n",
        ))
        .unwrap();
    store.save(draft("b",0, "## Exemplo\n````md\n```\n## No exemplo\n````\n~~~\n## Ainda cercado\n~~~\n\n## Fim\nTexto.\n")).unwrap();
    let work = plan(&store).unwrap();
    let texts: Vec<_> = work.batch.iter().map(|unit| unit.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "# Nota\nIntrodução.",
            "# Nota\n## Empréstimos\nAté três livros.",
            "# Nota\n## Multas\nPor dia.",
            "# Nota\n## Exemplo\n````md\n```\n## No exemplo\n````\n~~~\n## Ainda cercado\n~~~",
            "# Nota\n## Fim\nTexto."
        ]
    );
    apply(&store, &work, vec![vector(1., 0.); 5]).unwrap();
    assert!(plan(&store).unwrap().ready);
    store
        .save(draft(
            "a",
            1,
            "Introdução.\n\n## Empréstimos\nAté dois livros.\n\n## Multas\nPor dia.",
        ))
        .unwrap();
    let changed = plan(&store).unwrap();
    assert_eq!((changed.indexed, changed.batch.len()), (4, 1));
    assert_eq!(
        changed.batch[0].text,
        "# Nota\n## Empréstimos\nAté dois livros."
    );
}

#[test]
fn memory_embedding_markdown_groups_many_headings_without_losing_text() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let body = (0..512)
        .map(|i| format!("## Item {i}\nTexto {i}\n"))
        .collect::<String>();
    store.save(draft("a", 0, &body)).unwrap();
    let first = plan(&store).unwrap();
    assert!(first.total <= 64);
    assert!(first.batch[0].text.contains("Texto 0\n## Item 1"));
    let mut text = String::new();
    for _ in 0..8 {
        let work = plan(&store).unwrap();
        if work.ready {
            break;
        }
        for unit in &work.batch {
            text.push_str(unit.text.strip_prefix("# Nota\n").unwrap());
            text.push('\n');
        }
        apply(&store, &work, vec![vector(1., 0.); work.batch.len()]).unwrap();
    }
    assert_eq!(text, body);
}

#[test]
fn memory_embedding_only_discards_obsolete_items_from_an_inflight_batch() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "preservada")).unwrap();
    store.save(draft("b", 0, "anterior")).unwrap();
    store.save(draft("c", 0, "esquecida")).unwrap();
    let sent = plan(&store).unwrap();
    assert_eq!(sent.batch.len(), 3);
    store
        .save(Draft {
            pinned: true,
            ..draft("a", 1, "preservada")
        })
        .unwrap();
    store.save(draft("b", 1, "atualizada")).unwrap();
    store.delete("c", 1).unwrap();
    apply(
        &store,
        &sent,
        vec![vector(1., 0.), vector(0., 1.), vector(0., 1.)],
    )
    .unwrap();
    let next = plan(&store).unwrap();
    assert_eq!((next.indexed, next.total, next.batch.len()), (1, 2, 1));
    assert_eq!(next.batch[0].text, "# Nota\natualizada");
    apply(&store, &next, vec![vector(0., 1.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    assert_eq!(rank(&store, &vector(1., 0.), 3).unwrap(), ["a", "b"]);
}

#[test]
fn memory_embedding_clears_pending_generation_still_in_legacy_location() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(draft("a", 0, "alfa")).unwrap();
    let first = plan(&store).unwrap();
    apply(&store, &first, vec![vector(1., 0.)]).unwrap();
    assert!(plan(&store).unwrap().ready);
    store.save(draft("b", 0, "beta")).unwrap();
    let pending = plan(&store).unwrap();
    apply(&store, &pending, vec![vector(0., 1.)]).unwrap();
    std::fs::rename(
        dir.path().join(".hangar/vectors.sqlite3"),
        dir.path().join("vectors.sqlite3"),
    )
    .unwrap();
    clear_pending(&store).unwrap();
    assert!(!dir.path().join("vectors.sqlite3").exists());
    assert_eq!(plan(&store).unwrap().indexed, 1);
}
