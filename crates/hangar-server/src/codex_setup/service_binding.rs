//! Os consumidores compartilham as tarefas e o encerramento da mesma integração.
use super::service::Service;
use crate::{accounts::runtime::AccountRuntime, config_sync, routes::AppState};
use std::sync::Arc;

impl AppState {
    pub(crate) fn initialize_codex_setup(&self) {
        if self.codex_setup_service().is_err() {
            tracing::warn!(code="codex_setup_unavailable", "integração Codex indisponível; as demais rotas continuam disponíveis");
        }
    }

    pub fn codex_setup_service(&self) -> Result<Arc<Service>, String> {
        self.codex_setup.get_or_init(|| {
            let context = config_sync::http::context(self);
            let service = Service::new(
                self.accounts.clone(),
                config_sync::runtime::RuntimeConfig::from_state(self)?,
                context.roots.hangar.into(),
                self.side.runtime.get().map(|runtime| runtime.clone() as Arc<dyn AccountRuntime>),
            );
            let preparation: Arc<dyn crate::accounts::preparation::CodexSetup> = service.clone();
            *self.accounts.codex_setup.lock().unwrap_or_else(|error| error.into_inner()) = Some(Arc::downgrade(&preparation));
            Ok(service)
        }).clone()
    }
}

/// Só com o servidor pronto.
pub(crate) async fn maintain(state: Arc<AppState>) {
    state.startup.clone().wait().await;
    let (Ok(service), Ok(bridge)) = (state.codex_setup_service(), crate::accounts::http::bridge(&state)) else {
        tracing::warn!(code = "codex_maintenance_unavailable", "manutenção do Codex não começou");
        return;
    };
    super::maintenance::run(service, bridge).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{accounts::{AccountService, environment::AccountEnvironment}, auth::TrustedHosts, config::Config};
    use axum::{body::Body, extract::ConnectInfo, http::{Request, StatusCode}};
    use tower::ServiceExt;

    #[tokio::test]
    async fn invalid_runtime_setting_keeps_health_and_preserves_setup_error() {
        for setting in ["CP_FINISH_MIN_SECONDS", "CP_STALL_SECONDS", "CP_AUTOMATIONS"] {
            let home = tempfile::tempdir().unwrap();
            let address = "127.0.0.1:0".parse().unwrap();
            let mut state = AppState::new(Config {
                listen: address, internal_secret: "fixture-internal".into(),
                auth_token: "fixture-owner".into(), log_path: None, trusted: TrustedHosts::parse("127.0.0.1"),
            });
            state.accounts = AccountService::new(AccountEnvironment::from_map([
                ("HOME".into(), home.path().display().to_string()),
                ("USERPROFILE".into(), home.path().display().to_string()),
                (setting.into(), "invalid".into()),
            ].into()));
            state.initialize_codex_setup();
            assert!(matches!(state.codex_setup.get(), Some(Err(_))));
            assert!(state.codex_setup_service().is_err());
            assert!(crate::accounts::http::bridge(&state).is_err());
            let response = crate::routes::router(Arc::new(state)).oneshot(
                Request::builder().uri("/__hangar_server/health")
                    .extension(ConnectInfo(address)).body(Body::empty()).unwrap()
            ).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{setting}");
        }
    }
}
