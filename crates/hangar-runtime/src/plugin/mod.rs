//! As medidas de contexto e de velocidade que o plugin manda; as rotas ficam no servidor.
pub use hangar_plugin_state::{AgentLife, AgentState, PermissionGate, PullStatus, Receipt, ServiceError, Store};
pub mod context;
pub mod rate_store;
