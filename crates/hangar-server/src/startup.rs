//! Barreira da preparação inicial; a saúde permanece disponível enquanto os passos executam.
use axum::{extract::{Request, State}, middleware::Next, response::Response};
use std::sync::Arc;

pub use hangar_core::startup::{Readiness, unavailable};

/// Quanto um serviço espera as sessões voltarem na subida antes de seguir sem elas.
const RESTORATION_DEADLINE: std::time::Duration = std::time::Duration::from_secs(300);

/// Espera a preparação e o restauro das sessões; `false` quando o prazo venceu e o serviço segue sem eles.
pub(crate) async fn restored(state: &crate::routes::AppState, restoration: &Readiness) -> bool {
    let ready = async {
        state.startup.wait().await;
        restoration.wait().await;
    };
    tokio::time::timeout(RESTORATION_DEADLINE, ready).await.is_ok()
}

/// O cancelamento da porta pede a parada; o cleanup externo conserva o handle para aguardá-la.
#[derive(Default)]
pub struct Producers(std::sync::Mutex<Option<crate::AbortOnDrop>>);
impl Producers {
    pub(crate) fn register(self: &Arc<Self>, task: tokio::task::JoinHandle<()>) -> ProducerScope {
        let mut slot = self.0.lock().unwrap();
        assert!(slot.is_none(), "produtores da porta já registrados");
        *slot = Some(crate::AbortOnDrop(task));
        ProducerScope(self.clone())
    }
    fn cancel(&self) {
        if let Some(task) = self.0.lock().unwrap().as_ref() { task.0.abort(); }
    }
    pub(crate) async fn shutdown(&self) {
        let task = self.0.lock().unwrap().take();
        if let Some(mut task) = task {
            task.0.abort();
            let _ = (&mut task.0).await;
        }
    }
}
pub(crate) struct ProducerScope(Arc<Producers>);
impl Drop for ProducerScope { fn drop(&mut self) { self.0.cancel(); } }

pub async fn guard(State(state): State<Arc<crate::routes::AppState>>, request: Request, next: Next) -> Response {
    if !state.startup.is_ready() && !(request.uri().path() == "/__hangar_server/health" && matches!(*request.method(), axum::http::Method::GET | axum::http::Method::HEAD)) { return unavailable(); }
    next.run(request).await
}

