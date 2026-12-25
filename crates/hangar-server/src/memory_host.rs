//! Liga a memória, o Sonho e as chaves de API às sessões, contas, ajustes e cofre deste servidor.
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::HeaderMap;
use futures_util::future::BoxFuture;
use hangar_api::chat::ChatEvent;
use hangar_api::session::SessionRow;
use hangar_transcript::InternalInfo;
use serde_json::{Map, Value};

use crate::config_sync::runtime::RuntimeConfig;
use crate::dictation::{self, context::Context, model::OrganizationConfig, rename_suggestion};
use crate::mcp::identity::{self, Local, Origin};
use hangar_memory_service::host::{AgentSession, Host, MemoryState, SessionRecord, Transfer, VaultEntry, Writer, WriterCall, WriterConfig};
use crate::routes::AppState;
use crate::vault;

impl AppState {
    /// Montado a cada uso: os testes trocam campos do `AppState` depois de criá-lo.
    pub(crate) fn memory_state(self: &Arc<Self>) -> Arc<MemoryState> {
        let services = self.memory.clone();
        Arc::new(MemoryState {
            hangar_dir: self.hangar_dir.clone(),
            env: self.accounts.env.clone(),
            list_home: self.list.env().dirs.as_ref().map(|dirs| dirs.home.clone()),
            edge: self.edge(),
            diag: self.diag.clone(),
            peers: self.peers.clone(),
            connect_devices: self.connect_devices.clone(),
            connect_supervisor: self.connect_supervisor.clone(),
            guest_connect: self.share.as_ref().and_then(|share| share.connect.clone()),
            host: Arc::new(ServerHost(self.clone())),
            recall: services.recall,
            memory_sync: services.memory_sync,
            team_locks: services.team_locks,
            team_transport: services.team_transport,
            embeddings: services.embeddings,
        })
    }
}

/// O servidor visto pela memória.
struct ServerHost(Arc<AppState>);

impl ServerHost {
    fn config(&self) -> Result<RuntimeConfig, String> {
        RuntimeConfig::from_state(&self.0)
    }

    fn writer(&self, context: Context) -> Box<dyn Writer> {
        Box::new(ServerWriter { st: self.0.clone(), context })
    }
}

impl Host for ServerHost {
    fn ready(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.startup.wait())
    }

    fn server_id(&self) -> String {
        self.0.current_server_id()
    }

    fn report_hidden(&self, code: &str, detail: &str) {
        crate::problem_gate::report_hidden(&self.0.diag, "", code, Some(detail), None);
    }

    fn sessions(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>> {
        Box::pin(async move { self.0.list.discover(None).await.ok() })
    }

    fn fresh_session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, ()>> {
        Box::pin(async move { self.0.list.fresh_session(name).await.map(|found| found.map(|(row, _)| row)).map_err(drop) })
    }

    fn session_key<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, Option<String>> {
        Box::pin(crate::session_description::index::row_key(&self.0.list.env().mux, row))
    }

    fn other_terminal<'a>(&'a self, row: &'a SessionRow) -> Option<BoxFuture<'a, Option<InternalInfo>>> {
        if !crate::list::facts::is_other(&row.provider, row.headless) {
            return None;
        }
        Some(Box::pin(async move { self.0.state.runtime.get()?.other_info(&row.name).await }))
    }

    fn session_life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(crate::login_guests::gate::fresh_session_life(&self.0, name))
    }

    fn guest_opening(&self, name: &str) -> bool {
        self.0.login_guests.opening_owner(name).is_some()
    }

    fn agent_session<'a>(&'a self, headers: &'a HeaderMap) -> BoxFuture<'a, Option<AgentSession>> {
        Box::pin(async move {
            let env = self.0.list.env();
            let local = Local { home: &env.dirs.as_ref()?.home, mux: &env.mux };
            let (name, origin) = identity::resolve(headers, &local, &self.0.cfg.internal_secret).await.ok()?;
            matches!(origin, Origin::Key | Origin::Pane).then(|| AgentSession { name, by_key: matches!(origin, Origin::Key) })
        })
    }

    fn bench_session(&self, home: &Path, name: &str) -> std::io::Result<bool> {
        bench_session(home, name)
    }

    fn session_transfer(&self, home: &Path, row: &SessionRow) -> Result<Option<Transfer>, String> {
        let record = crate::list::local_transfers::session_record(home, row)?;
        Ok(record.map(|record| Transfer { id: record.id, phase: record.phase }))
    }

    fn session_record(&self, home: &Path, key: &str) -> std::io::Result<Option<SessionRecord>> {
        let spec = crate::session_open::record::read(home, key)?;
        Ok(spec.map(|spec| SessionRecord {
            provider: spec.provider.name().to_owned(),
            read_only: spec.read_only,
            created_at: spec.created_at,
            key: spec.key,
        }))
    }

    fn published_history(&self, home: &Path, name: &str, info: &InternalInfo) -> std::io::Result<Option<Vec<ChatEvent>>> {
        crate::speech::history::transfer_history::published_history(home, name, info, usize::MAX)
    }

    fn scheduled_prompts(&self) -> Option<Vec<String>> {
        self.0.scheduled_tasks.published().map(|tasks| tasks.iter().map(|task| task.input.prompt.clone()).collect())
    }

    fn search_index(&self) -> PathBuf {
        self.0.search.path().to_owned()
    }

    fn internal_paths(&self) -> HashSet<String> {
        self.0.search.internal_paths()
    }

    fn internal_prefixes(&self) -> Vec<String> {
        crate::search::internal_prefixes()
    }

    fn runtime_config(&self) -> Result<Map<String, Value>, String> {
        self.config()?.read_strict().map_err(|error| error.message)
    }

    fn runtime_config_or_empty(&self) -> Option<Map<String, Value>> {
        Some(self.config().ok()?.read())
    }

    fn apply_runtime_config(&self, changes: &Map<String, Value>, remove: &BTreeSet<String>) -> Result<(), String> {
        self.config()?.apply_from_api_keys(changes, remove).map(drop).map_err(|error| error.message)
    }

    fn vault_entry<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<VaultEntry>> {
        Box::pin(async move {
            let dir = &self.0.hangar_dir;
            if !matches!(vault::config::placement(dir), Ok(vault::config::Placement::Owner)) {
                return None;
            }
            let locked = self.0.vault.locked_entry(dir, name).await.ok()?;
            if !matches!(locked.entry.policy, vault::Policy::Free) {
                return None;
            }
            Some(VaultEntry {
                id: locked.entry.id.clone(),
                updated_at: locked.entry.updated_at,
                password: locked.entry.password.clone(),
                lease: Box::new(locked),
            })
        })
    }

    fn claude_command(&self) -> Option<tokio::process::Command> {
        self.0.accounts.claude_command()
    }

    fn has_cli(&self, provider: &str) -> bool {
        match provider {
            "claude" => self.0.accounts.claude_command().is_some(),
            "codex" => self.0.accounts.codex_command().is_some(),
            _ => false,
        }
    }

    fn account_homes(&self, provider: &str) -> Vec<PathBuf> {
        let accounts = &self.0.accounts;
        match provider {
            "claude" => accounts.claude_accounts().unwrap_or_default().into_iter().map(|(_, account)| account.home).collect(),
            "codex" => accounts.visible_codex_accounts().unwrap_or_default().into_iter().map(|account| account.home).collect(),
            _ => Vec::new(),
        }
    }

    fn quotas(&self, cached: bool) -> BoxFuture<'_, Option<Value>> {
        Box::pin(async move {
            let bridge = if cached { None } else { crate::accounts::http::bridge(&self.0).ok() };
            self.0.accounts.quotas(bridge, false, cached).await.ok()
        })
    }

    fn claude_models(&self) -> Vec<Value> {
        self.0.dictation_models.last_claude(&self.0.accounts)
    }

    fn background_slot(&self) -> Option<tokio::sync::SemaphorePermit<'static>> {
        rename_suggestion::BACKGROUND_LIGHT_SLOTS.try_acquire().ok()
    }

    fn writer_config(&self) -> BoxFuture<'_, Result<WriterConfig, ()>> {
        Box::pin(async move { dictation::routes::configuration(&self.0).await.map(from_organization) })
    }

    fn account_writer(&self, provider: &str, home: &Path) -> Result<Box<dyn Writer>, &'static str> {
        Ok(self.writer(dictation::context::account(provider, home, &self.0.accounts.env)?))
    }

    fn session_writer(&self, row: &SessionRow) -> Result<Box<dyn Writer>, &'static str> {
        let request = dictation::model::OrganizationRequest {
            session: Some(row.name.clone()),
            harness_allowed: true,
            ..Default::default()
        };
        Ok(self.writer(dictation::target::for_row(&self.0, row, &request)?))
    }

    fn external_prompt<'a>(&'a self, config: &'a WriterConfig, system_prompt: &'a str, input: &'a str, timeout: Duration)
        -> BoxFuture<'a, Result<String, &'static str>> {
        Box::pin(async move {
            dictation::service::run_external_prompt(&self.0, &to_organization(config), system_prompt, input, timeout).await
        })
    }
}

