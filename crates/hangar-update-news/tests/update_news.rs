use std::path::Path;

use serde_json::{Value, json};

use hangar_update_news::{Kind, known_version, mark_seen, record, record_component, unseen, valid_device};

fn item(id: &str, title: &str) -> Value { json!({ "id": id, "title": title, "kind": "new", "platforms": "all" }) }

fn file(home: &Path) -> std::path::PathBuf { home.join(".hangar").join("update-news.json") }

fn stored(home: &Path) -> Value { serde_json::from_slice(&std::fs::read(file(home)).unwrap()).unwrap() }

fn ids(news: &[Value]) -> Vec<&str> { news.iter().map(|item| item["id"].as_str().unwrap()).collect() }

fn for_app(id: &str, app: u64) -> Value { json!({ "id": id, "title": id, "kind": "new", "platforms": "all", "app": app }) }

/// O app antigo não recebe a novidade que pede app novo e não a perde: o app novo, no mesmo aparelho, vê uma vez.
#[test]
fn news_for_a_newer_app_waits_for_it_on_the_same_device() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "desk", 0).unwrap();
    record(home.path(), "1", "2", vec![item("a", "A"), for_app("v", 1)]).unwrap();
    let old = unseen(home.path(), "desk", 0).unwrap();
    assert_eq!(ids(&old.news), ["a"]);
    mark_seen(home.path(), "desk", old.through, 0).unwrap();
    assert!(unseen(home.path(), "desk", 0).unwrap().news.is_empty(), "o app antigo não vê de novo");
    let new = unseen(home.path(), "desk", 1).unwrap();
    assert_eq!((ids(&new.news), new.through), (vec!["v"], old.through));
    mark_seen(home.path(), "desk", new.through, 1).unwrap();
    assert!(unseen(home.path(), "desk", 1).unwrap().news.is_empty(), "vista pelo app novo, sai");
    assert!(stored(home.path())["devices"]["desk"].get("held").is_none());
}

/// Chegada gravada antes do campo `app`: o vídeo já pede o nível 1.
#[test]
fn a_video_recorded_without_app_waits_for_level_1() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "desk", 0).unwrap();
    record(home.path(), "1", "2", vec![json!({ "id": "v", "title": "V", "kind": "new", "platforms": "all", "video": {} })]).unwrap();
    let old = unseen(home.path(), "desk", 0).unwrap();
    assert!(old.news.is_empty());
    mark_seen(home.path(), "desk", old.through, 0).unwrap();
    assert_eq!(ids(&unseen(home.path(), "desk", 1).unwrap().news), ["v"]);
}

/// O mesmo id chegando de novo enquanto guardado: o app novo vê o texto mais novo.
#[test]
fn a_held_news_keeps_the_newest_text() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "desk", 0).unwrap();
    record(home.path(), "1", "2", vec![json!({ "id": "v", "title": "velho", "app": 1 })]).unwrap();
    record_component(home.path(), Kind::ComputerControl, "a", "b", vec![json!({ "id": "v", "title": "novo", "app": 1 })]).unwrap();
    let old = unseen(home.path(), "desk", 0).unwrap();
    mark_seen(home.path(), "desk", old.through, 0).unwrap();
    let new = unseen(home.path(), "desk", 1).unwrap();
    assert_eq!((ids(&new.news), new.news[0]["title"].as_str()), (vec!["v"], Some("novo")));
}

/// Guardada para o nível 2, o app de nível 1 continua sem ela; o app de nível 1 já vê a sua na hora.
#[test]
fn each_news_waits_for_its_own_level() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "desk", 1).unwrap();
    record(home.path(), "1", "2", vec![for_app("v1", 1), for_app("v2", 2)]).unwrap();
    let got = unseen(home.path(), "desk", 1).unwrap();
    assert_eq!(ids(&got.news), ["v1"]);
    mark_seen(home.path(), "desk", got.through, 1).unwrap();
    assert!(unseen(home.path(), "desk", 1).unwrap().news.is_empty());
    assert_eq!(ids(&unseen(home.path(), "desk", 2).unwrap().news), ["v2"]);
}