pub(crate) async fn maintenance(state: Arc<crate::routes::AppState>) {
    let pairing = state.settings_snapshot().and_then(|snapshot| {
        crate::machine_peers::pairing::Settings::from_snapshot(&snapshot)
    });
    match pairing {
        Ok(mut settings) => {
            settings.public_url = crate::machine_peers::pairing::live_public_url(&crate::share::tunnel::Real, settings.public_url).await;
            let printed = tokio::task::spawn_blocking(move || {
                use std::io::IsTerminal;
                crate::machine_peers::pairing::print_boot(
                    &settings,
                    &crate::machine_peers::network::lan_ip(),
                    std::io::stderr().is_terminal(),
                    &mut std::io::stderr().lock(),
                )
            }).await;
            if !matches!(printed, Ok(Ok(()))) {
                tracing::warn!(code = "pairing_print_failed", "não foi possível imprimir o pareamento");
            }
        }
        Err(error) => tracing::warn!(code = "pairing_config_failed", %error, "pareamento sem configuração válida"),
    }
    // `~/.hangar/plugin.json` e `plugin-dir`: a sessão aberta fora do Hangar e o lançador acham a ponte por eles.
    tokio::spawn(crate::config_sync::state::publish_plugin(state.clone()));
    crate::plugins::spawn_repair(state.clone());
    // Migração do Jev, depois o hcu (instala se faltar, atualiza de hora em hora) e o registro do MCP,
    // nessa ordem, numa tarefa só que não segura a subida; falha vai ao diário.
    crate::computer_control_install::spawn(state.clone());
    // O WhatsApp troca de versão sozinho sob os mesmos portões, 2 min depois da subida e de hora em hora.
    crate::whatsapp_update::spawn(state.clone());
    // O zap do Assistente também, com os mesmos portões.
    crate::zap_update::spawn(state.clone());
    {
        use crate::costs::pricing_refresh::{PricingRefresh, URL};
        let _ = PricingRefresh::start(crate::costs::pricing::default_dir(), URL, PricingRefresh::offline());
    }
    state.costs.schedule_warmup(std::time::Duration::from_secs(30));
    let _search_producer = state.search.start();
    crate::pages::routes::spawn_sweep(state.list.clone(), state.pages.clone());
    // Só aqui, pelo mesmo motivo do tmux abaixo: apaga arquivos das contas da máquina. Preso a esta
    // tarefa: parar a manutenção para a poda junto.
    // Servidor de ensaio não grava nas contas da máquina.
    let _codex_maintenance = std::env::var_os("CP_RUST_NO_ORPHAN_SWEEP").is_none_or(|value| value != "1")
        .then(|| crate::AbortOnDrop(tokio::spawn(crate::codex_setup::service_binding::maintain(state.clone()))));
    let _sidecar_prune = crate::AbortOnDrop(tokio::spawn(crate::sidecar_prune::run(state.clone())));
    if std::env::var_os("CP_RUST_NO_ORPHAN_SWEEP").is_none_or(|value| value != "1") && let Some(home) = std::env::home_dir() {
        tokio::task::spawn_blocking(move || {
            if let Err(error) = hangar_registration::claude_md_block::refresh(&home) {
                tracing::warn!(code = "claude_md_block_failed", %error, "bloco Sessões-irmãs do CLAUDE.md não atualizado");
            }
            // Depois do bloco: onde o link não pôde ser criado, o Claude lê a cópia.
            if let Err(error) = crate::config_sync::rules::refresh_copies(&home, &home.join(".claude")) {
                tracing::warn!(code = "claude_rule_copies_failed", %error, "cópias das regras do Claude não atualizadas");
            }
        });
    }
    // Só aqui, nunca no `serve_until_with_state`: os testes sobem servidores contra o tmux de verdade.
    #[cfg(unix)]
    tokio::spawn({
        let term = state.term.clone();
        async move { term.restore_after_crash().await }
    });
    // Reservas pré-aquecidas que um servidor que caiu deixou (todo sistema: a varredura abaixo é só Linux
    // e não apaga transcript nem marcadores). Só aqui, pelo mesmo motivo do tmux acima.
    // Atualização: o commit do checkout na subida (modo desenvolvedor) e a verificação periódica do
    // pacote. Só aqui, pelo mesmo motivo do tmux acima.
    {
        let home = state.accounts.env.home.clone();
        let _ = tokio::task::spawn_blocking(move || crate::update::dev::note_boot(&home)).await;
        match (crate::http_client().build(),crate::config_sync::runtime::RuntimeConfig::from_state(&state)) {
            (Ok(client),Ok(runtime)) => { crate::update::periodic::spawn(crate::update::periodic::Live {
                env: state.accounts.env.clone(), list: state.list.clone(), state: state.state.clone(), listen: state.cfg.listen, client, runtime }); }
            (Err(e),_) => tracing::warn!("update: verificação periódica sem cliente http: {e}"),
            (_,Err(e)) => tracing::warn!("update: verificação periódica sem configuração: {e}"),
        }
    }
    let prewarm = state.prewarm.clone();
    let _prewarm_sweeper = prewarm.spawn_sweeper();

    crate::update::git_engine::periodic::spawn(&state);
    std::future::pending::<()>().await;
}

