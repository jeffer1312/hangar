//! Testes de custos que instalam o gancho de pânico do servidor (`install_panic_hook`): cada caso
//! que instala o gancho reexecuta em processo isolado para não alterar o gancho dos outros testes.

mod costs_collect;
mod costs_generation;
mod costs_index;
