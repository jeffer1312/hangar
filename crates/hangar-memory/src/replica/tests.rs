use super::*;
use crate::store::Draft;

const CHANNEL: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn edit(store: &Store, id: &str, revision: u64, body: &str) {
    store
        .save(Draft {
            id: Some(id.into()),
            expected_revision: revision,
            title: "Decisão".into(),
            body: body.into(),
            ..Default::default()
        })
        .unwrap();
}

fn settled(store: &Store) -> bool {
    !Journal::open(store).unwrap().conflicted()
}

/// Onde o remetente está: na posição que o último recibo devolveu a ele.
fn confirmed(dest: &Store) -> Cursor {
    let mut journal = Journal::open(dest).unwrap();
    let asked = journal.ask(dest, CHANNEL, false, false).unwrap();
    asked.unwrap_or_else(|| journal.received(CHANNEL).unwrap())
}

fn send(source: &Store, dest: &Store) -> Cursor {
    let after = confirmed(dest);
    let transfer = batch(source, &after, MAX_BYTES).unwrap();
    assert!(!transfer.more);
    apply(dest, CHANNEL, transfer).unwrap()
}

#[test]
fn offline_edits_converge_on_one_version_without_a_choice_and_keep_the_other_in_history() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("desktop"));
    let b = Store::new(&dir.path().join("notebook"));
    edit(&a, "rota", 0, "Inicial");
    send(&a, &b);
    edit(&a, "rota", 1, "Azul");
    edit(&b, "rota", 1, "Verde");
    send(&a, &b);
    send(&b, &a);
    send(&a, &b);
    let chosen = a.get("rota").unwrap();
    assert!(["Azul", "Verde"].contains(&chosen.body.as_str()));
    let other = if chosen.body == "Azul" {
        "Verde"
    } else {
        "Azul"
    };
    for store in [&a, &b] {
        assert!(settled(store));
        let note = store.get("rota").unwrap();
        assert_eq!(note.validity, Validity::Current);
        assert_eq!(note.body, chosen.body);
        assert_eq!(store.search(&chosen.body, 5).unwrap()[0].id, "rota");
        assert!(store.search(other, 5).unwrap().is_empty());
    }
    assert!(
        a.history("rota")
            .unwrap()
            .iter()
            .any(|old| old.body == other)
    );
}

#[test]
fn the_same_note_imported_on_both_machines_stays_one_version() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("desktop"));
    let b = Store::new(&dir.path().join("notebook"));
    edit(&a, "rota", 0, "Mesmo texto");
    edit(&b, "rota", 0, "Mesmo texto");
    send(&a, &b);
    send(&b, &a);
    send(&a, &b);
    for store in [&a, &b] {
        assert!(settled(store));
        let note = store.get("rota").unwrap();
        assert_eq!(note.validity, Validity::Current);
        assert_eq!(note.body, "Mesmo texto");
    }
}

#[test]
fn sequenced_delivery_is_bounded_and_old_packets_cannot_rewind_a_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("desktop"));
    let b = Store::new(&dir.path().join("notebook"));
    edit(&a, "a", 0, &"A".repeat(64 * 1024));
    edit(&a, "b", 0, &"B".repeat(64 * 1024));
    let first = batch(&a, &Cursor::default(), 100_000).unwrap();
    let next = batch(&a, &first.end, 100_000).unwrap();
    assert!(first.more && !next.more);
    assert!(encode(&first).unwrap().len() <= 100_000);
    assert!(encode(&next).unwrap().len() <= 100_000);
    assert_eq!(apply(&b, CHANNEL, next.clone()).unwrap(), Cursor::default());
    assert!(b.current_notes().unwrap().is_empty());
    let mut forged = first.clone();
    forged.end.hash = CHANNEL.into();
    assert!(matches!(apply(&b, CHANNEL, forged), Err(Error::Invalid)));
    assert_eq!(received(&b, CHANNEL).unwrap(), Cursor::default());
    assert_eq!(apply(&b, CHANNEL, first.clone()).unwrap(), first.end);
    let head = apply(&b, CHANNEL, next.clone()).unwrap();
    assert_eq!(head, next.end);
    assert_eq!(apply(&b, CHANNEL, first.clone()).unwrap(), first.end);
    assert_eq!(received(&b, CHANNEL).unwrap(), head);
    assert_eq!(apply(&b, CHANNEL, next).unwrap(), head);
    let reopened = Store::new(&b.root);
    assert_eq!(received(&reopened, CHANNEL).unwrap(), head);
    assert_eq!(reopened.history("a").unwrap().len(), 1);
    assert_eq!(reopened.history("b").unwrap().len(), 1);
}

#[test]
fn a_delete_beats_a_concurrent_edit_and_an_older_backup_even_on_a_new_channel() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let restored = Store::new(&dir.path().join("restored"));
    edit(&a, "rota", 0, "Inicial");
    send(&a, &b);
    send(&a, &restored);
    edit(&b, "rota", 1, "Alterada");
    a.delete("rota", 1).unwrap();
    send(&b, &a);
    send(&a, &b);
    edit(&restored, "rota", 1, "Cópia antiga");
    let stale = batch(&restored, &Cursor::default(), MAX_BYTES).unwrap();
    apply(&a, &fingerprint(b"outro"), stale).unwrap();
    send(&a, &restored);
    for store in [&a, &b, &restored] {
        assert!(store.is_deleted("rota").unwrap());
        assert!(store.current_notes().unwrap().is_empty());
        assert!(settled(store));
    }
    let copy = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    assert!(copy.frames.iter().all(|frame| frame.content.is_none()));
    let fresh = Store::new(&dir.path().join("fresh"));
    apply(&fresh, CHANNEL, copy).unwrap();
    assert!(fresh.is_deleted("rota").unwrap());
    assert!(store::revisions(&fresh, "rota").unwrap().is_empty());
}

#[test]
fn applying_a_remote_delete_reports_the_note_that_left() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Inicial");
    edit(&a, "fila", 0, "Inicial");
    send(&a, &b);
    a.delete("rota", 1).unwrap();
    let after = received(&b, CHANNEL).unwrap();
    let transfer = batch(&a, &after, MAX_BYTES).unwrap();
    let applied = apply_reporting(&b, CHANNEL, transfer).unwrap();
    assert_eq!(applied.deleted, ["rota"]);
    assert!(b.is_deleted("rota").unwrap());
    assert!(!b.is_deleted("fila").unwrap());
}

