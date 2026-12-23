//! Testes de integração do hangar-server (contas, custos, Codex, harnesses, voz, busca e contratos).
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

mod accounts_claude_login;
mod accounts_codex_login;
mod accounts_lifecycle;
mod accounts_preparation;
#[cfg(target_os = "linux")]
mod accounts_reconcile;
mod agent_hooks_install;
mod archive_history;
mod archive_list;
mod ask_route;
mod auth_unavailable;
mod auto_report;
mod bench_env;
// A suíte de demonstração dá nota por `sh`.
#[cfg(unix)]
mod bench_routes;
mod claude_models;
mod cli_probe;
mod client_api;
mod cliproxy_keys;
mod codec_values;
mod codex_batch;
mod codex_ecc;
mod codex_fingerprints;
mod codex_fragments;
mod codex_hook_wrappers;
mod codex_normalize;
mod codex_pipeline_round;
mod codex_plugin_edits;
mod codex_plugins;
mod codex_service;
mod codex_skills;
mod codex_stage_sources;
mod codex_trust;
#[cfg(unix)]
mod codex_tui;
#[cfg(windows)]
mod codex_tui_windows;
mod command_capture;
mod commands;
mod contract_codex_routes;
mod contract_costs_areas;
mod contract_costs_index;
mod contract_costs_pricing;
mod contract_costs_reports;
mod contract_costs_simple;
#[cfg(unix)]
mod contract_credenciais;
mod contract_history;
mod contract_list;
mod contract_local_policy;
mod contract_pyjson;
mod contract_quotas_other;
mod contract_tail;
mod contract_terminal;
mod conversations;
mod costs_fast_paths;
mod costs_fx;
mod costs_hook;
mod costs_origins;
mod costs_report_unit;
mod costs_routes;
mod costs_session_unit;
mod costs_uso_unit;
#[cfg(unix)]
mod devices;
mod diag_client;
mod diag_report;
mod dictation_process;
mod dictation_provider;
mod dotenv_config;
mod engine_aliases;
mod engine_cli;
mod engines;
mod groups_context_cmd;
mod groups_local;
mod groups_outbox;
mod groups_peers;
mod groups_text;
#[cfg(unix)]
mod hangar_codex_shell;
mod harness_health;
mod harness_routes;
mod harness_setup;
mod harness_startup;
mod http_cors;
mod http_route_response;
mod json_large_input;
mod json_scrub;
#[cfg(unix)]
mod keyring;
mod list_bridge;
mod list_facts;
mod list_routes;
mod list_wake;
mod live_config;
mod mods_bridge;
mod mods_captures;
mod mods_routes;
mod mods_screen;
mod native_setup_cli;
mod pair_archive_default;
mod pairing_print;
mod perf_accounts_uploads;
mod placement_clone;
mod project_shortcuts;
mod provider_discovery;
mod provider_hooks;
mod push_expo;
mod python_repr;
mod runtime_actor;
mod runtime_codex;
mod runtime_receipt;
mod scopes_native;
mod search_context;
mod search_route;
mod session_pane_routes;
mod session_rename;
mod session_write_unowned;
mod session_write_unowned_routes;
mod shell_contracts;
mod shortcut_transfer;
mod shortcut_transfer_gaps;
mod speech_public;
mod transcript_notices;
mod uploads_contract;
mod uploads_store;
mod usage_cli;
mod value_coercion;
mod voice_settings;
mod voice_ws;
mod workspace_contract;
mod workspace_unavailable;
mod worktree_fetch_process;
mod worktree_routes;