/// Prepara sessões, chegada da atualização e limpeza de reservas em paralelo, preservando a ordem entre
/// `settle_switches` (que pode ajustar sidecars) e as leituras de `claude-headless/` (`clean_receipts` e `sweep_orphans`).
pub async fn prepare_sessions_with(
    env: crate::accounts::environment::AccountEnvironment,
    prewarm: &crate::prewarm::Store,
) {
    // Fora do caminho da subida: nada nela depende da origem gravada.
    let origin_home = env.home.clone();
    let filling = tokio::task::spawn_blocking(move || crate::session_open::record::fill_worktree_origins(&origin_home));
    tokio::spawn(async move {
        match filling.await {
            Ok(0) => {},
            Ok(count) => tracing::info!(count, "origem da worktree gravada nas sessões abertas antes do campo"),
            Err(error) => tracing::warn!(code = "worktree_origin_fill_failed", %error, "a passada da origem das worktrees caiu"),
        }
    });

    let has_runtime = matches!(crate::config::Config::runtime_instance(), Ok(Some(_)));
    let allow_sweep = std::env::var_os("CP_RUST_NO_ORPHAN_SWEEP").is_none_or(|value| value != "1");

    // Dentro da preparação: o aparelho que pergunta logo na subida já acha a chegada gravada, e a saúde segue livre.
    let arrived_home = env.home.clone();
    let record_arrived = async move {
        crate::update_arrived::record_startup(&arrived_home).await;
    };

    let sessions_and_prewarm = async move {
        let sweep_home = env.home.clone();
        if has_runtime {
            let _ = tokio::task::spawn_blocking(move || crate::runtime::claude_reopen::settle_switches(&env)).await;
        }
        // `clean_receipts` encerra processos e limpa rastros de reservas antes de `sweep_orphans` varrer `/proc`,
        // evitando que o cano morra antes de `remove_traces` encerrar o grupo de processos da reserva.
        prewarm.clean_receipts().await;
        // Órfãos do cano têm dono só: com o runtime ligado, o Rust varre uma vez, antes de anunciar o
        // gateway (o Python só abre sessões depois do anúncio). Só aqui, pelo mesmo motivo do tmux acima.
        // `CP_RUST_NO_ORPHAN_SWEEP=1`: o teste que sobe este binário de verdade nunca varre processos da máquina.
        if !has_runtime || !allow_sweep {
            return;
        }
        // A mesma pasta que o lançamento grava em `HANGAR_CANO_OWNER`: no Windows o `HOME` falta ou vem com `/`.
        // Pasta vazia viraria `.hangar` relativa: as sessões vivas sumiriam do conjunto e o cano delas morreria.
        if sweep_home.as_os_str().is_empty() {
            tracing::warn!("pasta da conta vazia: varredura de canos órfãos pulada");
            return;
        }
        // O Claude de um cano órfão pode estar renovando o token: matar agora apagaria o login.
        crate::accounts::refresh_guard::settle().await;
        let swept = tokio::task::spawn_blocking(move || {
            let base = sweep_home.join(".hangar");
            crate::runtime::process::sweep_orphans(
                &base.join("claude-headless"),
                &base.join("codex-sessions"),
                &base.join("antigravity-sessions"),
                &sweep_home.to_string_lossy(),
            )
        })
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "varredura de canos órfãos falhou");
            None
        });
        if let Some(count) = swept.filter(|count| *count > 0) {
            tracing::info!(count, "canos de sessão já encerrada finalizados");
        }
    };

    tokio::join!(record_arrived, sessions_and_prewarm);
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use std::sync::{OnceLock, atomic::{AtomicBool, Ordering}};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn startup_cleanup_waits_for_publication_after_the_http_future_is_cancelled() {
        let producers = Arc::new(Producers::default());
        let published = Arc::new(OnceLock::<Arc<AtomicBool>>::new());
        let (entered, entering) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let destination = published.clone();
        let scope = producers.register(tokio::spawn(async move {
            entered.send(()).unwrap();
            // Representa o trecho síncrono de criação/publicação: abort não o interrompe.
            blocked.recv().unwrap();
            destination.set(Arc::new(AtomicBool::new(false))).unwrap();
            std::future::pending::<()>().await;
        }));
        entering.await.unwrap();
        drop(scope); // O select de lib descarta a futura HTTP antes de entrar no cleanup.
        assert!(published.get().is_none());
        let destination = published.clone();
        let mut cleanup = tokio::spawn(async move {
            producers.shutdown().await;
            // A mesma ordem de omp_sync/codex_setup: só ler a célula depois do join.
            destination.get().expect("serviço publicado antes do cleanup").store(true, Ordering::Release);
        });
        let waiting = tokio::time::timeout(std::time::Duration::from_millis(30), &mut cleanup).await.is_err();
        release.send(()).unwrap();
        assert!(waiting, "cleanup não pode ler serviços enquanto a publicação está executando");
        tokio::time::timeout(std::time::Duration::from_secs(2), cleanup).await.unwrap().unwrap();
        assert!(published.get().unwrap().load(Ordering::Acquire), "serviço tardio também foi fechado");
    }
}
