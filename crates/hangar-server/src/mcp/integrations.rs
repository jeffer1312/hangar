//! Tools MCP das integrações externas (`integrations_list`, `integration_tools`, `integration_call`
//! e ferramentas fixadas `int__<id>__<tool>`), com guarda de sessão compartilhada, filtro por
//! projeto, aprovações com cancelamento, ramo de voz e envelope de conteúdo externo.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::http::HeaderMap;
use hangar_integrations::{
    ApprovalError, ApprovalResolution, ClientError, DiscoveredTool, IntegrationConfig,
    IntegrationSecrets, IntegrationStatus, MAX_REASON_CHARS, McpCallOutput, OpenApprovalRequest, RegistryError, SecretKeyError,
    SecretStoreError, ToolAccess, ToolsCache, classify_tool_access, compute_status,
    config_fingerprint, format_arguments_preview, format_origin, guard::wrap_external_result,
    truncate_preview_chars,
};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::identity::{self, Local, Origin};
use super::shared_guard;
use crate::integrations::remote::{self, Owner};
use crate::routes::AppState;

const MAX_MCP_TOOL_NAME_BYTES: usize = 64;
const LIST_TOOLS_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(3);
const UPSTREAM_REASON_CHARS: usize = 500;

/// Mapeamento em memória `(nome_mcp -> (integration_id, original_tool_name))` para rotear `int__*`.
#[derive(Default)]
pub(super) struct PinnedToolIndex {
    map: Mutex<HashMap<String, (String, String)>>,
}

impl PinnedToolIndex {
    pub fn replace_for_integration(&self, integration_id: &str, pairs: &[(String, String)]) {
        let mut guard = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        guard.retain(|_, (id, _)| id != integration_id);
        for (mcp_name, original_tool) in pairs {
            guard.insert(
                mcp_name.clone(),
                (integration_id.to_owned(), original_tool.clone()),
            );
        }
    }

    pub fn get(&self, mcp_name: &str) -> Option<(String, String)> {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(mcp_name)
            .cloned()
    }
}

#[derive(Deserialize)]
pub(super) struct IntegrationsListArgs {
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct IntegrationToolsArgs {
    pub integration: String,
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct IntegrationCallArgs {
    pub integration: String,
    pub tool: String,
    #[serde(default)]
    pub arguments: Option<Value>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub confirmed: Option<bool>,
    #[serde(default)]
    pub session: Option<String>,
}

fn dict_result(value: Value) -> CallToolResult {
    let mut result = CallToolResult::success(vec![ContentBlock::text(
        serde_json::to_string_pretty(&value).unwrap_or_default(),
    )]);
    result.structured_content = Some(value);
    result
}

fn local_home(st: &AppState) -> PathBuf {
    st.list
        .env()
        .dirs
        .as_ref()
        .map(|d| d.home.clone())
        .or_else(std::env::home_dir)
        .unwrap_or_default()
}

async fn resolve_caller(st: &AppState, headers: &HeaderMap) -> Result<(String, Origin), String> {
    let home = local_home(st);
    let local = Local {
        home: &home,
        mux: &st.list.env().mux,
    };
    identity::resolve(headers, &local, &st.cfg.internal_secret)
        .await
        .map_err(|e| format!("sessao_desconhecida: {e}"))
}

/// Sessões normais agem sempre como elas mesmas; só a voz pode indicar `session` explícita.
fn resolve_target_session<'a>(
    origin: Origin,
    caller_name: &'a str,
    explicit_session: Option<&'a str>,
) -> Option<&'a str> {
    if origin == Origin::Voice {
        explicit_session.map(str::trim).filter(|s| !s.is_empty())
    } else {
        Some(caller_name)
    }
}

/// Normaliza componentes léxicos (`./` e `../`) sem depender do caminho existir no disco.
pub(super) fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = out
                    .components()
                    .next_back()
                    .is_some_and(|c| matches!(c, Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !out.has_root() {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

pub(super) fn path_matches_project(raw_session_path: &str, project_entry: &str) -> bool {
    let session_trimmed = raw_session_path.trim();
    let project_trimmed = project_entry.trim();
    if session_trimmed.is_empty() || project_trimmed.is_empty() {
        return false;
    }
    if hangar_projects::slug(session_trimmed) == project_trimmed {
        return true;
    }
    // Só o nome da pasta (o projeto da cópia vinda de outra máquina, `sync::import`): casa a pasta da sessão, nunca
    // um ancestral dela, que abriria a integração a todo repositório dentro de uma pasta de mesmo nome.
    if !project_trimmed.contains(['/', '\\']) && last_folder(session_trimmed).is_some_and(|folder| folder_is(folder, project_trimmed)) {
        return true;
    }
    let norm_session = normalize_path(Path::new(session_trimmed));
    if norm_session
        .ancestors()
        .filter(|ancestor| ancestor.file_name().is_some())
        .any(|ancestor| hangar_projects::slug(&ancestor.to_string_lossy()) == project_trimmed)
    {
        return true;
    }
    let norm_project = normalize_path(Path::new(project_trimmed));
    // Em Rust `Path::starts_with("")` é true: nunca deixe projeto vazio/`.` casar qualquer pasta.
    if norm_project.as_os_str().is_empty() || norm_session.as_os_str().is_empty() {
        return false;
    }
    norm_session.starts_with(&norm_project)
}

pub(super) fn paths_match_projects(session_paths: &[String], projects: &[String]) -> bool {
    session_paths
        .iter()
        .any(|path| projects.iter().any(|project| path_matches_project(path, project)))
}

/// A última pasta de um caminho de qualquer sistema (`/` ou `\`), com `..` resolvido.
fn last_folder(path: &str) -> Option<&str> {
    let mut stack = Vec::new();
    for part in path.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".") {
        if part == ".." {
            stack.pop();
        } else {
            stack.push(part);
        }
    }
    stack.pop()
}

/// A pasta da sessão tem o nome `name`, como está ou como o slug a escreve.
fn folder_is(folder: &str, name: &str) -> bool {
    folder == name || hangar_projects::slug_label(folder) == name
}

/// Caminhos de uma máquina contra projetos de outra: a casa muda (`/home/a/hangar` e `C:\code\hangar`), então o
/// projeto gravado como caminho casa também pela última pasta dos dois lados, e o slug pela pasta sem o hash.
pub(crate) fn peer_paths_match_projects(paths: &[String], projects: &[String]) -> bool {
    paths_match_projects(paths, projects)
        || projects
            .iter()
            .filter_map(|project| hangar_projects::slug_folder(project.trim()).or_else(|| last_folder(project.trim())))
            .any(|name| paths.iter().any(|path| last_folder(path.trim()).is_some_and(|folder| folder_is(folder, name))))
}

async fn resolve_session_paths(st: &AppState, session_name: &str) -> Result<Vec<String>, String> {
    let snapshot = st.list.snapshot().await.map_err(|_| {
        "integration_project_denied: não foi possível consultar os caminhos da sessão".to_owned()
    })?;
    let Some(row) = snapshot.rows.iter().find(|r| r.name == session_name) else {
        return Ok(Vec::new());
    };
    let mut paths = Vec::new();
    if let Some(cwd) = row.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        paths.push(cwd.to_owned());
    }
    if let Some(git_cwd) = row.git_cwd.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && !paths.iter().any(|p| p == git_cwd)
    {
        paths.push(git_cwd.to_owned());
    }
    Ok(paths)
}

async fn ensure_project_allowed(
    st: &AppState,
    config: &IntegrationConfig,
    target_session: Option<&str>,
) -> Result<(), SendError> {
    if config.projects.is_empty() {
        return Ok(());
    }
    let Some(session_name) = target_session.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(SendError::Stale(format!(
            "integration_project_denied: a integração '{}' é restrita por projeto e exige uma sessão elegível",
            config.id
        )));
    };
    let paths = resolve_session_paths(st, session_name).await?;
    if paths_match_projects(&paths, &config.projects) {
        Ok(())
    } else {
        Err(SendError::Stale(format!(
            "integration_project_denied: a sessão '{session_name}' não pertence aos projetos permitidos pela integração '{}'",
            config.id
        )))
    }
}

pub(crate) fn load_integration(st: &AppState, id: &str) -> Result<IntegrationConfig, SendError> {
    match st.integrations.registry.get(id) {
        Ok(Some(cfg)) => Ok(cfg),
        Ok(None) => Err(SendError::Stale(format!(
            "integration_not_found: integração '{id}' não encontrada"
        ))),
        Err(err @ (RegistryError::Io(_) | RegistryError::Corrupted(_) | RegistryError::Unreadable { .. })) => {
            Err(SendError::Unavailable(map_registry_error(err)))
        }
        Err(err @ RegistryError::NotFound(_)) => Err(SendError::Stale(map_registry_error(err))),
        Err(err) => Err(SendError::Other(map_registry_error(err))),
    }
}