#[test]
fn a_diverged_sender_restores_the_common_prefix_without_losing_local_notes() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let backup = Store::new(&dir.path().join("backup"));
    edit(&a, "comum", 0, "Comum");
    send(&a, &backup);
    edit(&a, "antes", 0, "Antes da restauração");
    let old = send(&a, &b);
    edit(&backup, "depois", 0, "Depois da restauração");
    assert!(!is_current(&backup, &old).unwrap());
    let resend = batch(&backup, &old, MAX_BYTES).unwrap();
    assert_eq!(resend.after, Cursor::default());
    let confirmed = apply(&b, CHANNEL, resend).unwrap();
    assert!(is_current(&backup, &confirmed).unwrap());
    assert_eq!(b.current_notes().unwrap().len(), 3);
    send(&b, &backup);
    assert_eq!(backup.current_notes().unwrap().len(), 3);
}

#[test]
fn only_current_note_fields_travel_and_the_recipient_rebuilds_relations() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Obsoleta");
    status(&a).unwrap();
    edit(&a, "origem", 0, "Fonte");
    edit(
        &a,
        "rota",
        1,
        "Ver [Origem](/origem.md) em /home/exemplo/src e token=oculto",
    );
    std::fs::write(a.root.join("pending.json"), b"tarefa").unwrap();
    let copy = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    assert!(copy.frames[0].content.is_none());
    apply(&b, CHANNEL, copy).unwrap();
    assert_eq!(b.history("rota").unwrap().len(), 1);
    assert_eq!(
        b.get("rota").unwrap().body,
        "Ver [Origem](/origem.md) em … e token=***"
    );
    assert_eq!(b.get("origem").unwrap().backlinks, ["rota"]);
    assert!(!b.root.join("pending.json").exists());
}

#[test]
fn a_note_refused_here_lets_the_others_in_and_enters_when_the_obstacle_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "a", 0, "Primeira");
    edit(&a, "b", 0, "Segunda");
    edit(&b, "c", 0, "Local");
    let transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    let obstacle = b.root.join("b.md");
    std::fs::create_dir(&obstacle).unwrap();
    assert_eq!(apply(&b, CHANNEL, transfer.clone()).unwrap(), transfer.end);
    assert_eq!(b.get("a").unwrap().body, "Primeira");
    assert!(!b.root.join(".hangar/replica.pending").exists());
    assert_eq!(refused(&b, None).unwrap()[0].id, "b");
    // Sem nada novo aqui, o remetente não é chamado a reenviar a cada volta.
    assert_eq!(send(&a, &b), transfer.end);

    std::fs::remove_dir(&obstacle).unwrap();
    assert_eq!(send(&a, &b).seq, 1);
    assert_eq!(send(&a, &b), transfer.end);
    assert!(refused(&b, None).unwrap().is_empty());
    send(&b, &a);
    for store in [&a, &b] {
        assert!(settled(store));
        assert_eq!(store.get("b").unwrap().body, "Segunda");
        assert_eq!(store.get("c").unwrap().body, "Local");
        assert_eq!(store.history("b").unwrap().len(), 1);
    }
}

#[test]
fn a_refused_note_is_asked_again_after_an_hour_or_a_restart_without_repeating_its_header() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "a", 0, "Primeira");
    edit(&a, "b", 0, "Segunda");
    std::fs::create_dir_all(b.root.join("b.md")).unwrap();
    let end = send(&a, &b);
    let entries = Journal::open(&b).unwrap().entries.len();
    for (field, value) in [("at", serde_json::json!(0)), ("run", serde_json::json!("outra"))] {
        rewrite_journal(&b, |journal| journal["held"][0][field] = value);
        assert_eq!(send(&a, &b).seq, 1, "{field}");
        assert_eq!(send(&a, &b), end, "{field}");
        assert_eq!(send(&a, &b), end, "{field}");
        assert_eq!(refused(&b, None).unwrap().len(), 1, "{field}");
    }
    assert_eq!(Journal::open(&b).unwrap().entries.len(), entries);
}

/// Mexe no diário gravado, como o passar do tempo ou outra versão do programa fariam.
fn rewrite_journal(store: &Store, change: impl FnOnce(&mut serde_json::Value)) {
    let path = store.root.join(".hangar/replica.json");
    let mut journal = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut journal);
    std::fs::write(&path, journal.to_string()).unwrap();
}

/// A versão anterior regrava o diário só com os campos que conhece.
fn forget_like_the_older_version(store: &Store) {
    rewrite_journal(store, |journal| {
        for field in ["held", "unread", "checked"] {
            journal.as_object_mut().unwrap().remove(field);
        }
    });
}

#[test]
fn a_refused_note_sent_again_without_its_text_stays_listed() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "b", 0, "Segunda");
    std::fs::create_dir_all(b.root.join("b.md")).unwrap();
    send(&a, &b);
    rewrite_journal(&b, |journal| journal["held"][0]["at"] = serde_json::json!(0));
    assert_eq!(send(&a, &b), Cursor::default());
    let mut transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    transfer.frames[0].content = None;
    assert_eq!(apply(&b, CHANNEL, transfer.clone()).unwrap(), transfer.end);
    assert_eq!(refused(&b, None).unwrap()[0].id, "b");
}

#[test]
fn a_removal_of_a_note_never_accepted_here_is_only_recorded() {
    for removal in ["delete", "undo"] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        let import = import_source(&a);
        let id = a.current_notes().unwrap()[0].id.clone();
        let obstacle = b.root.join(format!("{id}.md"));
        std::fs::create_dir_all(&obstacle).unwrap();
        send(&a, &b);
        assert_eq!(refused(&b, None).unwrap().len(), 1, "{removal}");

        if removal == "delete" {
            a.delete(&id, 1).unwrap();
        } else {
            crate::portable::undo(&a, &import).unwrap();
        }
        edit(&a, "fila", 0, "Entra junto");
        let end = send(&a, &b);
        assert!(is_current(&a, &end).unwrap(), "{removal}");
        assert_eq!(send(&a, &b), end, "{removal}");
        assert!(refused(&b, None).unwrap().is_empty(), "{removal}");
        assert_eq!(b.get("fila").unwrap().body, "Entra junto");
        assert!(obstacle.is_dir(), "{removal}");
        std::fs::remove_dir(&obstacle).unwrap();
        assert_eq!(send(&a, &b), end, "{removal}");
        assert!(b.get(&id).is_err(), "{removal}");
    }
}

