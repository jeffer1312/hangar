//! Servidor do Hangar: lê conversas e custos das sessões e repassa o restante ao backend Python.
pub mod startup;
pub mod scheduled_tasks;
mod session_tools;
mod projects_routes;
pub mod accounts;
pub use hangar_memory_service::{api_keys, dream};
pub mod auto_continue;
mod auxiliary;
pub use hangar_central as central;
pub use hangar_search::{archive_history, archive_list, search_context};
pub mod assistant;
pub mod agent_call;
pub mod agent_models;
pub mod artifacts;
pub use hangar_core::auth;
pub mod remote_browser;
pub(crate) mod remote_fs;
mod browser_host;
pub mod config;
pub mod config_sync;
pub mod connect;
pub mod commands;
pub mod orq_conductor;
mod owner_ask;
pub use hangar_orq::storage as orq_storage;
pub mod claude_customizations;
pub mod jev_aux;
pub mod jev_aux_proxy;
pub mod keyring;
pub mod claude_defaults;
pub mod claude_p;
pub mod presence;
pub mod watchdog;
pub mod costs;
pub mod costs_routes;
pub use hangar_core::costs_failure;
pub mod devices;
pub mod diag;
pub mod draft_port;
pub(crate) mod diag_report;
pub use hangar_core::display_env;
pub mod fleet;
pub mod groups;
pub use hangar_integrations_service as integrations;
mod integrations_host;
pub mod interactions;
pub(crate) use hangar_core::json_envelope;
pub mod list;
pub mod locate;
pub mod loops;
pub mod mcp;
pub mod mermaid;
use hangar_memory_service::memory;
mod memory_host;
pub mod mods;
pub mod ext_channel;
pub mod ext_floats;
pub mod orgs;
pub mod webhooks;
pub mod nav_requests;
pub mod owned_routes;
pub mod pages;
pub mod port_stop;
pub mod port_tunnel;
pub mod prewarm;
pub(crate) mod queue_confirm;
pub(crate) mod queue_feed;
pub mod plugin;
pub mod proxy;
pub use hangar_core::query;
pub mod queue_panel;
mod plugin_listener;
pub mod routes;
pub mod runtime;
pub mod runtime_host;
pub use hangar_search as search;
pub mod search_host;
pub mod session_open;
pub use hangar_session_base::{
    cli_probe, command_capture, model_picker, permission_control, problem_gate, terminal_control, terminal_facts, terminal_input,
};
pub mod session_description;
pub mod session_rename;
pub mod session_defaults;
pub mod coordination_beta;
pub mod placement;
pub mod session_sleep;
pub mod session_visibility;
pub mod hide_children;
pub mod notice_ignores;
pub mod themes_routes;
pub mod night;
pub mod notice_actions;
mod sidecar_prune;
pub mod tags;
pub mod tour_progress;
pub mod update_arrived;
pub mod docs_routes;
pub mod plugins;
pub mod push;
pub mod push_expo;
pub mod session_media;
pub mod session_write;
pub mod share_reach;
pub mod side;
pub mod share;
pub mod state;
pub mod speech;
pub mod stats;
pub mod status;
pub mod telemetry_routes;
pub mod telemetry_hooks;
pub(crate) mod telemetry_log;
pub(crate) mod telemetry_names;
pub(crate) mod telemetry_scrub;
mod telemetry_ctx;
pub mod usage_cli;
pub mod send_cli;
pub mod subagents;
pub mod tail;
pub mod term;
pub use hangar_core::terminal_state;
pub use hangar_core::terminal_lock;
pub use hangar_accounts_service::{provider_accounts, provider_discovery};
pub mod provider_info;
pub mod provider_models;
pub mod omp_sync;
mod opencode_providers;
pub mod orchestration;
use hangar_core::terminal_process;
mod thumbnail;
pub use hangar_transcript as transcript;
pub mod transcription;
pub mod update_notes;
pub mod dictation;
pub mod workspace_routes;
pub(crate) mod workspace_http;
pub mod uploads;
pub use hangar_core::user_data;
pub mod connectors_cli;
pub mod mission_notify;
pub mod work_review_watch;
pub mod bench_service;
pub mod visual;
pub mod whatsapp_outbox;
pub mod machine_peers;
pub mod machine_move;
pub mod install_root;
pub mod update;
pub mod ui;
pub use hangar_vault as vault;
mod vault_host;
pub mod voice;
pub mod plans;
pub mod worktree_routes;
pub mod reviews;
mod computer_control;
mod computer_control_install;
mod whatsapp_update;
mod zap_update;
mod worktree_context;
mod worktree_fetch;
pub mod worktree_policy;
use hangar_core::warn_limit;

