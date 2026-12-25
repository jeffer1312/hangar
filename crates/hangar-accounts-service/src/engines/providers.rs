//! O catálogo HTTP e a abertura compartilham descoberta, logins e preferência do provedor.
use crate::{
    accounts::AccountService,
    provider_discovery::Providers,
};
use hangar_session_open_policy::{AgentProvider, OpenError, ProviderCatalog};
use serde_json::{Value, json};

pub struct Snapshot {
    pub probes: Providers,
    pub selection: ProviderCatalog,
    /// O agente da tarefa agendada que não diz qual; `None` = só há os que podem cobrar por chave.
    pub task: Option<AgentProvider>,
}
impl Snapshot {
    pub fn from_states(probes: Providers, logins: &[Option<bool>], engines: bool,
        codex: &[String], codex_by_key: bool, remembered: Option<String>) -> Self {
        let available = AgentProvider::ALL.into_iter()
            .filter(|provider| probes.get(provider.name()).is_some_and(|probe|probe.available))
            .collect();
        let selection = hangar_session_open_policy::provider_catalog(available,logins,engines,codex,remembered);
        let task = hangar_session_open_policy::task_provider(&selection)
            .filter(|provider| *provider != AgentProvider::Codex || !codex_by_key);
        Self { probes, selection, task }
    }
    pub fn response(&self) -> Value {
        let chosen = hangar_session_open_policy::choose_provider(&self.selection);
        let task = self.task.map(AgentProvider::name);
        Value::Object(self.probes.iter().map(|(name,probe)| (name.clone(),json!({
            "disponivel":probe.available,"motivo":probe.reason,"default":name==chosen.name(),
            "task_default":Some(name.as_str())==task,
        }))).collect())
    }
}

/// Conta Codex que entrou por chave de API. Login que não se leu conta como chave.
pub fn codex_by_key(auth: &Value) -> bool { !matches!(auth["method"].as_str(), Some("oauth" | "none")) }

pub async fn read(service: &AccountService) -> Result<Snapshot,OpenError> {
    let probes = crate::provider_discovery::providers(&service.env).await
        .map_err(|error|OpenError::new(503,"erro_provedores_indisponiveis",error))?;
    let available = |name:&str| probes.get(name).is_some_and(|probe|probe.available);
    let mut logins = Vec::new();
    if available("claude") {
        match service.claude_accounts() {
            Ok(accounts) => {
                // Todas de uma vez: a abertura de sessão sem provedor espera por esta leitura, e em janelas ela
                // somaria o tempo da CLI mais lenta de cada janela.
                logins = futures_util::future::join_all(accounts.iter().map(|(_,account)|service.read_claude_auth(account))).await
                    .into_iter().map(|state|state["loggedIn"].as_bool()).collect();
            }
            Err(error) => tracing::warn!(code=error.code,"catálogo de provedores: login Claude ilegível"),
        }
    }
    let codex = if available("codex") {
        let accounts = service.visible_codex_accounts()
            .map_err(|error|OpenError::new(error.status,error.code,error.message).with_params(error.params))?;
        futures_util::future::join_all(accounts.iter().map(|account|service.read_codex_auth_fast(account))).await
    } else { Vec::new() };
    let by_key = codex.iter().any(codex_by_key);
    let codex: Vec<String> = codex.iter().map(|state|state["status"].as_str().unwrap_or("unavailable").to_owned()).collect();
    let runtime = hangar_core::account_env::runtime_config(&service.env);
    let remembered = runtime["last_session_provider"].as_str().map(str::to_owned);
    Ok(Snapshot::from_states(probes,&logins,!super::store::state(&service.env).0.is_empty(),&codex,by_key,remembered))
}
