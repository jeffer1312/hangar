//! Testes de integração do hangar-server (conectividade, MCP, orquestração, terminal, updates e superfície).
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

mod artifacts;
mod auto_continue_routes;
mod auxiliary_routes;
mod boot_version;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod computer_control;
mod connect_account_devices;
mod connect_devices;
mod connect_link_stages;
mod connect_machine_remove;
mod connect_peers;
mod connect_port;
mod connect_preview;
mod connect_share;
mod connect_supervisor;
mod webhooks;
mod contract_orq_conductor;
mod delegation_guidance;
mod diag_routes;
mod docs_routes;
mod edge_rules;
mod guest_loops;
mod guest_push;
mod install_root;
mod integrations;
mod integrations_copy;
mod integrations_index;
mod integrations_remote_caller;
mod jev_aux_proxy;
mod jev_page;
mod jev_startup;
mod lifecycle_agents;
mod login_guests;
#[cfg(unix)]
mod login_guests_usage;
mod machine_peers;
mod mcp_integrations;
mod mermaid_routes;
#[cfg(windows)]
mod mux_breakaway;
mod hide_children;
mod notice_ignores;
mod orq_bigint;
mod orq_cli;
mod orq_core;
mod orq_http;
mod orq_timeline;
mod other_terminal;
mod other_terminal_lifecycle;
mod owner_refusal;
mod pages_routes;
mod peer_diagnostic;
mod peer_file;
mod plans_routes;
#[cfg(unix)]
mod plugins;
#[cfg(unix)]
mod port_stop;
mod port_tunnel;
mod prewarm_routes;
mod proxy;
#[cfg(unix)]
mod scope_retry;
mod session_defaults;
mod session_open;
mod session_open_cases;
#[cfg(unix)]
mod session_tools;
mod share_gate;
mod share_guest_routes;
mod share_life;
mod share_listen;
mod share_owner_routes;
mod share_pairs;
mod share_reach;
mod share_store;
mod share_tunnel;
mod standalone_boot;
mod state_monitor_round;
mod stats_agents;
mod tags;
mod tail_agents;
mod terminal_control;
mod terminal_input;
mod terminal_input_process;
mod terminal_input_tmux;
mod terminal_refusal_log;
mod terminal_runtime;
mod terminal_runtime_tmux;
mod tour_progress;
mod update_arrived;
mod update_git;
mod update_install;
mod update_launch;
mod update_launch_gate;
mod update_lock_contract;
mod update_process;
mod update_restart;
mod update_routes;
mod update_startup_steps;
mod update_state_contract;
mod update_steps_without_python;
mod web_ui;
#[cfg(unix)]
mod workflows;