/// Versão do contrato da porta privada (canal do estado, runtime) anunciada na saúde.
pub const INTERNAL_PROTOCOL: u32 = 113;

pub use hangar_core::net::http_client;
pub(crate) use hangar_core::net::{AbortOnDrop, nodelay};

/// Lê o cano até o fim ou erro: quem segura a outra ponta fechou.
pub async fn parent_gone<R: tokio::io::AsyncRead + Unpin>(mut pipe: R) {
    use tokio::io::AsyncReadExt;
    let mut buf = [0u8; 64];
    while let Ok(n) = pipe.read(&mut buf).await {
        if n == 0 {
            return;
        }
    }
}

/// O que pede a parada ordenada: sinal do sistema (systemd, Ctrl+C, fechamento no Windows). O stdin
/// não diz nada: sob o systemd é `/dev/null` e acabaria na hora. Os tratadores entram na chamada,
/// não no primeiro `await`: sinal que chega antes de o servidor atender ainda é parada pedida.
pub fn stop_requested() -> impl std::future::Future<Output = &'static str> + Send + 'static {
    shutdown_signal()
}

#[cfg(unix)]
fn shutdown_signal() -> impl std::future::Future<Output = &'static str> + Send + 'static {
    use tokio::signal::unix::{signal, SignalKind};
    let streams = match (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) {
        (Ok(term), Ok(interrupt)) => Some((term, interrupt)),
        _ => {
            tracing::error!(code = "stop_signal_unavailable", "sem os sinais de parada: só o kill encerra o servidor");
            None
        }
    };
    async move {
        let Some((mut term, mut interrupt)) = streams else { return std::future::pending().await };
        tokio::select! {
            _ = term.recv() => "SIGTERM",
            _ = interrupt.recv() => "SIGINT",
        }
    }
}

#[cfg(windows)]
fn shutdown_signal() -> impl std::future::Future<Output = &'static str> + Send + 'static {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
    let streams = match (ctrl_c(), ctrl_break(), ctrl_close(), ctrl_logoff(), ctrl_shutdown()) {
        (Ok(c), Ok(brk), Ok(close), Ok(logoff), Ok(shutdown)) => Some((c, brk, close, logoff, shutdown)),
        _ => {
            tracing::error!(code = "stop_signal_unavailable", "sem os eventos de parada do console: só o kill encerra o servidor");
            None
        }
    };
    async move {
        let Some((mut c, mut brk, mut close, mut logoff, mut shutdown)) = streams else { return std::future::pending().await };
        tokio::select! {
            _ = c.recv() => "ctrl_c",
            _ = brk.recv() => "ctrl_break",
            _ = close.recv() => "ctrl_close",
            _ = logoff.recv() => "ctrl_logoff",
            _ = shutdown.recv() => "ctrl_shutdown",
        }
    }
}

/// `routes::serve` até `stop` terminar. Sem esperar as conexões abertas: SSE nunca fecha sozinho.
/// `Ok(())` só quando parou por `stop`.
pub async fn serve_until(
    listener: tokio::net::TcpListener,
    cfg: config::Config,
    stop: impl std::future::Future<Output = ()>,
) -> std::io::Result<()> {
    serve_until_with_state(listener, routes::AppState::new(cfg), stop).await
}

pub async fn serve_until_with_state(
    listener: tokio::net::TcpListener,
    state: routes::AppState,
    stop: impl std::future::Future<Output = ()>,
) -> std::io::Result<()> {
    serve_until_with_guest(listener, state, None, stop).await
}