#[cfg(unix)]
#[test]
fn a_note_whose_folder_was_swapped_is_refused_alone() {
    for swapped in ["link", "file"] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        let outside = dir.path().join("fora");
        std::fs::create_dir(&outside).unwrap();
        std::fs::create_dir_all(&b.root).unwrap();
        let folder = b.root.join("notes");
        if swapped == "link" {
            std::os::unix::fs::symlink(&outside, &folder).unwrap();
        } else {
            std::fs::write(&folder, "Não é uma pasta.").unwrap();
        }
        edit(&a, "notes/nova", 0, "Nova");
        edit(&a, "rota", 0, "Azul");
        let end = send(&a, &b);
        assert!(is_current(&a, &end).unwrap(), "{swapped}");
        assert_eq!(b.get("rota").unwrap().body, "Azul");
        let notes = refused(&b, None).unwrap();
        assert_eq!((notes[0].id.as_str(), notes[0].reason.as_str()), ("notes/nova", "folder"));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

        std::fs::remove_file(&folder).unwrap();
        assert_ne!(send(&a, &b), end, "{swapped}");
        assert_eq!(send(&a, &b), end, "{swapped}");
        assert_eq!(b.get("notes/nova").unwrap().body, "Nova");
        assert!(refused(&b, None).unwrap().is_empty(), "{swapped}");
    }
}

#[test]
fn what_the_older_version_forgot_is_asked_again_once_per_start() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "a", 0, "Primeira");
    edit(&a, "b", 0, "Segunda");
    let obstacle = b.root.join("b.md");
    std::fs::create_dir_all(&obstacle).unwrap();
    let end = send(&a, &b);
    std::fs::remove_dir(&obstacle).unwrap();

    forget_like_the_older_version(&b);
    let after = send(&a, &b);
    assert_eq!(after.seq, 1);
    // Quem mandou também não tem mais o texto: o pedido não vira laço nem aviso na tela.
    let mut transfer = batch(&a, &after, MAX_BYTES).unwrap();
    transfer.frames[0].content = None;
    assert_eq!(apply(&b, CHANNEL, transfer).unwrap(), end);
    assert_eq!(send(&a, &b), end);
    assert!(refused(&b, None).unwrap().is_empty());
    assert!(b.get("b").is_err());

    forget_like_the_older_version(&b);
    assert_eq!(send(&a, &b).seq, 1);
    assert_eq!(send(&a, &b), end);
    assert_eq!(b.get("b").unwrap().body, "Segunda");
}

#[test]
fn a_removal_the_older_version_forgot_is_asked_again() {
    let (_dir, a, b) = with_a_blocked_removal();
    forget_like_the_older_version(&b);
    unblock(&b);
    let end = batch(&a, &received(&b, CHANNEL).unwrap(), MAX_BYTES).unwrap().end;
    assert_ne!(send(&a, &b), end);
    assert_eq!(send(&a, &b), end);
    assert!(b.is_deleted("rota").unwrap());
}

#[test]
fn a_note_with_a_broken_id_or_text_is_refused_alone_and_the_id_goes_no_further() {
    for removal in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        for id in ["a", "b", "c"] {
            edit(&a, id, 0, "Texto");
        }
        let mut transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
        transfer.frames[0].header.id = "../fora".into();
        if removal {
            transfer.frames[0].header.operation = Operation::Delete;
            transfer.frames[0].content = None;
        }
        transfer.frames[1].content.as_mut().unwrap().title = "Outro".into();
        transfer.end = transfer.frames.iter().fold(Cursor::default(), |end, frame| {
            end.advance(&digest(&frame.header).unwrap()).unwrap()
        });
        assert_eq!(apply(&b, CHANNEL, transfer.clone()).unwrap(), transfer.end);
        let notes = b.current_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, "c");
        assert!(!dir.path().join("fora.md").exists());
        let reasons: Vec<_> = refused(&b, None).unwrap().into_iter().map(|note| note.reason).collect();
        assert_eq!(reasons, if removal { &["bad_content"][..] } else { &["bad_id", "bad_content"][..] });
        // A versão anterior, numa terceira máquina, recusaria o lote inteiro por esse cabeçalho.
        let relayed = batch(&b, &Cursor::default(), MAX_BYTES).unwrap();
        assert!(relayed.frames.iter().all(|frame| store::valid_id(&frame.header.id)));
        assert_eq!(relayed.frames.len(), 2);
    }
}

#[test]
fn interrupted_publication_recovers_before_acknowledging_or_accepting_a_new_edit() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "a", 0, "Primeira");
    edit(&a, "b", 0, "Segunda");
    let transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    status(&b).unwrap();
    let obstacle = b.root.join(".hangar/index.sqlite3");
    std::fs::create_dir(&obstacle).unwrap();
    assert!(apply(&b, CHANNEL, transfer.clone()).is_err());
    assert!(b.root.join(".hangar/replica.pending").is_file());
    assert!(received(&b, CHANNEL).is_err());
    std::fs::remove_dir(obstacle).unwrap();
    let reopened = Store::new(&b.root);
    edit(&reopened, "b", 1, "Depois da queda");
    assert_eq!(received(&reopened, CHANNEL).unwrap(), transfer.end);
    apply(&reopened, CHANNEL, transfer).unwrap();
    assert_eq!(reopened.search("queda", 1).unwrap()[0].revision, 2);
    assert_eq!(reopened.history("a").unwrap().len(), 1);
}

#[test]
fn interrupted_publication_retries_directory_sync_before_confirming_the_batch() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "a", 0, "Primeira");
    edit(&a, "b", 0, "Segunda");
    edit(&b, "c", 0, "Local");
    let transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    status(&b).unwrap();
    let obstacle = b.root.join(".hangar/index.sqlite3");
    if obstacle.exists() {
        fs::remove_file(&obstacle).unwrap();
    }
    fs::create_dir(&obstacle).unwrap();
    assert!(apply(&b, CHANNEL, transfer.clone()).is_err());
    assert_eq!(b.history("c").unwrap()[0].body, "Local");
    assert!(b.history("a").is_err());
    fs::remove_dir(&obstacle).unwrap();
    // Estado de uma queda entre a gravação do arquivo e o commit/fsync do diretório.
    fs::copy(a.root.join("a.md"), b.root.join("a.md")).unwrap();
    let reached = std::cell::Cell::new(false);
    let recovery = journal::recover_with(&b, None, |dir| {
        assert_eq!(dir, b.root);
        reached.set(true);
        Err(Error::Unavailable)
    });
    assert!(reached.get());
    assert!(matches!(recovery, Err(Error::Unavailable)));
    assert!(b.root.join(".hangar/replica.pending").is_file());
    assert_eq!(received(&b, CHANNEL).unwrap(), transfer.end);
    assert_eq!(b.history("b").unwrap().len(), 1);
    assert!(!b.root.join(".hangar/replica.pending").exists());
}

#[test]
fn undo_hides_the_import_across_machines_but_a_new_explicit_import_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let import = || {
        let preview = crate::portable::preview("# Origem\nTexto").unwrap();
        let digest = preview.digest.clone();
        let id = preview.entries[0].id.clone();
        crate::portable::import(&a, preview, &digest, vec![id])
            .unwrap()
            .0
    };
    let first = import();
    send(&a, &b);
    crate::portable::undo(&a, &first).unwrap();
    send(&a, &b);
    assert!(b.current_notes().unwrap().is_empty());
    assert_eq!(status(&b).unwrap().notes, 0);
    import();
    send(&a, &b);
    assert_eq!(b.search("Texto", 1).unwrap()[0].revision, 2);
}