/// Por que uma chamada não foi admitida ou enviada. O Aprovar do cartão do Assistente responde diferente a cada
/// uma; para os outros chamadores vale só o texto (`String::from`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SendError {
    /// A integração não aceita mais a chamada como foi admitida: removida, desligada, destino ou autenticação
    /// trocados, restrita a projeto ou em Somente leitura. Nada saiu.
    Stale(String),
    /// O registro de integrações não se leu. Nada saiu.
    Unavailable(String),
    /// O resto (autenticação, compartilhamento, rede, recusa do servidor externo).
    Other(String),
}

impl SendError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Stale(reason) | Self::Unavailable(reason) | Self::Other(reason) => reason,
        }
    }
}

impl From<String> for SendError {
    fn from(reason: String) -> Self {
        Self::Other(reason)
    }
}

impl From<SendError> for String {
    fn from(error: SendError) -> Self {
        match error {
            SendError::Stale(reason) | SendError::Unavailable(reason) | SendError::Other(reason) => reason,
        }
    }
}

/// Sessão de outra máquina do dono numa chamada repassada (C1): a dona confere repasse e projeto com estes dados.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct PeerCaller {
    pub server_id: String,
    pub session: String,
    #[serde(default)]
    pub project_paths: Vec<String>,
    #[serde(default)]
    pub origin: PeerOrigin,
    /// A voz de lá já ouviu o sim falado do dono para esta chamada: a escrita dispensa o cartão daqui.
    #[serde(default)]
    pub voice_confirmed: bool,
    /// A sessão está no modo noite da máquina dela, que é o que vale para ela.
    #[serde(default)]
    pub night: bool,
}

/// Quem pediu na outra máquina. O Assistente segue só lendo; a voz de lá escreve com o sim falado de lá ou pelo
/// cartão daqui.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PeerOrigin {
    #[default]
    Session,
    Assistant,
    Voice,
}

/// De onde vem a chamada, para as conferências de compartilhamento e projeto.
#[derive(Clone, Copy)]
pub(crate) enum Scope<'a> {
    /// Sessão desta máquina; `None` para a voz sem sessão e o Assistente.
    Local(Option<&'a str>),
    /// A trava de sessão compartilhada já rodou na máquina que chama.
    Peer(&'a PeerCaller),
}

impl<'a> Scope<'a> {
    fn local_session(self) -> Option<&'a str> {
        match self {
            Self::Local(session) => session,
            Self::Peer(_) => None,
        }
    }
}

/// Quem pediu a chamada.
#[derive(Clone, Copy)]
pub(crate) enum Caller<'a> {
    /// Sessão, voz ou Assistente desta máquina.
    Local {
        server_id: &'a str,
        headers: &'a HeaderMap,
        name: &'a str,
        origin: Origin,
        session: Option<&'a str>,
    },
    /// `awaiting` avisa quando o cartão abre (`true`) e quando ele é respondido (`false`).
    Peer {
        caller: &'a PeerCaller,
        awaiting: &'a (dyn Fn(bool) + Send + Sync),
    },
}

impl<'a> Caller<'a> {
    fn scope(self) -> Scope<'a> {
        match self {
            Self::Local { session, .. } => Scope::Local(session),
            Self::Peer { caller, .. } => Scope::Peer(caller),
        }
    }

    fn origin(self) -> Option<Origin> {
        match self {
            Self::Local { origin, .. } => Some(origin),
            Self::Peer { caller, .. } => (caller.origin == PeerOrigin::Assistant).then_some(Origin::Assistant),
        }
    }
}

/// Repasse e projeto de uma chamada de outra máquina, conferidos só aqui, na dona.
pub(crate) fn ensure_peer_allowed(config: &IntegrationConfig, caller: &PeerCaller) -> Result<(), SendError> {
    if !config.share.includes(&caller.server_id) {
        return Err(SendError::Stale(format!(
            "integration_not_shared: a integração '{}' não está disponível para a máquina '{}'",
            config.id, caller.server_id
        )));
    }
    if !config.projects.is_empty() && !peer_paths_match_projects(&caller.project_paths, &config.projects) {
        return Err(SendError::Stale(format!(
            "integration_project_denied: a sessão '{}' de '{}' não pertence aos projetos permitidos pela integração '{}'",
            caller.session, caller.server_id, config.id
        )));
    }
    Ok(())
}

async fn ensure_scope_allowed(st: &AppState, config: &IntegrationConfig, scope: Scope<'_>) -> Result<(), SendError> {
    match scope {
        Scope::Local(session) => ensure_project_allowed(st, config, session).await,
        Scope::Peer(caller) => ensure_peer_allowed(config, caller),
    }
}

/// A recusa da escrita direta pelo Assistente: a escrita dele vira cartão.
pub(crate) fn assistant_read_only(tool: &str, integration: &str) -> String {
    format!(
        "assistant_read_only: a ferramenta '{tool}' da integração '{integration}' pode alterar dados; proponha com assistant_propose_action"
    )
}

/// Os segredos da integração (`SecretStore::get_for`), com a falha no log.
pub(crate) async fn integration_secrets(st: &AppState, config: &IntegrationConfig) -> Result<Option<IntegrationSecrets>, SecretStoreError> {
    st.integrations.secrets.get_for(config).await.inspect_err(|error| {
        if crate::warn_limit::allow(Some(&config.id), "integrations_secrets_unreadable") {
            tracing::warn!(code = "integrations_secrets_unreadable", integration = %config.id, %error, "segredos da integração ilegíveis; as que não dependem deles seguem");
        }
    })
}

/// O estado de uma integração para as listas: o de `compute_status`, e `Error` para a pronta cuja última chamada falhou.
pub(crate) async fn integration_status(st: &AppState, config: &IntegrationConfig) -> Result<IntegrationStatus, String> {
    let secrets = integration_secrets(st, config).await.map_err(map_secret_store_error)?;
    let status = compute_status(config, secrets.as_ref());
    Ok(if status == IntegrationStatus::Ready && st.integrations.last_errors_snapshot().contains_key(&config.id) {
        IntegrationStatus::Error
    } else {
        status
    })
}

/// A ferramenta só lê, pela política única (`classify_tool_access`): chama sem aprovação.
pub(crate) fn is_read_tool(config: &IntegrationConfig, tool: &DiscoveredTool) -> bool {
    classify_tool_access(config.policy, &config.allowed_tools, tool.read_only_hint, &tool.name) == ToolAccess::Read
}

/// Há ferramenta só de leitura entre as já descobertas; `None` = ferramentas ainda não descobertas (nada é descoberto aqui).
pub(crate) fn has_read_tool(st: &AppState, config: &IntegrationConfig) -> Option<bool> {
    st.integrations.tools_cache.get(&config.id).map(|tools| tools.iter().any(|tool| is_read_tool(config, tool)))
}

/// Se a rodada do Assistente lê esta integração: o estado do login e `reads`. `reads` é `Ok(true)` só para a
/// ligada, fora de projeto, pronta (`Ready`) e com ferramenta só de leitura; `Err` quando não deu para saber
/// (cofre ilegível, última chamada falhou, ferramentas ilegíveis) e quando o login que já valeu venceu (`AuthExpired`). As ferramentas vêm do cache e, sem ele, da descoberta,
/// que o preenche: é o que a rodada faz (`discover_tools_checked`), então o ✓ da tela e o liga-sozinho dizem o mesmo
/// que ela. Só a pronta sem cache fala com o servidor da integração.
/// `discover` falso fica no cache: o `GET /api/assistant` (também chamado pelos peers) não espera o servidor da integração.
pub(crate) async fn assistant_reads(st: &AppState, config: &IntegrationConfig, discover: bool) -> (Result<IntegrationStatus, String>, Result<bool, String>) {
    let status = integration_status(st, config).await;
    if let Err(reason) = &status {
        tracing::warn!(code = "assistant_integration_secrets_unreadable", integration = %config.id, "{reason}");
    }
    if !config.enabled || !config.projects.is_empty() {
        return (status, Ok(false));
    }
    let reads = match &status {
        // As ferramentas ficam descobertas depois que o login cai: sem login válido, a rodada não lê nada.
        Ok(IntegrationStatus::Ready) => match has_read_tool(st, config) {
            Some(readable) => Ok(readable),
            None if !discover => Ok(false),
            None => match st.integrations.clients.list_tools(&config.id).await {
                Ok(tools) => Ok(tools.iter().any(|tool| is_read_tool(config, tool))),
                Err(error) => {
                    tracing::warn!(code = "assistant_tools_unreadable", integration = %config.id, ?error, "ferramentas da integração ilegíveis");
                    Err(format!("ferramentas de {} ilegíveis", config.id))
                }
            },
        },
        // A pronta cuja última chamada falhou pode voltar sozinha: com `discover`, uma descoberta confere. Sem ela, o erro
        // guardado (que não expira) prenderia o liga-sozinho até alguém testar a integração de novo. A descoberta que
        // passa não apaga o erro: ele pode ser de uma ferramenta que segue quebrada, e o estado mostrado ficaria indo e voltando.
        Ok(IntegrationStatus::Error) if discover => match st.integrations.clients.list_tools(&config.id).await {
            Ok(tools) => {
                still_failing(&config.id, false);
                Ok(tools.iter().any(|tool| is_read_tool(config, tool)))
            }
            Err(error) => {
                if still_failing(&config.id, true) {
                    tracing::warn!(code = "assistant_integration_still_failing", integration = %config.id, ?error, "a integração segue falhando");
                } else {
                    tracing::debug!(integration = %config.id, ?error, "a integração segue falhando");
                }
                Err(format!("a última chamada de {} falhou", config.id))
            }
        },
        Ok(IntegrationStatus::Error) => Err(format!("a última chamada de {} falhou", config.id)),
        // Já conectada e o login venceu (token que expira de madrugada): o desliga-sozinho não a toma por nunca
        // conectada, e a rodada diz que o login venceu. Sem login nenhum (`AuthRequired`) segue `Ok(false)`.
        Ok(IntegrationStatus::AuthExpired) => Err(format!("o login de {} venceu", config.id)),
        Ok(_) => Ok(false),
        Err(reason) => Err(reason.clone()),
    };
    (status, reads)
}

