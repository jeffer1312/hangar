//! A memória do `--list` das máquinas fora do ar (`~/.hangar/peer-reach.json`): quem não respondeu
//! fica de fora das próximas varreduras pela escada de espera; `--list-all` e os recados tentam sempre.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use common::{Answer, FakeHost, FakeServer, Home, Route, peer_host};
use regex::Regex;
use serde_json::{Value, json};

const PEER_SESSIONS: &str = r#"[{"name": "pa", "state": "idle", "cwd": "/w"}]"#;
/// O relógio fixo dos casos.
const NOW: u64 = 1_700_000_000;

fn local() -> FakeServer {
    FakeServer::start(vec![Route::new("GET", "/api/sessions", 200, "[]"), Route::new("GET", "/api/external-pairs", 200, "[]")])
}

fn live_peer() -> FakeServer {
    FakeServer::start(vec![Route::new("GET", "/api/sessions", 200, PEER_SESSIONS)])
}

fn base_of(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Host com uma máquina `id` no `peers.json` (que existe de verdade), o tmux que falha em tudo e o
/// relógio em `NOW`.
fn host(home: &Home, id: &str, base: &str) -> FakeHost {
    hosts(home, &[(id, base)])
}

/// `host` com várias máquinas, na ordem dada.
fn hosts(home: &Home, machines: &[(&str, &str)]) -> FakeHost {
    let peers = home.home().join(".hangar").join("config").join("peers.json");
    std::fs::write(&peers, "{}").unwrap();
    let answer = |stdout: String| Answer { stdout, ..Answer::default() };
    let rows: String = machines.iter().map(|(id, base)| format!("{id}\t{base}\ttok-{id}\n")).collect();
    let server = BTreeMap::from([
        ("peers path".to_owned(), answer(format!("{}\n", peers.display()))),
        ("peers tsv".to_owned(), answer(rows)),
    ]);
    let host = FakeHost::new(Some(server), BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    host.set_now(NOW);
    host
}

fn reach_file(home: &Home) -> PathBuf {
    home.home().join(".hangar").join("peer-reach.json")
}

fn remember(home: &Home, memory: Value) {
    std::fs::write(reach_file(home), memory.to_string()).unwrap();
}

fn memory(home: &Home) -> Value {
    serde_json::from_slice(&std::fs::read(reach_file(home)).unwrap()).unwrap()
}

fn gets(server: &FakeServer) -> usize {
    server.requests().iter().filter(|request| request.method == "GET").count()
}

fn skipped_notice(id: &str) -> Regex {
    Regex::new(&format!(r"^⚠ servidor '{id}' fora do ar desde (\d\d/\d\d )?\d\d:\d\d \(próxima tentativa às (\d\d/\d\d )?\d\d:\d\d; --list-all tenta agora\)\n$")).unwrap()
}

#[test]
fn a_peer_without_answer_is_remembered_for_two_seconds() {
    let local = local();
    let home = Home::new(local.port, "");
    let alive = live_peer();
    let base = base_of(common::dead_port());
    let done = home.run(&["--list"], &[], &hosts(&home, &[("morta", &base), ("viva", &base_of(alive.port))]));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(done.stderr, format!("⚠ servidor 'morta' fora do ar ({base})\n"));
    assert_eq!(memory(&home), json!({"morta": {"base": base, "failures": 1, "since": 1_700_000_000_u64, "retry_at": 1_700_000_002_u64}}));
}

/// Todas fora do ar, ou a única do `peers.json`: cada uma é lembrada, e a espera curta da queda
/// recente cobre a rede daqui que caiu.
#[test]
fn every_peer_down_is_remembered_even_when_none_answers() {
    let local = local();
    let home = Home::new(local.port, "");
    let (one, two) = (base_of(common::dead_port()), base_of(common::dead_port()));
    let done = home.run(&["--list"], &[], &hosts(&home, &[("um", &one), ("dois", &two)]));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(done.stderr, format!("⚠ servidor 'um' fora do ar ({one})\n⚠ servidor 'dois' fora do ar ({two})\n"));
    let entry = |base: &str| json!({"base": base, "failures": 1, "since": NOW, "retry_at": NOW + 2});
    assert_eq!(memory(&home), json!({"um": entry(&one), "dois": entry(&two)}));
}

#[test]
fn the_only_peer_down_is_remembered() {
    let local = local();
    let home = Home::new(local.port, "");
    let base = base_of(common::dead_port());
    let done = home.run(&["--list"], &[], &host(&home, "morta", &base));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(memory(&home), json!({"morta": {"base": base, "failures": 1, "since": NOW, "retry_at": NOW + 2}}));
}

#[test]
fn a_peer_inside_its_wait_gets_no_request_and_the_notice_says_until_when() {
    let local = local();
    let peer = live_peer();
    let home = Home::new(local.port, "");
    let base = base_of(peer.port);
    let remembered = json!({"a": {"base": base, "failures": 3, "since": NOW - 60, "retry_at": NOW + 600}});
    remember(&home, remembered.clone());
    let done = home.run(&["--list"], &[], &host(&home, "a", &base));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert!(peer.requests().is_empty(), "{:?}", peer.requests());
    assert!(!done.stdout.contains("a::"), "{}", done.stdout);
    assert!(skipped_notice("a").is_match(&done.stderr), "{}", done.stderr);
    assert_eq!(memory(&home), remembered, "máquina pulada não conta falha");
}

#[test]
fn after_the_wait_it_tries_again_and_each_new_failure_climbs_one_step() {
    let local = local();
    let home = Home::new(local.port, "");
    let alive = live_peer();
    let base = base_of(common::dead_port());
    let host = hosts(&home, &[("morta", &base), ("viva", &base_of(alive.port))]);
    let tried = format!("⚠ servidor 'morta' fora do ar ({base})\n");
    // Até um dia de queda a espera para em 30 s; depois sobe pela escada.
    let steps = [(2_u64, false), (5, false), (30, false), (30, false), (120, true), (240, false), (300, false), (600, false), (1800, false), (1800, false)];
    let mut at = NOW;
    for (index, (wait, a_day_later)) in steps.into_iter().enumerate() {
        let failures = u64::try_from(index).unwrap() + 1;
        if a_day_later {
            at = NOW + 86_400;
        } else if index > 0 {
            // Um segundo antes do fim da espera a máquina ainda é pulada.
            host.set_now(at - 1);
            let done = home.run(&["--list"], &[], &host);
            assert!(skipped_notice("morta").is_match(&done.stderr), "falha {failures}: {}", done.stderr);
            assert_eq!(memory(&home)["morta"]["failures"].as_u64(), Some(failures - 1));
        }
        host.set_now(at);
        let done = home.run(&["--list"], &[], &host);
        assert_eq!(done.stderr, tried, "falha {failures}");
        let entry = &memory(&home)["morta"];
        assert_eq!(entry["failures"].as_u64(), Some(failures));
        assert_eq!(entry["since"].as_u64(), Some(NOW), "o início da queda não anda");
        assert_eq!(entry["retry_at"].as_u64(), Some(at + wait), "falha {failures}");
        at += wait;
    }
}

#[test]
fn a_2xx_answer_forgets_the_peer() {
    let local = local();
    let peer = live_peer();
    let home = Home::new(local.port, "");
    let base = base_of(peer.port);
    let other = json!({"base": "http://10.0.0.9:8765", "failures": 1, "since": NOW, "retry_at": NOW + 2});
    remember(&home, json!({"a": {"base": base, "failures": 2, "since": NOW - 10, "retry_at": NOW}, "outra": other}));
    let done = home.run(&["--list"], &[], &host(&home, "a", &base));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(gets(&peer), 1);
    assert!(done.stdout.contains("a::pa"), "{}", done.stdout);
    assert_eq!(memory(&home), json!({"outra": other}), "só a máquina varrida muda");
}

#[test]
fn a_new_address_in_peers_json_ignores_the_memory() {
    let local = local();
    let peer = live_peer();
    let home = Home::new(local.port, "");
    remember(&home, json!({"a": {"base": "http://127.0.0.1:1", "failures": 5, "since": NOW - 100, "retry_at": NOW + 600}}));
    let done = home.run(&["--list"], &[], &host(&home, "a", &base_of(peer.port)));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(gets(&peer), 1);
    assert!(done.stdout.contains("a::pa"), "{}", done.stdout);
    assert_eq!(memory(&home), json!({}));
}

#[test]
fn list_all_ignores_the_wait() {
    let local = local();
    let peer = live_peer();
    let home = Home::new(local.port, "");
    let base = base_of(peer.port);
    remember(&home, json!({"a": {"base": base, "failures": 4, "since": NOW - 100, "retry_at": NOW + 600}}));
    let done = home.run(&["--list-all"], &[], &host(&home, "a", &base));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(gets(&peer), 1);
    assert!(done.stdout.contains("a::pa"), "{}", done.stdout);
    assert_eq!(done.stderr, "");
    assert_eq!(memory(&home), json!({}));
}

#[test]
fn list_all_on_a_peer_still_down_climbs_one_step() {
    let local = local();
    let home = Home::new(local.port, "");
    let base = base_of(common::dead_port());
    let alive = live_peer();
    remember(&home, json!({"morta": {"base": base, "failures": 2, "since": NOW - 100, "retry_at": NOW + 20}}));
    let done = home.run(&["--list-all"], &[], &hosts(&home, &[("morta", &base), ("viva", &base_of(alive.port))]));
    assert_eq!(done.stderr, format!("⚠ servidor 'morta' fora do ar ({base})\n"));
    assert_eq!(memory(&home), json!({"morta": {"base": base, "failures": 3, "since": 1_699_999_900_u64, "retry_at": 1_700_000_030_u64}}));
}

#[test]
fn an_unreadable_file_is_no_memory() {
    let local = local();
    let home = Home::new(local.port, "");
    let base = base_of(common::dead_port());
    let alive = live_peer();
    std::fs::write(reach_file(&home), "{ isto não é json").unwrap();
    let done = home.run(&["--list"], &[], &hosts(&home, &[("morta", &base), ("viva", &base_of(alive.port))]));
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(done.stderr, format!("⚠ servidor 'morta' fora do ar ({base})\n"));
    assert_eq!(memory(&home), json!({"morta": {"base": base, "failures": 1, "since": 1_700_000_000_u64, "retry_at": 1_700_000_002_u64}}));
}

/// Recado a servidor::sessao não lê a memória: a máquina pulada pelo `--list` recebe o recado.
#[test]
fn a_message_to_a_skipped_peer_still_goes() {
    let local = local();
    let peer = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 200, r#"{"delivered": true}"#)]);
    let home = Home::new(local.port, "CP_SERVER_ID=casa\n");
    let base = base_of(peer.port);
    remember(&home, json!({"a": {"base": base, "failures": 3, "since": NOW - 60, "retry_at": NOW + 600}}));
    let host = peer_host("a", &base);
    host.set_now(NOW);
    let done = home.run(&["a::alvo", "oi"], &[], &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let paths: Vec<String> = peer.requests().into_iter().map(|request| request.path).collect();
    assert_eq!(paths, ["/api/sessions/alvo/input"]);
}
