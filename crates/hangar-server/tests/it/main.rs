//! Testes de integração do hangar-server num executável só: um módulo por assunto, o suporte na raiz.
//! Um executável por arquivo eram dezenas de links de ~180 MB cada; testes que mexem em estado do
//! processo inteiro (PATH, HOME, TZ, logger global, gancho de pânico) isolam-se via `run_in_isolated_process`.
//! O do diário é por servidor (o Python falso de cada um), e ali os nomes de sessão podem repetir.

mod common;
mod ticket_actions;
mod scheduled_tasks;
mod remote_browser;
mod connect_port;
mod connect_devices;
mod connect_peers;
mod connect_supervisor;
mod connect_share;
mod connect_preview;
mod port_tunnel;
// Usa o `list_support`, que só existe em Unix; parar servidor só existe no Linux.
#[cfg(unix)]
mod port_stop;
mod connect_account_devices;
mod connect_machine_remove;
mod cli_probe;
mod provider_discovery;
mod json_scrub;
mod json_large_input;
mod login_guests;
#[cfg(unix)]
mod login_guests_usage;
mod harness_routes;
mod groups_text;
mod delegation_guidance;
mod session_defaults;
mod notice_ignores;
mod tags;
mod placement_clone;
mod machine_peers;
mod update_process;
mod tour_progress;
mod update_arrived;
mod docs_routes;
mod edge_rules;
mod auxiliary_routes;
#[cfg(unix)]
mod plugins;
mod push_expo;
mod artifacts;
#[cfg(unix)]
mod workflows;
// As capturas do Python são de Linux x86_64 (caminhos, `local_available`, `unavailable`).
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod computer_control;
#[cfg(unix)]
mod session_tools;
mod archive_history;
mod archive_list;
mod session_media;
mod search_context;
mod search_route;
mod ask_route;
mod commands;
mod device_install;
#[cfg(unix)]
mod devices;
mod diag_report;
mod diag_routes;
mod auto_report;
mod auto_continue_routes;
mod install_root;
mod web_ui;
mod update_routes;
mod update_install;
mod update_steps_without_python;
mod codex_hook_wrappers;
mod dictation_routes;
mod dictation_public;
mod dictation_public_cases;
mod dictation_timing;
mod session_open_cases;
mod baton;
mod browser_host;
mod claude_models;
mod dictation_harness;
mod dictation_process;
mod dictation_provider;
mod fake;
#[cfg(unix)]
mod groups_support;
#[cfg(unix)]
mod list_support;
mod mods_support;
mod sink;
#[cfg(unix)]
mod voice_support;
mod workspace_fixture;
mod shortcut_transfer;

/// Pedido de uma rota do app num servidor falso. Qualquer processo da máquina pode sondar uma porta de
/// loopback nova (um detector de servidor local manda `HEAD /`): o falso não conta o que não é rota.
pub fn app_route(path: &str) -> bool { path.starts_with("/api/") || path.starts_with("/internal/") }

/// O `hangar-cano` do mesmo target e perfil do servidor, fixado sem mexer no ambiente do processo.
pub fn use_cano_bin() {
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_hangar-server"))
        .with_file_name(format!("hangar-cano{}", std::env::consts::EXE_SUFFIX));
    assert!(bin.is_file(), "compile `hangar-cano` no mesmo target e perfil: {}", bin.display());
    if let Err(other) = hangar_server::runtime::process::use_cano_binary(bin) {
        panic!("o cano já tinha sido resolvido para {}", other.display());
    }
    // Um `systemd-run` falso, que só executa o resto: nenhum escopo no systemd da máquina, e o relançamento,
    // que recusa subir sem escopo, passa igual com ou sem o barramento do usuário (o `verificar-local` não tem).
    #[cfg(unix)] {
        static FAKE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let fake = FAKE.get_or_init(|| {
            let exe = std::env::current_exe().expect("executável de testes");
            let fake = exe.with_file_name("fake-systemd-run");
            write_executable(&fake, "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done; shift\nexec \"$@\"\n");
            fake
        });
        let prefix = std::iter::once(fake.clone().into_os_string()).chain(["--user", "--scope", "--collect", "-q", "--"].map(Into::into)).collect();
        // Já sondado por quem subiu antes sem este passo: só fica gravado o escopo provado, que também serve.
        let _ = hangar_server::runtime::process::use_scope_prefix(prefix);
    }
}