/// `guest`: porta do convidado (`HANGAR_SERVER_GUEST_LISTEN`), ligada sem segurar a principal.
pub async fn serve_until_with_guest(
    listener: tokio::net::TcpListener,
    mut state: routes::AppState,
    guest: Option<std::net::SocketAddr>,
    stop: impl std::future::Future<Output = ()>,
) -> std::io::Result<()> {
    // Convidados, avisos e Codex nascem uma vez só desta leitura: a falha que passa sozinha não pode desligá-los até reiniciar.
    for wait in [200, 400, 800, 1600] {
        if state.settings_snapshot().is_ok() { break; }
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
    }
    let boot_environment = state.accounts.env.base.clone();
    let boot_root = install_root::root(&state.accounts.env.home)
        .unwrap_or_else(||state.accounts.env.home.join(".hangar/current"));
    let _boot_version = AbortOnDrop(tokio::spawn(async move {
        if boot_version::ensure(boot_root,boot_environment).await.is_err() {
            tracing::warn!(code="boot_version_failed","versão em execução não foi preparada");
        }
    }));
    if state.login_guests.needs_initialization {
        state.login_guests=std::sync::Arc::new(login_guests::Service::from_state(&state).await);
    }
    // Lida na subida: no Windows o executável é aberto pela junction, que a troca de versão move.
    let _ = update::running_package();
    let cfg = state.cfg.clone();
    let remote_browser = state.remote_browser.clone();
    let browser_dir = state.hangar_dir.join("nav");
    let browser_list = state.list.clone();
    let transcription = state.transcription.clone();
    let connectors = state.connectors.clone();
    let integrations = state.integrations.clone();
    let startup_producers = state.startup_producers.clone();
    let omp_sync = state.omp_sync.clone();
    let codex_setup = state.codex_setup.clone();
    let harness_installer = state.harness_installer.clone();
    let codex_logins=state.accounts.codex_logins.clone();
    let codex_readers=state.accounts.codex_readers.clone();
    let device_logins=state.accounts.device_logins.clone();
    let ext_channel = if std::env::var_os("CP_RUST_NO_ORPHAN_SWEEP").is_some_and(|v| v == "1") {
        None
    } else {
        match ext_channel::Running::start(ext_channel::ExtDeps {
            home: state.accounts.env.home.clone(),
            auth_token: state.cfg.auth_token.clone(),
            hub: state.hub.clone(),
            list: state.list.clone(),
            devices: state.devices.clone(),
            diag: state.diag.clone(),
            mods: state.mods.clone(),
        }) {
            Ok(running) => Some(running),
            Err(error) => {
                tracing::warn!(code = "ext_channel_start_failed", %error, "canal IPC externo indisponível; o servidor segue sem ele");
                None
            }
        }
    };
    let mut runtime_registry=None;
    let mut runtime_producers=None;
    let refresh_loop = std::sync::Arc::new(std::sync::Mutex::new(None));
    let result=async {
    let _recovery = AbortOnDrop(tokio::spawn({
        let (readiness, transcription) = (state.startup.clone(), transcription.clone());
        async move { readiness.wait().await; if let Some(home) = std::env::home_dir() { transcription.recover_on_startup(&home).await; } }
    }));
    let _ardia_updates = AbortOnDrop(tokio::spawn({
        let (readiness, home, dir) = (state.startup.clone(), state.accounts.env.home.clone(), state.hangar_dir.clone());
        let diary = diag::diary_dir_in(&state.accounts.env);
        async move { readiness.wait().await; ardia::routes::keep_updated(home, dir, diary).await; }
    }));
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let _allocator_trim = AbortOnDrop(tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tick.tick().await;
            let _ = tokio::task::spawn_blocking(trim_allocator).await;
        }
    }));
    if let Some(instance) = config::Config::runtime_instance().map_err(std::io::Error::other)? {
        let private = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = private.local_addr()?.port();
        let registry = std::sync::Arc::new(runtime::gateway::RuntimeRegistry::new(instance.clone()).with_diagnostics(state.diag.clone()).with_startup(state.startup.clone()).with_mods(state.mods.clone()).with_accounts(state.accounts.clone())
            .with_interactions(state.interactions.clone()).with_plugin(state.plugin.clone())
            .with_terminal_states(state.list.published.clone()).with_terms(state.term.clone()).with_agent_prep(runtime_host::agent_prep())
            .with_permissions(state.state.permissions.clone())
            .with_terminal_pool(state.state.pool.clone())
            .with_plugin_bridge(session_open::claude::PluginBridge { port: cfg.listen.port(), secret: cfg.auth_token.clone() }));
        registry.bind_lifecycle();
        // A vigia só nasce depois da subida (abaixo): a escrita que chega antes espera por ela.
        if state.list.env().dirs.is_some() { registry.expect_watcher(); }
        state.state.lifecycle.set(registry.clone()).map_err(|_|std::io::Error::other("state_lifecycle_already_bound"))?;
        runtime_registry=Some(registry.clone());
        state.list.set_runtime(registry.clone());
        state.list.set_plugin_runtime(registry.clone());
        let _ = state.state.runtime.set(registry.clone());
        // O hub do chat pergunta ao registro quem é dono do Codex com terminal, e o registro o avisa na troca.
        registry.bind_hubs(state.side.hubs.downgrade());
        let _ = state.side.runtime.set(registry.clone());
        state.initialize_codex_setup();
        let _ = state.accounts.quotas.runtime.set(registry.clone());
        let _ = state.accounts.quotas.diag.set(state.diag.clone());
        runtime_producers = Some(AbortOnDrop(tokio::spawn({
            let registry = registry.clone();
            let readiness = state.startup.clone();
            let refresh_loop = refresh_loop.clone();
            let accounts = state.accounts.clone();
            let dirs = state.list.env().dirs.clone();
            let capture_program = state.list.env().capture_program.clone();
            let transfer_share = state.share.clone();
            async move {
                readiness.wait().await;
                tokio::spawn(accounts::antigravity_routes::sweep_terms(accounts.env.clone()));
        // Sem catálogo legível não há janela a fechar; isso não pode impedir o servidor de subir.
        if let Err(error) = accounts.recover_claude_logins(accounts.claude_windows.clone()).await {
            tracing::warn!(code = "claude_login_recovery_failed", reason = error.code, "catálogo de contas ilegível na subida");
        }
        *refresh_loop.lock().unwrap() = Some(accounts::claude_refresh::start(accounts, registry.clone()));

        if !readiness.prepares() {
        // A troca de conta que o Rust anterior deixou no meio, antes de qualquer sessão subir pelo spec.
        { let env=registry.codex_environment();
          if tokio::task::spawn_blocking(move||runtime::claude_reopen::settle_switches(&env)).await.is_err() {
              tracing::warn!("trocas de conta interrompidas não foram conferidas");
          } }
        }
        // A vigia do Codex com terminal precisa das pastas da lista (sidecars e fila).
        let _codex_watch = match dirs {
            Some(dirs) => {
                let watcher = std::sync::Arc::new(runtime::codex_terminal::Watcher::new(runtime::codex_terminal::WatchConfig {
                    home: dirs.home.clone(), queue_dir: dirs.claude.join(".hangar-queue"),
                    mux: list::mux::Mux::default(), mux_program: capture_program }));
                registry.bind_watcher(watcher.clone());
                registry.recover_transfers().await;
                // Sem a conferência, convite de sessão morta fica em "não sei": a falha tenta de novo depois.
                let mut snapshot_retry=None;
                if let Some(share)=&transfer_share {
                    match registry.pending_transfer_snapshot(share.store.active_sessions()).await {
                        Ok((lives,uncertain))=>share.lives.facts().apply_transfer_snapshot(lives,uncertain),
                        Err(error)=>{
                            tracing::warn!(code=%error.code,"convites aguardam registros de transferência legíveis");
                            let (registry,share)=(registry.clone(),share.clone());
                            snapshot_retry=Some(AbortOnDrop(tokio::spawn(async move { loop {
                                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                                match registry.pending_transfer_snapshot(share.store.active_sessions()).await {
                                    Ok((lives,uncertain))=>{share.lives.facts().apply_transfer_snapshot(lives,uncertain);break;},
                                    Err(error)=>tracing::warn!(code=%error.code,"convites aguardam registros de transferência legíveis"),
                                }
                            }})));
                        },
                    }
                }
                // Presas ao desligamento: uma adoção tardia abriria sessão depois do `registry.shutdown()`.
                // Os Claude com terminal que já tinham fila aqui: o Rust os adota, sem esperar o Python.
                let claude_terminals = { let (watcher,registry)=(watcher.clone(),registry.clone());
                  AbortOnDrop(tokio::spawn(async move { watcher.register_claude_terminals(&registry).await; })) };
                // E os Codex sem terminal com cano vivo ou mensagem esperando.
                let codex_headless = { let (watcher,registry)=(watcher.clone(),registry.clone());
                  AbortOnDrop(tokio::spawn(async move { watcher.register_codex_headless(&registry).await; })) };
                let mut tasks=vec![claude_terminals,codex_headless,AbortOnDrop(tokio::spawn(watcher.run(registry.clone())))];
                tasks.extend(snapshot_retry);
                tasks
            }
            _ => Vec::new(),
        };
        // As sessões Claude sem terminal que já existem: o Rust as reconhece sozinho, sem esperar o Python.
        let _claude_boot = AbortOnDrop(tokio::spawn(registry.clone().register_claude_headless()));
        let _agy_boot = AbortOnDrop(tokio::spawn(registry.clone().register_antigravity_headless()));
        let _opencode_boot = AbortOnDrop(tokio::spawn(registry.clone().register_opencode()));
        let _claude_park = AbortOnDrop(tokio::spawn(registry.clone().watch_idle_claude()));
                std::future::pending::<()>().await;
            }
        })));
        println!("{}",runtime::gateway::startup_line(INTERNAL_PROTOCOL,&instance,port));
        let gateway = runtime::gateway::serve(private,registry.clone(),cfg.internal_secret.clone(),instance,INTERNAL_PROTOCOL);
        let result = tokio::select! {
            result = routes::serve_with_guest(listener,state,guest) => result,
            result = gateway => result,
            () = stop => Ok(()),
        };
        return result;
    }
    tokio::select! {
        r = routes::serve_with_guest(listener, state, guest) => r,
        () = stop => Ok(()),
    }
    }.await;
    if let Some(mut producer) = runtime_producers {
        producer.0.abort();
        let _ = (&mut producer.0).await;
    }
    let cleanup = async {
        if let Some(ext) = ext_channel { ext.stop().await; }
        startup_producers.shutdown().await;
        harness_installer.shutdown().await;
        if let Some(service) = omp_sync.get() { service.close().await; }
        let codex_setup_result = match codex_setup.get() {
            Some(Ok(service)) => service.shutdown().await,
            Some(Err(_)) | None => Ok(()),
        };
        transcription.shutdown().await;
        // Conectores vivos saem com a árvore inteira, não só o processo líder.
        connectors.shutdown().await;
        integrations.shutdown().await;
        let refresh = refresh_loop.lock().unwrap().take();
        if let Some((stop, task)) = refresh { let _ = stop.send(true); let _ = task.await; }
        tokio::join!(codex_readers.close(),codex_logins.close(),device_logins.close());
        if let Some(registry)=runtime_registry {
            registry.shutdown().await.map_err(|error|std::io::Error::other(error.code))?;
        }
        codex_setup_result.map_err(std::io::Error::other)?;
        Ok::<_, std::io::Error>(())
    };
    let (_, cleanup) = tokio::join!(remote_browser.shutdown(&browser_dir, &browser_list), cleanup);
    cleanup?;
    result
}

