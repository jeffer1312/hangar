//! No Antigravity `--conta` é a pasta Google `~/.antigravity-<nome>` desta máquina, nunca uma conta Claude.

mod common;

use common::{FakeServer, Home, Route, plain_host};

#[test]
fn account_with_antigravity_sends_the_google_folder_and_prepares_no_claude_account() {
    let server = FakeServer::start(vec![Route::new("*", "", 200, "{}")]);
    let home = Home::new(server.port, "");
    home.run(&["--new", "agy", "/tmp", "--provider", "antigravity", "--conta", "trabalho"], &[], &plain_host());
    let create = server.requests().into_iter().find(|r| r.method == "POST" && r.path == "/api/sessions").expect("pedido de criação");
    let body: serde_json::Value = serde_json::from_slice(&create.body).unwrap();
    assert_eq!(body["config_dir"], home.home().join(".antigravity-trabalho").to_string_lossy().as_ref());
    assert_eq!(body["provider"], "antigravity");
}

#[test]
fn account_with_antigravity_on_another_machine_is_refused_before_any_request() {
    let server = FakeServer::start(vec![Route::new("*", "", 200, "{}")]);
    let home = Home::new(server.port, "");
    let done = home.run(&["--new", "agy", "/tmp", "--provider", "antigravity", "--conta", "trabalho", "--machine", "outra"], &[], &plain_host());
    assert_eq!(done.code, 2, "{}", done.stderr);
    assert_eq!(done.stderr, "erro: --conta do Antigravity só vale para sessão nesta máquina\n");
    assert!(server.requests().is_empty());
}
