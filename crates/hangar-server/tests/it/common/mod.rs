// crates/hangar-server/tests/common/mod.rs
//! Caminhos e comparação dos testes de contrato com o golden do Python.
#![allow(dead_code)]

pub mod costs;
pub mod search_home;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hangar_server::accounts::{AccountService, environment::AccountEnvironment};
use hangar_server::{auth::TrustedHosts, config::Config, routes::AppState};
use hangar_server::transcript::pyjson;
use serde_json::Value;

pub fn contract() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../backend/tests/fixtures/contract")
}

pub fn golden(name: &str) -> Value {
    let path = contract().join("golden").join(name);
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    pyjson::loads_lossless(&raw).expect("golden é JSON")
}

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() { copy_dir(&entry.path(), &target) } else { std::fs::copy(entry.path(), target).unwrap(); }
    }
}

/// Copia o HOME da captura da busca e aponta o índice do Kimi para a cópia.
pub fn copy_search_home(home: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/search/home"), home);
    let index = home.join(".kimi-code/session_index.jsonl");
    // Escapado como texto JSON: o `\` do caminho do Windows quebrava a linha do índice do Kimi.
    let escaped = serde_json::to_string(&*home.to_string_lossy()).unwrap();
    std::fs::write(&index, std::fs::read_to_string(&index).unwrap().replace("{HOME}", escaped.trim_matches('"'))).unwrap();
}

/// Forma canônica para comparar: a mesma serialização dos dois lados, chaves ordenadas.
pub fn canon(v: &Value) -> String {
    pyjson::dumps(v, true)
}

pub fn test_state(listen: std::net::SocketAddr, secret: &str, token: &str) -> AppState {
    AppState::new(Config {
        listen, internal_secret: secret.into(),
        auth_token: token.into(), log_path: None, trusted: TrustedHosts::parse("127.0.0.1"),
    })
}

/// Servidor do dono (`fixture-owner`) com o HOME em `home`: a base `http://…` e a tarefa. Não passa pelo
/// `fake::spawn_state`, que desliga o diário do processo inteiro e troca a lista.
pub async fn serve_home(home: &Path, adjust: impl FnOnce(&mut AppState)) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut state = test_state(address, "fixture-internal", "fixture-owner");
    state.accounts = AccountService::new(AccountEnvironment::for_home(home));
    adjust(&mut state);
    let router = hangar_server::routes::router(Arc::new(state));
    let task = tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap();
    });
    (format!("http://{address}"), task)
}