#[test]
fn restored_backup_fills_a_header_only_page_without_reviving_superseded_text() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let backup = Store::new(&dir.path().join("backup"));
    let b = Store::new(&dir.path().join("b"));
    let c = Store::new(&dir.path().join("c"));
    edit(&a, "rota", 0, "Inicial");
    send(&a, &backup);
    edit(&a, "rota", 1, &"B".repeat(64 * 1024));
    let first = batch(&a, &Cursor::default(), 4096).unwrap();
    assert!(first.more && first.frames[0].content.is_none());
    let cursor = apply(&b, CHANNEL, first).unwrap();
    send(&b, &c);
    assert!(b.current_notes().unwrap().is_empty());
    assert!(c.current_notes().unwrap().is_empty());

    let replay = batch(&backup, &Cursor::default(), MAX_BYTES).unwrap();
    assert_eq!(replay.end, cursor);
    assert_eq!(apply(&b, CHANNEL, replay.clone()).unwrap(), cursor);
    assert_eq!(apply(&b, CHANNEL, replay.clone()).unwrap(), cursor);
    send(&b, &c);
    for store in [&b, &c] {
        assert_eq!(store.get("rota").unwrap().body, "Inicial");
        assert_eq!(store.history("rota").unwrap().len(), 1);
    }

    let current = send(&a, &b);
    assert_eq!(apply(&b, CHANNEL, replay.clone()).unwrap(), replay.end);
    assert_eq!(received(&b, CHANNEL).unwrap(), current);
    assert_eq!(b.get("rota").unwrap().body, "B".repeat(64 * 1024));
    assert_eq!(b.history("rota").unwrap().len(), 2);
    assert!(settled(&b));
    b.delete("rota", 2).unwrap();
    assert_eq!(apply(&b, CHANNEL, replay).unwrap(), cursor);
    assert_eq!(received(&b, CHANNEL).unwrap(), current);
    assert!(b.is_deleted("rota").unwrap());
}

#[test]
fn restored_pages_acknowledge_only_the_text_sent_in_each_batch() {
    let dir = tempfile::tempdir().unwrap();
    let origin = Store::new(&dir.path().join("origin"));
    let backup = Store::new(&dir.path().join("backup"));
    let dest = Store::new(&dir.path().join("dest"));
    let body = "A".repeat(64 * 1024);
    for id in ["a", "b", "c", "d", "e"] {
        edit(&origin, id, 0, &body);
    }
    let mut position = Cursor::default();
    for _ in 0..3 {
        let page = batch(&origin, &position, MAX_BYTES).unwrap();
        position = apply(&backup, CHANNEL, page).unwrap();
    }
    for id in ["a", "b", "c"] {
        edit(&origin, id, 1, &"B".repeat(64 * 1024));
    }
    let partial = batch(&origin, &Cursor::default(), MAX_BYTES).unwrap();
    assert_eq!(partial.end.seq, 5);
    let previous = apply(&dest, CHANNEL, partial).unwrap();
    assert_eq!(dest.current_notes().unwrap().len(), 2);
    let mut next = Cursor::default();
    for count in [2, 4, 5] {
        let page = batch(&backup, &next, MAX_BYTES).unwrap();
        next = apply(&dest, CHANNEL, page).unwrap();
        assert_eq!(next.seq, count);
        assert_eq!(received(&dest, CHANNEL).unwrap(), previous);
    }
    assert_eq!(dest.current_notes().unwrap().len(), 5);
    assert_eq!(dest.get("c").unwrap().body, body);
}

#[test]
fn portable_paths_at_field_limits_still_fit_after_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let field = |limit: usize| format!("{} ~/", "a".repeat(limit - 3));
    let note = a
        .save(Draft {
            title: field(512),
            body: field(64 * 1024),
            evidence: Some(field(4096)),
            ..Draft::default()
        })
        .unwrap();
    send(&a, &b);
    let copy = b.get(&note.id).unwrap();
    assert_eq!(copy.title, note.title.replace("~/", "*"));
    assert_eq!(copy.body, note.body.replace("~/", "*"));
    assert_eq!(copy.evidence, note.evidence.map(|s| s.replace("~/", "*")));
}

fn import_source(store: &Store) -> String {
    let preview = crate::portable::preview("# Origem\nTexto").unwrap();
    let digest = preview.digest.clone();
    let id = preview.entries[0].id.clone();
    crate::portable::import(store, preview, &digest, vec![id])
        .unwrap()
        .0
}

#[test]
fn undo_of_an_independent_import_preserves_the_other_machines_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let first = import_source(&a);
    let second = import_source(&b);
    status(&a).unwrap();
    let old = batch(&b, &Cursor::default(), MAX_BYTES).unwrap();
    crate::portable::undo(&a, &first).unwrap();
    crate::portable::undo(&b, &second).unwrap();
    status(&a).unwrap();
    status(&b).unwrap();
    let last = import_source(&a);
    send(&a, &b);
    send(&b, &a);
    send(&a, &b);
    for store in [&a, &b] {
        apply(store, &fingerprint(b"backup"), old.clone()).unwrap();
        assert!(settled(store));
        let notes = store.current_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].evidence, Some(format!("Importação {last}")));
    }
}

#[test]
fn undo_of_one_conflicting_import_restores_the_remaining_version() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let first = import_source(&a);
    let other = import_source(&b);
    send(&a, &b);
    assert!(settled(&b));
    crate::portable::undo(&a, &first).unwrap();
    send(&a, &b);
    send(&b, &a);
    for store in [&a, &b] {
        assert!(settled(store));
        let notes = store.current_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].evidence, Some(format!("Importação {other}")));
    }
}

/// Duas versões da mesma nota aceitas como a versão anterior fazia, sem a escolha automática.
fn left_in_conflict() -> (tempfile::TempDir, Store, Store) {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("desktop"));
    let b = Store::new(&dir.path().join("notebook"));
    edit(&a, "rota", 0, "Azul");
    send(&a, &b);
    edit(&a, "rota", 1, "Verde");
    edit(&b, "rota", 1, "Amarelo");
    let transfer = batch(&a, &received(&b, CHANNEL).unwrap(), MAX_BYTES).unwrap();
    {
        let _guard = b.lock().unwrap();
        accept_locked(&b, transfer).unwrap();
    }
    (dir, a, b)
}