fn bench_session(home: &Path, name: &str) -> std::io::Result<bool> {
    crate::session_write::relaunch::bench_env_checked(home, name).map(|bench| bench.is_some())
}

/// A conta do ditado que anota a memória.
struct ServerWriter {
    st: Arc<AppState>,
    context: Context,
}

impl Writer for ServerWriter {
    fn provider(&self) -> &str {
        &self.context.provider
    }

    fn models(&self) -> BoxFuture<'_, Result<Vec<Value>, &'static str>> {
        Box::pin(async move {
            let st = &self.st;
            st.dictation_models.get_context(&st.accounts, &st.dictation_slots, &self.context, false).await.map(|(models, _)| models)
        })
    }

    fn default_model<'a>(&'a self, config: &'a WriterConfig) -> BoxFuture<'a, Result<String, &'static str>> {
        Box::pin(async move { rename_suggestion::harness_model(&self.st, &to_organization(config), &self.context).await })
    }

    fn run<'a>(&'a self, call: WriterCall<'a>) -> BoxFuture<'a, Result<String, &'static str>> {
        Box::pin(dictation::harness::run_prompt(
            &self.st, &self.context, call.model, call.effort, call.system_prompt, call.input, call.timeout,
        ))
    }
}

fn from_organization(config: OrganizationConfig) -> WriterConfig {
    WriterConfig {
        llm_base_url: config.llm_base_url,
        llm_api_key: config.llm_api_key,
        llm_model: config.llm_model,
        llm_reasoning_effort: config.llm_reasoning_effort,
        claude_model: config.dictation_claude_model,
        codex_model: config.dictation_codex_model,
    }
}

/// Só os campos que a chamada à API e a escolha do modelo leem.
fn to_organization(config: &WriterConfig) -> OrganizationConfig {
    OrganizationConfig {
        dictation_claude_model: config.claude_model.clone(),
        dictation_codex_model: config.codex_model.clone(),
        llm_base_url: config.llm_base_url.clone(),
        llm_api_key: config.llm_api_key.clone(),
        llm_model: config.llm_model.clone(),
        llm_reasoning_effort: config.llm_reasoning_effort.clone(),
        ..Default::default()
    }
}

#[cfg(test)]
mod api_keys;
#[cfg(test)]
mod tests;