/// Marca se a descoberta da integração com erro guardado segue falhando; `true` = a falha é nova. A conferência do
/// liga-sozinho repete a cada poucos minutos: o aviso sai uma vez por sequência de falhas, não a cada volta.
fn still_failing(id: &str, failing: bool) -> bool {
    static FAILING: std::sync::LazyLock<Mutex<HashSet<String>>> = std::sync::LazyLock::new(Default::default);
    let mut set = FAILING.lock().unwrap_or_else(PoisonError::into_inner);
    if failing { set.insert(id.to_owned()) } else { set.remove(id) }
}

/// Garante que integrações marcadas como expiradas localmente não sejam chamadas sem reconexão.
pub(crate) async fn check_local_auth_state(st: &AppState, config: &IntegrationConfig) -> Result<(), String> {
    let secrets = integration_secrets(st, config).await.map_err(map_secret_store_error)?;
    match compute_status(config, secrets.as_ref()) {
        IntegrationStatus::AuthExpired => Err(format!(
            "integration_auth_expired: a autorização OAuth da integração '{}' expirou; reconecte nas configurações",
            config.id
        )),
        IntegrationStatus::AuthRequired => Err(format!(
            "integration_auth_required: a integração '{}' exige autenticação antes do uso",
            config.id
        )),
        IntegrationStatus::Disabled => Err(format!(
            "integration_disabled: integração '{}' está desabilitada",
            config.id
        )),
        IntegrationStatus::Ready | IntegrationStatus::Error => Ok(()),
    }
}

pub(super) async fn integrations_list(
    st: &AppState,
    api: &Router,
    headers: &HeaderMap,
    args: IntegrationsListArgs,
) -> Result<Value, String> {
    let (caller_name, origin) = resolve_caller(st, headers).await?;
    let target_session = resolve_target_session(origin, &caller_name, args.session.as_deref());
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }

    let (configs, unread) = st.integrations.registry.load_with_unread().map_err(map_registry_error)?;
    let enabled: Vec<IntegrationConfig> = configs.into_iter().filter(|c| c.enabled).collect();
    let remote_items = remote::agent_entries(st).await;
    let project_bound = enabled.iter().any(|c| !c.projects.is_empty()) || remote_items.iter().any(|item| item["project_bound"] == true);
    let session_paths = match target_session {
        Some(session_name) if project_bound => {
            resolve_session_paths(st, session_name).await.unwrap_or_default()
        }
        _ => Vec::new(),
    };

    let cancel_warnings = st.integrations.cancel_warnings_snapshot();
    let mut out = Vec::new();
    for cfg in enabled {
        if !cfg.projects.is_empty()
            && (target_session.is_none() || !paths_match_projects(&session_paths, &cfg.projects))
        {
            continue;
        }
        let (status, unread_secrets) = match integration_status(st, &cfg).await {
            Ok(status) => (status, None),
            Err(reason) => (IntegrationStatus::Error, Some(reason)),
        };
        let tools_count = st
            .integrations
            .tools_cache
            .get(&cfg.id)
            .map_or(0, |tools| tools.len());
        let mut item = json!({
            "id": cfg.id,
            "name": cfg.name,
            "status": status,
            "policy": cfg.policy,
            "pinned": cfg.pinned,
            "tools_count": tools_count,
        });
        if let Some(warning) = cancel_warnings.get(&cfg.id) {
            item["last_warning"] = json!(warning);
        }
        if let Some(reason) = unread_secrets {
            item["last_error"] = json!(reason);
        }
        out.push(item);
    }
    for entry in unread {
        let reason = map_registry_error(entry.error());
        out.push(json!({"id": entry.id, "name": entry.name, "status": IntegrationStatus::Error, "last_error": reason}));
    }
    // A de outra máquina presa a projeto segue a regra das daqui, com os projetos que a dona mandou.
    for mut item in remote_items {
        let projects = item.as_object_mut().and_then(|item| item.remove("projects"));
        let projects: Vec<String> = projects.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        if item["project_bound"] == true && (target_session.is_none() || !peer_paths_match_projects(&session_paths, &projects)) {
            continue;
        }
        out.push(item);
    }
    // Revalida o compartilhamento antes de retornar metadados caso um convite tenha aberto durante as leituras.
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }
    Ok(json!({ "integrations": out }))
}

pub(crate) async fn discover_tools_checked(
    st: &AppState,
    api: &Router,
    integration_id: &str,
    target_session: Option<&str>,
) -> Result<Vec<DiscoveredTool>, String> {
    match st.integrations.clients.list_tools(integration_id).await {
        Ok(tools) => {
            st.integrations.clear_error(integration_id);
            Ok(tools)
        }
        Err(err) => {
            if let Some(session_name) = target_session {
                shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS)
                    .await?;
            }
            Err(map_client_error(st, integration_id, err))
        }
    }
}

pub(super) async fn integration_tools(
    st: &AppState,
    api: &Router,
    headers: &HeaderMap,
    args: IntegrationToolsArgs,
) -> Result<Value, String> {
    let (caller_name, origin) = resolve_caller(st, headers).await?;
    let target_session = resolve_target_session(origin, &caller_name, args.session.as_deref());
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }

    if let Some((id, machine)) = remote::split_remote(&args.integration) {
        let machine = &remote::peer_key(st, machine).await;
        remote::ensure_usable_here(st, id, machine).await?;
        let me = st.current_server_id();
        if me.trim().is_empty() {
            return Err(remote::no_server_id());
        }
        let paths = remote_paths(st, target_session).await?;
        let owner = Owner { peers: &st.peers, key: machine };
        let tools = owner.tools(id, &me, &paths).await.map_err(|e| e.message(machine))?;
        if let Some(session_name) = target_session {
            shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
        }
        return Ok(json!({ "tools": tools }));
    }

    let config = load_integration(st, &args.integration)?;
    ensure_project_allowed(st, &config, target_session).await?;
    if !config.enabled {
        return Err(format!(
            "integration_disabled: integração '{}' está desabilitada",
            config.id
        ));
    }

    let discovered = match st.integrations.tools_cache.get(&config.id) {
        Some(tools) => tools,
        None => {
            check_local_auth_state(st, &config).await?;
            discover_tools_checked(st, api, &config.id, target_session).await?
        }
    };
    // Revalida o compartilhamento após qualquer espera assíncrona antes de expor metadados externos.
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }
    let summaries = ToolsCache::into_tool_summaries(&config, discovered);
    Ok(json!({ "tools": summaries }))
}

pub(super) async fn integration_call(
    st: &AppState,
    api: &Router,
    server_id: &str,
    headers: &HeaderMap,
    args: IntegrationCallArgs,
    external_started: Arc<AtomicBool>,
) -> Result<CallToolResult, String> {
    let args_value = match args.arguments {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(Value::Object(map)) => Value::Object(map),
        Some(_) => {
            return Err("integration_invalid_arguments: `arguments` deve ser um objeto JSON".into());
        }
    };
    let (caller_name, origin) = resolve_caller(st, headers).await?;
    let target_session = resolve_target_session(origin, &caller_name, args.session.as_deref());
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }

    if let Some((id, machine)) = remote::split_remote(&args.integration) {
        let machine = &remote::peer_key(st, machine).await;
        remote::ensure_usable_here(st, id, machine).await?;
        let call = RemoteCall { headers, caller_name: &caller_name, origin, target_session, id, machine };
        return Box::pin(remote_call(st, api, call, &args.tool, args_value, args.reason, args.confirmed, external_started)).await;
    }

    let config = load_integration(st, &args.integration)?;
    ensure_project_allowed(st, &config, target_session).await?;
    if !config.enabled {
        return Err(format!(
            "integration_disabled: integração '{}' está desabilitada",
            config.id
        ));
    }

    execute_checked_call(
        st,
        api,
        server_id,
        headers,
        &caller_name,
        origin,
        target_session,
        config,
        &args.tool,
        args_value,
        args.reason,
        args.confirmed,
        false,
        external_started,
    )
    .await
}

