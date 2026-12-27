//! A abertura de sessão até o cano e o terminal: resolver o pedido, preparar a conta, subir o agente, adotar o que ficou de
//! pé. Quem chama (rotas, CLI, vínculo com a criadora) fica no servidor. Spec: `docs/specs/2026-10-15-unified-session-open.md`.
pub use hangar_session_base::session_open::{record, terminal};
pub mod adopt;
pub mod agents;
// O mesmo catálogo de cenários serve aos testes da abertura no servidor.
#[cfg(test)]
#[path = "../../../hangar-server/src/session_open/cases.rs"]
#[allow(dead_code)]
pub(crate) mod cases;
pub mod claude;
pub mod codex;
pub mod facts;
pub mod fallen_store;
pub mod local;
pub mod open;
pub mod opencode;
pub mod orphans;
pub mod prep;
pub mod resolve;
pub mod restore_snapshot;
pub mod restore_spec;

pub use open::remove_record;
pub use resolve::{OpenCaller, OpenFacts, Resolved, resolve_open};

pub use hangar_session_open_policy::{
    Account, AccountSource, AgentProvider, BenchEnv, ChangeReason, ClaudeCustomizations, OpenError,
    PermissionMode, SPEC_VERSION, ServiceTier, SessionChange, SessionOpenRequest, SessionSpec,
    Surface, WorktreeSpec,
};