/// Recebe o lote sem acertar conflitos, com a trava já na mão de quem chama.
fn accept_locked(store: &Store, transfer: Batch) -> Result<Vec<String>, Error> {
    let mut end = transfer.after.clone();
    let mut chain = Vec::new();
    for frame in &transfer.frames {
        end = end.advance(&digest(&frame.header).unwrap()).unwrap();
        chain.push(end.hash.clone());
    }
    let mut journal = Journal::open(store).unwrap();
    let start = transfer.after.seq;
    journal.accept(store, CHANNEL, start, start, chain, transfer.frames)
}

fn files_aside(store: &Store) -> usize {
    kept(&store.root, "unreadable").len()
}

/// O texto das cópias guardadas ao lado das notas de uma pasta.
fn kept(dir: &std::path::Path, kind: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains(&format!(".md.{kind}-")))
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect()
}

/// Edição à mão que ainda se lê, com a mesma revisão do Git.
fn edit_by_hand(store: &Store, id: &str, from: &str, to: &str) {
    let path = store.root.join(format!("{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from));
    std::fs::write(path, text.replace(from, to)).unwrap();
}

/// A versão gravada no Git deixa de poder ser lida.
fn break_in_git(store: &Store, id: &str, revision: u64) {
    let path = store.root.join(format!(".git/refs/hangar/notes/{id}/rev/{revision}"));
    assert!(path.is_file());
    std::fs::write(path, "1".repeat(40)).unwrap();
}

#[test]
fn a_hand_edit_is_kept_aside_when_a_version_a_removal_or_an_undo_arrives() {
    for arriving in ["version", "removal", "undo"] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        let import = import_source(&a);
        let id = a.current_notes().unwrap()[0].id.clone();
        edit(&a, "intacta", 0, "Azul");
        send(&a, &b);
        edit_by_hand(&b, &id, "Texto", "Edição só daqui");
        edit(&a, "intacta", 1, "Verde");
        match arriving {
            "version" => edit(&a, &id, 1, "Chegou"),
            "removal" => a.delete(&id, 1).unwrap(),
            _ => {
                crate::portable::undo(&a, &import).unwrap();
            }
        }
        send(&a, &b);
        let file = b.root.join(format!("{id}.md"));
        if arriving == "version" {
            assert_eq!(b.get(&id).unwrap().body, "Chegou");
        } else {
            assert!(!file.exists(), "{arriving}");
        }
        let copies = kept(file.parent().unwrap(), "edited");
        assert_eq!(copies.len(), 1, "{arriving}");
        assert!(copies[0].contains("Edição só daqui"), "{arriving}");
        assert_eq!(b.get("intacta").unwrap().body, "Verde");
    }
}

#[test]
fn a_recorded_batch_whose_place_was_taken_keeps_both_texts_and_frees_the_project() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    let transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    status(&b).unwrap();
    let obstacle = b.root.join(".hangar/index.sqlite3");
    if obstacle.exists() {
        fs::remove_file(&obstacle).unwrap();
    }
    fs::create_dir(&obstacle).unwrap();
    assert!(apply(&b, CHANNEL, transfer.clone()).is_err());
    fs::remove_dir(&obstacle).unwrap();
    let staging = b.root.join(".hangar/replica.pending");
    let recorded = fs::read(&staging).unwrap();
    fs::remove_file(&staging).unwrap();
    edit(&b, "rota", 0, "Local");
    fs::write(&staging, recorded).unwrap();

    assert_eq!(received(&b, CHANNEL).unwrap(), transfer.end);
    assert!(!staging.exists());
    assert_eq!(b.get("rota").unwrap().body, "Local");
    assert!(kept(&b.root, "received")[0].contains("Azul"));
    send(&b, &a);
    assert_eq!(a.get("rota").unwrap().body, "Local");
}

#[test]
fn an_unreadable_file_returns_to_its_place_when_the_batch_is_not_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    send(&a, &b);
    let path = b.root.join("rota.md");
    std::fs::write(&path, "Edição só daqui.").unwrap();
    edit(&a, "rota", 1, "Verde");
    let transfer = batch(&a, &received(&b, CHANNEL).unwrap(), MAX_BYTES).unwrap();
    // Uma pasta no lugar do diário pendente faz a gravação dele falhar.
    let staging = b.root.join(".hangar/replica.pending");
    {
        let _guard = b.lock().unwrap();
        std::fs::create_dir(&staging).unwrap();
        assert!(accept_locked(&b, transfer).is_err());
        std::fs::remove_dir(&staging).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Edição só daqui.");
    assert_eq!(files_aside(&b), 0);

    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Verde");
    assert_eq!(files_aside(&b), 1);
}

#[test]
fn a_crash_before_the_unreadable_file_moves_still_publishes_the_received_version() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    send(&a, &b);
    let path = b.root.join("rota.md");
    fs::write(&path, "Edição só daqui.").unwrap();
    edit(&a, "rota", 1, "Verde");
    let transfer = batch(&a, &received(&b, CHANNEL).unwrap(), MAX_BYTES).unwrap();
    // O índice impedido interrompe a publicação com o lote já registrado.
    let obstacle = b.root.join(".hangar/index.sqlite3");
    if obstacle.exists() {
        fs::remove_file(&obstacle).unwrap();
    }
    fs::create_dir(&obstacle).unwrap();
    assert!(apply(&b, CHANNEL, transfer).is_err());
    assert!(b.root.join(".hangar/replica.pending").is_file());
    // Estado de uma queda logo depois do registro: o arquivo ilegível ainda no lugar.
    let moved = fs::read_dir(&b.root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|file| file.to_string_lossy().contains(".unreadable-"))
        .unwrap();
    fs::rename(moved, &path).unwrap();
    fs::remove_dir(&obstacle).unwrap();

    received(&b, CHANNEL).unwrap();
    assert_eq!(b.get("rota").unwrap().body, "Verde");
    assert_eq!(files_aside(&b), 1);
}

/// A nota `rota` existe nas duas, foi excluída em `a` e em `b` há uma pasta no lugar do arquivo.
fn with_a_blocked_removal() -> (tempfile::TempDir, Store, Store) {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "fila", 0, "Azul");
    edit(&a, "rota", 0, "Azul");
    send(&a, &b);
    let path = b.root.join("rota.md");
    std::fs::rename(&path, b.root.join("rota.guardada")).unwrap();
    std::fs::create_dir(&path).unwrap();
    edit(&a, "fila", 1, "Verde");
    a.delete("rota", 1).unwrap();
    let end = send(&a, &b);
    assert!(is_current(&a, &end).unwrap());
    (dir, a, b)
}

fn unblock(b: &Store) {
    let path = b.root.join("rota.md");
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(b.root.join("rota.guardada"), path).unwrap();
}

