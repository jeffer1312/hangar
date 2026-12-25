//! Memória privada do Hangar, isolada por instalação do dono e projeto.
#![deny(unsafe_code)]

pub mod access;
pub mod brief;
pub mod forget;
pub mod habits;
pub mod layer;
pub mod origins;
pub mod portable;
pub mod privacy;
pub mod project;
pub mod recall;
pub mod replica;
pub mod seal;
pub mod semantic;
pub mod settings;
pub mod store;
pub mod summary;
pub mod team;
pub mod usage;

use hangar_core::ids::sha256_hex as fingerprint;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("memória desativada")]
    Disabled,
    #[error("projeto não identificado")]
    UnknownProject,
    #[error("dados de memória inválidos")]
    Invalid,
    #[error("a memória mudou desde a leitura")]
    Conflict,
    #[error("o projeto da sessão mudou")]
    ScopeChanged,
    #[error("nota não encontrada")]
    NotFound,
    #[error("memória indisponível")]
    Unavailable,
    /// O id da nota que impediu a operação.
    #[error("a nota {0} não pôde ser lida")]
    Unreadable(String),
}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::Unavailable
    }
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}
