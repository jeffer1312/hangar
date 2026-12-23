//! O duelo de layout: quatro agentes criam a mesma página do zero e a pessoa vota sem saber quem fez cada uma. É uma
//! rodada como as outras (fila, pausa, Parar, retomada), sem suíte nem nota. O pedido livre ([`request`]) é um duelo de um
//! pedido só, com a resposta em texto ou página e uma escolha entre todas.
pub(crate) mod asks;
mod ballot;
pub(crate) mod http;
pub(crate) mod page;
mod ranking;
pub(crate) mod request;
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
/// O pedido livre nas telas; no `run.json` ele é um duelo.
pub(crate) const REQUEST_KIND: &str = "request";
pub(crate) const NAME: &str = "Duelo de layout";
pub(crate) const REQUEST_NAME: &str = "Pedido livre";

/// O duelo não tem suíte em disco: `dir` é a pasta da própria rodada, que já some do agente com os registros.
pub(crate) fn suite_in(dir: PathBuf) -> Suite {
    Suite { format: FORMAT, name: NAME.to_owned(), preamble: None, forbidden_in_prompt: Vec::new(), repos: BTreeMap::new(), dir }
}