/// Linha do log de um pânico: só local e thread. A mensagem do pânico pode citar texto de conversa.
fn panic_line(loc: Option<&std::panic::Location<'_>>, thread: Option<&str>) -> String {
    let at = loc.map_or_else(|| "?".to_string(), |l| format!("{}:{}", l.file(), l.line()));
    format!("pânico em {at} (thread {})", thread.unwrap_or("?"))
}

/// Fixa os limites de devolução, `mmap` direto e arenas do glibc. Sem fixar `M_MMAP_THRESHOLD`, o
/// glibc sobe esse limite dinamicamente até 32 MiB após picos de alocação, puxando buffers grandes
/// temporários para dentro das arenas onde qualquer objeto pequeno retido impede o trim.
/// Em plataformas sem glibc, não faz nada.
///
/// # Segurança
///
/// No Linux GNU, deve ser chamada durante a inicialização do processo, antes de criar qualquer
/// outra thread, inclusive as do runtime Tokio. O glibc altera parâmetros do alocador sem
/// sincronização com as threads que podem lê-los durante alocações.
pub unsafe fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" { fn mallopt(param: i32, value: i32) -> i32; }
        const M_TRIM_THRESHOLD: i32 = -1;
        const M_MMAP_THRESHOLD: i32 = -3;
        const M_ARENA_MAX: i32 = -8;
        // A pré-condição do chamador impede alocações concorrentes durante a configuração do glibc.
        unsafe {
            mallopt(M_TRIM_THRESHOLD, 128 * 1024);
            mallopt(M_MMAP_THRESHOLD, 128 * 1024);
            mallopt(M_ARENA_MAX, 2);
        }
    }
}

