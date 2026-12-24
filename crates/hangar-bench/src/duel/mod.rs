//! O duelo de layout: quatro agentes criam a mesma página do zero e a pessoa vota sem saber quem fez cada uma. É uma
//! rodada como as outras (fila, pausa, Parar, retomada), sem suíte nem nota.
pub(crate) mod asks;
mod ballot;
pub(crate) mod http;
pub(crate) mod page;
mod ranking;
mod shot;
mod start;
pub(crate) mod store;

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::suite::{FORMAT, Suite};

pub use ballot::Refusal;
pub use start::DuelRequest;

/// `kind` do `run.json`; ausente = rodada de testes.
pub(crate) const KIND: &str = "duel";
pub(crate) const NAME: &str = "Duelo de layout";

/// O duelo não tem suíte em disco: `dir` é a pasta da própria rodada, que já some do agente com os registros.
pub(crate) fn suite_in(dir: PathBuf) -> Suite {
    Suite { format: FORMAT, name: NAME.to_owned(), preamble: None, forbidden_in_prompt: Vec::new(), repos: BTreeMap::new(), dir }
}