/// Volta de versão: a guardada da chegada desfeita não chega ao app novo; a de outra chegada fica.
#[test]
fn going_back_drops_the_held_news_of_the_undone_arrival() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "desk", 0).unwrap();
    record_component(home.path(), Kind::ComputerControl, "a", "b", vec![for_app("c", 1)]).unwrap();
    record(home.path(), "1.4", "1.5", vec![for_app("v", 1)]).unwrap();
    let old = unseen(home.path(), "desk", 0).unwrap();
    mark_seen(home.path(), "desk", old.through, 0).unwrap();
    record(home.path(), "1.5", "1.4", vec![]).unwrap();
    assert_eq!(ids(&unseen(home.path(), "desk", 1).unwrap().news), ["c"]);
}

/// Revisão nova que o app já mostra, vista por ele, tira a guardada antiga do mesmo id.
#[test]
fn a_compatible_revision_seen_drops_the_held_one() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "desk", 0).unwrap();
    record(home.path(), "1", "2", vec![for_app("v", 2)]).unwrap();
    let old = unseen(home.path(), "desk", 0).unwrap();
    mark_seen(home.path(), "desk", old.through, 0).unwrap();
    record(home.path(), "2", "3", vec![for_app("v", 1)]).unwrap();
    let got = unseen(home.path(), "desk", 1).unwrap();
    assert_eq!(ids(&got.news), ["v"]);
    mark_seen(home.path(), "desk", got.through, 1).unwrap();
    assert!(unseen(home.path(), "desk", 2).unwrap().news.is_empty());
}

#[test]
fn a_new_device_gets_nothing_older_than_24_hours() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
    let old = json!({ "seq": 1, "from": "1", "to": "2", "at": "2026-01-01T00:00:00Z", "news": [item("a", "A")] });
    std::fs::write(file(home.path()), json!({ "seq": 1, "arrivals": [old], "devices": {} }).to_string()).unwrap();
    let first = unseen(home.path(), "phone", 0).unwrap();
    assert!(first.news.is_empty());
    assert_eq!(first.through, 1);
    assert_eq!(stored(home.path())["devices"]["phone"]["cursor"], 1);
}

#[test]
fn a_new_device_gets_what_arrived_in_the_last_24_hours() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
    let old = json!({ "seq": 1, "from": "1", "to": "2", "at": "2026-01-01T00:00:00Z", "news": [item("a", "A")] });
    std::fs::write(file(home.path()), json!({ "seq": 1, "arrivals": [old], "devices": {} }).to_string()).unwrap();
    record(home.path(), "2", "3", vec![item("b", "B")]).unwrap();
    let first = unseen(home.path(), "phone", 0).unwrap();
    assert_eq!(ids(&first.news), ["b"]);
    assert_eq!(first.through, 2);
    mark_seen(home.path(), "phone", first.through, 0).unwrap();
    assert!(unseen(home.path(), "phone", 0).unwrap().news.is_empty());
}

#[test]
fn an_arrival_after_the_cursor_shows_and_mark_seen_hides_it() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    assert_eq!(record(home.path(), "1", "2", vec![item("a", "A"), item("b", "B")]).unwrap(), Some(1));
    let got = unseen(home.path(), "phone", 0).unwrap();
    assert_eq!(ids(&got.news), ["a", "b"]);
    assert_eq!(got.through, 1);
    let arrival = &stored(home.path())["arrivals"][0];
    assert_eq!((arrival["from"].as_str(), arrival["to"].as_str()), (Some("1"), Some("2")));
    assert!(chrono::DateTime::parse_from_rfc3339(arrival["at"].as_str().unwrap()).is_ok());
    assert_eq!(mark_seen(home.path(), "phone", got.through, 0).unwrap(), 1);
    let after = unseen(home.path(), "phone", 0).unwrap();
    assert!(after.news.is_empty());
    assert_eq!(after.through, 1);
}