/// No filho de um `fork` feito por teste: fecha o que herdou do processo de testes, menos `keep` e a
/// entrada e saída padrão. Os testes rodam juntos, e o filho seguraria o pipe ou socket que outro teste
/// já fechou. Depois do fork só cabem chamadas seguras: ordena na pilha e usa `close_range`.
#[cfg(target_os = "linux")]
pub unsafe fn close_inherited_fds<const N: usize>(mut keep: [libc::c_int; N]) {
    let close = |first: u32, last: u32| unsafe { libc::syscall(libc::SYS_close_range, first, last, 0) };
    keep.sort_unstable();
    let mut first = 3u32;
    for fd in keep {
        let Ok(fd) = u32::try_from(fd) else { continue };
        if fd < first { continue; }
        if fd > first { close(first, fd - 1); }
        first = fd + 1;
    }
    close(first, u32::MAX);
}

/// Endereço TCP que recusa conexão: a porta 1, que o kernel nunca sorteia num bind em `:0`. Conferida uma vez
/// por processo; se algo escutar nela, os testes que dependem da recusa param aqui, com o motivo. Soltar um
/// listener e usar a porta dele deixava outro teste ocupá-la, e um socket com `bind` e sem `listen` não
/// recusa no macOS (a conexão fica pendurada).
pub fn refused_address() -> std::net::SocketAddr {
    static CHECKED: std::sync::Once = std::sync::Once::new();
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], 1));
    CHECKED.call_once(|| {
        let refused = std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(5))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::ConnectionRefused);
        assert!(refused, "{address} não recusou conexão; estes testes precisam dela fechada");
    });
    address
}

/// A porta fechou: conexão recusada dentro do prazo. Um filho de outro teste, entre o fork e o exec, pode
/// carregar por instantes a cópia do socket que o servidor acabou de fechar.
/// Espera pela condição; se a porta nunca fechar, o teste trava e o prazo do executor de testes aponta.
pub async fn assert_closed(address: std::net::SocketAddr, what: &str) {
    while tokio::net::TcpStream::connect(address).await.is_ok() {
        tracing::debug!("{what} ainda aceita conexão em {address}");
        tokio::task::yield_now().await;
    }
}

/// O lease, esperando a cópia que um filho de outro teste carrega entre o fork e o exec: a trava do
/// flock é da descrição aberta, e o exec a solta em instantes. Dono de verdade segura além do prazo.
pub fn lease_when_free(path: &std::path::Path) -> std::sync::Arc<hangar_server::runtime::queue::Lease> {
    loop {
        match hangar_server::runtime::queue::acquire_lease(path) {
            Ok(lease) => return lease,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::yield_now(),
            Err(error) => panic!("lease ocupado: {error}"),
        }
    }
}

/// Grava um executável sem abrir o arquivo para escrita neste processo: quem grava é um `install` à
/// parte. Gravado aqui, um filho de outro teste nascido nesse instante herdaria o descritor de escrita, e
/// rodar o arquivo daria "Text file busy" (ETXTBSY).
#[cfg(unix)]
pub fn write_executable(path: &std::path::Path, content: impl AsRef<[u8]>) {
    let source = path.with_extension("conteudo");
    std::fs::write(&source, content).unwrap();
    let status = std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(path).status().unwrap();
    assert!(status.success(), "install não gravou {}", path.display());
    std::fs::remove_file(&source).unwrap();
}

