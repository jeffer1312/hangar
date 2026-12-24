//! A bancada de agentes: roda competidores (harness, conta, modelo e esforço) nos casos de uma suíte,
//! cada execução numa cópia isolada do repositório, e dá a nota pelos testes escondidos. O formato
//! dos arquivos está em `docs/bench/formato.md`. Ligado como `hangar-server bench`; não depende do
//! servidor: endereço e senha vêm de quem chama.
#![forbid(unsafe_code)]

mod cases;
mod cli;
mod draft;
mod copy;
pub mod demo;
mod driver;
mod duel;
mod error;
mod estimate;
mod generate;
mod grade;
mod holdout;
pub mod http;
mod junit;
mod leak;
mod newrun;
mod quota;
mod record;
mod report;
mod roster;
mod runner;
mod service;
mod standby;
mod start;
mod suite;
mod usage;
mod verdict;
mod view;

/// Nos testes: conta as leituras dos registros da rodada feitas na thread que pediu, a do laço do servidor num runtime
/// de uma thread só.
#[cfg(test)]
pub(crate) mod on_loop {
    use std::cell::Cell;

    thread_local! {
        static WATCHED: Cell<bool> = const { Cell::new(false) };
        static READS: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn watch() {
        WATCHED.set(true);
    }

    pub(crate) fn note() {
        if WATCHED.get() {
            READS.set(READS.get() + 1);
        }
    }

    pub(crate) fn reads() -> usize {
        READS.get()
    }
}

pub use cli::cli;
pub use cases::ReviewRequest;
pub use draft::DraftUpdate;
pub use duel::DuelRequest;
pub use generate::write::CaseRequest;
pub use newrun::EstimateRequest;
pub use record::Kind;
pub use roster::{NewCompetitor, VariantRequest};
pub use service::{Feed, Finished, Phase, Service, ServiceError, StartRequest};
pub use suite::Harness;
pub use verdict::Headline;
