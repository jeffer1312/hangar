//! O que a configuração compartilhada precisa do estado do servidor.
use super::{after::{Actions, BridgeReport, Step}, runtime::{RuntimeConfig, SettingsSource}};
use crate::{accounts::environment::AccountEnvironment, machine_peers::dotenv::SettingsSnapshot, routes::AppState};
use std::sync::Arc;

impl SettingsSource for AppState {
    fn account_env(&self) -> &AccountEnvironment { &self.accounts.env }
    fn settings(&self) -> Result<Arc<SettingsSnapshot>, String> { self.settings_snapshot() }
}

/// Os arquivos com que o CLI acha o plugin e a ponte desta máquina.
pub async fn publish_plugin(state: Arc<AppState>) {
    let config = RuntimeConfig::from_state(&state);
    super::plugin_publish::publish_logged(state.accounts.env.home.clone(), state.cfg.listen.port(), state.cfg.auth_token.clone(),
        state.harness_probe.clone(), config).await;
}

pub(super) struct NativeActions {
    pub state: Arc<AppState>,
    pub repo: std::path::PathBuf,
}

impl Actions for NativeActions {
    fn bridge(&self) -> Step<'_, BridgeReport> {
        let env = self.state.accounts.env.clone();
        let repo = self.repo.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || crate::harness_setup::skills::rebuild_report(&env, &repo, false))
                .await.map_err(|_| "falha ao reconstruir os espelhos de skills".to_owned())
        })
    }

    fn hook(&self, name: &'static str) -> Step<'_> {
        let accounts = self.state.accounts.clone();
        let repo = self.repo.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || crate::harness_setup::hooks::sync_installer(&accounts, &repo, name))
                .await.map_err(|_| "falha ao instalar os hooks do Hangar".to_owned())?
                .map_err(|errors| errors.join("\n"))
        })
    }

    fn codex(&self) -> Step<'_> {
        Box::pin(async {
            self.state.codex_setup_service()?.start("config_sync", true).await
        })
    }
}
