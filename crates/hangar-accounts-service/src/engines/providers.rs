//! O catálogo HTTP e a abertura compartilham descoberta, logins e preferência do provedor.
use crate::{
    accounts::{AccountService, claude_auth::token_signature, environment::Account},
    provider_discovery::Providers,
};
use hangar_session_open_policy::{AgentProvider, Login, OpenError, ProviderCatalog};
use serde_json::{Value, json};

pub struct Snapshot {
    pub probes: Providers,
    pub selection: ProviderCatalog,
    /// O agente da tarefa agendada que não diz qual; `None` = só há os que podem cobrar por chave.
    pub task: Option<AgentProvider>,
}
impl Snapshot {
    pub fn from_states(probes: Providers, claude: &[(Value, Login)], engines: bool, codex: &[Value], remembered: Option<String>) -> Self {
        let available: Vec<AgentProvider> = AgentProvider::ALL.into_iter()
            .filter(|provider| probes.get(provider.name()).is_some_and(|probe|probe.available))
            .collect();
        let task = hangar_session_open_policy::task_provider(&available,
            &claude.iter().map(|(_,login)|*login).collect::<Vec<_>>(), &codex.iter().map(codex_login).collect::<Vec<_>>());
        let logins: Vec<Option<bool>> = claude.iter().map(|(state,_)|state["loggedIn"].as_bool()).collect();
        let states: Vec<String> = codex.iter().map(|state|state["status"].as_str().unwrap_or("unavailable").to_owned()).collect();
        let selection = hangar_session_open_policy::provider_catalog(available,&logins,engines,&states,remembered);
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

fn claude_login(state: &Value) -> Login {
    match state["loggedIn"].as_bool() {
        None => Login::Unknown,
        Some(false) => Login::SignedOut,
        Some(true) if state["by_key"] == true => Login::ApiKey,
        Some(true) => Login::Subscription,
    }
}
/// O login com que a sessão da conta roda.
pub async fn read_claude_login(service: &AccountService, account: &Account) -> (Value, Login) {
    let state = service.read_claude_auth(account).await;
    // A consulta do login roda sem as `ANTHROPIC_*` do servidor, mas a sessão herda a chave.
    let inherited = service.env.base.get("ANTHROPIC_API_KEY").is_some_and(|key| !key.is_empty());
    let login = match claude_login(&state) {
        _ if inherited => Login::ApiKey,
        // CLI que não respondeu: o token gravado ainda diz que é assinatura.
        Login::Unknown if token_signature(&account.home, false).ok().flatten().is_some() => Login::Subscription,
        login => login,
    };
    (state, login)
}
/// Login do Codex que não se leu conta como chave: na dúvida, o dono decide.
pub fn codex_login(auth: &Value) -> Login {
    match auth["method"].as_str() {
        Some("oauth") => Login::Subscription,
        Some("none") if auth["by_key"] != true => Login::SignedOut,
        _ => Login::ApiKey,
    }
}

pub async fn read(service: &AccountService) -> Result<Snapshot,OpenError> {
    let probes = crate::provider_discovery::providers(&service.env).await
        .map_err(|error|OpenError::new(503,"erro_provedores_indisponiveis",error))?;
    let available = |name:&str| probes.get(name).is_some_and(|probe|probe.available);
    let mut logins = Vec::new();
    if available("claude") {
        match service.claude_accounts() {
            Ok(mut accounts) => {
                accounts.sort_by_key(|(_,account)|!account.is_default);
                // Todas de uma vez: a abertura de sessão sem provedor espera por esta leitura, e em janelas ela
                // somaria o tempo da CLI mais lenta de cada janela.
                logins = futures_util::future::join_all(accounts.iter().map(|(_,account)|read_claude_login(service,account))).await;
            }
            Err(error) => tracing::warn!(code=error.code,"catálogo de provedores: login Claude ilegível"),
        }
    }
    let codex = if available("codex") {
        let mut accounts = service.visible_codex_accounts()
            .map_err(|error|OpenError::new(error.status,error.code,error.message).with_params(error.params))?;
        accounts.sort_by_key(|account|!account.is_default);
        futures_util::future::join_all(accounts.iter().map(|account|service.read_codex_auth_fast(account))).await
    } else { Vec::new() };
    let runtime = hangar_core::account_env::runtime_config(&service.env);
    let remembered = runtime["last_session_provider"].as_str().map(str::to_owned);
    Ok(Snapshot::from_states(probes,&logins,!super::store::state(&service.env).0.is_empty(),&codex,remembered))
}