/// Caminhos da sessão que vão à dona, que confere o filtro por projeto; voz sem sessão manda nenhum.
async fn remote_paths(st: &AppState, target_session: Option<&str>) -> Result<Vec<String>, String> {
    match target_session {
        Some(session_name) => resolve_session_paths(st, session_name).await,
        None => Ok(Vec::new()),
    }
}

/// Quem pede uma chamada a uma integração de outra máquina (`id@machine`).
struct RemoteCall<'a> {
    headers: &'a HeaderMap,
    caller_name: &'a str,
    origin: Origin,
    target_session: Option<&'a str>,
    id: &'a str,
    machine: &'a str,
}

/// Chamada repassada à dona (C1). Aqui ficam só a trava de sessão compartilhada e o sim falado da voz; repasse,
/// projeto, política e cartão são da dona. O C1 não cancela na dona: quem desiste depois do envio não sabe o efeito.
#[allow(clippy::too_many_arguments)]
async fn remote_call(
    st: &AppState,
    api: &Router,
    call: RemoteCall<'_>,
    tool: &str,
    args_value: Value,
    reason: Option<String>,
    confirmed: Option<bool>,
    external_started: Arc<AtomicBool>,
) -> Result<CallToolResult, String> {
    let RemoteCall { headers, caller_name, origin, target_session, id, machine } = call;
    let owner = Owner { peers: &st.peers, key: machine };
    let me = st.current_server_id();
    if me.trim().is_empty() {
        return Err(remote::no_server_id());
    }
    let paths = remote_paths(st, target_session).await?;
    let mut voice_confirmed = false;
    if origin == Origin::Voice {
        let integration = format!("{id}@{machine}");
        let tools = owner.tools(id, &me, &paths).await.map_err(|e| e.message(machine))?;
        let found = tools.iter().find(|t| t.name == tool).ok_or_else(|| {
            format!("integration_tool_not_found: ferramenta '{tool}' não encontrada na integração '{integration}'")
        })?;
        if found.effective_access == ToolAccess::AskWrite {
            let voice = VoiceWrite { headers, target_session, integration: &integration, tool };
            if let Some(challenge) = voice_challenge(st, voice, &args_value, confirmed) {
                return Ok(challenge);
            }
            voice_confirmed = true;
        }
    }
    let peer_origin = match origin {
        Origin::Assistant => PeerOrigin::Assistant,
        Origin::Voice => PeerOrigin::Voice,
        Origin::Key | Origin::Pane | Origin::Name => PeerOrigin::Session,
    };
    let night = origin.is_session() && crate::night::includes(st, caller_name).await;
    let body = json!({
        "call_id": hangar_core::ids::random_hex(16),
        "tool": tool,
        "arguments": args_value,
        "reason": reason,
        "caller": {
            "server_id": me,
            "session": target_session.unwrap_or(caller_name),
            "project_paths": paths,
            "origin": peer_origin,
            "voice_confirmed": voice_confirmed,
            "night": night,
        },
    });
    // A partir do POST a dona pode executar: cancelar daqui em diante tem efeito remoto desconhecido.
    external_started.store(true, Ordering::SeqCst);
    let request_id = owner.open(id, &body).await.map_err(|e| e.message(machine))?;
    let mut reply = remote::finish(&owner, &request_id).await.map_err(|e| e.message(machine))?;
    // Se convite/par abriu enquanto a dona rodava a chamada, nunca devolve a resposta.
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }
    if reply["status"] == "ok" {
        return serde_json::from_value(reply["result"].take()).map_err(|_| {
            format!("integration_owner_offline: a máquina '{machine}' respondeu fora do contrato das integrações")
        });
    }
    let code = reply["code"].as_str().unwrap_or("integration_error");
    // A dona só barra; o relatório da noite é o desta máquina.
    if code == "night_mode" && let Some(refusal) = crate::night::refuse(st, caller_name, "message", format!("{id}@{machine}: {tool}")).await {
        return Err(refusal);
    }
    Err(reply["message"].as_str().map_or_else(|| format!("{code}: a máquina '{machine}' recusou a chamada"), str::to_owned))
}

/// Uma escrita pedida pela voz.
#[derive(Clone, Copy)]
struct VoiceWrite<'a> {
    headers: &'a HeaderMap,
    target_session: Option<&'a str>,
    integration: &'a str,
    tool: &'a str,
}

/// A escrita pela voz só segue com o sim falado do dono: sem ele, arma a confirmação e devolve o pedido dela.
/// `None` = confirmada agora.
fn voice_challenge(st: &AppState, voice: VoiceWrite<'_>, args_value: &Value, confirmed: Option<bool>) -> Option<CallToolResult> {
    let VoiceWrite { headers, target_session, integration, tool } = voice;
    let voice_token = headers.get("x-hangar-voice").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let args_hash = canonical_args_hash(args_value);
    if confirmed == Some(true)
        && st.integrations.consume_voice_confirmation(voice_token, target_session, integration, tool, &args_hash)
    {
        return None;
    }
    // Chamada `confirmed: true` sem desafio prévio nunca arma nova confirmação reutilizável.
    if confirmed != Some(true) {
        st.integrations.record_voice_confirmation(voice_token, target_session, integration, tool, args_hash);
    }
    Some(dict_result(json!({
        "status": "voice_confirmation_required",
        "integration": integration,
        "tool": tool,
        "arguments_preview": format_arguments_preview(args_value),
        "message": format!(
            "A ferramenta '{tool}' da integração '{integration}' pode alterar dados externos. Resuma em voz a integração, ferramenta e argumentos principais, peça o sim falado do dono e só depois chame integration_call novamente com confirmed: true."
        ),
    })))
}

pub(super) async fn call_pinned_tool(
    st: &AppState,
    api: &Router,
    server_id: &str,
    index: &PinnedToolIndex,
    headers: &HeaderMap,
    mcp_name: &str,
    raw_args: JsonObject,
    external_started: Arc<AtomicBool>,
) -> Result<CallToolResult, String> {
    let (caller_name, origin) = resolve_caller(st, headers).await?;
    let target_session = if origin == Origin::Voice {
        None
    } else {
        Some(caller_name.as_str())
    };
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }

    let (config, original_tool) =
        resolve_pinned_target(st, api, index, target_session, mcp_name).await?;

    execute_checked_call(
        st,
        api,
        server_id,
        headers,
        &caller_name,
        origin,
        target_session,
        config,
        &original_tool,
        Value::Object(raw_args),
        None,
        None,
        true,
        external_started,
    )
    .await
}

async fn resolve_pinned_target(
    st: &AppState,
    api: &Router,
    index: &PinnedToolIndex,
    target_session: Option<&str>,
    mcp_name: &str,
) -> Result<(IntegrationConfig, String), String> {
    if let Some((integration_id, original_tool)) = index.get(mcp_name) {
        let config = load_integration(st, &integration_id)?;
        if !config.pinned {
            return Err(format!("Unknown tool: {mcp_name}"));
        }
        ensure_project_allowed(st, &config, target_session).await?;
        if !config.enabled {
            return Err(format!(
                "integration_disabled: integração '{}' está desabilitada",
                config.id
            ));
        }
        return Ok((config, original_tool));
    }

    let rest = mcp_name
        .strip_prefix("int__")
        .ok_or_else(|| format!("Unknown tool: {mcp_name}"))?;

    if let Some((id, tool_part)) = rest.split_once("__")
        && let Some(config) = st.integrations.registry.get(id).map_err(map_registry_error)?
    {
        if !config.pinned {
            return Err(format!("Unknown tool: {mcp_name}"));
        }
        ensure_project_allowed(st, &config, target_session).await?;
        if !config.enabled {
            return Err(format!(
                "integration_disabled: integração '{}' está desabilitada",
                config.id
            ));
        }
        let tools = match st.integrations.tools_cache.get(&config.id) {
            Some(tools) => tools,
            None => {
                check_local_auth_state(st, &config).await?;
                discover_tools_checked(st, api, &config.id, target_session).await?
            }
        };
        let pairs = build_pairs_for_integration(&config.id, &tools);
        index.replace_for_integration(&config.id, &pairs);
        if let Some((_, original)) = pairs.into_iter().find(|(mcp, _)| mcp == mcp_name) {
            return Ok((config, original));
        }
        return Err(format!(
            "integration_tool_not_found: ferramenta '{tool_part}' não encontrada na integração '{}'",
            config.id
        ));
    }

    // Caso o `id` longo tenha sido truncado com hash antes do separador `__`, varre o catálogo.
    let configs = st.integrations.registry.list().map_err(map_registry_error)?;
    for config in configs {
        if !config.enabled || !config.pinned {
            continue;
        }
        let safe_id = sanitize_segment(&config.id);
        let prefix_len = safe_id.len().min(48);
        if !rest.starts_with(&safe_id[..prefix_len]) {
            continue;
        }
        if ensure_project_allowed(st, &config, target_session).await.is_err() {
            continue;
        }
        let tools = match st.integrations.tools_cache.get(&config.id) {
            Some(cached) => cached,
            None => {
                if check_local_auth_state(st, &config).await.is_err() {
                    continue;
                }
                let Ok(discovered) = st.integrations.clients.list_tools(&config.id).await else {
                    continue;
                };
                st.integrations.clear_error(&config.id);
                discovered
            }
        };
        let pairs = build_pairs_for_integration(&config.id, &tools);
        index.replace_for_integration(&config.id, &pairs);
        if let Some((_, original)) = pairs.into_iter().find(|(mcp, _)| mcp == mcp_name) {
            return Ok((config, original));
        }
    }

    Err(format!("Unknown tool: {mcp_name}"))
}