#[test]
fn a_removal_that_cannot_be_applied_waits_alone_and_the_rest_enters() {
    let (_dir, a, b) = with_a_blocked_removal();
    assert_eq!(b.get("fila").unwrap().body, "Verde");
    assert!(!b.is_deleted("rota").unwrap());
    let notes = refused(&b, None).unwrap();
    assert_eq!((notes.len(), notes[0].id.as_str(), notes[0].reason.as_str()), (1, "rota", "not_a_file"));
    let end = received(&b, CHANNEL).unwrap();
    assert_eq!(send(&a, &b), end);
    let entries = Journal::open(&b).unwrap().entries.len();

    unblock(&b);
    assert_ne!(send(&a, &b), end);
    assert_eq!(send(&a, &b), end);
    assert!(b.is_deleted("rota").unwrap());
    assert!(refused(&b, None).unwrap().is_empty());
    assert_eq!(Journal::open(&b).unwrap().entries.len(), entries);
}

/// Em `b` falta desfazer a importação de `a`: a versão que sobraria não se lê no Git agora.
struct FailingUndo {
    _dir: tempfile::TempDir,
    a: Store,
    b: Store,
    id: String,
    kept: String,
    version: std::path::PathBuf,
    good: Vec<u8>,
}

impl FailingUndo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        let first = import_source(&a);
        let kept = import_source(&b);
        let id = b.current_notes().unwrap()[0].id.clone();
        let transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
        {
            let _guard = b.lock().unwrap();
            accept_locked(&b, transfer).unwrap();
        }
        let version = b.root.join(format!(".git/refs/hangar/notes/{id}/rev/1"));
        let good = std::fs::read(&version).unwrap();
        break_in_git(&b, &id, 1);
        crate::portable::undo(&a, &first).unwrap();
        status(&a).unwrap();
        Self { _dir: dir, a, b, id, kept, version, good }
    }

    fn repair(&self) {
        std::fs::write(&self.version, &self.good).unwrap();
    }

    fn undone(&self) -> bool {
        let notes = self.b.current_notes().unwrap();
        let note = notes.iter().find(|note| note.id == self.id);
        refused(&self.b, None).unwrap().is_empty()
            && note.is_some_and(|note| note.evidence == Some(format!("Importação {}", self.kept)))
    }
}

#[test]
fn a_passing_failure_is_asked_again_at_once_and_only_once() {
    for repaired in [true, false] {
        let case = FailingUndo::new();
        let (a, b) = (&case.a, &case.b);
        edit(a, "fila", 0, "Entra junto");
        let transfer = batch(a, &confirmed(b), MAX_BYTES).unwrap();
        let applied = apply_reporting(b, CHANNEL, transfer.clone()).unwrap();
        assert_eq!((applied.cursor, applied.refused), (transfer.after.clone(), 1), "{repaired}");
        assert_eq!(b.get("fila").unwrap().body, "Entra junto");

        if repaired {
            case.repair();
        }
        assert_eq!(send(a, b), transfer.end, "{repaired}");
        assert_eq!(case.undone(), repaired);
        if !repaired {
            // O prazo da falha de disco vale daqui em diante.
            assert_eq!(send(a, b), transfer.end);
            rewrite_journal(b, |journal| journal["held"][0]["at"] = serde_json::json!(0));
            assert_eq!(send(a, b), transfer.after);
            case.repair();
            assert_eq!(send(a, b), transfer.end);
            assert!(case.undone());
        }
    }
}

#[test]
fn pages_after_a_failing_change_enter_without_waiting_for_it() {
    const PAGE: usize = 100_000;
    let case = FailingUndo::new();
    let (a, b) = (&case.a, &case.b);
    for id in ["p1", "p2", "p3"] {
        edit(a, id, 0, &"A".repeat(64 * 1024));
        status(a).unwrap();
    }
    let first = batch(a, &confirmed(b), PAGE).unwrap();
    let second = batch(a, &first.end, PAGE).unwrap();
    assert!(first.more && second.more);
    assert_eq!(apply(b, CHANNEL, first.clone()).unwrap(), first.after);
    // Já estava no depósito quando a primeira falhou: entra, e o pedido continua valendo.
    assert_eq!(apply(b, CHANNEL, second.clone()).unwrap(), first.after);
    assert!(b.get("p2").is_ok());
    // Repetida só a página pedida, o remetente segue de onde estava.
    assert_eq!(apply(b, CHANNEL, first.clone()).unwrap(), second.end);
    let third = batch(a, &second.end, PAGE).unwrap();
    assert!(!third.more);
    assert_eq!(apply(b, CHANNEL, third.clone()).unwrap(), third.end);
    assert!(b.get("p3").is_ok());

    // Com o prazo vencido, a mudança nova entra antes de a recusada ser pedida.
    rewrite_journal(b, |journal| journal["held"][0]["at"] = serde_json::json!(0));
    edit(a, "p4", 0, "Nova");
    let last = batch(a, &third.end, PAGE).unwrap();
    assert_eq!(apply(b, CHANNEL, last.clone()).unwrap(), first.after);
    assert_eq!(b.get("p4").unwrap().body, "Nova");
    case.repair();
    assert_eq!(apply(b, CHANNEL, first).unwrap(), last.end);
    assert!(case.undone());
}

#[test]
fn a_sender_that_lost_the_asked_position_is_not_held_back_by_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    let rebuilt = Store::new(&dir.path().join("rebuilt"));
    edit(&a, "a", 0, "Primeira");
    edit(&a, "b", 0, "Segunda");
    let obstacle = b.root.join("b.md");
    std::fs::create_dir_all(&obstacle).unwrap();
    let end = send(&a, &b);
    std::fs::remove_dir(&obstacle).unwrap();
    let asked = send(&a, &b);
    assert_eq!(asked.seq, 1);
    edit(&rebuilt, "z", 0, "Outro histórico");
    let transfer = batch(&rebuilt, &asked, MAX_BYTES).unwrap();
    assert_eq!(apply(&b, CHANNEL, transfer).unwrap(), end);
    let transfer = batch(&rebuilt, &end, MAX_BYTES).unwrap();
    assert_eq!(apply(&b, CHANNEL, transfer.clone()).unwrap(), transfer.end);
    assert_eq!(b.get("z").unwrap().body, "Outro histórico");
    assert_eq!(send(&rebuilt, &b), transfer.end);
}

#[test]
fn a_rebuilt_history_drops_only_the_refusals_that_did_not_come_back() {
    for back in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        let rebuilt = Store::new(&dir.path().join("rebuilt"));
        edit(&a, "a", 0, "Primeira");
        edit(&a, "b", 0, "Segunda");
        std::fs::create_dir_all(b.root.join("b.md")).unwrap();
        let end = send(&a, &b);
        edit(&rebuilt, "z", 0, "Outro histórico");
        if back {
            send(&a, &rebuilt);
        }
        let transfer = batch(&rebuilt, &end, MAX_BYTES).unwrap();
        assert_eq!(apply(&b, CHANNEL, transfer.clone()).unwrap(), transfer.end);
        assert_eq!(refused(&b, None).unwrap().len(), usize::from(back));
    }
}

