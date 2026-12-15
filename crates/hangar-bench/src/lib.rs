//! A bancada de agentes: roda competidores (harness, conta, modelo e esforço) nos casos de uma suíte,
//! cada execução numa cópia isolada do repositório, e dá a nota pelos testes escondidos. O formato
//! dos arquivos está em `docs/bench/formato.md`. Ligado como `hangar-server bench`; não depende do
//! servidor: endereço e senha vêm de quem chama.
#![forbid(unsafe_code)]

mod cli;
mod copy;
mod driver;
mod error;
mod estimate;
mod grade;
mod junit;
mod leak;
mod record;
mod report;
mod runner;
mod suite;
mod usage;

pub use cli::cli;
pub use error::Error;
pub use suite::{Case, Competitor, FORMAT, Grade, Harness, Repo, Suite, Tests, load_case};