struct CancelWarningGuard<'a> {
    st: &'a AppState,
    integration_id: String,
    tool: String,
    started: Arc<AtomicBool>,
    armed: bool,
}

impl Drop for CancelWarningGuard<'_> {
    fn drop(&mut self) {
        if self.armed && self.started.load(Ordering::SeqCst) {
            self.st
                .integrations
                .record_cancel_warning(&self.integration_id, &self.tool);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_checked_call(
    st: &AppState,
    api: &Router,
    server_id: &str,
    headers: &HeaderMap,
    caller_name: &str,
    origin: Origin,
    target_session: Option<&str>,
    config: IntegrationConfig,
    tool_name: &str,
    args_value: Value,
    reason: Option<String>,
    confirmed: Option<bool>,
    from_pinned_alias: bool,
    external_started: Arc<AtomicBool>,
) -> Result<CallToolResult, String> {
    let caller = Caller::Local { server_id, headers, name: caller_name, origin, session: target_session };
    // No heap: o núcleo dentro do future de quem chama estourava a pilha da thread do tokio no build de debug.
    Box::pin(checked_call(st, api, caller, config, tool_name, args_value, reason, confirmed, from_pinned_alias, external_started))
        .await
}

/// Núcleo da chamada de uma ferramenta: admissão, cartão quando é escrita e envio. Serve à sessão desta máquina
/// e à chamada repassada por outra máquina do dono.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn checked_call(
    st: &AppState,
    api: &Router,
    caller: Caller<'_>,
    mut config: IntegrationConfig,
    tool_name: &str,
    args_value: Value,
    reason: Option<String>,
    confirmed: Option<bool>,
    from_pinned_alias: bool,
    external_started: Arc<AtomicBool>,
) -> Result<CallToolResult, String> {
    let scope = caller.scope();
    // Sincroniza leitura inicial com mutações administrativas (ex.: `AllowAlways` provisório antes de commit).
    config = {
        let _admin_guard = st.integrations.lock_integration(&config.id).await;
        load_integration(st, &config.id)?
    };
    if !config.enabled {
        return Err(format!(
            "integration_disabled: integração '{}' está desabilitada",
            config.id
        ));
    }
    if from_pinned_alias && !config.pinned {
        return Err(format!(
            "integration_unpinned: integração '{}' foi desafixada; use integration_call",
            config.id
        ));
    }
    let expected_config_fp = config_fingerprint(&config);
    let discovered = match st.integrations.tools_cache.get_tool(&config.id, tool_name) {
        Some(found) => found,
        None => {
            check_local_auth_state(st, &config).await?;
            let tools = discover_tools_checked(st, api, &config.id, scope.local_session()).await?;
            tools.into_iter().find(|t| t.name == tool_name).ok_or_else(|| {
                format!(
                    "integration_tool_not_found: ferramenta '{tool_name}' não encontrada na integração '{}'",
                    config.id
                )
            })?
        }
    };

    let access = classify_tool_access(
        config.policy,
        &config.allowed_tools,
        discovered.read_only_hint,
        &discovered.name,
    );
    // O Assistente só lê; a escrita dele vira cartão para o dono aprovar. O `/mcp/assistant/` já recusa antes; esta
    // segunda conferência fica para quem chegar aqui por outro caminho.
    if caller.origin() == Some(Origin::Assistant) && access != ToolAccess::Read {
        return Err(assistant_read_only(&discovered.name, &config.id));
    }

    // Escrever num serviço ligado é falar em nome do dono, mesmo com a ferramenta sempre liberada.
    if matches!(access, ToolAccess::AskWrite | ToolAccess::AllowedAlways) {
        let refusal = match caller {
            Caller::Local { name, origin, .. } if origin.is_session() =>
                crate::night::refuse(st, name, "message", format!("{}: {}", config.name, discovered.name)).await,
            Caller::Peer { caller, .. } if caller.night => Some(hangar_night::refusal("night_mode: o dono está dormindo e isto espera por ele", false)),
            _ => None,
        };
        if let Some(refusal) = refusal { return Err(refusal); }
    }

    let mut waited_for_approval = false;
    match access {
        ToolAccess::Blocked => {
            return Err(format!(
                "integration_read_only: a integração '{}' está em modo somente leitura e bloqueia a ferramenta '{}'",
                config.id, discovered.name
            ));
        }
        ToolAccess::Read | ToolAccess::AllowedAlways => {}
        ToolAccess::AskWrite => {
            if let Caller::Local { origin: Origin::Voice, headers, session: target_session, .. } = caller {
                let voice = VoiceWrite { headers, target_session, integration: &config.id, tool: &discovered.name };
                if let Some(challenge) = voice_challenge(st, voice, &args_value, confirmed) {
                    return Ok(challenge);
                }
                waited_for_approval = true;
            } else if let Caller::Peer { caller: PeerCaller { origin: PeerOrigin::Voice, voice_confirmed: true, .. }, .. } = caller {
                // O sim falado da outra máquina vale como o da voz daqui: uma confirmação só.
                waited_for_approval = true;
            } else {
                check_local_auth_state(st, &config).await?;
                let (origin_label, session_key) = match caller {
                    Caller::Local { server_id, headers, name, .. } => (
                        format_origin(&server_id_or_local(st, server_id), name),
                        resolve_approval_session_key(st, headers, name).await,
                    ),
                    Caller::Peer { caller, .. } => (
                        format_origin(&caller.server_id, &caller.session),
                        format!("peer:{}", format_origin(&caller.server_id, &caller.session)),
                    ),
                };
                let origin_label = truncate_preview_chars(&origin_label.replace('\0', ""), 256);
                let session_key = truncate_preview_chars(&session_key.replace('\0', ""), 256);
                let effective_reason = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .map(|r| truncate_preview_chars(&r.replace('\0', ""), MAX_REASON_CHARS))
                    .unwrap_or_else(|| {
                        truncate_preview_chars(
                            &format!("Executar {} na integração {}", discovered.name, config.name)
                                .replace('\0', ""),
                            MAX_REASON_CHARS,
                        )
                    });
                let waiter = st
                    .integrations
                    .approvals
                    .open_request_for_config(
                        OpenApprovalRequest {
                            origin: origin_label,
                            session_key,
                            integration_id: config.id.clone(),
                            integration_name: config.name.clone(),
                            tool: discovered.name.clone(),
                            arguments_preview: format_arguments_preview(&args_value),
                            reason: effective_reason,
                        },
                        Some(expected_config_fp),
                    )
                    .map_err(map_approval_error)?;

                let awaiting = match caller {
                    Caller::Peer { awaiting, .. } => Some(awaiting),
                    Caller::Local { .. } => None,
                };
                awaiting.inspect(|notify| notify(true));
                let resolution = waiter.wait().await;
                awaiting.inspect(|notify| notify(false));
                match resolution {
                    ApprovalResolution::AllowOnce | ApprovalResolution::AllowAlways => {}
                    ApprovalResolution::Denied => {
                        return Err(format!(
                            "integration_denied: o dono negou a execução de '{}' na integração '{}'",
                            discovered.name, config.id
                        ));
                    }
                    ApprovalResolution::TimedOut => {
                        return Err(format!(
                            "integration_approval_timeout: tempo esgotado aguardando aprovação do dono para '{}' na integração '{}'",
                            discovered.name, config.id
                        ));
                    }
                    ApprovalResolution::Cancelled => {
                        return Err(format!(
                            "integration_approval_cancelled: o pedido de aprovação para '{}' na integração '{}' foi cancelado",
                            discovered.name, config.id
                        ));
                    }
                }
                waited_for_approval = true;
            }
        }
    }

    let integration_id = config.id.clone();
    let output = admit_and_send_scoped(
        st,
        api,
        scope,
        config,
        &discovered,
        args_value,
        expected_config_fp,
        waited_for_approval,
        from_pinned_alias,
        external_started,
    )
    .await?;
    let wrapped = wrap_external_result(&integration_id, &output.text);
    if output.is_error {
        Ok(CallToolResult::error(vec![ContentBlock::text(wrapped)]))
    } else {
        Ok(CallToolResult::success(vec![ContentBlock::text(wrapped)]))
    }
}

/// Admissão e envio de uma chamada cuja aprovação já foi decidida (`approved`): revalida o que pode ter
/// mudado desde a leitura (compartilhamento, `enabled`, fixação, destino, projeto e política) e repete a
/// conferência presa à trava da integração, logo antes do envio. Chamam a `integration_call`, depois do
/// pedido de aprovação, e o Aprovar do cartão do Assistente, em que o clique do dono é a aprovação.
/// `external_started` vira `true` quando o pedido sai para o servidor externo: erro depois disso tem efeito
/// remoto desconhecido.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn admit_and_send(
    st: &AppState,
    api: &Router,
    target_session: Option<&str>,
    config: IntegrationConfig,
    tool: &DiscoveredTool,
    args_value: Value,
    expected_config_fp: [u8; 32],
    approved: bool,
    from_pinned_alias: bool,
    external_started: Arc<AtomicBool>,
) -> Result<McpCallOutput, SendError> {
    let scope = Scope::Local(target_session);
    Box::pin(admit_and_send_scoped(st, api, scope, config, tool, args_value, expected_config_fp, approved, from_pinned_alias, external_started))
        .await
}

