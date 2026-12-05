use std::{fs, path::Path};

use hangar_api::status::StatusSnapshot;
use serde_json::{Value, json};

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/status.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// A fixture é lida também pelo core e pelo nativo: nenhum campo pode sumir na ida e volta.
#[test]
fn fixture_round_trips_without_losing_fields() {
    let original = fixture();
    let snapshot: StatusSnapshot = serde_json::from_value(original.clone()).unwrap();
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), original);
    assert!(snapshot.server.is_some() && snapshot.leftovers.is_some() && snapshot.pc.is_some(), "fixture sem todos os blocos");
    assert!(snapshot.host.as_ref().is_some_and(|host| host.cpu_pct.is_some()));
    assert!(snapshot.sessions.as_ref().is_some_and(|sessions| sessions.items.is_some()));
}

/// As partes do Hangar, com a dos ajudantes, somam a faixa Hangar; as três faixas somam a memória usada.
#[test]
fn hangar_parts_with_helpers_sum_the_hangar_band() {
    let snapshot: StatusSnapshot = serde_json::from_value(fixture()).unwrap();
    let pc = snapshot.pc.unwrap();
    let keys: Vec<&str> = pc.hangar_parts.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["server", "app", "cano", "tmux", "helpers"]);
    assert_eq!(pc.hangar_parts.iter().filter_map(|p| p.rss_bytes).sum::<u64>(), pc.hangar.rss_bytes);
    let host = snapshot.host.unwrap();
    assert_eq!(pc.hangar.rss_bytes + pc.agents.rss_bytes + pc.rest.rss_bytes, host.mem_total - host.mem_available);
}

/// Servidor de antes das sessões uma a uma: sem `items`, a lista fica ausente e não volta vazia.
#[test]
fn sessions_without_items_read_as_absent() {
    let mut original = fixture();
    original["sessions"].as_object_mut().unwrap().remove("items");
    original["host"].as_object_mut().unwrap().remove("cpu_pct");
    let snapshot: StatusSnapshot = serde_json::from_value(original.clone()).unwrap();
    assert_eq!(snapshot.sessions.as_ref().unwrap().items, None);
    assert_eq!(snapshot.host.as_ref().unwrap().cpu_pct, None);
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), original);
}

/// Servidor antigo manda só o mínimo; os blocos sem fonte ficam ausentes, nunca zerados.
#[test]
fn minimal_snapshot_has_every_block_absent() {
    let minimal = json!({"generated_at": "2026-11-17T14:23:05Z", "attention": []});
    let snapshot: StatusSnapshot = serde_json::from_value(minimal.clone()).unwrap();
    assert_eq!(snapshot.generated_at, "2026-11-17T14:23:05Z");
    assert!(snapshot.server.is_none());
    assert!(snapshot.exits.is_none());
    assert!(snapshot.update.is_none());
    assert!(snapshot.machines.is_none());
    assert!(snapshot.sessions.is_none());
    assert!(snapshot.slow.is_none());
    assert!(snapshot.host.is_none());
    assert!(snapshot.outside.is_none());
    assert!(snapshot.leftovers.is_none());
    assert!(snapshot.pc.is_none());
    assert!(snapshot.attention.is_empty());
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), minimal);
}