/// Copia um executável sem reabrir para escrita neste processo (evita ETXTBSY no Unix).
/// Tenta `hard_link` primeiro: O(1), zero bytes copiados e `canonicalize()` preserva o caminho novo.
pub fn copy_executable(source: &std::path::Path, path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    if std::fs::hard_link(source, path).is_ok() {
        return;
    }
    if cfg!(windows) {
        std::fs::copy(source, path).unwrap();
        return;
    }
    #[cfg(target_os = "linux")]
    if std::process::Command::new("cp")
        .args(["--reflink=auto", "-p"])
        .arg(source)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return;
    }
    let status = std::process::Command::new("install").arg("-m").arg("755").arg(source).arg(path).status().unwrap();
    assert!(status.success(), "install não copiou {}", path.display());
}

/// Nome de um teste deste executável para o `--exact`: o caminho do módulo de `module_path!()` sem o
/// do crate, que o libtest não mostra.
pub fn exact_name(module: &str, test: &str) -> String {
    match module.split_once("::") {
        Some((_, path)) => format!("{path}::{test}"),
        None => test.to_string(),
    }
}

/// Saída de um teste que reexecuta este executável com `--exact`: exatamente um teste rodou. Nome que
/// não casa não acha teste nenhum, e o filho sai com sucesso sem ter testado nada.
#[track_caller]
pub fn assert_ran_one(stdout: &[u8]) {
    let stdout = String::from_utf8_lossy(stdout);
    assert!(stdout.contains("running 1 test\n"), "o filho não rodou exatamente um teste:\n{stdout}");
}

/// Reexecuta o próprio executável `it` com `--exact` num processo isolado para testes que alteram
/// estado global do processo (PATH, HOME, TZ, assinante global do tracing, gancho de pânico).
/// Retorna `true` no processo pai após validar o filho e `false` no processo filho.
#[track_caller]
pub fn run_in_isolated_process(module: &str, test: &str, env_key: &str) -> bool {
    if std::env::var_os(env_key).is_some() {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &exact_name(module, test), "--test-threads=1", "--nocapture"])
        .env(env_key, "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "teste isolado {test} falhou:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_ran_one(&output.stdout);
    true
}

mod auth_unavailable;
#[cfg(unix)]
mod contract_credenciais;
mod contract_local_policy;
mod contract_orq_conductor;
mod contract_quotas_other;
mod costs_hook;
mod diag_client;
mod lifecycle_agents;
#[cfg(windows)]
mod mux_breakaway;
mod orq_bigint;
mod orq_core;
mod orq_http;
mod orq_timeline;
mod other_terminal;
mod other_terminal_lifecycle;
mod pair_archive_default;
mod provider_hooks;
mod runtime_diagnostics;
#[cfg(unix)]
mod scope_retry;
mod shell_contracts;
mod stats_agents;
mod tail_agents;
mod terminal_refusal_log;
mod usage_cli;
mod workspace_unavailable;
mod worktree_fetch_process;