#[allow(clippy::too_many_arguments)]
async fn admit_and_send_scoped(
    st: &AppState,
    api: &Router,
    scope: Scope<'_>,
    mut config: IntegrationConfig,
    tool: &DiscoveredTool,
    args_value: Value,
    expected_config_fp: [u8; 32],
    approved: bool,
    from_pinned_alias: bool,
    external_started: Arc<AtomicBool>,
) -> Result<McpCallOutput, SendError> {
    let target_session = scope.local_session();
    check_local_auth_state(st, &config).await?;

    // Revalidação obrigatória na admissão de todo envio (com ou sem cartão): impede TOCTOU de
    // compartilhamento, destino alterado, integração desafixada/desabilitada ou `AllowAlways` revogado.
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }
    config = load_integration(st, &config.id)?;
    if !config.enabled {
        return Err(SendError::Stale(format!(
            "integration_disabled: integração '{}' está desabilitada",
            config.id
        )));
    }
    if from_pinned_alias && !config.pinned {
        return Err(SendError::Other(format!(
            "integration_unpinned: integração '{}' foi desafixada; use integration_call",
            config.id
        )));
    }
    if config_fingerprint(&config) != expected_config_fp {
        return Err(SendError::Stale(format!(
            "integration_config_changed: o destino ou autenticação da integração '{}' mudou; tente novamente",
            config.id
        )));
    }
    ensure_scope_allowed(st, &config, scope).await?;
    let admitted_access = classify_tool_access(
        config.policy,
        &config.allowed_tools,
        tool.read_only_hint,
        &tool.name,
    );
    match admitted_access {
        ToolAccess::Blocked => {
            return Err(SendError::Stale(format!(
                "integration_read_only: a integração '{}' está em modo somente leitura e bloqueia a ferramenta '{}'",
                config.id, tool.name
            )));
        }
        ToolAccess::AskWrite if !approved => {
            return Err(SendError::Other(format!(
                "integration_approval_required: a permissão de '{}' na integração '{}' mudou e exige nova aprovação",
                tool.name, config.id
            )));
        }
        ToolAccess::Read | ToolAccess::AllowedAlways | ToolAccess::AskWrite => {}
    }

    let mut cancel_guard = CancelWarningGuard {
        st,
        integration_id: config.id.clone(),
        tool: tool.name.clone(),
        started: external_started.clone(),
        armed: true,
    };
    let guard_rejection = Arc::new(std::sync::Mutex::new(None::<SendError>));
    let guard_rejection_cb = Arc::clone(&guard_rejection);
    let guard_id = config.id.clone();
    let guard_tool = tool.clone();
    let call_result = st
        .integrations
        .clients
        .call_tool_guarded(
            &config.id,
            &tool.name,
            args_value,
            Some(expected_config_fp),
            Some(external_started),
            move || {
                let guard_rejection = Arc::clone(&guard_rejection_cb);
                let guard_id = guard_id.clone();
                let guard_tool = guard_tool.clone();
                async move {
                    let check: Result<tokio::sync::OwnedMutexGuard<()>, SendError> = async {
                        // Sincroniza a admissão com mutações administrativas (`PATCH`/`DELETE`/`AllowAlways`)
                        // mantendo a trava até a requisição entrar na fila do transporte.
                        let admin_guard = st.integrations.lock_integration(&guard_id).await;
                        let fresh_pre = load_integration(st, &guard_id)?;
                        ensure_scope_allowed(st, &fresh_pre, scope).await?;
                        // Revalida compartilhamento após `ensure_project_allowed` e relê a política de forma
                        // síncrona após o último await antes do envio externo.
                        if let Some(session_name) = target_session {
                            shared_guard::ensure_unshared(
                                st,
                                api,
                                session_name,
                                shared_guard::INTEGRATIONS,
                            )
                            .await?;
                        }
                        let fresh = load_integration(st, &guard_id)?;
                        if !fresh.enabled {
                            return Err(SendError::Stale(format!(
                                "integration_disabled: integração '{}' está desabilitada",
                                fresh.id
                            )));
                        }
                        if from_pinned_alias && !fresh.pinned {
                            return Err(SendError::Other(format!(
                                "integration_unpinned: integração '{}' foi desafixada; use integration_call",
                                fresh.id
                            )));
                        }
                        if config_fingerprint(&fresh) != expected_config_fp {
                            return Err(SendError::Stale(format!(
                                "integration_config_changed: o destino ou autenticação da integração '{}' mudou; tente novamente",
                                fresh.id
                            )));
                        }
                        match classify_tool_access(
                            fresh.policy,
                            &fresh.allowed_tools,
                            guard_tool.read_only_hint,
                            &guard_tool.name,
                        ) {
                            ToolAccess::Blocked => Err(SendError::Stale(format!(
                                "integration_read_only: a ferramenta '{}' da integração '{}' exige escrita e a política atual é somente leitura",
                                guard_tool.name, fresh.id
                            ))),
                            ToolAccess::AskWrite if !approved => Err(SendError::Other(format!(
                                "integration_approval_required: a permissão de '{}' na integração '{}' mudou e exige nova aprovação",
                                guard_tool.name, fresh.id
                            ))),
                            ToolAccess::Read | ToolAccess::AllowedAlways | ToolAccess::AskWrite => {
                                Ok(admin_guard)
                            }
                        }
                    }
                    .await;
                    match check {
                        Ok(admin_guard) => Ok(admin_guard),
                        Err(error) => {
                            let msg = error.message().to_owned();
                            *guard_rejection.lock().unwrap_or_else(PoisonError::into_inner) =
                                Some(error);
                            Err(ClientError::Protocol(msg))
                        }
                    }
                }
            },
        )
        .await;
    cancel_guard.armed = false;

    let output = match call_result {
        Ok(output) => output,
        Err(err) => {
            if let Some(msg) = guard_rejection
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                return Err(msg);
            }
            if let Some(session_name) = target_session {
                shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS)
                    .await?;
            }
            return Err(SendError::Other(map_client_error(st, &config.id, err)));
        }
    };
    st.integrations.clear_error(&config.id);

    // Se convite/par abriu enquanto a chamada externa rodava, nunca devolve a resposta.
    if let Some(session_name) = target_session {
        shared_guard::ensure_unshared(st, api, session_name, shared_guard::INTEGRATIONS).await?;
    }

    Ok(output)
}

