use std::path::Path;

use chrono::TimeZone;

use super::*;

const DAY: i64 = 86_400;

/// Meio-dia UTC: o mesmo dia do calendário em quase todo fuso, para o teste não depender da máquina.
fn noon() -> i64 {
    chrono::Utc.with_ymd_and_hms(2026, 12, 16, 12, 0, 0).unwrap().timestamp()
}

fn event(at: i64, action: Action, result: Outcome, ids: &[&str]) -> Event {
    Event {
        at,
        project: "p1".into(),
        provider: "claude".into(),
        action,
        result,
        layer: Layer::Project,
        note_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
        hits: ids.len() as u32,
        label: (action == Action::Search).then(|| "termo".to_owned()),
    }
}

fn count(day: &Day, action: Action) -> Counts {
    day.counts
        .iter()
        .filter(|c| c.action == action)
        .fold(Counts::default(), |acc, c| Counts { hit: acc.hit + c.hit, empty: acc.empty + c.empty })
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

#[test]
fn usage_counts_each_day_apart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    record(root, &event(now, Action::Search, Outcome::Hit, &["a"])).unwrap();
    record(root, &event(now, Action::Search, Outcome::Hit, &["a"])).unwrap();
    record(root, &event(now - DAY, Action::Read, Outcome::Hit, &["a"])).unwrap();
    let days = daily(root, 7, now).unwrap();
    assert_eq!(days.len(), 7);
    assert_eq!(count(&days[6], Action::Search), Counts { hit: 2, empty: 0 });
    assert_eq!(count(&days[6], Action::Read), Counts::default());
    assert_eq!(count(&days[5], Action::Read), Counts { hit: 1, empty: 0 });
    assert!(days[..5].iter().all(|d| d.counts.is_empty()));
    assert!(days[5].date < days[6].date);
    let line = &days[6].counts[0];
    assert_eq!((line.project.as_str(), line.provider.as_str(), line.layer), ("p1", "claude", Layer::Project));
    assert_eq!(last_used_all(root).unwrap().get("p1").copied(), Some(now));
    assert_eq!(last_used_all(root).unwrap().get("p2").copied(), None);
    assert_eq!(last_used_all(root).unwrap(), BTreeMap::from([("p1".to_owned(), now)]));
}

#[test]
fn usage_tells_empty_search_from_hit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    record(root, &event(now, Action::Search, Outcome::Hit, &["a"])).unwrap();
    record(root, &event(now, Action::Search, Outcome::Empty, &[])).unwrap();
    record(root, &event(now, Action::Recall, Outcome::Empty, &[])).unwrap();
    let today = &daily(root, 1, now).unwrap()[0];
    assert_eq!(count(today, Action::Search), Counts { hit: 1, empty: 1 });
    assert_eq!(count(today, Action::Recall), Counts { hit: 0, empty: 1 });
    // A consulta automática vazia não entra nas últimas ações; a busca vazia do agente entra.
    let listed: Vec<_> = recent(root, 10).unwrap().into_iter().map(|r| (r.action, r.result)).collect();
    assert_eq!(listed, vec![(Action::Search, Outcome::Empty), (Action::Search, Outcome::Hit)]);
}