mod accounts_catalog;
mod accounts_claude_login;
mod accounts_codex_login;
mod accounts_lifecycle;
mod accounts_preparation;
#[cfg(target_os = "linux")]
mod accounts_reconcile;
mod client_api;
mod contract_codex_routes;
mod contract_costs_areas;
mod contract_costs_index;
mod contract_costs_pricing;
mod contract_costs_reports;
mod contract_costs_simple;
mod contract_history;
mod transcript_notices;
mod contract_list;
mod contract_pyjson;
mod contract_tail;
mod contract_terminal;
mod conversation_contract;
mod conversations;
mod costs_fast_paths;
mod costs_fx;
mod costs_origins;
mod costs_report_unit;
mod costs_routes;
mod costs_session_unit;
mod costs_uso_unit;
mod groups_close;
mod groups_context_cmd;
mod groups_convert;
mod groups_deliver;
mod groups_federation;
mod groups_fed_exit;
mod groups_fed_notice;
mod groups_legacy;
mod groups_local;
mod groups_outbox;
mod groups_peers;
mod groups_routes;
mod groups_sweep;
mod group_tag;
mod group_tag_fed;
#[cfg(unix)]
mod keyring;
mod list_bridge;
mod list_facts;
mod list_routes;
mod list_wake;
#[cfg(unix)]
mod mcp;
mod mermaid_routes;
mod mods_actor;
mod mods_bridge;
mod mods_bridge_terminal;
mod mods_captures;
mod mods_click;
mod mods_e2e;
mod mods_fixtures;
mod mods_routes;
mod mods_screen;
mod mods_side;
mod mods_state;
mod mods_surface;
mod mods_terminal_link;
mod mods_terminal_routes;
mod mods_terminal_state;
mod mods_tree;
mod pages_routes;
mod perf_accounts_uploads;
mod plans_routes;
mod owner_refusal;
mod prewarm_routes;
mod plugin_loopback;
mod proxy;
mod runtime_actor;
mod runtime_cano;
#[cfg(target_os = "linux")]
mod runtime_claude_terminal;
#[cfg(target_os = "linux")]
mod runtime_claude_reopen;
mod runtime_codex;
#[cfg(unix)]
mod runtime_codex_watch;
mod runtime_contract;
mod runtime_gateway;
mod runtime_ingress;
mod runtime_lease;
mod runtime_open;
mod runtime_process;
mod runtime_protocol;
mod runtime_queue;
mod runtime_quota;
mod runtime_receipt;
mod runtime_recovery;
mod runtime_side_events;
mod session_open;
mod btw;
mod session_write_answer;
mod session_write_control;
mod session_write_input;
mod session_write_model_effort;
#[cfg(unix)]
mod session_write_permissions;
mod session_close_by_name;
mod session_write_routes;
mod session_write_unowned;
mod session_write_unowned_routes;
mod session_pane_routes;
mod session_rename;
mod share_reach;
mod share_store;
mod share_pairs;
mod share_tunnel;
mod share_life;
mod share_gate;
mod share_listen;
mod standalone_boot;
mod share_owner_routes;
mod share_guest_routes;
mod share_guest_serving;
mod share_pair_routes;
mod share_pair_access;
mod state_monitor_round;
mod terminal_control;
mod terminal_input;
mod terminal_input_process;
mod terminal_input_tmux;
mod terminal_runtime;
mod terminal_runtime_tmux;
mod uploads_contract;
mod uploads_store;
mod voice_settings;
mod voice_ws;
mod speech_public;
mod workspace_routes;
mod workspace_contract;
mod project_shortcuts;
mod worktree_routes;

mod codex_setup;

mod harness_setup;
mod harness_startup;
mod agent_hooks_install;
mod dotenv_config;
mod value_coercion;
mod codec_values;
mod http_cors;
mod http_route_response;
mod boot_version;

mod engine_aliases;
mod runtime_boot;

mod live_config;

mod engines;
mod engine_cli;
mod engine_routes;
mod python_repr;

mod harness_health;
mod guest_loops;

mod codex_trust;
mod command_capture;
mod codex_ecc;

mod peer_file;

mod codex_normalize;
mod codex_plugins;
mod pairing_print;


mod codex_fragments;


mod codex_service;


mod codex_batch;

// O lançador do Codex com terminal e o `hangar-codex` do shell, com o `codex` e o tmux falsos.
#[cfg(unix)]
mod codex_tui;
#[cfg(windows)]
mod codex_tui_windows;
#[cfg(unix)]
mod hangar_codex_shell;


mod codex_skills;



mod codex_fingerprints;
mod codex_stage_sources;

mod codex_plugin_edits;



mod guest_push;

mod codex_pipeline_round;

mod update_git;


mod update_launch;
mod update_launch_gate;
mod update_startup_steps;

mod update_state_contract;

mod update_lock_contract;



mod update_restart;



mod peer_diagnostic;












fn physical_tempdir() -> tempfile::TempDir {
    let parent = std::env::temp_dir().canonicalize().unwrap();
    #[cfg(windows)]
    let parent = {
        let text = parent.to_str().unwrap();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            std::path::PathBuf::from(format!(r"\\{rest}"))
        } else {
            std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
        }
    };
    tempfile::tempdir_in(parent).unwrap()
}

mod native_setup_cli;

mod scopes_native;

mod jev_startup;

mod jev_page;

mod cliproxy_keys;

mod shortcut_transfer_gaps;

mod integrations;

mod mcp_integrations;

mod orq_cli;
