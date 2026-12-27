//! Leitura tipada, escopos e composição das instruções do Codex.
#![forbid(unsafe_code)]

mod compose;
mod error;
pub mod files;
mod limit;
pub mod projects;
pub mod toml;

pub use compose::render;
pub use error::Error;
pub use limit::limit;
