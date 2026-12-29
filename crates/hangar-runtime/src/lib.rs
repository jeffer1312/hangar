//! O runtime das sessões: os atores e a posse da escrita do terminal, a abertura até o cano, a fila, o estado ao vivo, a
//! lista e o hub do SSE do chat. Nada aqui conhece o estado do servidor, que responde por `OpenPanels`, `ListShares`,
//! `ScheduledRows` e `AgentPrep`.
//!
//! Os módulos têm o nome que tinham no `hangar-server`, que os reexporta no mesmo caminho.
pub mod auto_continue;
pub mod claude_customizations;
pub mod diag;
pub mod dictation;
pub mod groups;
mod interactions;
pub mod jev_aux;
pub mod list;
pub mod live_delta;
pub mod locate;
pub mod login_guests;
pub mod machine_move;
pub mod mods;
pub mod nav_requests;
pub mod owner_ask;
pub mod plugin;
pub mod prewarm;
pub mod provider_models;
pub mod queue_confirm;
pub mod queue_feed;
pub mod queue_panel;
pub mod runtime;
pub mod session_defaults;
pub mod session_description;
pub mod session_open;
pub mod session_visibility;
pub mod session_write;
pub mod share;
pub mod side;
pub mod state;
pub mod stats;
pub mod subagents;
pub mod tail;
pub mod telemetry_ctx;

// O caminho que o código já usava no servidor.
use hangar_accounts_service::{accounts, engines, provider_accounts};
use hangar_core::net::{AbortOnDrop, http_client};
use hangar_core::{display_env, install_root, terminal_process, terminal_state, warn_limit};
use hangar_costs as costs;
use hangar_orq as orchestration;
use hangar_provider_hooks as provider_hooks;
use hangar_session_base::{
    loops, model_picker, permission_control, problem_gate, speech, terminal_control, terminal_facts, terminal_input,
};
use hangar_telemetry_marks as telemetry_hooks;
use hangar_transcript as transcript;