#[test]
fn a_refusal_leaves_when_a_later_version_enters() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    let mut transfer = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
    transfer.frames[0].content.as_mut().unwrap().title = "Outro".into();
    apply(&b, CHANNEL, transfer).unwrap();
    assert_eq!(refused(&b, None).unwrap().len(), 1);
    edit(&a, "rota", 1, "Verde");
    let end = send(&a, &b);
    assert!(is_current(&a, &end).unwrap());
    assert_eq!(b.get("rota").unwrap().body, "Verde");
    assert!(refused(&b, None).unwrap().is_empty());
}

#[test]
fn a_waiting_undo_nobody_repeats_does_not_stop_the_choice_nor_revive_its_text() {
    let case = FailingUndo::new();
    let (a, b) = (&case.a, &case.b);
    send(a, b);
    assert!(!settled(b));
    case.repair();
    status(b).unwrap();
    assert!(settled(b));
    let note = b.get(&case.id).unwrap();
    assert_eq!(note.evidence, Some(format!("Importação {}", case.kept)));
    let end = send(a, b);
    assert!(is_current(a, &end).unwrap());
    assert!(case.undone());
}

#[test]
fn a_broken_git_reference_of_one_note_holds_back_only_that_note() {
    for removal in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        edit(&a, "rota", 0, "Azul");
        send(&a, &b);
        let broken = b.root.join(".git/refs/hangar/notes/rota/deleted");
        std::fs::write(&broken, "quebrada").unwrap();
        if removal {
            a.delete("rota", 1).unwrap();
        } else {
            edit(&a, "rota", 1, "Verde");
        }
        edit(&a, "fila", 0, "Entra junto");
        send(&a, &b);
        assert_eq!(b.get("fila").unwrap().body, "Entra junto");
        let notes = refused(&b, None).unwrap();
        assert_eq!((notes.len(), notes[0].id.as_str(), notes[0].reason.as_str()), (1, "rota", "io"));

        std::fs::remove_file(&broken).unwrap();
        send(&a, &b);
        assert!(refused(&b, None).unwrap().is_empty(), "{removal}");
        assert_eq!(b.is_deleted("rota").unwrap(), removal);
        if !removal {
            assert_eq!(b.get("rota").unwrap().body, "Verde");
        }
    }
}

/// Os cabeçalhos do lote com a posição de cada um.
fn chained(frames: &[Frame]) -> (Vec<String>, Vec<Cursor>) {
    let hashes: Vec<String> = frames.iter().map(|frame| digest(&frame.header).unwrap()).collect();
    let mut positions = Vec::new();
    let mut end = Cursor::default();
    for hash in &hashes {
        end = end.advance(hash).unwrap();
        positions.push(end.clone());
    }
    (hashes, positions)
}

#[test]
fn a_note_skipped_for_its_id_enters_whole_once_the_id_is_accepted() {
    for case in ["edited", "edited again later", "deleted"] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        edit(&a, "rota", 0, "Primeira");
        status(&a).unwrap();
        if case == "deleted" {
            a.delete("rota", 1).unwrap();
        } else {
            edit(&a, "rota", 1, "Segunda");
        }
        edit(&a, "fila", 0, "Entra junto");
        let real = batch(&a, &Cursor::default(), MAX_BYTES).unwrap();
        assert_eq!(real.frames.len(), 3);
        let (hashes, positions) = chained(&real.frames);

        // O mesmo histórico, com um id que esta versão não aceita.
        let mut foreign = real.clone();
        for frame in foreign.frames.iter_mut().filter(|frame| frame.header.id == "rota") {
            frame.header.id = "../rota".into();
        }
        let first = digest(&foreign.frames[0].header).unwrap();
        for frame in foreign.frames.iter_mut().filter(|frame| !frame.header.parents.is_empty()) {
            frame.header.parents = vec![first.clone()];
        }
        foreign.end = chained(&foreign.frames).1.pop().unwrap();
        assert_eq!(apply(&b, CHANNEL, foreign.clone()).unwrap(), foreign.end, "{case}");
        assert_eq!(b.get("fila").unwrap().body, "Entra junto");
        assert_eq!(refused(&b, None).unwrap().len(), usize::from(case != "deleted"), "{case}");

        // A versão seguinte do programa aceita o id.
        rewrite_journal(&b, |journal| {
            let chain: Vec<_> = positions.iter().map(|position| &position.hash).collect();
            journal["receipts"][CHANNEL] = serde_json::json!(chain);
            for held in journal["held"].as_array_mut().unwrap() {
                let seq = usize::try_from(held["seq"].as_u64().unwrap()).unwrap();
                held["id"] = serde_json::json!("rota");
                held["hash"] = serde_json::json!(hashes[seq]);
                held["run"] = serde_json::json!("outra");
            }
        });
        if case == "edited again later" {
            edit(&a, "rota", 2, "Terceira");
            edit(&a, "zona", 0, "Não espera");
        }
        assert_eq!(send(&a, &b), Cursor::default(), "{case}");
        assert_eq!(b.get("zona").is_ok(), case == "edited again later");
        let end = send(&a, &b);
        assert!(is_current(&a, &end).unwrap());
        assert_eq!(send(&a, &b), end, "{case}");
        assert!(refused(&b, None).unwrap().is_empty(), "{case}");
        match case {
            "deleted" => assert!(b.is_deleted("rota").unwrap()),
            "edited" => assert_eq!(b.get("rota").unwrap().body, "Segunda"),
            _ => assert_eq!(b.get("rota").unwrap().body, "Terceira"),
        }
    }
}

#[test]
fn a_note_created_here_after_a_removal_that_never_had_it_is_not_left_only_here() {
    for removal in ["delete", "undo"] {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::new(&dir.path().join("a"));
        let b = Store::new(&dir.path().join("b"));
        let import = import_source(&a);
        let id = a.current_notes().unwrap()[0].id.clone();
        let obstacle = b.root.join(format!("{id}.md"));
        std::fs::create_dir_all(&obstacle).unwrap();
        send(&a, &b);
        if removal == "delete" {
            a.delete(&id, 1).unwrap();
        } else {
            crate::portable::undo(&a, &import).unwrap();
        }
        send(&a, &b);
        assert!(obstacle.is_dir(), "{removal}");
        std::fs::remove_dir(&obstacle).unwrap();

        let draft = || Draft {
            id: Some(id.clone()),
            title: "Rota".into(),
            body: "Nova daqui".into(),
            ..Draft::default()
        };
        if removal == "delete" {
            // Como o de qualquer nota excluída, o ID não volta em nenhuma das duas.
            for store in [&a, &b] {
                assert!(store.is_deleted(&id).unwrap());
                assert!(matches!(store.save(draft()), Err(Error::Conflict)));
            }
        } else {
            b.save(draft()).unwrap();
            send(&b, &a);
            assert_eq!(a.get(&id).unwrap().body, "Nova daqui");
        }
        assert!(settled(&a) && settled(&b), "{removal}");
    }
}

