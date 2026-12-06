//! Continuar a sessão em outra máquina (#788): o lado que recebe (`incoming`).
use std::path::{Path, PathBuf};

use axum::http::Method;

pub mod incoming;

/// Nomes dentro do `tar` do pacote, os mesmos nas duas pontas.
pub const PACKAGE_MANIFEST: &str = "manifest.json";
pub const PACKAGE_BUNDLE: &str = "repo.bundle";
/// Pasta da conversa no pacote; dentro dela, os nomes do `portable::collect`.
pub const PACKAGE_CONVERSATION: &str = "conversation";

/// `~/.hangar/machine-moves`: os registros de A; os de B ficam em `incoming/`.
pub fn records_dir(home: &Path) -> PathBuf { home.join(".hangar").join("machine-moves") }

/// Pacote e extração em disco: `/tmp` costuma ser memória, e o pacote vai a 100 MiB.
pub fn cache_dir(home: &Path) -> PathBuf { home.join(".cache").join("hangar").join("machine-moves") }

/// As rotas de B que o Rust atende sem repassar (`owned_routes`).
pub(crate) fn matches(method: &Method, path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/machine-moves/incoming") else { return false };
    let id = |s: &str| !s.is_empty() && !s.contains('/');
    match rest.strip_prefix('/') {
        None => rest.is_empty() && *method == Method::POST,
        Some(tail) => match tail.split_once('/') {
            None => id(tail) && *method == Method::GET,
            Some((name, action)) => id(name) && matches!((method.as_str(), action), ("PUT", "package") | ("POST", "open" | "commit" | "abort")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_incoming_routes_are_known_and_nothing_else() {
        assert!(matches(&Method::POST, "/api/machine-moves/incoming"));
        assert!(matches(&Method::GET, "/api/machine-moves/incoming/m1"));
        assert!(matches(&Method::PUT, "/api/machine-moves/incoming/m1/package"));
        for action in ["open", "commit", "abort"] {
            assert!(matches(&Method::POST, &format!("/api/machine-moves/incoming/m1/{action}")));
        }
        assert!(!matches(&Method::GET, "/api/machine-moves/incoming"));
        assert!(!matches(&Method::POST, "/api/machine-moves/incoming/m1/package"));
        assert!(!matches(&Method::POST, "/api/machine-moves/incoming//open"));
        assert!(!matches(&Method::GET, "/api/machine-moves/incoming/m1/x/y"));
    }
}
