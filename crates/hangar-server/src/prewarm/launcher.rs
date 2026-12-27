//! O lançador da reserva no servidor: resolve, prepara a conta e sobe o cano pelo mesmo caminho da abertura.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::{Launcher, Planned, Spawned, fingerprint, unsupported};
use crate::accounts::environment::AccountEnvironment;
use crate::runtime::process;
use crate::session_open::{Account, AgentProvider, OpenCaller, OpenError, SessionOpenRequest, SessionSpec, Surface};

/// O lançador do servidor: o mesmo `ServerHost`, os mesmos fatos e o mesmo ambiente do runtime que
/// a abertura usa.
pub struct ServerLauncher { st: Arc<crate::routes::AppState>, host: tokio::sync::OnceCell<crate::session_open::server::ServerHost> }

impl ServerLauncher {
    pub fn new(st: Arc<crate::routes::AppState>) -> Self { Self { st, host: tokio::sync::OnceCell::new() } }

    async fn host(&self) -> &crate::session_open::server::ServerHost {
        self.host.get_or_init(|| crate::session_open::server::ServerHost::new(self.st.clone())).await
    }

}

/// O ambiente com que o runtime sobe o cano das sessões.
fn runtime_env(st: &crate::routes::AppState) -> AccountEnvironment {
    st.state.runtime.get().map_or_else(AccountEnvironment::capture, |runtime| runtime.codex_environment())
}

fn failed(detail: String) -> OpenError { OpenError::new(500, "erro_criacao_sessao", detail).because("prewarm_failed") }

/// `Launcher::plan` sobre um `ServerHost` que quem chama já tem (a abertura reusa o dela).
pub(crate) async fn plan_on(st: &crate::routes::AppState, host: &crate::session_open::server::ServerHost, request: &SessionOpenRequest, sid: &str)
    -> Result<Planned, OpenError> {
    use crate::session_open::open::OpenHost;
    let (facts_env, handle, asked, accounts) = (AccountEnvironment::from_map(host.env().clone()), tokio::runtime::Handle::current(), request.clone(), st.accounts.clone());
    let resolved = tokio::task::spawn_blocking(move || {
        let facts = crate::session_open::facts::LocalFacts::shared(facts_env, &accounts, handle);
        crate::session_open::resolve_open(&asked, &OpenCaller::Owner, &facts)
    }).await.unwrap_or_else(|_| Err(failed("a resolução da reserva não terminou".into())))?;
    // O que o pedido não disse (provedor e terminal padrão do servidor) também precisa caber.
    let spec = resolved.spec;
    if spec.provider != AgentProvider::Claude { return Err(unsupported("outro provedor")); }
    if spec.surface != Surface::Headless { return Err(unsupported("sessão com terminal")); }
    if matches!(spec.account, Account::Engine { .. }) { return Err(unsupported("motor")); }
    let mut spec = spec;
    spec.conversation = Some(sid.to_owned());
    let settings = crate::session_open::open::conversation_settings(host, &spec, sid, false).await?;
    let mut meta = crate::session_open::open::headless_sidecar(&spec, sid, resolved.previous_non_plan, settings.as_ref(), None);
    meta["name"] = json!(spec.name);
    meta["key"] = json!(spec.key);
    let env = runtime_env(st);
    let config_dir = spec.account.config_dir().map_or_else(|| env.claude_base.clone(), PathBuf::from);
    let account = crate::session_open::open::account_key(host, &spec, None)?;
    let (bridge, handle) = (host.bridge(), tokio::runtime::Handle::current());
    let (planned_spec, planned_meta, previous_non_plan) = (spec.clone(), meta, resolved.previous_non_plan);
    let launch = tokio::task::spawn_blocking(move || {
        let facts = crate::session_open::facts::LocalFacts::new(env.clone(), handle);
        crate::runtime::claude_launch::plan_for(&env, bridge.as_ref(), &planned_spec, &planned_meta, &facts)
    }).await.map_err(|_| failed("o comando da reserva não foi montado".into()))?
        .map_err(|e| failed(format!("o comando da reserva não foi montado: {}", e.code)))?;
    let fingerprint = fingerprint(&launch, &spec.cwd);
    Ok(Planned { session_id: sid.to_owned(), fingerprint, home: host.home().to_owned(), config_dir, account, launch, spec, previous_non_plan, settings })
}

impl Launcher for ServerLauncher {
    fn new_session_id(&self) -> String { crate::session_open::open::new_session_id() }

    fn plan<'a>(&'a self, request: &'a SessionOpenRequest, sid: &'a str) -> BoxFuture<'a, Result<Planned, OpenError>> {
        Box::pin(async move { plan_on(&self.st, self.host().await, request, sid).await })
    }

    fn spawn<'a>(&'a self, planned: &'a Planned, sidecar_dir: &'a Path) -> BoxFuture<'a, Result<Spawned, OpenError>> {
        Box::pin(async move {
            use crate::session_open::claude;
            use crate::session_open::open::OpenHost;
            let host = self.host().await;
            let spec = &planned.spec;
            let guard = prepare(host, spec).await?;
            if let Err(error) = claude::pretrust_async(claude::claude_json(host.terminal(), host.home(), spec.account.config_dir()), spec.cwd.clone(),
                host.terminal().windows).await {
                tracing::warn!(code = "prewarm_confiar_pasta", "{error}");
            }
            let (dir, config_dir) = (sidecar_dir.to_owned(), spec.account.config_dir().map(str::to_owned));
            let stamp = tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&dir)?;
                Ok::<_, std::io::Error>(crate::runtime::gateway::claude_config_stamp(config_dir.as_deref()))
            }).await.map_err(|_| failed("a pasta do cano não foi preparada".into()))?
                .map_err(|e| failed(format!("a pasta do cano não foi preparada: {:?}", e.kind())))?;
            let launch = process::LaunchSpec { provider: process::Provider::Claude, key: spec.key.clone(), cwd: spec.cwd.clone().into(),
                program: planned.launch.program.clone(), env: planned.launch.env.clone().into_iter().collect(), sidecar_dir: sidecar_dir.to_owned() };
            let cano = crate::runtime::gateway::spawn_unregistered(&launch, stamp).await
                .map_err(|e| OpenError::new(503, "erro_prewarm_nao_subiu", format!("o processo da reserva não subiu: {}", e.code())))?;
            Ok(Spawned { cano, guard })
        })
    }
}

/// O começo da abertura para a reserva: o modelo de motor sai do `settings.json` (a reserva nasceria nele)
/// e a conta é preparada como na abertura (login, guarda, reconciliação no processo); os avisos vão ao log.
pub(super) async fn prepare(host: &dyn crate::session_open::open::OpenHost, spec: &SessionSpec)
    -> Result<Option<crate::accounts::AccountGuard>, OpenError> {
    for warning in crate::session_open::claude::drop_foreign_model(host.home(), spec.account.config_dir()) {
        tracing::warn!(code = "prewarm_aviso", "{warning}");
    }
    let (guard, warnings) = crate::session_open::open::prepare_account(host, spec, None).await?;
    for warning in warnings { tracing::warn!(code = "prewarm_aviso", "{warning}"); }
    Ok(guard)
}