#[test]
fn versions_left_in_conflict_by_an_older_version_are_settled_on_status() {
    let (_dir, _a, b) = left_in_conflict();
    assert!(!settled(&b));
    assert_eq!(status(&b).unwrap().notes, 1);
    assert!(settled(&b));
    assert!(["Verde", "Amarelo"].contains(&b.get("rota").unwrap().body.as_str()));
}

#[test]
fn versions_left_in_conflict_are_settled_by_an_empty_batch() {
    let (_dir, a, b) = left_in_conflict();
    assert!(!settled(&b));
    let empty = batch(&a, &received(&b, CHANNEL).unwrap(), MAX_BYTES).unwrap();
    assert!(empty.frames.is_empty());
    apply(&b, CHANNEL, empty).unwrap();
    assert!(settled(&b));
}

#[test]
fn a_note_that_became_unreadable_neither_stops_the_others_nor_travels_as_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    edit(&a, "fila", 0, "Inicial");
    std::fs::write(a.root.join("rota.md"), "Sem cabeçalho.").unwrap();
    // O diário nasce com a nota já ilegível: vai a versão publicada.
    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Azul");
    edit(&a, "fila", 1, "Nova");
    send(&a, &b);
    assert_eq!(b.get("fila").unwrap().body, "Nova");
    assert_eq!(b.get("rota").unwrap().body, "Azul");
    assert!(!b.is_deleted("rota").unwrap());
    assert!(!a.is_deleted("rota").unwrap());
}

#[test]
fn a_version_from_the_other_machine_keeps_the_local_unreadable_file_aside() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    send(&a, &b);
    std::fs::write(b.root.join("rota.md"), "Edição só daqui.").unwrap();
    edit(&a, "rota", 1, "Verde");
    edit(&a, "fila", 0, "Outra");
    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Verde");
    assert_eq!(b.get("fila").unwrap().body, "Outra");
    assert!(b.unreadable_notes().unwrap().is_empty());
    let kept: Vec<_> = std::fs::read_dir(&b.root)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("rota.md.unreadable-"))
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read_to_string(kept[0].path()).unwrap(), "Edição só daqui.");
}

#[test]
fn a_note_unreadable_in_the_file_and_in_git_waits_outside_and_enters_when_it_returns() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    edit(&a, "fila", 0, "Inicial");
    let path = a.root.join("rota.md");
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, "Sem cabeçalho.").unwrap();
    break_in_git(&a, "rota", 1);
    assert_eq!(status(&a).unwrap().notes, 1);
    send(&a, &b);
    assert_eq!(b.get("fila").unwrap().body, "Inicial");
    assert!(matches!(b.get("rota"), Err(Error::NotFound)));

    std::fs::write(&path, good).unwrap();
    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Azul");
}

#[test]
fn a_note_unreadable_in_the_file_and_in_git_accepts_the_version_of_the_other_machine() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    edit(&b, "rota", 0, "Perdida");
    std::fs::write(b.root.join("rota.md"), "Sem cabeçalho.").unwrap();
    break_in_git(&b, "rota", 1);
    send(&a, &b);
    let note = b.get("rota").unwrap();
    assert_eq!((note.body.as_str(), note.revision), ("Azul", 2));
    assert_eq!(kept(&b.root, "unreadable"), ["Sem cabeçalho."]);
}

/// Uma nota cujo texto registrado no diário já não está no arquivo nem no Git.
fn with_lost_text() -> (tempfile::TempDir, Store, Store) {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(&dir.path().join("a"));
    let b = Store::new(&dir.path().join("b"));
    edit(&a, "rota", 0, "Azul");
    edit(&a, "zona", 0, "Outra");
    edit_by_hand(&a, "rota", "Azul", "Primeira mão");
    status(&a).unwrap();
    edit_by_hand(&a, "rota", "Primeira mão", "Segunda mão");
    (dir, a, b)
}

#[test]
fn a_file_that_no_longer_matches_the_record_travels_as_a_new_version() {
    let (_dir, a, b) = with_lost_text();
    send(&a, &b);
    send(&b, &a);
    for store in [&a, &b] {
        assert!(settled(store));
        assert_eq!(store.get("rota").unwrap().body, "Segunda mão");
        assert_eq!(store.get("zona").unwrap().body, "Outra");
    }
}

#[test]
fn an_unreadable_note_without_its_registered_text_goes_later_and_the_others_go_now() {
    let (_dir, a, b) = with_lost_text();
    let path = a.root.join("rota.md");
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, "Sem cabeçalho.").unwrap();
    send(&a, &b);
    assert_eq!(b.get("zona").unwrap().body, "Outra");
    assert!(matches!(b.get("rota"), Err(Error::NotFound)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Sem cabeçalho.");

    std::fs::write(&path, good).unwrap();
    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Segunda mão");
}

#[test]
fn a_republished_hand_edit_keeps_the_whole_file_aside() {
    let (_dir, a, b) = with_lost_text();
    edit_by_hand(&a, "rota", "\ntitle:", "\ntags: [lacre]\ntitle:");
    send(&a, &b);
    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Segunda mão");
    let copies = kept(&a.root, "edited");
    assert_eq!(copies.len(), 1);
    assert!(copies[0].contains("tags: [lacre]") && copies[0].contains("Segunda mão"));
}

#[test]
fn a_text_that_could_not_be_read_still_travels_after_the_older_version_forgot_it() {
    let (_dir, a, b) = with_lost_text();
    let path = a.root.join("rota.md");
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, "Sem cabeçalho.").unwrap();
    send(&a, &b);
    forget_like_the_older_version(&a);
    std::fs::write(&path, good).unwrap();
    send(&a, &b);
    assert_eq!(b.get("rota").unwrap().body, "Segunda mão");
}

#[test]
fn a_conflict_with_one_version_gone_waits_a_turn_and_settles_on_the_other() {
    let (_dir, _a, b) = left_in_conflict();
    break_in_git(&b, "rota", 2);
    status(&b).unwrap();
    assert!(!settled(&b));
    status(&b).unwrap();
    assert!(settled(&b));
    assert_eq!(b.get("rota").unwrap().body, "Verde");
}