#[test]
fn mark_seen_never_goes_back_and_is_capped_at_seq() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    record(home.path(), "1", "2", vec![item("a", "A")]).unwrap();
    record(home.path(), "2", "3", vec![item("b", "B")]).unwrap();
    assert_eq!(mark_seen(home.path(), "phone", 99, 0).unwrap(), 2);
    assert_eq!(mark_seen(home.path(), "phone", 1, 0).unwrap(), 2);
    assert_eq!(stored(home.path())["devices"]["phone"]["cursor"], 2);
}

#[test]
fn two_devices_are_independent() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    unseen(home.path(), "desk", 0).unwrap();
    record(home.path(), "1", "2", vec![item("a", "A")]).unwrap();
    let phone = unseen(home.path(), "phone", 0).unwrap();
    mark_seen(home.path(), "phone", phone.through, 0).unwrap();
    assert!(unseen(home.path(), "phone", 0).unwrap().news.is_empty());
    assert_eq!(ids(&unseen(home.path(), "desk", 0).unwrap().news), ["a"]);
}

#[test]
fn a_repeated_id_shows_once_newest_arrival_first() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    record(home.path(), "1", "2", vec![item("a", "old A"), item("b", "B")]).unwrap();
    record(home.path(), "2", "3", vec![item("c", "C"), item("a", "new A")]).unwrap();
    let got = unseen(home.path(), "phone", 0).unwrap();
    assert_eq!(ids(&got.news), ["c", "a", "b"]);
    assert_eq!(got.news[1]["title"], "new A");
    assert_eq!(got.through, 2);
}

#[test]
fn record_without_news_only_keeps_the_version() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(known_version(home.path()).unwrap(), None);
    assert_eq!(record(home.path(), "1", "2", vec![]).unwrap(), None);
    assert_eq!(known_version(home.path()).unwrap().as_deref(), Some("2"));
    let data = stored(home.path());
    assert_eq!((data["seq"].as_u64(), data["arrivals"].as_array().map(Vec::len)), (Some(0), Some(0)));
    assert_eq!(record(home.path(), "2", "3", vec![item("a", "A")]).unwrap(), Some(1));
    assert_eq!(known_version(home.path()).unwrap().as_deref(), Some("3"));
}

#[test]
fn a_file_without_version_reads_as_none() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
    std::fs::write(file(home.path()), br#"{"seq":0,"arrivals":[],"devices":{}}"#).unwrap();
    assert_eq!(known_version(home.path()).unwrap(), None);
}

#[test]
fn only_the_last_50_arrivals_are_kept() {
    let home = tempfile::tempdir().unwrap();
    for n in 1..=51 { record(home.path(), "x", "y", vec![item(&format!("n{n}"), "N")]).unwrap(); }
    let data = stored(home.path());
    assert_eq!(data["seq"], 51);
    let arrivals = data["arrivals"].as_array().unwrap();
    assert_eq!(arrivals.len(), 50);
    assert_eq!((arrivals[0]["seq"].as_u64(), arrivals[49]["seq"].as_u64()), (Some(2), Some(51)));
}

#[test]
fn only_the_50_most_recently_seen_devices_are_kept() {
    let home = tempfile::tempdir().unwrap();
    let devices: serde_json::Map<String, Value> = (0..50)
        .map(|n| (format!("d{n}"), json!({ "cursor": 0, "at": format!("2026-01-01T00:00:{n:02}Z") })))
        .collect();
    std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
    std::fs::write(file(home.path()), json!({ "seq": 0, "arrivals": [], "devices": devices }).to_string()).unwrap();
    unseen(home.path(), "fresh", 0).unwrap();
    let data = stored(home.path());
    let kept = data["devices"].as_object().unwrap();
    assert_eq!(kept.len(), 50);
    assert!(kept.contains_key("fresh"));
    assert!(!kept.contains_key("d0"), "o visto há mais tempo sai");
    assert!(kept.contains_key("d1"));
}

