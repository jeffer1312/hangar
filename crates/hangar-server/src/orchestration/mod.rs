//! Orquestração: motor, painel e linha do tempo vivem em `hangar-orq` e `hangar-orq-panel`;
//! aqui ficam as rotas HTTP e o inventário ligado ao `AppState`.
pub use hangar_orq_panel::*;
pub(crate) use hangar_core::orq_codec::body_encoding;

mod http;
pub mod policy;
pub use http::{matches, serve};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod orq_cases;