/// Devolve ao kernel páginas livres retidas no meio das arenas do glibc. `M_TRIM_THRESHOLD` só
/// encolhe o topo de cada arena; `malloc_trim(0)` varre todas as arenas e descarta páginas livres
/// abaixo de objetos de longa duração. Em plataformas sem glibc, não faz nada.
pub fn trim_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" { fn malloc_trim(pad: usize) -> i32; }
        // `malloc_trim` é seguro com múltiplas threads no glibc (trava cada arena internamente).
        unsafe { malloc_trim(0); }
    }
}

/// Troca o hook padrão, que imprime a mensagem no stderr (o Python o herda) mesmo quando o
/// pânico é capturado. Chamar depois de `init_log`, para a linha sair no mesmo destino.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let t = std::thread::current();
        tracing::error!("{}", panic_line(info.location(), t.name()));
        // Para a subida seguinte dizer onde a vida caiu: só o lugar, nunca a mensagem.
        // Só o pânico da thread principal derruba o servidor; o de uma tarefa o runtime captura e a vida segue.
        if t.name() == Some("main") && let (Some(path), Some(at)) = (PANIC_MARKER.get(), info.location())
            && let Err(error) = std::fs::write(path, serde_json::json!({"pid": std::process::id(), "at": panic_site(at.file(), at.line())}).to_string()) {
            tracing::warn!(code = "panic_marker_write_failed", kind = ?error.kind(), "lugar do pânico não gravado");
        }
    }));
}

