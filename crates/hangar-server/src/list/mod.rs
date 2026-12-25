//! Descoberta da lista de sessões: leitores do sistema (processos, panes) que o resto da lista
//! consome sem saber de que plataforma veio cada dado.
pub use hangar_session_base::list::{
    agy_context, capped, choices, classify, current_tool, dirs, discover, discover_other, facts, facts_files, info, links, local_transfers,
    mux, plan, plugin_tools, procs, session_effort, sig,
};
pub mod bridge;
pub mod context;
pub mod hub;
pub mod limit;
pub mod local_facts;
pub mod login_expiring;
pub mod local_shortcuts;
pub mod pair_levels;
pub mod ports;
pub mod queue_count;
pub mod reply;
pub mod session_cost;
pub mod subagents_count;
pub mod transfer_check;