pub(super) async fn list_pinned_tools(
    st: &AppState,
    api: &Router,
    index: &PinnedToolIndex,
    headers: &HeaderMap,
) -> Vec<Tool> {
    let Ok((me, origin)) = resolve_caller(st, headers).await else {
        return Vec::new();
    };
    if origin == Origin::Voice {
        return Vec::new();
    }
    if shared_guard::ensure_unshared(st, api, &me, shared_guard::INTEGRATIONS)
        .await
        .is_err()
    {
        return Vec::new();
    }
    let Ok(configs) = st.integrations.registry.list() else {
        return Vec::new();
    };
    let mut pinned: Vec<IntegrationConfig> = configs
        .into_iter()
        .filter(|cfg| cfg.enabled && cfg.pinned)
        .collect();
    if pinned.is_empty() {
        return Vec::new();
    }
    if pinned.iter().any(|cfg| !cfg.projects.is_empty()) {
        let session_paths = resolve_session_paths(st, &me).await.unwrap_or_default();
        pinned.retain(|cfg| {
            cfg.projects.is_empty() || paths_match_projects(&session_paths, &cfg.projects)
        });
    }
    if pinned.is_empty() {
        return Vec::new();
    }

    // Descobre integrações prontas ainda ausentes do cache em paralelo com teto curto.
    let discovery_futures = pinned.iter().map(|cfg| async move {
        if let Some(cached) = st.integrations.tools_cache.get(&cfg.id) {
            return Some(cached);
        }
        let secrets = integration_secrets(st, cfg).await.ok()?;
        if compute_status(cfg, secrets.as_ref()) != IntegrationStatus::Ready {
            return None;
        }
        match tokio::time::timeout(
            LIST_TOOLS_DISCOVERY_TIMEOUT,
            st.integrations.clients.list_tools(&cfg.id),
        )
        .await
        {
            Ok(Ok(tools)) => {
                st.integrations.clear_error(&cfg.id);
                Some(tools)
            }
            _ => None,
        }
    });
    let discovered_lists = futures_util::future::join_all(discovery_futures).await;

    // Se convite/par abriu durante a descoberta, omite as tools int__* preservando o catálogo fixo.
    if shared_guard::ensure_unshared(st, api, &me, shared_guard::INTEGRATIONS)
        .await
        .is_err()
    {
        return Vec::new();
    }

    let mut used_names = HashSet::new();
    let mut out = Vec::new();
    for (cfg, maybe_tools) in pinned.into_iter().zip(discovered_lists) {
        let Some(tools) = maybe_tools else {
            continue;
        };
        let tool_names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        let mcp_names = assign_mcp_tool_names(&cfg.id, &tool_names);
        let mut pairs = Vec::with_capacity(tools.len());
        for (mcp_name, tool) in mcp_names.into_iter().zip(tools) {
            if !used_names.insert(mcp_name.clone()) {
                continue;
            }
            pairs.push((mcp_name.clone(), tool.name.clone()));
            out.push(to_rmcp_tool(mcp_name, &cfg, tool));
        }
        index.replace_for_integration(&cfg.id, &pairs);
    }
    out
}

fn build_pairs_for_integration(
    integration_id: &str,
    tools: &[DiscoveredTool],
) -> Vec<(String, String)> {
    let tool_names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assign_mcp_tool_names(integration_id, &tool_names)
        .into_iter()
        .zip(tools.iter().map(|t| t.name.clone()))
        .collect()
}

/// Resolve nomes `int__<id>__<tool>` independentemente da ordem em que o servidor listar as tools.
pub(super) fn assign_mcp_tool_names(integration_id: &str, tool_names: &[&str]) -> Vec<String> {
    let safe_id = sanitize_segment(integration_id);
    let candidates: Vec<String> = tool_names
        .iter()
        .map(|name| format!("int__{safe_id}__{}", sanitize_segment(name)))
        .collect();
    let mut counts: HashMap<&str, usize> = HashMap::with_capacity(candidates.len());
    for cand in &candidates {
        *counts.entry(cand.as_str()).or_insert(0) += 1;
    }

    let mut used = HashSet::with_capacity(tool_names.len());
    let mut out = vec![String::new(); tool_names.len()];
    let mut need_hash = Vec::new();

    for (idx, cand) in candidates.iter().enumerate() {
        if cand.len() <= MAX_MCP_TOOL_NAME_BYTES && counts[cand.as_str()] == 1 {
            used.insert(cand.clone());
            out[idx] = cand.clone();
        } else {
            need_hash.push(idx);
        }
    }

    // Ordena colisões pelo nome bruto antes de atribuir sufixos para manter estabilidade entre descobertas.
    need_hash.sort_by(|&a, &b| tool_names[a].cmp(tool_names[b]));
    for idx in need_hash {
        let raw_name = tool_names[idx];
        let cand = &candidates[idx];
        let hash = short_tool_hash(integration_id, raw_name);
        let prefix_budget = MAX_MCP_TOOL_NAME_BYTES - 1 - hash.len();
        let prefix = &cand[..cand.len().min(prefix_budget)];
        let hashed = format!("{prefix}_{hash}");
        if used.insert(hashed.clone()) {
            out[idx] = hashed;
            continue;
        }
        for n in 2u32.. {
            let suffix = format!("_{hash}_{n}");
            let budget = MAX_MCP_TOOL_NAME_BYTES.saturating_sub(suffix.len());
            let prefix = &cand[..cand.len().min(budget)];
            let alt = format!("{prefix}{suffix}");
            if used.insert(alt.clone()) {
                out[idx] = alt;
                break;
            }
        }
    }

    out
}

fn hash_canonical_value(ctx: &mut ring::digest::Context, val: &Value) {
    match val {
        Value::Null => ctx.update(b"n"),
        Value::Bool(b) => {
            ctx.update(b"b");
            ctx.update(&[u8::from(*b)]);
        }
        Value::Number(num) => {
            ctx.update(b"d");
            let text = num.to_string();
            ctx.update(&(text.len() as u64).to_le_bytes());
            ctx.update(text.as_bytes());
        }
        Value::String(s) => {
            ctx.update(b"s");
            ctx.update(&(s.len() as u64).to_le_bytes());
            ctx.update(s.as_bytes());
        }
        Value::Array(items) => {
            ctx.update(b"a");
            ctx.update(&(items.len() as u64).to_le_bytes());
            for item in items {
                hash_canonical_value(ctx, item);
            }
        }
        Value::Object(map) => {
            ctx.update(b"o");
            ctx.update(&(map.len() as u64).to_le_bytes());
            let ordered: BTreeMap<&str, &Value> =
                map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for (k, v) in ordered {
                ctx.update(&(k.len() as u64).to_le_bytes());
                ctx.update(k.as_bytes());
                hash_canonical_value(ctx, v);
            }
        }
    }
}

fn canonical_args_hash(val: &Value) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    hash_canonical_value(&mut ctx, val);
    ctx.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sanitize_segment(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("tool");
    }
    out
}

fn short_tool_hash(integration_id: &str, tool_name: &str) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(integration_id.as_bytes());
    ctx.update(b"\0");
    ctx.update(tool_name.as_bytes());
    let digest = ctx.finish();
    digest.as_ref()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn to_rmcp_tool(mcp_name: String, config: &IntegrationConfig, tool: DiscoveredTool) -> Tool {
    let mut schema_map = match tool.input_schema {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    schema_map
        .entry("type")
        .or_insert_with(|| Value::String("object".to_owned()));
    let description = match tool
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        Some(desc) => format!("[{}] {desc}", config.name),
        None => format!(
            "[{}] Ferramenta '{}' da integração '{}'",
            config.name, tool.name, config.id
        ),
    };
    let mut out = Tool::new(mcp_name, description, Arc::new(schema_map));
    if let Some(read_only) = tool.read_only_hint {
        out = out.with_annotations(ToolAnnotations::new().read_only(read_only));
    }
    out
}

fn server_id_or_local(st: &AppState, fallback_server_id: &str) -> String {
    let current = st.current_server_id();
    if !current.trim().is_empty() {
        current
    } else if !fallback_server_id.trim().is_empty() {
        fallback_server_id.to_owned()
    } else {
        "local".to_owned()
    }
}

async fn resolve_approval_session_key(
    st: &AppState,
    headers: &HeaderMap,
    caller_name: &str,
) -> String {
    if let Some(key) = headers
        .get("x-hangar-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        return truncate_preview_chars(&key.replace('\0', ""), 256);
    }
    if let Ok(snapshot) = st.list.snapshot().await
        && let Some(life) = snapshot
            .rows
            .iter()
            .find(|r| r.name == caller_name)
            .and_then(|r| r.lifecycle_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return truncate_preview_chars(&life.replace('\0', ""), 256);
    }
    truncate_preview_chars(&format!("session:{}", caller_name.replace('\0', "")), 256)
}

pub(crate) fn map_registry_error(err: RegistryError) -> String {
    match err {
        RegistryError::Validation(v) => format!("integration_invalid: {v}"),
        RegistryError::AlreadyExists(id) => {
            format!("integration_already_exists: integração '{id}' já existe")
        }
        RegistryError::NotFound(id) => {
            format!("integration_not_found: integração '{id}' não encontrada")
        }
        RegistryError::Unreadable { id, reason } => {
            format!("integration_unreadable: integração '{id}' ilegível no catálogo ({reason})")
        }
        RegistryError::Corrupted(reason) => {
            format!("integration_registry_corrupted: catálogo de integrações ilegível ({reason})")
        }
        RegistryError::Io(reason) => {
            format!("integration_registry_io: erro ao acessar catálogo de integrações ({reason})")
        }
    }
}