#[test]
fn usage_keeps_reads_and_shown_apart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    record(root, &event(now, Action::Read, Outcome::Hit, &["decisions/a"])).unwrap();
    record(root, &event(now, Action::Recall, Outcome::Hit, &["decisions/a", "pessoal:prefs/x"])).unwrap();
    record(root, &event(now, Action::Brief, Outcome::Hit, &["decisions/a"])).unwrap();
    // Acerto de busca não é leitura da nota.
    record(root, &event(now, Action::Search, Outcome::Hit, &["decisions/a"])).unwrap();
    let mut owner = event(now + 5, Action::Read, Outcome::Hit, &["decisions/a"]);
    owner.provider = OWNER.into();
    record(root, &owner).unwrap();
    let uses = note_uses(root, "p1", &ids(&["decisions/a", "pessoal:prefs/x", "decisions/never"]), now).unwrap();
    let a = &uses["decisions/a"];
    assert_eq!((a.reads, a.shown), (2, 1));
    assert_eq!(a.last_at, Some(now));
    assert_eq!(a.last_provider.as_deref(), Some("claude"));
    assert_eq!(a.days, [0, 0, 0, 0, 0, 0, 2]);
    assert_eq!((uses["pessoal:prefs/x"].reads, uses["pessoal:prefs/x"].shown), (1, 0));
    assert_eq!(uses["decisions/never"], NoteUses::default());
    // Abertura depois da leitura não muda a última leitura.
    let mut later = event(now + 60, Action::Brief, Outcome::Hit, &["decisions/a", "decisions/only-shown"]);
    later.provider = "codex".into();
    record(root, &later).unwrap();
    let after = note_uses(root, "p1", &ids(&["decisions/a", "decisions/only-shown"]), now).unwrap();
    assert_eq!((after["decisions/a"].reads, after["decisions/a"].shown), (2, 2));
    assert_eq!(after["decisions/a"].last_at, Some(now));
    assert_eq!(after["decisions/a"].last_provider.as_deref(), Some("claude"));
    let shown_only = &after["decisions/only-shown"];
    assert_eq!((shown_only.reads, shown_only.shown, shown_only.last_at), (0, 1, None));
    assert_eq!(shown_only.last_provider, None);
    // A camada não depende do projeto de quem leu.
    let other = note_uses(root, "p2", &ids(&["pessoal:prefs/x", "decisions/a"]), now).unwrap();
    assert_eq!(other["pessoal:prefs/x"].reads, 1);
    assert_eq!(other["decisions/a"].reads, 0);
    // O dono aparece nas últimas ações, mas não soma no dia nem na nota.
    assert_eq!(count(&daily(root, 1, now).unwrap()[0], Action::Read), Counts { hit: 1, empty: 0 });
    assert_eq!(recent(root, 1).unwrap()[0].provider, OWNER);
    assert_eq!(last_used_all(root).unwrap().get("p1").copied(), Some(now + 60));
}

#[test]
fn usage_drops_what_is_older_than_ninety_days() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let start = noon();
    record(root, &event(start, Action::Read, Outcome::Hit, &["old"])).unwrap();
    record(root, &event(start + 80 * DAY, Action::Read, Outcome::Hit, &["kept"])).unwrap();
    record(root, &event(start + 85 * DAY, Action::Search, Outcome::Hit, &[])).unwrap();
    assert_eq!(files(&root.join("usage/days")), 3);
    let later = start + 91 * DAY;
    record(root, &event(later, Action::Read, Outcome::Hit, &["new"])).unwrap();
    assert_eq!(files(&root.join("usage/days")), 3);
    assert!(daily(root, 1, start).unwrap()[0].counts.is_empty());
    let uses = note_uses(root, "p1", &ids(&["old", "kept", "new"]), later).unwrap();
    assert_eq!(uses["old"], NoteUses::default());
    assert_eq!(uses["kept"].reads, 1);
    // A leitura de 11 dias atrás sai da semana da nota, o total fica.
    assert_eq!(uses["kept"].days, [0; WEEK]);
    assert_eq!(uses["new"].days, [0, 0, 0, 0, 0, 0, 1]);
}