/// O arquivo do pânico desta vida (`update::stop_intent::PANIC_FILE`), marcado na subida; sem ele (testes) o gancho
/// não grava nada.
pub(crate) static PANIC_MARKER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// O lugar do pânico no formato da telemetria (`events::Kind::Site`): o arquivo do workspace sem `.rs`, com `.`
/// no lugar das pastas, e a linha, em até 64 caracteres. Fora do workspace é `dependency`.
pub fn panic_site(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let file = file.strip_prefix("crates/").unwrap_or(&file);
    // Caminho absoluto (registro do cargo, `/rustc`) ou fora da pasta é de dependência.
    if file.starts_with('/') || file.starts_with("..") || file.contains(':') { return "dependency".to_owned(); }
    let line = format!(":{line}");
    let site: String = format!("crates.{}", file.trim_end_matches(".rs").replace('/', ".")).chars().take(64 - line.len()).collect();
    site + &line
}

use hangar_core::log_rotate::{LOG_MAX_BYTES, rotate_log};

/// Log em arquivo (HANGAR_SERVER_LOG) ou no stderr. Nunca recebe texto de conversa. Avisos e erros
/// também vão à camada da telemetria, que só os conta com consentimento e depois da limpeza.
pub fn init_log(path: Option<&std::path::Path>) {
    if let Some(p) = path {
        rotate_log(p, LOG_MAX_BYTES);
    }
    // Sem estes avisos, o log ia para o stderr (o Python o herda) sem dizer por quê.
    let file = path.and_then(|p| match std::fs::OpenOptions::new().create(true).append(true).open(p) {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("hangar-server: log em {} não abriu ({e}); segue no stderr", p.display());
            None
        }
    });
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    // O mesmo INFO que o `fmt()` sozinho aplicava.
    let registry = tracing_subscriber::registry().with(tracing_subscriber::filter::LevelFilter::INFO)
        .with(crate::telemetry_hooks::WarnCounter).with(telemetry_log::layer());
    let fmt = tracing_subscriber::fmt::layer().with_target(false);
    let init = match file {
        Some(f) => registry.with(fmt.with_writer(std::sync::Mutex::new(f))).try_init(),
        None => registry.with(fmt.with_writer(std::io::stderr)).try_init(),
    };
    if let Err(e) = init {
        eprintln!("hangar-server: log não iniciou: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_panic_site_is_the_workspace_file_or_dependency() {
        assert_eq!(panic_site("crates/hangar-server/src/runtime/claude.rs", 12), "crates.hangar-server.src.runtime.claude:12");
        assert_eq!(panic_site("hangar-server/src/side.rs", 3), "crates.hangar-server.src.side:3", "o workspace mora em crates/");
        assert_eq!(panic_site("hangar-server\\src\\side.rs", 3), "crates.hangar-server.src.side:3");
        assert_eq!(panic_site("/home/u/.cargo/registry/src/index/tokio-1.0/src/lib.rs", 9), "dependency");
        assert_eq!(panic_site("/rustc/abc/library/core/src/option.rs", 9), "dependency");
        assert_eq!(panic_site("../vendor/gpui/src/x.rs", 9), "dependency");
        let long = panic_site(&format!("hangar-server/src/{}.rs", "a".repeat(80)), 1234);
        assert!(long.len() <= 64 && long.ends_with(":1234") && long.starts_with("crates.hangar-server.src.a"), "{long}");
        let here = std::panic::Location::caller();
        let site = panic_site(here.file(), here.line());
        assert_eq!(hangar_telemetry::events::closed(hangar_telemetry::events::CONTEXT, "panic_at", &site).as_deref(), Some(site.as_str()));
    }

    #[test]
    fn panic_line_has_location_and_thread_only() {
        let loc = std::panic::Location::caller();
        let line = panic_line(Some(loc), Some("worker"));
        assert!(line.contains(&format!("{}:{}", loc.file(), loc.line())));
        assert!(line.contains("worker"));
        let secret = "texto-da-conversa-xyz";
        assert!(!line.contains(secret));
        assert_eq!(panic_line(None, None), "pânico em ? (thread ?)");
    }

    #[test]
    fn log_rotates_past_the_limit_keeping_three_copies() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hangar-server.log");
        let read = |n: &str| std::fs::read_to_string(dir.path().join(n)).ok();
        std::fs::write(&p, "abc").unwrap();
        rotate_log(&p, 10);
        assert_eq!(read("hangar-server.log").as_deref(), Some("abc"), "abaixo do teto fica");
        for round in ["g1", "g2", "g3", "g4"] {
            std::fs::write(&p, format!("{round}-cheio-demais")).unwrap();
            rotate_log(&p, 10);
        }
        assert_eq!(read("hangar-server.log"), None);
        assert_eq!(read("hangar-server.log.1").as_deref(), Some("g4-cheio-demais"));
        assert_eq!(read("hangar-server.log.3").as_deref(), Some("g2-cheio-demais"));
        assert_eq!(read("hangar-server.log.4"), None);
    }
}

#[cfg(all(unix, test))]
pub(crate) use hangar_core::terminal_process::write_test_executable;

pub use hangar_harness_setup::cliproxy_config;
pub mod codex_setup;
pub mod codex_tui;

pub mod harness_setup;
pub mod provider_hooks;

pub use hangar_core::value_coercion;
pub use hangar_core::http_contract;
pub use hangar_core::http_cors;

pub use hangar_core::http_body_limit;
pub use hangar_core::http_route_response;
pub mod boot_version;
pub mod login_guests;

pub mod shortcuts;
pub mod shortcut_transfer;

pub mod ardia;
pub mod engines;
pub use hangar_core::http_body_input;
