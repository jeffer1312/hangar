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
mod start;
mod suite;
mod usage;
mod verdict;
mod view;

pub use cli::cli;
pub use cases::ReviewRequest;
pub use draft::DraftUpdate;
pub use generate::write::CaseRequest;
pub use newrun::EstimateRequest;
pub use roster::NewCompetitor;
pub use service::{Feed, Finished, Phase, Service, ServiceError, StartRequest};
pub use suite::Harness;