#[test]
fn a_corrupt_file_starts_over_and_the_next_record_repairs_it() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
    std::fs::write(file(home.path()), b"{ not json").unwrap();
    assert_eq!(known_version(home.path()).unwrap(), None);
    assert_eq!(record(home.path(), "1", "2", vec![item("a", "A")]).unwrap(), Some(1));
    assert_eq!(known_version(home.path()).unwrap().as_deref(), Some("2"));
    assert_eq!(stored(home.path())["seq"], 1);
}

#[test]
fn going_back_to_the_previous_version_drops_what_the_new_one_brought() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    record(home.path(), "1.4", "1.5", vec![item("a", "A")]).unwrap();
    record(home.path(), "1.5", "1.4", vec![]).unwrap();
    assert!(unseen(home.path(), "phone", 0).unwrap().news.is_empty());
    assert_eq!(known_version(home.path()).unwrap().as_deref(), Some("1.4"));
    // Instalada de verdade depois, aparece.
    record(home.path(), "1.4", "1.5", vec![item("a", "A")]).unwrap();
    assert_eq!(ids(&unseen(home.path(), "phone", 0).unwrap().news), ["a"]);
}

/// Volta de versão do Hangar com uma chegada do hcu no meio continua desfazendo a do Hangar, e a do hcu fica.
#[test]
fn going_back_with_an_hcu_arrival_in_between_still_drops_the_hangar_arrival() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    record(home.path(), "1.4", "1.5", vec![item("a", "A")]).unwrap();
    record_component(home.path(), Kind::ComputerControl, "v0.7.0", "v0.8.0", vec![item("computer-control-v0.8.0", "C")]).unwrap();
    record(home.path(), "1.5", "1.4", vec![]).unwrap();
    assert_eq!(ids(&unseen(home.path(), "phone", 0).unwrap().news), ["computer-control-v0.8.0"]);
    assert_eq!(known_version(home.path()).unwrap().as_deref(), Some("1.4"));
}

/// A chegada do hcu não toca a versão do Hangar e nunca é desfeita por ela, mesmo com versões que batem.
#[test]
fn a_component_arrival_keeps_the_hangar_version_and_is_never_undone() {
    let home = tempfile::tempdir().unwrap();
    unseen(home.path(), "phone", 0).unwrap();
    record(home.path(), "0", "1.4", vec![]).unwrap();
    assert_eq!(record_component(home.path(), Kind::ComputerControl, "1.5", "1.4", vec![item("c", "C")]).unwrap(), Some(1));
    assert_eq!(known_version(home.path()).unwrap().as_deref(), Some("1.4"));
    record(home.path(), "1.4", "1.5", vec![]).unwrap();
    assert_eq!(ids(&unseen(home.path(), "phone", 0).unwrap().news), ["c"]);
    assert_eq!(stored(home.path())["arrivals"][0]["kind"], "computer-control");
    assert_eq!(record_component(home.path(), Kind::ComputerControl, "1.4", "1.6", vec![]).unwrap(), None);
}

/// Chegada gravada antes do campo `kind` é do Hangar, e a do Hangar continua sem o campo.
#[test]
fn an_arrival_without_kind_reads_as_hangar() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
    let old = json!({ "seq": 1, "from": "1.4", "to": "1.5", "at": "2026-01-01T00:00:00Z", "news": [item("a", "A")] });
    std::fs::write(file(home.path()), json!({ "version": "1.5", "seq": 1, "arrivals": [old], "devices": {} }).to_string()).unwrap();
    record(home.path(), "1.5", "1.4", vec![]).unwrap();
    assert_eq!(stored(home.path())["arrivals"], json!([]));
    record(home.path(), "1.4", "1.5", vec![item("b", "B")]).unwrap();
    assert!(stored(home.path())["arrivals"][0].get("kind").is_none());
}

#[test]
fn device_ids_are_1_to_64_safe_characters() {
    assert!(valid_device("a"));
    assert!(valid_device("Phone_01-x"));
    assert!(valid_device(&"x".repeat(64)));
    assert!(!valid_device(""));
    assert!(!valid_device(&"x".repeat(65)));
    assert!(!valid_device("a/b"));
    assert!(!valid_device("a b"));
    assert!(!valid_device("ação"));
}
