//! Testes de integração do hangar-server (runtime, sessões, grupos, mods e ditado).
//!
//! Os testes de integração do `hangar-server` são divididos em 3 executáveis balanceados
//! (`it`, `it_surface` e `it_domain`) para compilar em paralelo nos núcleos da máquina e do CI.
//! Testes que mexem em estado global do processo isolam-se via `run_in_isolated_process`.

mod root_support;
#[allow(unused_imports)]
pub use root_support::*;

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod fake;
#[cfg(unix)]
#[allow(dead_code)]
mod list_support;
#[allow(dead_code)]
mod sink;
#[cfg(unix)]
#[allow(dead_code)]
mod voice_support;
#[allow(dead_code)]
mod workspace_fixture;

mod accounts_catalog;
#[cfg(unix)]
mod assistant_drawing;
mod assistant_enable;
mod assistant_look;
mod assistant_mcp;
mod assistant_routes;
mod assistant_round;
mod assistant_zap;
mod baton;
mod browser_host;
mod btw;
mod claude_headless_bloco3;
mod codex_setup;
mod conversation_contract;
mod dictation_harness;
mod dictation_public;
mod dictation_public_cases;
mod dictation_routes;
mod dictation_timing;
mod engine_routes;
mod group_tag;
mod group_tag_fed;
mod groups_close;
mod groups_convert;
mod groups_deliver;
mod groups_fed_exit;
mod groups_fed_notice;
mod groups_federation;
mod groups_legacy;
mod groups_routes;
#[cfg(unix)]
mod groups_support;
mod groups_sweep;
mod integrations_remote;
mod machine_move_groups;
mod machine_move_incoming;
mod machine_move_outgoing;
#[cfg(unix)]
mod mcp;
mod mods_actor;
mod mods_bridge_terminal;
mod mods_click;
mod mods_e2e;
mod mods_fixtures;
mod mods_side;
mod mods_state;
mod mods_support;
mod mods_surface;
mod mods_terminal_link;
mod mods_terminal_routes;
mod mods_terminal_state;
mod mods_tree;
mod plugin_loopback;
/// Só o apoio: os testes do navegador remoto rodam no `it_surface`.
#[allow(dead_code)]
mod remote_browser {
    pub(crate) mod support;
    mod transport_cases;
    mod transport_gaps_cases;
    mod url_cases;
}
mod remote_run;
mod remote_run_cli;
mod runtime_boot;
mod runtime_cano;
#[cfg(target_os = "linux")]
mod runtime_claude_reopen;
#[cfg(target_os = "linux")]
mod runtime_claude_terminal;
#[cfg(unix)]
mod runtime_codex_watch;
mod runtime_diagnostics;
mod runtime_gateway;
mod runtime_ingress;
mod runtime_lease;
mod runtime_open;
mod runtime_process;
mod runtime_protocol;
mod runtime_queue;
mod runtime_recovery;
mod runtime_side_events;
mod scheduled_tasks;
mod session_close_by_name;
mod session_media;
mod session_write_answer;
mod session_write_control;
mod session_write_input;
mod session_write_model_effort;
#[cfg(unix)]
mod session_write_permissions;
mod session_write_routes;
mod share_guest_serving;
mod share_pair_access;
mod share_pair_routes;
mod ticket_actions;
mod workspace_routes;
mod zap_routes;