/// O código, para os agentes, e a frase, que a tela mostra sozinha.
pub(crate) fn secret_store_reason(err: SecretStoreError) -> (&'static str, String) {
    match err {
        SecretStoreError::InvalidId => ("integration_invalid", "identificador de integração inválido".into()),
        SecretStoreError::KeyLost
        | SecretStoreError::Key(SecretKeyError::Absent | SecretKeyError::Lost) => {
            ("integration_secrets_key_lost", "chave de segredos das integrações ausente no chaveiro".into())
        }
        SecretStoreError::Key(
            SecretKeyError::Locked | SecretKeyError::Bus | SecretKeyError::Unsupported,
        ) => ("integration_secrets_unavailable", "chaveiro de segredos das integrações indisponível".into()),
        SecretStoreError::Corrupted => {
            ("integration_secrets_corrupted", "arquivo de segredos das integrações ilegível".into())
        }
        SecretStoreError::Io(reason) => {
            ("integration_secrets_io", format!("erro ao ler segredos das integrações ({reason})"))
        }
    }
}

pub(crate) fn map_secret_store_error(err: SecretStoreError) -> String {
    let (code, text) = secret_store_reason(err);
    format!("{code}: {text}")
}

fn map_client_error(st: &AppState, id: &str, err: ClientError) -> String {
    match err {
        ClientError::Disabled => {
            format!("integration_disabled: integração '{id}' está desabilitada")
        }
        ClientError::AuthRequired(reason) => {
            st.integrations.record_error(id, reason.clone());
            format!("integration_auth_required: {reason}")
        }
        ClientError::AuthExpired(reason) => {
            st.integrations.record_error(id, reason.clone());
            format!("integration_auth_expired: {reason}")
        }
        ClientError::Timeout(reason) => {
            st.integrations.record_error(id, reason.clone());
            format!("integration_timeout: {reason}")
        }
        ClientError::Transport(reason) => upstream_failure(
            st,
            id,
            "falha de transporte ao comunicar com o servidor MCP",
            &reason,
        ),
        ClientError::Protocol(reason) => upstream_failure(
            st,
            id,
            "falha de protocolo ao comunicar com o servidor MCP",
            &reason,
        ),
        ClientError::ToolNotFound(name) => {
            format!("integration_tool_not_found: ferramenta '{name}' não encontrada na integração '{id}'")
        }
        ClientError::RemoteError { code, message } => {
            // Não persiste texto bruto remoto em `last_error` para nunca armazenar eco de segredo.
            let summary = format!("erro remoto MCP ({code}) retornado pelo servidor externo");
            st.integrations.record_error(id, summary);
            format!(
                "integration_upstream_error: erro remoto MCP ({code}):\n{}",
                wrap_external_result(id, &message)
            )
        }
        ClientError::Registry(e) => map_registry_error(e),
        ClientError::Secrets(e) => map_secret_store_error(e),
        error @ ClientError::MissingVariable(_) => {
            let msg = error.to_string();
            st.integrations.record_error(id, msg.clone());
            format!("integration_missing_variable: {msg}")
        }
    }
}

/// O motivo pode trazer o corpo da resposta externa: volta a quem chamou, curto e envelopado, e nunca
/// ao `last_error`.
fn upstream_failure(st: &AppState, id: &str, summary: &str, reason: &str) -> String {
    st.integrations.record_error(id, summary);
    format!(
        "integration_upstream_error: {summary}:\n{}",
        wrap_external_result(id, &truncate_preview_chars(reason, UPSTREAM_REASON_CHARS))
    )
}

fn map_approval_error(err: ApprovalError) -> String {
    match err {
        ApprovalError::Invalid(reason) => format!("integration_approval_invalid: {reason}"),
        ApprovalError::TooMany => {
            "integration_approval_too_many: muitos pedidos de aprovação aguardando resposta".into()
        }
        ApprovalError::Cooldown => {
            "integration_approval_cooldown: o dono acabou de negar um pedido desta sessão; aguarde antes de tentar de novo".into()
        }
        ApprovalError::Lost
        | ApprovalError::Stale
        | ApprovalError::Answered
        | ApprovalError::Claimed => {
            format!("integration_approval_cancelled: {err}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_filter_distinguishes_sibling_prefixes_nested_paths_and_slugs() {
        assert!(path_matches_project("/tmp/proj", "/tmp/proj"));
        assert!(path_matches_project("/tmp/proj/sub", "/tmp/proj"));
        assert!(path_matches_project("/tmp/proj/sub/", "/tmp/proj/"));
        assert!(path_matches_project("/tmp/proj/sub/..", "/tmp/proj"));
        assert!(!path_matches_project("/tmp/proj2", "/tmp/proj"), "prefixo irmão não pode casar");
        assert!(!path_matches_project("/tmp/proj", ""), "projeto vazio é fail-closed");
        assert!(!path_matches_project("/tmp/proj", "."), "ponto relativo não casa caminho absoluto");

        // O slug guarda o hash do cwd como o sistema o escreve: no Windows, com barra invertida.
        let (root, sep, top) = if cfg!(windows) { (r"C:\tmp\proj", '\\', r"C:\") } else { ("/tmp/proj", '/', "/") };
        let slug = hangar_projects::slug(root);
        assert!(path_matches_project(root, &slug));
        assert!(path_matches_project(&format!("{root}{sep}"), &slug));
        assert!(path_matches_project(&format!("{root}{sep}sub"), &slug));
        assert!(!path_matches_project(&format!("{root}2"), &slug));
        assert!(!path_matches_project(&format!("{root}2{sep}sub"), &slug));
        assert!(!path_matches_project(root, &hangar_projects::slug(top)));
    }

    #[test]
    fn folder_name_project_matches_only_the_session_folder() {
        assert!(path_matches_project("/work/acme/api", "api"));
        assert!(path_matches_project(r"C:\work\api\", "api"));
        assert!(!path_matches_project("/work/api/src", "api"), "ancestral não casa");
        assert!(!path_matches_project("/work/outra/api/sub", "api"));
        let paths = |p: &[&str]| p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(peer_paths_match_projects(&paths(&[r"C:\code\api"]), &paths(&["/home/a/api"])));
        assert!(!peer_paths_match_projects(&paths(&["/work/api/src"]), &paths(&["/home/a/api"])));
        assert!(!peer_paths_match_projects(&paths(&["/work/api/src"]), &paths(&["api"])));
        // Slug de outra casa: casa a pasta de mesmo nome, nunca o ancestral.
        let slug = hangar_projects::slug("/home/a/my api");
        assert!(peer_paths_match_projects(&paths(&[r"C:\code\my api"]), std::slice::from_ref(&slug)));
        assert!(!peer_paths_match_projects(&paths(&["/work/my api/src"]), std::slice::from_ref(&slug)));
        assert!(path_matches_project("/work/my api", "my-api"), "o nome que a cópia grava do slug");
    }

    #[test]
    fn mcp_tool_names_are_deterministic_sanitized_capped_at_64_and_collision_free() {
        let order_a = assign_mcp_tool_names("github", &["get_issue", "issues.create", "issues:create"]);
        let order_b = assign_mcp_tool_names("github", &["issues:create", "issues.create", "get_issue"]);
        assert_eq!(order_a[0], "int__github__get_issue");
        assert_eq!(order_b[2], "int__github__get_issue");

        // Colisão pós-sanitização recebe hash em todas as envolvidas, independente da ordem da lista.
        assert_ne!(order_a[1], "int__github__issues_create");
        assert_ne!(order_a[2], "int__github__issues_create");
        assert_ne!(order_a[1], order_a[2]);
        assert_eq!(order_a[1], order_b[1]);
        assert_eq!(order_a[2], order_b[0]);
        assert!(order_a[1].len() <= MAX_MCP_TOOL_NAME_BYTES);
        assert!(order_a[2].len() <= MAX_MCP_TOOL_NAME_BYTES);

        let long_name = "tool_with_a_very_long_name_that_certainly_exceeds_sixty_four_bytes_total";
        let out_a = assign_mcp_tool_names("my-integration", &[long_name]);
        let out_b = assign_mcp_tool_names("my-integration", &[long_name]);
        assert_eq!(out_a, out_b);
        assert_eq!(out_a[0].len(), MAX_MCP_TOOL_NAME_BYTES);
        assert!(out_a[0].starts_with("int__my-integration__"));
        assert!(
            out_a[0]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        );
    }
}
