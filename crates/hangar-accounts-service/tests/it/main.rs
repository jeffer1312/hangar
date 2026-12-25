//! Testes de integração das contas: chave e travas, apelidos, leitores de cota e descoberta dos agentes.
mod accounts_lifecycle;
mod contract_quotas_other;
mod engine_aliases;
mod provider_discovery;

pub use hangar_core::test_support::{refused_address, run_in_isolated_process};