#[test]
fn usage_loses_no_count_between_two_writers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let now = noon();
    let writers: Vec<_> = (0..2)
        .map(|_| {
            let root = root.clone();
            std::thread::spawn(move || {
                for i in 0..40 {
                    record(&root, &event(now + i, Action::Read, Outcome::Hit, &["a"])).unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    assert_eq!(count(&daily(&root, 1, now).unwrap()[0], Action::Read), Counts { hit: 80, empty: 0 });
    assert_eq!(note_uses(&root, "p1", &ids(&["a"]), now).unwrap()["a"].reads, 80);
    assert_eq!(recent(&root, 500).unwrap().len(), 80);
}

#[test]
fn usage_rewrites_a_corrupted_file_from_zero() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    record(root, &event(now, Action::Read, Outcome::Hit, &["a"])).unwrap();
    let day = std::fs::read_dir(root.join("usage/days")).unwrap().next().unwrap().unwrap().path();
    let notes = root.join("usage/notes/p1.json");
    for path in [&day, &notes, &root.join("usage/recent.jsonl"), &root.join("usage/last.json")] {
        std::fs::write(path, b"{ quebrado").unwrap();
    }
    assert!(daily(root, 1, now).unwrap()[0].counts.is_empty());
    assert_eq!(note_uses(root, "p1", &ids(&["a"]), now).unwrap()["a"], NoteUses::default());
    assert!(recent(root, 10).unwrap().is_empty());
    assert_eq!(last_used_all(root).unwrap().get("p1").copied(), None);
    record(root, &event(now, Action::Read, Outcome::Hit, &["a"])).unwrap();
    assert_eq!(count(&daily(root, 1, now).unwrap()[0], Action::Read), Counts { hit: 1, empty: 0 });
    assert_eq!(note_uses(root, "p1", &ids(&["a"]), now).unwrap()["a"].reads, 1);
    assert_eq!(recent(root, 10).unwrap().len(), 1);
    assert_eq!(last_used_all(root).unwrap().get("p1").copied(), Some(now));
    for path in [&day, &notes] {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap();
    }
}

#[test]
fn usage_recent_keeps_the_newest_with_a_short_label() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    for i in 0..(RECENT_MAX as i64 + 5) {
        let mut e = event(now + i, Action::Search, Outcome::Hit, &[]);
        e.label = Some(format!("{i} {}", "é".repeat(100)));
        record(root, &e).unwrap();
    }
    let items = recent(root, 1000).unwrap();
    assert_eq!(items.len(), RECENT_MAX);
    assert_eq!(items[0].at, now + RECENT_MAX as i64 + 4);
    assert_eq!(items[RECENT_MAX - 1].at, now + 5);
    assert_eq!(items[0].label.as_ref().unwrap().chars().count(), LABEL_CHARS);
    assert_eq!(recent(root, 3).unwrap().len(), 3);
}

#[test]
fn usage_recall_reads_only_what_went_whole_into_the_text() {
    use crate::layer::open;
    use crate::recall::{render_layers_read, select_layers, useful};
    use crate::store::{Draft, Kind};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = crate::project::open_store_with_label(root, &"c".repeat(64), Some("App")).unwrap();
    let note = |id: Option<&str>, title: &str, body: &str| Draft {
        id: id.map(str::to_owned),
        title: title.into(),
        body: body.into(),
        kind: Kind::Decision,
        ..Default::default()
    };
    open(root, Layer::Knowledge)
        .unwrap()
        .save(note(Some("rust/xwin"), "Compilação cruzada", "Usar cargo xwin para gerar o exe."))
        .unwrap();
    open(root, Layer::Personal)
        .unwrap()
        .save(note(
            None,
            "Retenção de comprovantes",
            "Guardar comprovantes de pagamento por ano. Ver [xwin](../../_conhecimento/rust/xwin.md).",
        ))
        .unwrap();
    let prompt = useful("Como funciona a retenção dos comprovantes de pagamento?").unwrap();
    let hits = select_layers(&project, root, &prompt, None).unwrap();
    let direct = "pessoal:decisions/retencao-de-comprovantes";
    assert_eq!(hits.len(), 2, "o acerto e a nota ligada a ele");

    // A nota ligada vai no texto, mas não foi pedida: só o acerto conta como leitura.
    let (text, read) = render_layers_read(&project, root, &hits, "claude", &[]).unwrap();
    assert!(text.contains("cargo xwin"));
    assert_eq!(read, [direct]);
    // Já mostrada pela abertura, a nota não soma leitura de novo.
    let opened = [(direct.to_owned(), 1)];
    let (text, read) = render_layers_read(&project, root, &hits, "claude", &opened).unwrap();
    assert!(!text.is_empty());
    assert!(read.is_empty());
    // Referência curta não é leitura.
    let (text, read) = render_layers_read(&project, root, &hits, "codex", &[]).unwrap();
    assert!(text.contains(direct));
    assert!(read.is_empty());

    let now = noon();
    let mut delivered = event(now, Action::Recall, Outcome::Hit, &[]);
    delivered.hits = 2;
    record(root, &delivered).unwrap();
    let uses = note_uses(root, "p1", &ids(&[direct, "conhecimento:rust/xwin"]), now).unwrap();
    assert!(uses.values().all(|u| u.reads == 0));
    assert_eq!(count(&daily(root, 1, now).unwrap()[0], Action::Recall), Counts { hit: 1, empty: 0 });
}

#[test]
fn usage_forgets_the_counts_of_a_forgotten_note() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    record(root, &event(now, Action::Read, Outcome::Hit, &["decisions/a", "decisions/b"])).unwrap();
    record(root, &event(now, Action::Read, Outcome::Hit, &["pessoal:prefs/x"])).unwrap();
    record(root, &event(now + 1, Action::Forget, Outcome::Hit, &["decisions/a"])).unwrap();
    // O dono esquece pela página sem registrar uso do agente.
    forget_notes(root, "p1", &ids(&["pessoal:prefs/x"])).unwrap();
    let uses = note_uses(root, "p1", &ids(&["decisions/a", "decisions/b", "pessoal:prefs/x"]), now).unwrap();
    assert_eq!(uses["decisions/a"], NoteUses::default());
    assert_eq!(uses["decisions/b"].reads, 1);
    assert_eq!(uses["pessoal:prefs/x"], NoteUses::default());
    // Um ID reaproveitado começa do zero.
    record(root, &event(now + 2, Action::Read, Outcome::Hit, &["decisions/a"])).unwrap();
    assert_eq!(note_uses(root, "p1", &ids(&["decisions/a"]), now).unwrap()["decisions/a"].reads, 1);
    // Esquecer nota sem uso não falha.
    forget_notes(root, "p9", &ids(&["decisions/nunca"])).unwrap();
}

#[test]
fn usage_forgets_layer_notes_by_the_local_id_of_the_layer_store() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    record(root, &event(now, Action::Read, Outcome::Hit, &["pessoal:prefs/x", "pessoal:prefs/y", "prefs/x"])).unwrap();
    // O Desfazer da importação e a sincronização da camada só conhecem o ID do store dela.
    let personal = Layer::Personal.id().unwrap();
    forget_notes(root, &personal, &ids(&["prefs/x"])).unwrap();
    let uses = note_uses(root, "p1", &ids(&["pessoal:prefs/x", "pessoal:prefs/y", "prefs/x"]), now).unwrap();
    assert_eq!(uses["pessoal:prefs/x"], NoteUses::default());
    assert_eq!(uses["pessoal:prefs/y"].reads, 1);
    // A nota de mesmo ID local no projeto não é a da camada.
    assert_eq!(uses["prefs/x"].reads, 1);
}

#[test]
fn usage_ignores_a_search_without_text() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let now = noon();
    for label in [None, Some(""), Some("   ")] {
        let mut listing = event(now, Action::Search, Outcome::Hit, &["a", "b"]);
        listing.label = label.map(str::to_owned);
        record(root, &listing).unwrap();
    }
    assert!(daily(root, 1, now).unwrap()[0].counts.is_empty());
    assert!(recent(root, 10).unwrap().is_empty());
    assert_eq!(last_used_all(root).unwrap().get("p1").copied(), None);
    let mut search = event(now, Action::Search, Outcome::Hit, &["a"]);
    search.label = Some("retenção".into());
    record(root, &search).unwrap();
    assert_eq!(count(&daily(root, 1, now).unwrap()[0], Action::Search), Counts { hit: 1, empty: 0 });
}
