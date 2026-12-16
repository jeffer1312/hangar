//! Página Integrações do servidor conectado: catálogo pronto, cadastro HTTP/stdio sem expor segredos,
//! OAuth 2.1, teste de conexão e liberação por ferramenta.
use super::*;
use super::settings::{COMFORT_WIDTH, PageHeader, SettingsPage, section_head, settings_alert_banner, settings_box};
use super::vault::{alert, alert_banner, chip, field_error, muted};
use gpui_kit::component::switch::Switch;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Quanto o card da integração recém-criada fica aceso, apagando aos poucos.
const FRESH_GLOW: Duration = Duration::from_millis(2600);

/// Logos embutidos (`assets/integrations`): marca fora desta lista cai na inicial do nome.
const LOGOS: [&str; 12] = ["gmail", "googledrive", "googlecalendar", "notion", "linear", "slack", "figma", "atlassian", "github",
    "cloudflare", "sentry", "supabase"];

const READ_SECONDS: u64 = 25;
const MUTATION_SECONDS: u64 = 30;
const TEST_SECONDS: u64 = 45;
const MAX_SLUG_BYTES: usize = 64;
const MAX_NAME_BYTES: usize = 200;
const MAX_URL_BYTES: usize = 2048;

const RESERVED_HTTP_HEADERS: [&str; 5] = [
    "authorization",
    "accept",
    "mcp-session-id",
    "mcp-protocol-version",
    "last-event-id",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) enum PresetAuthKind {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "bearer")]
    Bearer,
    #[serde(rename = "oauth_dcr")]
    OAuthDcr,
    #[serde(rename = "oauth_manual_client")]
    OAuthManualClient,
    /// Só chega de servidor anterior ao preset por token.
    #[serde(rename = "oauth_dcr_or_bearer")]
    OAuthDcrOrBearer,
    /// App público do Hangar no provedor: Client ID e endereços vêm do preset, a tela só tem "Conectar".
    #[serde(rename = "oauth_hangar_app")]
    OAuthHangarApp,
    /// Tipo de um servidor mais novo: o cartão pede atualização em vez de derrubar o catálogo.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct SetupGuide {
    pub title: String,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub docs_hint: Option<String>,
    #[serde(default)]
    pub docs_url: Option<String>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    /// Vídeo curto que mostra a configuração; abre no navegador do sistema.
    #[serde(default)]
    pub video_url: Option<String>,
}

/// Marca do serviço que o servidor manda: o logo embutido (`assets/integrations/<icon>.svg`) e a cor dele.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Brand {
    pub icon: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct CatalogPreset {
    pub id: String,
    pub name: String,
    #[allow(dead_code)]
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    pub url: String,
    #[serde(default)]
    pub url_editable: bool,
    pub auth_kind: PresetAuthKind,
    #[serde(default)]
    pub default_scopes: Vec<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub requires_loopback_redirect: bool,
    #[serde(default)]
    pub setup_guide: Option<SetupGuide>,
    #[serde(default)]
    pub brand: Option<Brand>,
    #[serde(default)]
    pub hangar_app: Option<HangarApp>,
    /// Fora da grade de adicionar; serve só para editar a integração já criada com ele.
    #[serde(default)]
    pub hidden: bool,
}

/// Login pelo app do Hangar: o serviço nativo que a integração criada usa.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct HangarApp {
    pub service: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Transport {
    RemoteHttp {
        url: String,
        #[serde(default)]
        header_names: Vec<String>,
    },
    LocalStdio {
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default)]
        env_keys: Vec<String>,
    },
    /// Servido no próprio processo do Hangar (o Slack pelo app do Hangar).
    Builtin { service: String },
    /// Tipo de um servidor mais novo: a integração aparece pedindo atualização, sem derrubar a lista.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum AuthConfig {
    None,
    Bearer,
    #[serde(rename = "oauth_dcr")]
    OAuthDcr,
    #[serde(rename = "oauth_manual_client")]
    OAuthManualClient {
        client_id: String,
        #[serde(default)]
        scopes: Vec<String>,
    },
    #[serde(rename = "oauth_hangar_app")]
    OAuthHangarApp,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PermissionPolicy {
    #[default]
    ReadFreeAskWrite,
    AllowAll,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum IntegrationStatus {
    Ready,
    AuthRequired,
    AuthExpired,
    Disabled,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ToolAccess {
    Read,
    AllowedAlways,
    AskWrite,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(super) struct ToolSummary {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub read_only_hint: Option<bool>,
    pub effective_access: ToolAccess,
}

/// Representação pública da integração recebida do servidor (nunca carrega segredos).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(super) struct IntegrationItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub transport: Transport,
    pub auth: AuthConfig,
    #[serde(default)]
    pub policy: PermissionPolicy,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub projects: Vec<String>,
    #[serde(default)]
    pub allowed_tools: BTreeSet<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub created_at: f64,
    #[allow(dead_code)]
    #[serde(default)]
    pub updated_at: f64,
    pub status: IntegrationStatus,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub brand: Option<Brand>,
    #[serde(default)]
    can_reuse_google_credentials: bool,
    /// Time e usuário da conta conectada pelo app do Hangar; `None` antes do login.
    #[serde(default)]
    pub account_label: Option<String>,
}

impl IntegrationItem {
    /// Transporte ou login de um servidor mais novo: o card pede atualização e não abre edição.
    fn is_unknown(&self) -> bool {
        matches!(self.transport, Transport::Unknown) || matches!(self.auth, AuthConfig::Unknown)
    }

    /// Token pessoal ainda não salvo: o caminho é a edição, que tipo desconhecido não abre.
    fn offers_token(&self) -> bool {
        self.auth == AuthConfig::Bearer && self.status == IntegrationStatus::AuthRequired && !self.is_unknown()
    }

    /// Login que abre no navegador: OAuth de MCP remoto ou o app do Hangar, que o servidor só aceita no serviço
    /// nativo ou no MCP remoto do preset.
    fn is_oauth(&self) -> bool {
        match self.auth {
            _ if matches!(self.transport, Transport::Unknown) => false,
            AuthConfig::OAuthHangarApp => true,
            AuthConfig::OAuthDcr | AuthConfig::OAuthManualClient { .. } => {
                matches!(self.transport, Transport::RemoteHttp { .. })
            }
            _ => false,
        }
    }
}

#[derive(Deserialize)]
struct IntegrationsListResponse {
    integrations: Vec<IntegrationItem>,
}

#[derive(Deserialize)]
struct CatalogResponse {
    presets: Vec<CatalogPreset>,
}

#[derive(Deserialize)]
struct ToolsResponse {
    tools: Vec<ToolSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum OAuthStartResponse {
    OpenUrl {
        authorize_url: String,
        #[allow(dead_code)]
        #[serde(default)]
        redirect_uri: String,
    },
    HandoffDesktop {
        authorize_url: String,
        #[allow(dead_code)]
        #[serde(default)]
        redirect_uri: String,
        #[serde(default)]
        reason: String,
    },
}

/// Os agentes na ordem da tela, com o nome de produto; agente que o servidor mandar e não estiver aqui aparece pelo id.
const FOUND_AGENTS: [(&str, &str); 6] = [
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("antigravity", "Antigravity"),
    ("pi", "Pi"),
    ("omp", "omp"),
    ("kimi", "Kimi"),
];

/// Variável ou cabeçalho achado na configuração de um agente; `to_enter` chega sem valor, para a pessoa digitar.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct FoundValue {
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub to_enter: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum FoundTransport {
    LocalStdio {
        command: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: Vec<FoundValue>,
    },
    RemoteHttp {
        url: String,
        #[serde(default)]
        headers: Vec<FoundValue>,
        #[serde(default)]
        bearer: Option<FoundValue>,
        #[serde(default)]
        oauth_client_id: Option<String>,
        #[serde(default)]
        oauth: bool,
    },
}

/// Onde o MCP apareceu. O agente fica texto: agente novo de um servidor mais novo não derruba a leitura.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct FoundSource {
    pub agent: String,
    #[serde(default)]
    pub account: String,
    pub file: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub disabled: bool,
}

/// MCP que algum agente desta máquina carrega (`GET /api/integrations/catalog/agents`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct FoundServer {
    pub name: String,
    pub suggested_id: String,
    /// Ausente quando o Hangar não fala o transporte (`unsupported`).
    #[serde(default)]
    pub transport: Option<FoundTransport>,
    #[serde(default)]
    pub unsupported: Option<String>,
    #[serde(default)]
    pub dropped: Vec<String>,
    #[serde(default)]
    pub sources: Vec<FoundSource>,
    #[serde(default)]
    pub added_as: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct UnreadableAgentFile {
    pub file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(super) struct AgentScan {
    #[serde(default)]
    pub servers: Vec<FoundServer>,
    #[serde(default)]
    pub unreadable: Vec<UnreadableAgentFile>,
}

/// O que o Adicionar de "Encontradas nos seus agentes" traz ao formulário além dos campos de sempre.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FoundPrefill {
    /// Agentes de onde veio (ícones da nota do topo) e o resumo "Claude, Codex · N arquivos".
    agents: Vec<String>,
    summary: String,
    dropped: Vec<String>,
    /// Variáveis (stdio) ou cabeçalhos (HTTP), cada um no próprio campo do formulário.
    values: Vec<FoundValue>,
    bearer_to_enter: bool,
    oauth_again: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TransportKind {
    RemoteHttp,
    LocalStdio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuthKindChoice {
    OAuthDcr,
    OAuthManualClient,
    Bearer,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FormDraft {
    pub is_edit: bool,
    pub id: String,
    pub name: String,
    pub preset: Option<String>,
    pub enabled: bool,
    pub transport: TransportKind,
    pub url: String,
    pub existing_headers: Vec<String>,
    pub removed_headers: BTreeSet<String>,
    pub new_headers_raw: String,
    pub command_raw: String,
    pub cwd: String,
    pub existing_env_keys: Vec<String>,
    pub removed_env_keys: BTreeSet<String>,
    pub new_env_raw: String,
    pub auth_kind: AuthKindChoice,
    pub client_id: String,
    pub client_secret: String,
    reuse_google_credentials_from: Option<String>,
    pub scopes_raw: String,
    pub bearer_token: String,
    pub policy: PermissionPolicy,
    pub pinned: bool,
    pub projects_raw: String,
    /// Comando formatado na abertura da edição junto do vetor original, para preservar argumentos com espaços/quebras sem reedição.
    pub original_command: Option<(String, Vec<String>)>,
    /// Transporte salvo ao abrir a edição, para omitir `transport` do PATCH quando nada nele mudar.
    pub original_transport: Option<Transport>,
    /// Autenticação salva ao abrir a edição: a do app do Hangar trava a conexão.
    pub original_auth: Option<AuthConfig>,
    /// Política salva ao abrir a edição, para omitir `policy` do PATCH quando não for alterada.
    pub original_policy: Option<PermissionPolicy>,
}

enum FormMode {
    Preset(CatalogPreset),
    Custom,
    Edit(IntegrationItem, Option<CatalogPreset>),
    /// Adicionar de "Encontradas nos seus agentes": a criação de sempre, já preenchida.
    Found(FoundServer),
}

/// Retorno da última ação numa integração (Testar, Autenticar, Ativa…), mostrado no card dela.
#[derive(Clone)]
enum Feedback {
    Info(String),
    /// Andamento do login (abrindo, conclua no navegador): some sozinho quando a integração deixa de pedir login.
    Pending(String),
    Error(String),
}

struct PendingHandoff {
    handoff_id: u64,
    integration_id: String,
    authorize_url: String,
    reason: String,
}

pub(super) struct IntegrationsPage {
    api: Api,
    runtime: Arc<Runtime>,
    hangar: WeakEntity<Hangar>,
    seq: u64,
    catalog_seq: u64,
    oauth_start_seq: u64,
    tools_epoch: u64,
    tools_seq: HashMap<String, u64>,
    handoff_seq: u64,
    items: Option<Result<Vec<IntegrationItem>, String>>,
    catalog: Option<Result<Vec<CatalogPreset>, String>>,
    tools: HashMap<String, Vec<ToolSummary>>,
    tools_errors: HashMap<String, String>,
    loading_tools: HashSet<String>,
    pending_tools_reload: HashSet<String>,
    open_tools: HashSet<String>,
    busy: HashSet<String>,
    /// Presets do catálogo cuja integração está sendo criada pelo "Conectar".
    creating: HashSet<String>,
    testing: HashSet<String>,
    feedback: HashMap<String, Feedback>,
    /// Integração recém-criada: a página rola até ela uma vez e o card acende e apaga.
    fresh: Option<(String, Instant)>,
    reveal: Rc<Cell<bool>>,
    notice: Option<String>,
    handoff: Option<PendingHandoff>,
    found_seq: u64,
    /// MCPs achados na configuração dos agentes desta máquina.
    found: Option<Result<AgentScan, String>>,
    /// Agente escolhido em "Mostrar de"; `None` = todos.
    found_filter: Option<String>,
}

struct IntegrationForm {
    api: Api,
    runtime: Arc<Runtime>,
    page: WeakEntity<IntegrationsPage>,
    is_edit: bool,
    preset: Option<String>,
    url_editable: bool,
    preset_auth: Option<PresetAuthKind>,
    setup_guide: Option<SetupGuide>,
    enabled: bool,
    transport: TransportKind,
    auth_kind: AuthKindChoice,
    policy: PermissionPolicy,
    pinned: bool,
    id_input: Entity<InputState>,
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
    existing_headers: Vec<String>,
    removed_headers: BTreeSet<String>,
    headers_input: Entity<TextareaState>,
    command_input: Entity<TextareaState>,
    cwd_input: Entity<InputState>,
    existing_env_keys: Vec<String>,
    removed_env_keys: BTreeSet<String>,
    env_input: Entity<TextareaState>,
    client_id_input: Entity<InputState>,
    client_secret_input: Entity<InputState>,
    google_credential_sources: Vec<(String, String)>,
    reuse_google_credentials_from: Option<String>,
    scopes_input: Entity<InputState>,
    bearer_input: Entity<InputState>,
    projects_input: Entity<TextareaState>,
    original_command: Option<(String, Vec<String>)>,
    original_transport: Option<Transport>,
    original_auth: Option<AuthConfig>,
    original_policy: Option<PermissionPolicy>,
    found: Option<FoundPrefill>,
    /// Um campo por valor de `found.values`; só entram no rascunho no transporte de onde vieram.
    found_inputs: Vec<Entity<InputState>>,
    found_transport: TransportKind,
    saving: bool,
    error: Option<String>,
}

struct InitialFormValues {
    is_edit: bool,
    id: String,
    name: String,
    preset: Option<String>,
    url_editable: bool,
    preset_auth: Option<PresetAuthKind>,
    setup_guide: Option<SetupGuide>,
    enabled: bool,
    transport: TransportKind,
    url: String,
    existing_headers: Vec<String>,
    command: String,
    cwd: String,
    existing_env_keys: Vec<String>,
    auth_kind: AuthKindChoice,
    client_id: String,
    scopes: String,
    policy: PermissionPolicy,
    pinned: bool,
    projects: String,
    original_command: Option<(String, Vec<String>)>,
    original_transport: Option<Transport>,
    original_auth: Option<AuthConfig>,
    original_policy: Option<PermissionPolicy>,
    bearer: String,
    found: Option<FoundPrefill>,
}

impl IntegrationsPage {
    fn new(
        api: Api,
        runtime: Arc<Runtime>,
        hangar: WeakEntity<Hangar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut page = Self {
            api,
            runtime,
            hangar,
            seq: 0,
            catalog_seq: 0,
            oauth_start_seq: 0,
            tools_epoch: 0,
            tools_seq: HashMap::new(),
            handoff_seq: 0,
            items: None,
            catalog: None,
            tools: HashMap::new(),
            tools_errors: HashMap::new(),
            loading_tools: HashSet::new(),
            pending_tools_reload: HashSet::new(),
            open_tools: HashSet::new(),
            busy: HashSet::new(),
            creating: HashSet::new(),
            testing: HashSet::new(),
            feedback: HashMap::new(),
            fresh: None,
            reveal: Rc::new(Cell::new(false)),
            notice: None,
            handoff: None,
            found_seq: 0,
            found: None,
            found_filter: None,
        };
        page.load(window, cx);
        page
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.seq += 1;
        self.catalog_seq += 1;
        self.tools_epoch += 1;
        let seq = self.seq;
        let catalog_seq = self.catalog_seq;
        self.items = None;
        self.catalog = None;
        self.tools_errors.clear();
        self.pending_tools_reload.clear();
        self.tools_seq.clear();
        self.feedback.clear();
        let api_list = self.api.clone();
        run(
            &self.runtime,
            async move { api_list.server_read(&["integrations"], &[], READ_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                if seq != this.seq {
                    return;
                }
                let parsed = result
                    .map_err(|e| integrations_failure(&e))
                    .and_then(|v| {
                        serde_json::from_value::<IntegrationsListResponse>(v)
                            .map(|r| r.integrations)
                            .map_err(|_| tr("invalid_response"))
                    });
                if let Ok(list) = parsed {
                    this.reconcile_loaded_items(list, window, cx);
                    return;
                }
                this.items = Some(parsed);
            },
        );
        let api_cat = self.api.clone();
        run(
            &self.runtime,
            async move { api_cat.server_read(&["integrations", "catalog"], &[], READ_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, _, _| {
                if catalog_seq != this.catalog_seq {
                    return;
                }
                this.catalog = Some(
                    result
                        .map_err(|e| integrations_failure(&e))
                        .and_then(|v| {
                            serde_json::from_value::<CatalogResponse>(v)
                                .map(|r| r.presets)
                                .map_err(|_| tr("invalid_response"))
                        }),
                );
            },
        );
        self.load_found(true, window, cx);
        cx.notify();
    }

    /// Relê os MCPs dos agentes. `reset` volta ao "carregando" (Atualizar, Tentar de novo); depois de salvar, a lista
    /// antiga fica na tela até a nova chegar.
    fn load_found(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.found_seq += 1;
        let seq = self.found_seq;
        if reset {
            self.found = None;
        }
        let api = self.api.clone();
        run(
            &self.runtime,
            async move { api.server_read(&["integrations", "catalog", "agents"], &[], READ_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, _, _| {
                if seq != this.found_seq {
                    return;
                }
                this.found = Some(result.map_err(|e| integrations_failure(&e)).and_then(|v| {
                    serde_json::from_value::<AgentScan>(v).map_err(|_| tr("invalid_response"))
                }));
            },
        );
        cx.notify();
    }

    fn reconcile_loaded_items(
        &mut self,
        list: Vec<IntegrationItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let alive: HashSet<String> = list.iter().map(|it| it.id.clone()).collect();
        // Invalida cache das seções fechadas e revalida `effective_access` nas seções abertas.
        self.tools.clear();
        self.tools_errors.retain(|id, _| alive.contains(id));
        self.open_tools.retain(|id| alive.contains(id));
        let open_ids: Vec<String> = self.open_tools.iter().cloned().collect();
        self.items = Some(Ok(list));
        self.settle_pending_logins();
        for id in open_ids {
            self.load_tools(&id, window, cx);
        }
    }

    /// Login concluído (Conectada) ou recusado (Erro): a nota de andamento sai de vez, para não voltar quando o token vencer.
    fn settle_pending_logins(&mut self) {
        let Some(Ok(list)) = self.items.as_ref() else { return };
        let settled: HashSet<String> = list
            .iter()
            .filter(|it| matches!(it.status, IntegrationStatus::Ready | IntegrationStatus::Error))
            .map(|it| it.id.clone())
            .collect();
        self.feedback.retain(|id, fb| !(matches!(fb, Feedback::Pending(_)) && settled.contains(id)));
    }

    pub(super) fn reload_items(&mut self, reconcile_tools: bool, window: &mut Window, cx: &mut Context<Self>) {
        let seq = self.seq;
        let api = self.api.clone();
        run(
            &self.runtime,
            async move { api.server_read(&["integrations"], &[], READ_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                if seq != this.seq {
                    return;
                }
                match result
                    .map_err(|e| integrations_failure(&e))
                    .and_then(|v| {
                        serde_json::from_value::<IntegrationsListResponse>(v)
                            .map(|r| r.integrations)
                            .map_err(|_| tr("invalid_response"))
                    }) {
                    Ok(list) if reconcile_tools => this.reconcile_loaded_items(list, window, cx),
                    Ok(list) => {
                        this.items = Some(Ok(list));
                        this.settle_pending_logins();
                    }
                    Err(msg) if this.items.is_none() => this.items = Some(Err(msg)),
                    Err(_) => {}
                }
            },
        );
    }

    fn next_tools_seq(&mut self, id: &str) -> u64 {
        let entry = self.tools_seq.entry(id.to_owned()).or_insert(0);
        *entry += 1;
        *entry
    }

    fn current_tools_seq(&self, id: &str) -> u64 {
        self.tools_seq.get(id).copied().unwrap_or(0)
    }

    fn bump_tools_seq(&mut self, id: &str) {
        let _ = self.next_tools_seq(id);
    }

    /// O catálogo já chegou e não traz o preset: a novidade que aponta para o cartão dele não tem onde aparecer.
    pub(crate) fn catalog_lacks(&self, preset_id: &str) -> bool {
        matches!(&self.catalog, Some(Ok(presets)) if !presets.iter().any(|preset| preset.id == preset_id))
    }

    fn preset_for(&self, preset_id: Option<&str>) -> Option<CatalogPreset> {
        let id = preset_id?;
        self.catalog
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|p| p.id == id)
            .cloned()
    }

    fn open_form(&mut self, mode: FormMode, window: &mut Window, cx: &mut Context<Self>) {
        let title = match &mode {
            FormMode::Preset(p) => p.name.clone(),
            FormMode::Custom | FormMode::Found(_) => tr_shared("integrations_add_custom", &[]),
            FormMode::Edit(item, _) => format!("{} · {}", tr_shared("integrations_edit", &[]), item.name),
        };
        let existing = self
            .items
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let (api, runtime, page) = (self.api.clone(), self.runtime.clone(), cx.entity().downgrade());
        let form = cx.new(|cx| IntegrationForm::new(api, runtime, page, mode, existing, window, cx));
        let focus = form.read(cx).initial_focus().clone();
        window.open_dialog(cx, move |dialog, _, _| {
            popup::dialog(dialog)
                .w(px(560.))
                .title(title.clone())
                .child(form.clone())
        });
        window.on_next_frame(move |window, cx| focus.update(cx, |input, cx| input.focus(window, cx)));
    }

    fn saved(
        &mut self,
        created: bool,
        item: IntegrationItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Invalida leituras de lista anteriores à gravação confirmada.
        self.seq += 1;
        self.notice = None;
        self.feedback.insert(
            item.id.clone(),
            Feedback::Info(tr_shared(if created { "integrations_created" } else { "integrations_saved" }, &[])),
        );
        if created {
            self.fresh = Some((item.id.clone(), Instant::now()));
            self.reveal.set(true);
        }
        if let Some(Ok(list)) = self.items.as_mut() {
            if let Some(slot) = list.iter_mut().find(|existing| existing.id == item.id) {
                *slot = item.clone();
            } else {
                list.push(item.clone());
            }
        } else {
            // Se ainda não havia lista utilizável (ex.: POST terminou antes do primeiro GET), busca e reconcilia a lista.
            self.items = None;
            self.reload_items(true, window, cx);
        }
        self.tools_errors.remove(&item.id);
        self.tools.remove(&item.id);
        self.load_tools(&item.id, window, cx);
        if should_auto_start_oauth(created, &item) {
            self.start_oauth(item.id.clone(), window, cx);
        }
        // O achado com o mesmo destino passa a "Já adicionada".
        self.load_found(false, window, cx);
        cx.notify();
    }

    fn patch_field(&mut self, id: String, body: Value, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert(id.clone()) {
            return;
        }
        self.notice = None;
        self.feedback.remove(&id);
        let (api, path) = (self.api.clone(), id.clone());
        run(
            &self.runtime,
            async move {
                api.server_send(reqwest::Method::PATCH, &["integrations", &path], Some(body), MUTATION_SECONDS)
                    .await
            },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.busy.remove(&id);
                match result {
                    Ok(value) => {
                        // Evita que um reload_items iniciado antes do PATCH sobrescreva o item atualizado.
                        this.seq += 1;
                        if let Some(updated) = value
                            .get("integration")
                            .cloned()
                            .and_then(|v| serde_json::from_value::<IntegrationItem>(v).ok())
                            && let Some(Ok(list)) = this.items.as_mut()
                            && let Some(slot) = list.iter_mut().find(|item| item.id == updated.id)
                        {
                            *slot = updated;
                        } else if this.items.is_none() {
                            // Se Atualizar estava em voo e foi invalidado por `this.seq += 1`, dispara leitura substituta.
                            this.reload_items(true, window, cx);
                        }
                        if this.open_tools.contains(&id) {
                            this.load_tools(&id, window, cx);
                        } else {
                            this.bump_tools_seq(&id);
                            this.tools.remove(&id);
                            this.tools_errors.remove(&id);
                        }
                    }
                    Err(error) => {
                        this.feedback.insert(id, Feedback::Error(integrations_failure(&error)));
                    }
                }
            },
        );
        cx.notify();
    }

    fn set_enabled(&mut self, id: String, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.patch_field(id, json!({ "enabled": on }), window, cx);
    }

    fn set_policy(&mut self, id: String, policy: PermissionPolicy, window: &mut Window, cx: &mut Context<Self>) {
        self.patch_field(id, json!({ "policy": policy }), window, cx);
    }

    fn set_pinned(&mut self, id: String, pinned: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.patch_field(id, json!({ "pinned": pinned }), window, cx);
    }

    fn toggle_allowed_tool(
        &mut self,
        id: String,
        tool_name: String,
        allow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.patch_field(id, build_tool_toggle_patch(&tool_name, allow), window, cx);
    }

    fn test_connection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.testing.insert(id.clone()) {
            return;
        }
        self.notice = None;
        self.feedback.remove(&id);
        let (api, path) = (self.api.clone(), id.clone());
        run(
            &self.runtime,
            async move {
                api.server_send(reqwest::Method::POST, &["integrations", &path, "test"], None, TEST_SECONDS)
                    .await
            },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.testing.remove(&id);
                match result {
                    Ok(value) => {
                        let tools = value
                            .get("tools")
                            .cloned()
                            .and_then(|v| serde_json::from_value::<Vec<ToolSummary>>(v).ok())
                            .unwrap_or_default();
                        let count = tools.len().to_string();
                        let ok = tr_shared("integrations_test_ok", &[("n", &count)]);
                        // Conta que o teste leu: confirma em qual time e usuário entrou.
                        let account = value.get("account_label").and_then(Value::as_str);
                        this.tools_errors.remove(&id);
                        this.bump_tools_seq(&id);
                        this.tools.insert(id.clone(), tools);
                        this.open_tools.insert(id.clone());
                        this.feedback.insert(
                            id.clone(),
                            Feedback::Info(account.map_or_else(|| ok.clone(), |acc| format!("{ok} · {acc}"))),
                        );
                        this.seq += 1;
                        this.reload_items(false, window, cx);
                    }
                    Err(error) => {
                        this.feedback.insert(id.clone(), Feedback::Error(integrations_failure(&error)));
                        this.seq += 1;
                        this.reload_items(false, window, cx);
                    }
                }
            },
        );
        cx.notify();
    }

    fn start_oauth(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert(id.clone()) {
            return;
        }
        self.oauth_start_seq += 1;
        let start_seq = self.oauth_start_seq;
        self.notice = None;
        self.feedback
            .insert(id.clone(), Feedback::Pending(tr_shared("integrations_oauth_opening", &[])));
        self.handoff = None;
        let (api, path) = (self.api.clone(), id.clone());
        let start_body = oauth_start_body(&api);
        run(
            &self.runtime,
            async move {
                api.server_send(
                    reqwest::Method::POST,
                    &["integrations", &path, "oauth", "start"],
                    Some(start_body),
                    MUTATION_SECONDS,
                )
                .await
            },
            window,
            cx,
            move |this: &mut Self, result, _, cx| {
                this.busy.remove(&id);
                if start_seq != this.oauth_start_seq {
                    // Outra tentativa de login começou depois: a nota "abrindo" desta não vale mais.
                    if matches!(this.feedback.get(&id), Some(Feedback::Pending(_))) {
                        this.feedback.remove(&id);
                    }
                    return;
                }
                match result {
                    Ok(value) => match serde_json::from_value::<OAuthStartResponse>(value) {
                        Ok(OAuthStartResponse::OpenUrl { authorize_url, .. }) => {
                            if let Some(safe) = safe_authorize_url(&authorize_url) {
                                // O retorno do app do Hangar (hangar://) volta a este app: ele repassa ao servidor certo.
                                super::oauth_callback::remember_pending(&authorize_url, &this.api);
                                cx.open_url(&safe);
                                this.feedback.insert(
                                    id,
                                    Feedback::Pending(tr_shared("integrations_oauth_started", &[])),
                                );
                            } else {
                                this.feedback.insert(id, Feedback::Error(tr("invalid_response")));
                            }
                        }
                        Ok(OAuthStartResponse::HandoffDesktop {
                            authorize_url,
                            reason,
                            ..
                        }) => {
                            this.feedback.remove(&id);
                            this.handoff_seq += 1;
                            this.handoff = Some(PendingHandoff {
                                handoff_id: this.handoff_seq,
                                integration_id: id,
                                authorize_url,
                                reason,
                            });
                        }
                        Err(_) => {
                            this.feedback.insert(id, Feedback::Error(tr("invalid_response")));
                        }
                    },
                    Err(error) => {
                        this.feedback.insert(id, Feedback::Error(integrations_failure(&error)));
                    }
                }
            },
        );
        cx.notify();
    }

    /// "Conectar" do app do Hangar: cria a integração e o `saved` já abre o login no navegador.
    fn connect_hangar_app(&mut self, preset: CatalogPreset, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.items.as_ref().and_then(|r| r.as_ref().ok()).map(Vec::as_slice).unwrap_or(&[]);
        let Some(body) = hangar_app_create_body(&preset, existing) else {
            self.notice = Some(tr_shared("integrations_unknown_kind", &[]));
            cx.notify();
            return;
        };
        let key = preset.id.clone();
        if !self.creating.insert(key.clone()) {
            return;
        }
        self.notice = None;
        let api = self.api.clone();
        run(
            &self.runtime,
            async move { api.server_send(reqwest::Method::POST, &["integrations"], Some(body), MUTATION_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.creating.remove(&key);
                let created = result.map_err(|e| integrations_failure(&e)).and_then(|v| {
                    v.get("integration")
                        .cloned()
                        .and_then(|v| serde_json::from_value::<IntegrationItem>(v).ok())
                        .ok_or_else(|| tr("invalid_response"))
                });
                match created {
                    Ok(item) => this.saved(true, item, window, cx),
                    Err(err) => this.notice = Some(err),
                }
            },
        );
        cx.notify();
    }

    fn open_handoff_on_desktop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(handoff) = self.handoff.as_ref() else {
            return;
        };
        let (handoff_id, id, authorize_url) = (
            handoff.handoff_id,
            handoff.integration_id.clone(),
            handoff.authorize_url.clone(),
        );
        if !self.busy.insert(id.clone()) {
            return;
        }
        let api = self.api.clone();
        let path = id.clone();
        run(
            &self.runtime,
            async move {
                api.server_send(
                    reqwest::Method::POST,
                    &["integrations", &path, "oauth", "open-on-desktop"],
                    Some(json!({ "authorize_url": authorize_url })),
                    MUTATION_SECONDS,
                )
                .await
            },
            window,
            cx,
            move |this: &mut Self, result, _, _| {
                this.busy.remove(&id);
                let same_handoff = this
                    .handoff
                    .as_ref()
                    .is_some_and(|h| h.handoff_id == handoff_id);
                match result {
                    Ok(_) => {
                        // Não apaga o handoff de outra integração aberta enquanto esta chamada estava em voo.
                        if same_handoff {
                            this.handoff = None;
                        }
                        if same_handoff || this.handoff.is_none() {
                            this.feedback.insert(
                                id,
                                Feedback::Pending(tr_shared("integrations_oauth_desktop_opened", &[])),
                            );
                        }
                    }
                    Err(error) => {
                        if same_handoff || this.handoff.is_none() {
                            this.feedback.insert(id, Feedback::Error(integrations_failure(&error)));
                        }
                    }
                }
            },
        );
        cx.notify();
    }

    fn toggle_tools(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_tools.remove(&id) {
            cx.notify();
            return;
        }
        self.open_tools.insert(id.clone());
        if !self.tools.contains_key(&id) {
            self.load_tools(&id, window, cx);
        }
        cx.notify();
    }

    fn load_tools(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = id.to_owned();
        if !self.loading_tools.insert(id.clone()) {
            // Nova leitura pedida após mudança de política: reexecuta assim que o GET em voo voltar.
            self.pending_tools_reload.insert(id);
            return;
        }
        self.tools_errors.remove(&id);
        let seq = self.next_tools_seq(&id);
        let epoch = self.tools_epoch;
        let (api, path) = (self.api.clone(), id.clone());
        run(
            &self.runtime,
            async move { api.server_read(&["integrations", &path, "tools"], &[], READ_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.loading_tools.remove(&id);
                if epoch != this.tools_epoch {
                    // Descarta o resultado obsoleto sem perder eventual releitura pedida após Atualizar.
                    if this.pending_tools_reload.remove(&id)
                        && this
                            .items
                            .as_ref()
                            .is_some_and(|res| res.as_ref().is_ok_and(|list| list.iter().any(|it| it.id == id)))
                    {
                        this.load_tools(&id, window, cx);
                    }
                    return;
                }
                if this.pending_tools_reload.remove(&id) {
                    this.load_tools(&id, window, cx);
                    return;
                }
                if seq != this.current_tools_seq(&id) {
                    return;
                }
                match result {
                    Ok(value) => match serde_json::from_value::<ToolsResponse>(value) {
                        Ok(parsed) => {
                            this.tools_errors.remove(&id);
                            this.tools.insert(id, parsed.tools);
                        }
                        Err(_) => {
                            this.tools_errors.insert(id, tr("invalid_response"));
                        }
                    },
                    Err(error) => {
                        this.tools_errors.insert(id, integrations_failure(&error));
                    }
                }
            },
        );
    }

    fn confirm_remove(&mut self, item: &IntegrationItem, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        let (id, name) = (item.id.clone(), item.name.clone());
        let title = tr_shared("integrations_remove_confirm", &[("name", &name)]);
        let remove_label = tr_shared("integrations_remove", &[]);
        chrome::confirm_alert(
            window,
            cx,
            title,
            String::new(),
            remove_label,
            ButtonVariant::Danger,
            move |window, cx| {
                let id = id.clone();
                let _ = page.update(cx, |this, cx| this.remove(id, window, cx));
                true
            },
        );
    }

    fn remove(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert(id.clone()) {
            return;
        }
        self.notice = None;
        self.feedback.remove(&id);
        let (api, path) = (self.api.clone(), id.clone());
        run(
            &self.runtime,
            async move {
                api.server_send(reqwest::Method::DELETE, &["integrations", &path], None, MUTATION_SECONDS)
                    .await
            },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.busy.remove(&id);
                match result {
                    Ok(_) => {
                        this.seq += 1;
                        this.open_tools.remove(&id);
                        this.tools.remove(&id);
                        this.tools_errors.remove(&id);
                        this.pending_tools_reload.remove(&id);
                        this.bump_tools_seq(&id);
                        if this.handoff.as_ref().is_some_and(|h| h.integration_id == id) {
                            this.handoff = None;
                        }
                        if let Some(Ok(list)) = this.items.as_mut() {
                            list.retain(|item| item.id != id);
                        } else if this.items.is_none() {
                            // Se Atualizar estava em voo e foi invalidado por `this.seq += 1`, dispara leitura substituta.
                            this.reload_items(true, window, cx);
                        }
                        this.feedback.remove(&id);
                        this.notice = Some(tr_shared("integrations_removed", &[]));
                        this.load_found(false, window, cx);
                    }
                    Err(error) => {
                        this.feedback.insert(id, Feedback::Error(integrations_failure(&error)));
                    }
                }
            },
        );
        cx.notify();
    }

    fn mark_section(&self, el: Div, key: &'static str, cx: &App) -> Div {
        match self.hangar.upgrade() {
            Some(hangar) => hangar.read(cx).mark(el, key),
            None => el,
        }
    }

    /// O cabeçalho fixo: Atualizar e a integração própria à direita, o aviso da última ação embaixo. `mark` é o destaque
    /// da busca, que mora no `Hangar`; ler o `Hangar` daqui, no meio do desenho dele, não daria.
    fn header(&self, mark: impl FnOnce(Div) -> Div, cx: &mut Context<Self>) -> PageHeader {
        let custom = mark(div().child(
            Button::new("integrations-add-custom")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label(tr_shared("integrations_add_custom", &[]))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_form(FormMode::Custom, window, cx);
                })),
        ));
        let refresh = Button::new("integrations-refresh")
            .outline()
            .small()
            .icon(IconName::RefreshCw)
            .label(tr_shared("integrations_refresh", &[]))
            .on_click(cx.listener(|this, _, window, cx| this.load(window, cx)));
        PageHeader::new(tr_shared("integrations_title", &[]))
            .lead(tr_shared("integrations_subtitle", &[]))
            .action(refresh)
            .action(custom)
            .when_some(self.notice.clone(), |header, notice| {
                header.note(div().id("integrations-notice").role(Role::Status).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(notice))
            })
    }

    fn render_configured(&self, items: &[IntegrationItem], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let head = self.mark_section(
            section_head(
                IconName::Plug,
                tr_shared("integrations_configured_heading", &[]),
                None,
                None,
                px(16.),
            ),
            "integrations_search_row_configured",
            cx,
        );
        // O cabeçalho da seção mora no topo da caixa, com o tom que o separa das linhas.
        let body = if items.is_empty() {
            div()
                .px_4()
                .py(px(18.))
                .child(muted(tr_shared("integrations_empty", &[])))
                .into_any_element()
        } else {
            div()
                .id("integrations-configured")
                .role(Role::List)
                .aria_label(tr_shared("integrations_configured_heading", &[]))
                .flex()
                .flex_col()
                .children(items.iter().flat_map(|item| {
                    let open = self.open_tools.contains(&item.id);
                    std::iter::once(self.render_item(item, open, window, cx))
                        .chain(open.then(|| self.render_tools(item, cx)))
                }))
                .into_any_element()
        };
        settings_box().child(head).child(body).into_any_element()
    }

    fn render_item(
        &self,
        item: &IntegrationItem,
        tools_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = item.id.clone();
        let busy = self.busy.contains(&id);
        let testing = self.testing.contains(&id);
        let locked = busy || testing;
        let (status_text, status_fg, status_bg) = status_presentation(item.status);
        let unknown = item.is_unknown();
        let hangar_app = item.auth == AuthConfig::OAuthHangarApp;
        let transport_summary = match &item.transport {
            // Google pelo app do Hangar: a conta (e-mail) diz mais que o endereço fixo do preset.
            Transport::RemoteHttp { url, .. } if !unknown && hangar_app => item.account_label.clone().unwrap_or_else(|| url.clone()),
            Transport::RemoteHttp { url, .. } if !unknown => url.clone(),
            Transport::LocalStdio { command, .. } if !unknown => command.join(" "),
            Transport::Builtin { .. } if !unknown => item
                .account_label
                .clone()
                .unwrap_or_else(|| tr_shared("integrations_transport_builtin", &[])),
            _ => tr_shared("integrations_unknown_kind", &[]),
        };
        let is_oauth = item.is_oauth();
        let needs_auth = is_oauth
            && matches!(
                item.status,
                IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired | IntegrationStatus::Error
            );
        let google_hint = google_hint_key(item.preset.as_deref(), hangar_app, item.status).map(|key| tr_shared(key, &[]));

        let (projects_badge, projects_tooltip) = if item.projects.is_empty() {
            (
                tr_shared("integrations_projects_all", &[]),
                tr_shared("integrations_field_projects_hint", &[]),
            )
        } else {
            (
                tr_shared(
                    "integrations_projects_count",
                    &[("n", &item.projects.len().to_string())],
                ),
                item.projects.join("\n"),
            )
        };
        let projects_item = item.clone();
        let projects_preset = self.preset_for(item.preset.as_deref());
        let projects_btn = Button::new(SharedString::from(format!("integrations-projects-{id}")))
            .ghost()
            .xsmall()
            .label(projects_badge)
            .tooltip(projects_tooltip)
            .disabled(locked || unknown)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_form(
                    FormMode::Edit(projects_item.clone(), projects_preset.clone()),
                    window,
                    cx,
                );
            }));

        let page = cx.entity().downgrade();
        let id_policy = id.clone();
        let current_policy = item.policy;
        let policy_btn = Button::new(SharedString::from(format!("integrations-policy-{id}")))
            .outline()
            .xsmall()
            .disabled(locked)
            .label(policy_label(current_policy, true))
            .tooltip(policy_label(current_policy, false))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu);
                for policy in [
                    PermissionPolicy::ReadFreeAskWrite,
                    PermissionPolicy::AllowAll,
                    PermissionPolicy::ReadOnly,
                ] {
                    let page = page.clone();
                    let id_policy = id_policy.clone();
                    menu = menu.item(
                        PopupMenuItem::new(policy_label(policy, false))
                            .checked(current_policy == policy)
                            .on_click(move |_, window, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.set_policy(id_policy.clone(), policy, window, cx);
                                });
                            }),
                    );
                }
                menu
            });

        let id_pin = id.clone();
        let pinned = item.pinned;
        let pin_check = Checkbox::new(SharedString::from(format!("integrations-pin-{id}")))
            .small()
            .label(tr_shared("integrations_field_pinned", &[]))
            .checked(pinned)
            .disabled(locked)
            .on_click(cx.listener(move |this, on: &bool, window, cx| {
                this.set_pinned(id_pin.clone(), *on, window, cx);
            }));

        let id_enable = id.clone();
        let enable_switch = Switch::new(SharedString::from(format!("integrations-enable-{id}")))
            .checked(item.enabled)
            .disabled(locked)
            .accessibility_label(format!("{} · {}", tr_shared("integrations_enabled", &[]), item.name))
            .tooltip(tr_shared("integrations_enabled", &[]))
            .on_click(cx.listener(move |this, on: &bool, window, cx| {
                this.set_enabled(id_enable.clone(), *on, window, cx);
            }));

        let id_oauth = id.clone();
        let oauth_label = tr_shared(
            match item.status {
                IntegrationStatus::AuthRequired if hangar_app => "integrations_connect",
                IntegrationStatus::AuthRequired => "integrations_authorize",
                _ => "integrations_reconnect",
            },
            &[],
        );
        let feedback = self.feedback.get(&id).cloned();
        // O erro da ação que a pessoa acabou de fazer explica mais que o `last_error` guardado: um aviso vermelho por vez.
        let shown_error = match &feedback {
            Some(Feedback::Error(err)) => Some(err.clone()),
            _ => item.last_error.clone().filter(|err| !err.is_empty() && item.status != IntegrationStatus::Ready),
        };
        let waiting_login = matches!(item.status, IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired);
        let info = match feedback {
            Some(Feedback::Info(text)) => Some(text),
            Some(Feedback::Pending(text)) if waiting_login => Some(text),
            _ => None,
        };
        let oauth_btn = is_oauth.then(|| {
            let btn = Button::new(SharedString::from(format!("integrations-oauth-{id}")))
                .xsmall()
                .disabled(locked || !item.enabled)
                .label(oauth_label);
            let btn = if needs_auth { btn.primary() } else { btn.outline() };
            btn.on_click(cx.listener(move |this, _, window, cx| {
                this.start_oauth(id_oauth.clone(), window, cx);
            }))
        });

        // Token pessoal ainda não salvo: o caminho é a edição, onde fica o campo do token.
        let token_btn = item.offers_token().then(|| {
            let token_item = item.clone();
            let token_preset = self.preset_for(item.preset.as_deref());
            Button::new(SharedString::from(format!("integrations-token-{id}")))
                .primary()
                .xsmall()
                .disabled(locked)
                .label(tr_shared("integrations_add_token", &[]))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_form(FormMode::Edit(token_item.clone(), token_preset.clone()), window, cx);
                }))
        });

        let id_test = id.clone();
        let test_btn = Button::new(SharedString::from(format!("integrations-test-{id}")))
            .outline()
            .xsmall()
            .loading(testing)
            .disabled(locked || !item.enabled)
            .label(tr_shared(
                if testing { "integrations_testing" } else { "integrations_test" },
                &[],
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.test_connection(id_test.clone(), window, cx);
            }));

        let id_tools = id.clone();
        let tools_btn = Button::new(SharedString::from(format!("integrations-tools-btn-{id}")))
            .ghost()
            .xsmall()
            .icon(if tools_open { IconName::ChevronUp } else { IconName::ChevronDown })
            .label(tr_shared("integrations_tools_heading", &[]))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_tools(id_tools.clone(), window, cx);
            }));

        let edit_item = item.clone();
        let edit_preset = self.preset_for(item.preset.as_deref());
        let edit_btn = Button::new(SharedString::from(format!("integrations-edit-{id}")))
            .ghost()
            .xsmall()
            .icon(IconName::Pencil)
            .tooltip(tr_shared("integrations_edit", &[]))
            .accessibility_label(format!("{} · {}", tr_shared("integrations_edit", &[]), item.name))
            .disabled(locked || unknown)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_form(
                    FormMode::Edit(edit_item.clone(), edit_preset.clone()),
                    window,
                    cx,
                );
            }));

        let remove_item = item.clone();
        let remove_btn = Button::new(SharedString::from(format!("integrations-remove-{id}")))
            .ghost()
            .xsmall()
            .icon(IconName::Trash)
            .tooltip(tr_shared("integrations_remove", &[]))
            .accessibility_label(format!("{} · {}", tr_shared("integrations_remove", &[]), item.name))
            .disabled(locked)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_remove(&remove_item, window, cx);
            }));

        let local = matches!(item.transport, Transport::LocalStdio { .. });
        let icon = integration_icon(item.brand.as_ref(), &item.name, local, 40.).relative().child(
            div()
                .absolute()
                .right(px(-3.))
                .bottom(px(-3.))
                .size(px(12.))
                .rounded_full()
                .border_2()
                .border_color(theme::settings_card_ring())
                .bg(status_dot(item.status)),
        );
        // Recém-criada: a página rola até ela uma vez e o fundo acende e apaga, para a pessoa ver onde ela entrou.
        let glow = self.fresh.as_ref().filter(|(fresh, _)| *fresh == id).map(|(_, at)| {
            let t = (at.elapsed().as_secs_f32() / FRESH_GLOW.as_secs_f32()).min(1.);
            if t < 1. { motion::request_frame(window, cx); }
            // Aceso por inteiro no primeiro terço, para a pessoa achar o card; depois apaga.
            if t >= 1. { 0. } else if cx.reduce_motion() || t < 0.45 { 1. } else { let x = (t - 0.45) / 0.55; 1. - x * x }
        });
        let scroll = self.hangar.upgrade().map(|hangar| hangar.read(cx).settings_ui.scroll.clone());
        let reveal = (self.fresh.as_ref().is_some_and(|(fresh, _)| *fresh == id)).then(|| self.reveal.clone()).zip(scroll);

        div()
            .id(SharedString::from(format!("integrations-row-{id}")))
            .role(Role::ListItem)
            .aria_label(item.name.clone())
            .relative()
            .mt(px(-1.))
            .border_t_1()
            .border_color(theme::border())
            .px_4()
            .py(px(12.))
            .flex()
            .items_start()
            .gap(px(14.))
            .when_some(glow.filter(|g| *g > 0.), |el, g| {
                el.bg(theme::accent().opacity(0.24 * g))
                    .child(div().absolute().inset_0().border_2().border_color(theme::accent().opacity(g)))
            })
            .when_some(reveal, |el, (reveal, scroll)| el.child(super::settings::reveal_here(scroll, reveal)))
            .child(icon)
            .child(div().flex_1().min_w_0().flex().flex_col().gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().font_weight(FontWeight::MEDIUM).child(item.name.clone()))
                            .child(
                                div()
                                    .font_family(theme::MONO)
                                    .text_xs()
                                    .text_color(theme::faint())
                                    .child(item.id.clone()),
                            )
                            .child(chip(status_text, status_fg, status_bg)),
                    )
                    .child(enable_switch),
            )
            .child(
                div()
                    .text_xs()
                    .font_family(theme::MONO)
                    .text_color(theme::muted())
                    .truncate()
                    .child(transport_summary),
            )
            .when_some(shown_error, |el, err| {
                el.child(field_error(SharedString::from(format!("integrations-item-err-{id}")), err))
            })
            .when_some(info, |el, text| {
                el.child(
                    div()
                        .id(SharedString::from(format!("integrations-item-info-{id}")))
                        .role(Role::Status)
                        .text_sm()
                        .text_color(theme::muted())
                        .whitespace_normal()
                        .child(text),
                )
            })
            .when_some(google_hint, |el, hint| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme::warning_text())
                        .whitespace_normal()
                        .child(hint),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(policy_btn)
                    .child(projects_btn)
                    .child(pin_check)
                    .child(div().flex_1())
                    .children(oauth_btn)
                    .children(token_btn)
                    .child(test_btn)
                    .child(tools_btn)
                    .child(edit_btn)
                    .child(remove_btn),
            ))
            .into_any_element()
    }

    fn render_tools(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id.clone();
        let loading = self.loading_tools.contains(&id);
        let busy = self.busy.contains(&id);
        let body = if loading && !self.tools.contains_key(&id) {
            muted(tr_shared("integrations_loading", &[])).into_any_element()
        } else if let Some(reason) = self.tools_errors.get(&id) {
            let retry_id = id.clone();
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(field_error(
                    SharedString::from(format!("integrations-tools-err-{id}")),
                    tr_shared("integrations_tools_load_error", &[("reason", reason)]),
                ))
                .child(
                    div().child(
                        Button::new(SharedString::from(format!("integrations-tools-retry-{id}")))
                            .outline()
                            .xsmall()
                            .disabled(loading || busy)
                            .label(tr_shared("integrations_retry", &[]))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.load_tools(&retry_id, window, cx);
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element()
        } else {
            match self.tools.get(&id) {
                None => muted(tr_shared("integrations_tools_empty", &[])).into_any_element(),
                Some(tools) if tools.is_empty() => {
                    muted(tr_shared("integrations_tools_empty", &[])).into_any_element()
                }
                Some(tools) => div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(tools.iter().map(|tool| {
                        let tool_name = tool.name.clone();
                        let is_read = tool.read_only_hint == Some(true);
                        let (kind_text, kind_color) = if is_read {
                            (tr_shared("integrations_tool_read_only", &[]), theme::success_text())
                        } else {
                            (tr_shared("integrations_tool_write", &[]), theme::warning_text())
                        };
                        let (access_text, access_color) = tool_access_label(tool.effective_access);
                        let allowed = item.allowed_tools.contains(&tool_name);
                        let id_allow = id.clone();
                        let tool_allow = tool_name.clone();
                        div()
                            .p_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::boxed())
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_family(theme::MONO)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(tool_name.clone()),
                                    )
                                    .child(chip(kind_text, kind_color, theme::inset()))
                                    .child(chip(access_text, access_color, theme::inset()))
                                    .child(div().flex_1())
                                    .when(!is_read, |el| {
                                        el.child(
                                            Switch::new(SharedString::from(format!(
                                                "integrations-tool-allow-{id}-{tool_name}"
                                            )))
                                            .small()
                                            .label(tr_shared("integrations_tool_allow_always", &[]))
                                            .checked(allowed)
                                            .disabled(busy)
                                            .on_click(cx.listener(move |this, on: &bool, window, cx| {
                                                this.toggle_allowed_tool(
                                                    id_allow.clone(),
                                                    tool_allow.clone(),
                                                    *on,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            )
                            .when_some(
                                tool.description.clone().filter(|d| !d.trim().is_empty()),
                                |el, desc| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::muted())
                                            .whitespace_normal()
                                            .child(desc),
                                    )
                                },
                            )
                            .into_any_element()
                    }))
                    .into_any_element(),
            }
        };
        div()
            .id(SharedString::from(format!("integrations-tools-{id}")))
            .mt(px(-1.))
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::inset())
            .px_4()
            .py(px(12.))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::muted())
                    .child(tr_shared("integrations_tools_heading", &[])),
            )
            .child(body)
            .into_any_element()
    }

    fn render_catalog(&self, existing: &[IntegrationItem], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let head = self.mark_section(
            section_head(
                IconName::Globe,
                tr_shared("integrations_catalog_heading", &[]),
                Some(tr_shared("integrations_catalog_hint", &[])),
                None,
                // Fora de caixa: os cartões da grade é que levam a superfície.
                px(0.),
            ),
            "integrations_search_row_catalog",
            cx,
        );
        let body = match &self.catalog {
            None => div()
                .px_4()
                .py(px(14.))
                .child(muted(tr_shared("integrations_loading", &[])))
                .into_any_element(),
            Some(Err(err)) => alert_banner("integrations-catalog-error", err.clone()).into_any_element(),
            Some(Ok(presets)) if addable_presets(presets).next().is_none() => settings_box()
                .px_4()
                .py(px(14.))
                .child(muted(tr_shared("integrations_catalog_empty", &[])))
                .into_any_element(),
            Some(Ok(presets)) => {
                // Colunas pela largura da coluna da página (navegação e recuos fora, com teto); cada cartão tem no mínimo ~300px.
                let room = (f32::from(window.viewport_size().width) - 340.).min(COMFORT_WIDTH - 56.);
                let columns = ((room / 300.).floor() as u16).clamp(1, 4);
                div()
                    .id("integrations-catalog")
                    .role(Role::List)
                    .aria_label(tr_shared("integrations_catalog_heading", &[]))
                    .grid()
                    .grid_cols(columns)
                    .gap_3()
                    .children(addable_presets(presets).map(|preset| self.render_preset_card(preset, existing, cx)))
                    .into_any_element()
            }
        };
        div().flex().flex_col().gap_2().child(head).child(body).into_any_element()
    }

    /// Cartão do catálogo: quem é o serviço (logo e nome), como entra (selo do login), o que faz e o botão de conectar.
    /// Serviço já conectado mostra "Conectada" e o botão vira "Conectar conta", para outra conta do mesmo serviço.
    fn render_preset_card(&self, preset: &CatalogPreset, existing: &[IntegrationItem], cx: &mut Context<Self>) -> AnyElement {
        let connected = existing.iter().filter(|item| item.preset.as_deref() == Some(preset.id.as_str())).count();
        let preset_cloned = preset.clone();
        let hangar_app = preset.auth_kind == PresetAuthKind::OAuthHangarApp;
        let creating = self.creating.contains(&preset.id);
        let connect = preset_connect_button(preset, connected > 0)
            .loading(creating)
            .disabled(creating || preset.auth_kind == PresetAuthKind::Unknown)
            .on_click(cx.listener(move |this, _, window, cx| {
                // App do Hangar não tem o que preencher: o cartão cria direto e o login abre em seguida.
                if hangar_app {
                    this.connect_hangar_app(preset_cloned.clone(), window, cx);
                } else {
                    this.open_form(FormMode::Preset(preset_cloned.clone()), window, cx);
                }
            }));
        let card = preset_card_view(preset, connected > 0, true, connect.into_any_element())
            .hover(|style| style.border_color(theme::accent().opacity(0.6)));
        match preset.id.as_str() {
            SLACK_APP_PRESET => popup::anchor(card, crate::tour::anchors::SLACK_APP).into_any_element(),
            GMAIL_APP_PRESET => popup::anchor(card, crate::tour::anchors::GOOGLE_APP).into_any_element(),
            _ => card.into_any_element(),
        }
    }

    /// "Encontradas nos seus agentes": os MCPs que cada agente desta máquina carrega, com o Adicionar que abre a
    /// criação de sempre já preenchida.
    fn render_found(&self, cx: &mut Context<Self>) -> AnyElement {
        let scan = match &self.found {
            Some(Ok(scan)) => Some(scan),
            _ => None,
        };
        let agents = scan
            .map(|scan| found_agents(scan.servers.iter().flat_map(|server| &server.sources)))
            .unwrap_or_default();
        // Agente escolhido que sumiu na releitura volta a "todos".
        let filter = self.found_filter.clone().filter(|agent| agents.contains(agent));
        let picker = if agents.len() > 1 {
            Some(self.found_filter_button(agents, filter.clone(), cx).into_any_element())
        } else {
            None
        };
        let head = found_head(picker);
        let unreadable = scan.filter(|scan| !scan.unreadable.is_empty()).map(|scan| {
            let files: Vec<&str> = scan.unreadable.iter().map(|file| file.file.as_str()).collect();
            settings_alert_banner(
                theme::Alert::Warning,
                tr_shared("integrations_found_unreadable", &[("files", &files.join(", "))]),
            )
            .id("integrations-found-unreadable")
            .role(Role::Status)
        });
        let body = match &self.found {
            None => settings_box()
                .child(
                    div()
                        .id("integrations-found-loading")
                        .role(Role::Status)
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py(px(12.))
                        .text_size(px(13.))
                        .text_color(theme::muted())
                        .child(chrome::Spinner::new("integrations-found-spin", IconName::LoaderCircle, px(14.), theme::muted()))
                        .child(tr_shared("integrations_found_loading", &[])),
                )
                .into_any_element(),
            Some(Err(err)) => settings_box()
                .child(
                    div()
                        .id("integrations-found-error")
                        .role(Role::Alert)
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px_4()
                        .py(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().text_size(px(13.5)).child(tr_shared("integrations_found_error", &[])))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(theme::danger_text())
                                        .whitespace_normal()
                                        .child(err.clone()),
                                ),
                        )
                        .child(
                            Button::new("integrations-found-retry")
                                .outline()
                                .xsmall()
                                .label(tr_shared("integrations_retry", &[]))
                                .on_click(cx.listener(|this, _, window, cx| this.load_found(true, window, cx))),
                        ),
                )
                .into_any_element(),
            Some(Ok(scan)) if scan.servers.is_empty() => settings_box()
                .child(
                    div()
                        .px_4()
                        .py(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(13.5)).child(tr_shared("integrations_found_empty", &[])))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme::muted())
                                .whitespace_normal()
                                .child(tr_shared("integrations_found_empty_hint", &[])),
                        ),
                )
                .into_any_element(),
            Some(Ok(scan)) => self.render_found_table(scan, filter.as_deref(), cx),
        };
        let section = div().relative().flex().flex_col().gap_2().child(head).children(unreadable).child(body);
        // A dica só aparece com algo para adicionar.
        if scan.is_some_and(|scan| !scan.servers.is_empty()) {
            popup::anchor(section, crate::tour::anchors::INTEGRATIONS_FOUND).into_any_element()
        } else {
            section.into_any_element()
        }
    }

    /// "Mostrar de": todos os agentes ou um só; só existe com dois agentes ou mais.
    fn found_filter_button(&self, agents: Vec<String>, current: Option<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        found_filter_face(current.as_deref())
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let all = weak.clone();
                let mut menu = sidebar::menu_style(menu).item(
                    PopupMenuItem::new(tr_shared("integrations_found_filter_all", &[]))
                        .checked(current.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = all.update(cx, |this, cx| {
                                this.found_filter = None;
                                cx.notify();
                            });
                        }),
                );
                for agent in &agents {
                    let (weak, pick, shown) = (weak.clone(), agent.clone(), agent.clone());
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .children(chrome::provider_logo(&shown, 12., theme::text()))
                                .child(agent_name(&shown).to_owned())
                        })
                        .checked(current.as_deref() == Some(agent.as_str()))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.found_filter = Some(pick.clone());
                                cx.notify();
                            });
                        }),
                    );
                }
                menu
            })
    }

    fn render_found_table(&self, scan: &AgentScan, filter: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let shown = scan
            .servers
            .iter()
            .filter(|server| filter.is_none_or(|agent| server.sources.iter().any(|source| source.agent == agent)));
        found_table_view(FOUND_WIDTHS, shown.enumerate().map(|(ix, server)| self.render_found_row(ix, server, cx)))
            .into_any_element()
    }

    /// Linha do achado; o Adicionar abre a criação de sempre já preenchida.
    fn render_found_row(&self, ix: usize, server: &FoundServer, cx: &mut Context<Self>) -> AnyElement {
        found_row_view(ix, server, FOUND_WIDTHS, |button| {
            let found = server.clone();
            button
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_form(FormMode::Found(found.clone()), window, cx);
                }))
                .into_any_element()
        })
        .into_any_element()
    }
}

impl InitialFormValues {
    fn from_mode(mode: FormMode, existing: &[IntegrationItem]) -> Self {
        match mode {
            FormMode::Preset(p) => {
                let auth_kind = match p.auth_kind {
                    PresetAuthKind::None => AuthKindChoice::None,
                    PresetAuthKind::Bearer => AuthKindChoice::Bearer,
                    PresetAuthKind::OAuthDcr | PresetAuthKind::OAuthDcrOrBearer => {
                        AuthKindChoice::OAuthDcr
                    }
                    PresetAuthKind::OAuthManualClient => AuthKindChoice::OAuthManualClient,
                    // O app do Hangar não abre formulário: o cartão cria direto.
                    PresetAuthKind::OAuthHangarApp | PresetAuthKind::Unknown => AuthKindChoice::None,
                };
                Self {
                    is_edit: false,
                    id: suggest_preset_id(&p.id, existing),
                    name: p.name,
                    preset: Some(p.id),
                    url_editable: p.url_editable,
                    preset_auth: Some(p.auth_kind),
                    setup_guide: p.setup_guide,
                    enabled: true,
                    transport: TransportKind::RemoteHttp,
                    url: p.url,
                    existing_headers: Vec::new(),
                    command: String::new(),
                    cwd: String::new(),
                    existing_env_keys: Vec::new(),
                    auth_kind,
                    client_id: String::new(),
                    scopes: p.default_scopes.join(", "),
                    policy: PermissionPolicy::ReadFreeAskWrite,
                    pinned: false,
                    projects: String::new(),
                    original_command: None,
                    original_transport: None,
                    original_auth: None,
                    original_policy: None,
                    bearer: String::new(),
                    found: None,
                }
            }
            FormMode::Custom => Self {
                is_edit: false,
                id: String::new(),
                name: String::new(),
                preset: None,
                url_editable: true,
                preset_auth: None,
                setup_guide: None,
                enabled: true,
                transport: TransportKind::RemoteHttp,
                url: String::new(),
                existing_headers: Vec::new(),
                command: String::new(),
                cwd: String::new(),
                existing_env_keys: Vec::new(),
                auth_kind: AuthKindChoice::OAuthDcr,
                client_id: String::new(),
                scopes: String::new(),
                policy: PermissionPolicy::ReadFreeAskWrite,
                pinned: false,
                projects: String::new(),
                original_command: None,
                original_transport: None,
                original_auth: None,
                original_policy: None,
                bearer: String::new(),
                found: None,
            },
            FormMode::Found(server) => {
                let agents = found_agents(&server.sources);
                let summary = found_summary(&server.sources);
                let mut found = FoundPrefill { agents, summary, dropped: server.dropped, ..FoundPrefill::default() };
                let (mut transport, mut url, mut command, mut cwd) =
                    (TransportKind::RemoteHttp, String::new(), String::new(), String::new());
                let (mut auth_kind, mut client_id, mut bearer, mut original_command) =
                    (AuthKindChoice::None, String::new(), String::new(), None);
                match server.transport {
                    Some(FoundTransport::LocalStdio { command: argv, cwd: dir, env }) => {
                        transport = TransportKind::LocalStdio;
                        command = format_command_for_input(&argv);
                        // O vetor original vai inteiro enquanto o comando não for reeditado.
                        original_command = Some((command.clone(), argv));
                        cwd = dir.unwrap_or_default();
                        found.values = env;
                    }
                    Some(FoundTransport::RemoteHttp { url: address, headers, bearer: token, oauth_client_id, oauth }) => {
                        url = address;
                        found.values = headers;
                        match (token, oauth_client_id) {
                            (Some(token), _) => {
                                auth_kind = AuthKindChoice::Bearer;
                                found.bearer_to_enter = token.to_enter;
                                bearer = token.value;
                            }
                            (None, Some(id)) => {
                                auth_kind = AuthKindChoice::OAuthManualClient;
                                client_id = id;
                            }
                            (None, None) if oauth => {
                                auth_kind = AuthKindChoice::OAuthDcr;
                                found.oauth_again = true;
                            }
                            (None, None) => {}
                        }
                    }
                    None => {}
                }
                Self {
                    is_edit: false,
                    id: server.suggested_id,
                    name: server.name,
                    preset: None,
                    url_editable: true,
                    preset_auth: None,
                    setup_guide: None,
                    enabled: true,
                    transport,
                    url,
                    existing_headers: Vec::new(),
                    command,
                    cwd,
                    existing_env_keys: Vec::new(),
                    auth_kind,
                    client_id,
                    scopes: String::new(),
                    policy: PermissionPolicy::default(),
                    pinned: false,
                    projects: String::new(),
                    original_command,
                    original_transport: None,
                    original_auth: None,
                    original_policy: None,
                    bearer,
                    found: Some(found),
                }
            }
            FormMode::Edit(item, preset_meta) => {
                let original_transport = Some(item.transport.clone());
                let (transport, url, existing_headers, command, cwd, existing_env_keys, original_command) =
                    match &item.transport {
                        Transport::RemoteHttp { url, header_names } => (
                            TransportKind::RemoteHttp,
                            url.clone(),
                            header_names.clone(),
                            String::new(),
                            String::new(),
                            Vec::new(),
                            None,
                        ),
                        Transport::LocalStdio {
                            command,
                            cwd,
                            env_keys,
                        } => {
                            let formatted = format_command_for_input(command);
                            (
                                TransportKind::LocalStdio,
                                String::new(),
                                Vec::new(),
                                formatted.clone(),
                                cwd.clone().unwrap_or_default(),
                                env_keys.clone(),
                                Some((formatted, command.clone())),
                            )
                        }
                        // Conexão que vem do preset: a edição não mostra nem manda transporte.
                        Transport::Builtin { .. } | Transport::Unknown => (
                            TransportKind::RemoteHttp,
                            String::new(),
                            Vec::new(),
                            String::new(),
                            String::new(),
                            Vec::new(),
                            None,
                        ),
                    };
                // Cloudflare criada antes do preset público, ainda na URL padrão: a edição já propõe "Sem autenticação".
                let public_default = preset_meta.as_ref().is_some_and(|p| {
                    p.auth_kind == PresetAuthKind::None
                        && matches!(&item.transport, Transport::RemoteHttp { url, .. } if *url == p.url)
                });
                let (auth_kind, client_id, scopes) = match &item.auth {
                    AuthConfig::OAuthDcr if public_default => (AuthKindChoice::None, String::new(), String::new()),
                    AuthConfig::None => (AuthKindChoice::None, String::new(), String::new()),
                    AuthConfig::Bearer => (AuthKindChoice::Bearer, String::new(), String::new()),
                    AuthConfig::OAuthDcr => (AuthKindChoice::OAuthDcr, String::new(), String::new()),
                    AuthConfig::OAuthManualClient { client_id, scopes } => (
                        AuthKindChoice::OAuthManualClient,
                        client_id.clone(),
                        scopes.join(", "),
                    ),
                    AuthConfig::OAuthHangarApp | AuthConfig::Unknown => (AuthKindChoice::None, String::new(), String::new()),
                };
                Self {
                    is_edit: true,
                    id: item.id,
                    name: item.name,
                    preset: item.preset,
                    url_editable: preset_meta.as_ref().is_none_or(|p| p.url_editable),
                    preset_auth: preset_meta.as_ref().map(|p| p.auth_kind),
                    setup_guide: preset_meta.and_then(|p| p.setup_guide),
                    enabled: item.enabled,
                    transport,
                    url,
                    existing_headers,
                    command,
                    cwd,
                    existing_env_keys,
                    auth_kind,
                    client_id,
                    scopes,
                    policy: item.policy,
                    pinned: item.pinned,
                    projects: item.projects.join("\n"),
                    original_command,
                    original_transport,
                    original_auth: Some(item.auth.clone()),
                    original_policy: Some(item.policy),
                    bearer: String::new(),
                    found: None,
                }
            }
        }
    }
}

impl IntegrationForm {
    fn new(
        api: Api,
        runtime: Arc<Runtime>,
        page: WeakEntity<IntegrationsPage>,
        mode: FormMode,
        existing: &[IntegrationItem],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let google_credential_sources = match &mode {
            FormMode::Preset(preset) => google_credential_sources(preset, existing),
            _ => Vec::new(),
        };
        let initial = InitialFormValues::from_mode(mode, existing);
        let input = |val: String, hint: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(val).placeholder(hint))
        };
        let masked_input = |hint: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(hint))
        };
        let area = |val: String, hint: String, rows: usize, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(rows)
                    .default_value(val)
                    .placeholder(hint)
            })
        };

        let secret_hint = if initial.is_edit {
            tr_shared("integrations_secret_kept_hint", &[])
        } else {
            String::new()
        };

        let id_input = input(initial.id, tr_shared("integrations_field_id_hint", &[]), window, cx);
        let name_input = input(
            initial.name,
            tr_shared("integrations_field_name_placeholder", &[]),
            window,
            cx,
        );
        let url_input = input(initial.url, "https://...".into(), window, cx);
        let headers_hint = if initial.existing_headers.is_empty() { String::new() } else { secret_hint.clone() };
        let headers_input = area(String::new(), headers_hint, 2, window, cx);
        let command_input = area(
            initial.command,
            tr_shared("integrations_field_command_hint", &[]),
            3,
            window,
            cx,
        );
        let cwd_input = input(initial.cwd, tr_shared("integrations_optional", &[]), window, cx);
        let env_input = area(
            String::new(),
            if initial.is_edit {
                secret_hint.clone()
            } else {
                tr_shared("integrations_field_env_hint", &[])
            },
            3,
            window,
            cx,
        );
        let client_id_input = input(initial.client_id, String::new(), window, cx);
        let client_secret_input = masked_input(secret_hint.clone(), window, cx);
        let scopes_input = input(initial.scopes, tr_shared("integrations_optional", &[]), window, cx);
        let bearer = initial.bearer;
        let bearer_input = cx.new(|cx| InputState::new(window, cx).masked(true).default_value(bearer).placeholder(secret_hint));
        // Chave escrita no arquivo do agente chega vazia e mascarada; referência `${NOME}` chega preenchida.
        let found_inputs = initial.found.as_ref().map_or_else(Vec::new, |found| {
            found
                .values
                .iter()
                .map(|value| {
                    if value.to_enter {
                        masked_input(String::new(), window, cx)
                    } else {
                        input(value.value.clone(), String::new(), window, cx)
                    }
                })
                .collect()
        });
        let projects_input = area(
            initial.projects,
            tr_shared("integrations_field_projects_hint", &[]),
            2,
            window,
            cx,
        );

        Self {
            api,
            runtime,
            page,
            is_edit: initial.is_edit,
            preset: initial.preset,
            url_editable: initial.url_editable,
            preset_auth: initial.preset_auth,
            setup_guide: initial.setup_guide,
            enabled: initial.enabled,
            transport: initial.transport,
            auth_kind: initial.auth_kind,
            policy: initial.policy,
            pinned: initial.pinned,
            id_input,
            name_input,
            url_input,
            existing_headers: initial.existing_headers,
            removed_headers: BTreeSet::new(),
            headers_input,
            command_input,
            cwd_input,
            existing_env_keys: initial.existing_env_keys,
            removed_env_keys: BTreeSet::new(),
            env_input,
            client_id_input,
            client_secret_input,
            google_credential_sources,
            reuse_google_credentials_from: None,
            scopes_input,
            bearer_input,
            projects_input,
            original_command: initial.original_command,
            original_transport: initial.original_transport,
            original_auth: initial.original_auth,
            original_policy: initial.original_policy,
            found_transport: initial.transport,
            found: initial.found,
            found_inputs,
            saving: false,
            error: None,
        }
    }

    fn initial_focus(&self) -> &Entity<InputState> {
        if self.is_edit {
            &self.name_input
        } else {
            &self.id_input
        }
    }

    fn draft(&self, cx: &App) -> FormDraft {
        let found = self.found_typed(cx);
        let typed_headers = self.headers_input.read(cx).value().to_string();
        let typed_env = self.env_input.read(cx).value().to_string();
        let (new_headers_raw, new_env_raw) = match self.transport {
            TransportKind::RemoteHttp => (found_lines(self.transport, &found, &typed_headers), typed_env),
            TransportKind::LocalStdio => (typed_headers, found_lines(self.transport, &found, &typed_env)),
        };
        FormDraft {
            is_edit: self.is_edit,
            id: self.id_input.read(cx).value().to_string(),
            name: self.name_input.read(cx).value().to_string(),
            preset: self.preset.clone(),
            enabled: self.enabled,
            transport: self.transport,
            url: self.url_input.read(cx).value().to_string(),
            existing_headers: self.existing_headers.clone(),
            removed_headers: self.removed_headers.clone(),
            new_headers_raw,
            command_raw: self.command_input.read(cx).value().to_string(),
            cwd: self.cwd_input.read(cx).value().to_string(),
            existing_env_keys: self.existing_env_keys.clone(),
            removed_env_keys: self.removed_env_keys.clone(),
            new_env_raw,
            auth_kind: self.effective_auth(),
            client_id: self.client_id_input.read(cx).value().to_string(),
            client_secret: self.client_secret_input.read(cx).value().to_string(),
            reuse_google_credentials_from: self.reuse_google_credentials_from.clone(),
            scopes_raw: self.scopes_input.read(cx).value().to_string(),
            bearer_token: self.bearer_input.read(cx).value().to_string(),
            policy: self.policy,
            pinned: self.pinned,
            projects_raw: self.projects_input.read(cx).value().to_string(),
            original_command: self.original_command.clone(),
            original_transport: self.original_transport.clone(),
            original_auth: self.original_auth.clone(),
            original_policy: self.original_policy,
        }
    }

    fn clear_secrets(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.bearer_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.client_secret_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.headers_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.env_input.update(cx, |input, cx| input.set_value("", window, cx));
        for found in &self.found_inputs {
            found.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    /// Os valores achados como estão nos campos agora; só valem no transporte de onde vieram.
    fn found_typed(&self, cx: &App) -> Vec<(String, String)> {
        match &self.found {
            Some(found) if self.transport == self.found_transport => found
                .values
                .iter()
                .zip(&self.found_inputs)
                .map(|(value, input)| (value.name.clone(), input.read(cx).value().to_string()))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// As variáveis ou cabeçalhos achados no agente, cada um com o próprio campo; o de chave escrita no arquivo vem
    /// vazio, com a borda de aviso até a pessoa digitar.
    fn found_value_rows(&self, off: bool, cx: &App) -> Option<Div> {
        let found = self
            .found
            .as_ref()
            .filter(|found| !found.values.is_empty() && self.transport == self.found_transport)?;
        Some(div().flex().flex_col().gap(px(6.)).children(found.values.iter().zip(&self.found_inputs).map(
            |(value, state)| {
                let mut control = Input::new(state)
                    .small()
                    .flex_1()
                    .disabled(off)
                    .aria_label(value.name.clone());
                if value.to_enter {
                    control = control.mask_toggle();
                    if state.read(cx).value().is_empty() {
                        control = control.border_color(theme::warning());
                    }
                }
                found_value_row(value.name.clone(), control, value.to_enter)
            },
        )))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let draft = self.draft(cx);
        let payload = if self.is_edit {
            build_patch_body(&draft)
        } else {
            build_create_body(&draft)
        };
        let body = match payload {
            Ok(body) => body,
            Err(err) => {
                self.error = Some(err);
                cx.notify();
                return;
            }
        };

        (self.saving, self.error) = (true, None);
        let (api, is_edit, id) = (self.api.clone(), self.is_edit, draft.id.trim().to_owned());
        run(
            &self.runtime,
            async move {
                if is_edit {
                    api.server_send(reqwest::Method::PATCH, &["integrations", &id], Some(body), MUTATION_SECONDS)
                        .await
                } else {
                    api.server_send(reqwest::Method::POST, &["integrations"], Some(body), MUTATION_SECONDS)
                        .await
                }
            },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.saving = false;
                match result {
                    Ok(value) => {
                        this.clear_secrets(window, cx);
                        if let Some(item) = value
                            .get("integration")
                            .cloned()
                            .and_then(|v| serde_json::from_value::<IntegrationItem>(v).ok())
                        {
                            let created = !this.is_edit;
                            let _ = this.page.update(cx, |page, cx| {
                                page.saved(created, item, window, cx);
                            });
                        }
                        window.close_dialog(cx);
                    }
                    Err(error) => this.error = Some(integrations_failure(&error)),
                }
            },
        );
        cx.notify();
    }

    /// Autenticação salva que o preset não oferece mais (GitHub antigo em OAuth) vira a primeira opção dele.
    fn effective_auth(&self) -> AuthKindChoice {
        let options = self.auth_options();
        if options.is_empty() || options.contains(&self.auth_kind) { self.auth_kind } else { options[0] }
    }

    fn auth_options(&self) -> Vec<AuthKindChoice> {
        if self.transport == TransportKind::LocalStdio {
            return Vec::new();
        }
        match self.preset_auth {
            // A URL trocada de um preset público pode apontar para um endpoint com login.
            Some(PresetAuthKind::None) if self.url_editable => vec![AuthKindChoice::None, AuthKindChoice::OAuthDcr],
            Some(PresetAuthKind::None) => vec![AuthKindChoice::None],
            Some(PresetAuthKind::Bearer) => vec![AuthKindChoice::Bearer],
            Some(PresetAuthKind::OAuthDcr) => vec![AuthKindChoice::OAuthDcr],
            Some(PresetAuthKind::OAuthManualClient) => vec![AuthKindChoice::OAuthManualClient],
            Some(PresetAuthKind::OAuthDcrOrBearer) => {
                vec![AuthKindChoice::OAuthDcr, AuthKindChoice::Bearer]
            }
            Some(PresetAuthKind::OAuthHangarApp | PresetAuthKind::Unknown) => Vec::new(),
            None => vec![
                AuthKindChoice::OAuthDcr,
                AuthKindChoice::OAuthManualClient,
                AuthKindChoice::Bearer,
                AuthKindChoice::None,
            ],
        }
    }
}

impl Hangar {
    /// A página é refeita a cada abertura e a cada conexão: nenhum rascunho ou dado de formulário sobrevive à saída.
    pub(super) fn render_integrations(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let top = || PageHeader::new(tr_shared("integrations_title", &[])).lead(tr_shared("integrations_subtitle", &[]));
        let Some(api) = self.api.clone() else {
            return SettingsPage::new(top(), muted(tr("settings_offline")));
        };
        if self
            .integrations_page
            .as_ref()
            .is_none_or(|(connection, _)| *connection != self.connection)
        {
            let (runtime, hangar) = (self.runtime.clone(), cx.entity().downgrade());
            let page = cx.new(|cx| IntegrationsPage::new(api, runtime, hangar, window, cx));
            self.integrations_page = Some((self.connection, page));
        }
        let Some(page) = self.integrations_page.as_ref().map(|(_, page)| page.clone()) else {
            return SettingsPage::new(top(), div());
        };
        // O cabeçalho sai da própria página, para os cliques voltarem a ela; o destaque da busca vem daqui.
        let this = &*self;
        let header = page.update(cx, |page, cx| page.header(|el| this.mark_fixed(el, "integrations_search_row_custom"), cx));
        SettingsPage::new(header, page)
    }
}

impl Render for IntegrationsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Título, Atualizar, a integração própria e o aviso da última ação moram no cabeçalho fixo (`header`).
        let mut page = div().flex().flex_col().gap_4();
        if let Some(handoff) = &self.handoff {
            let reason = handoff.reason.clone();
            let (fill, line, _) = theme::alert_surface(theme::Alert::Warning);
            page = page.child(
                div()
                    .id("integrations-oauth-handoff")
                    .flex()
                    .flex_col()
                    .px_4()
                    .py(px(12.))
                    .gap_2()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(line)
                    .bg(fill)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::warning_text())
                            .child(tr_shared("integrations_oauth_handoff_title", &[])),
                    )
                    .when(!reason.is_empty(), |el| el.child(muted(reason)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("integrations-handoff-open")
                                    .primary()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label(tr_shared("integrations_oauth_open_desktop", &[]))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_handoff_on_desktop(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("integrations-handoff-close")
                                    .ghost()
                                    .small()
                                    .label(tr_shared("integrations_close", &[]))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.handoff = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        let items = match &self.items {
            None => {
                return page.child(
                    div()
                        .id("integrations-loading")
                        .role(Role::Status)
                        .child(muted(tr_shared("integrations_loading", &[]))),
                );
            }
            Some(Err(err)) => {
                let err_text = if err.is_empty() {
                    tr_shared("integrations_load_error", &[])
                } else {
                    err.clone()
                };
                return page
                    .child(alert_banner("integrations-load-error", err_text))
                    .child(
                        div().child(
                            Button::new("integrations-retry")
                                .outline()
                                .small()
                                .label(tr_shared("integrations_retry", &[]))
                                .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                        ),
                    );
            }
            Some(Ok(items)) => items,
        };

        page.child(self.render_configured(items, window, cx))
            .child(self.render_found(cx))
            .child(self.render_catalog(items, window, cx))
    }
}

impl Render for IntegrationForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let off = self.saving;
        let field = form_field;

        let mut body = div().flex().flex_col().gap(px(12.)).text_size(px(13.));

        if let Some(found) = &self.found {
            body = body.child(found_note_view(&found.agents, &found.summary, &found.dropped));
        }
        let found_rows = self.found_value_rows(off, cx);

        if let Some(guide) = &self.setup_guide {
            let docs_url = guide.docs_url.clone().and_then(|url| safe_authorize_url(&url));
            let video_url = guide.video_url.clone().and_then(|url| safe_authorize_url(&url));
            body = body.child(
                div()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::inset())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent_text())
                            .child(format!(
                                "{} · {}",
                                tr_shared("integrations_setup_guide_title", &[]),
                                guide.title
                            )),
                    )
                    // O vídeo vem antes dos passos: mostra o caminho inteiro que os passos descrevem.
                    .when_some(video_url, |el, url| {
                        el.child(
                            div().child(
                                Button::new("integrations-open-video")
                                    .outline()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label(tr_shared("integrations_setup_video", &[]))
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            ),
                        )
                    })
                    .children(guide.steps.iter().enumerate().map(|(ix, step)| {
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .whitespace_normal()
                            .child(format!("{}. {}", ix + 1, step))
                    }))
                    .when_some(guide.docs_hint.clone(), |el, hint| {
                        el.child(
                            div()
                                .font_family(theme::MONO)
                                .text_xs()
                                .text_color(theme::faint())
                                .whitespace_normal()
                                .child(hint),
                        )
                    })
                    .when_some(guide.redirect_uri.clone(), |el, uri| {
                        let copy = uri.clone();
                        el.child(
                            div()
                                .mt(px(4.))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(muted(tr_shared("integrations_setup_redirect", &[])).text_xs())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .px_2()
                                                .py_1()
                                                .rounded(px(6.))
                                                .bg(theme::boxed())
                                                .font_family(theme::MONO)
                                                .text_xs()
                                                .whitespace_normal()
                                                .child(uri),
                                        )
                                        .child(
                                            Button::new("integrations-copy-redirect")
                                                .outline()
                                                .xsmall()
                                                .icon(IconName::Copy)
                                                .label(tr_shared("integrations_copy", &[]))
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                                }),
                                        ),
                                ),
                        )
                    })
                    .when_some(docs_url, |el, url| {
                        el.child(
                            div().mt(px(4.)).child(
                                Button::new("integrations-open-docs")
                                    .primary()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label(tr_shared("integrations_setup_open_docs", &[]))
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            ),
                        )
                    }),
            );
        }

        body = body
            .child(field(
                tr_shared("integrations_field_id", &[]),
                Some(tr_shared("integrations_field_id_hint", &[])),
                Input::new(&self.id_input)
                    .small()
                    .disabled(off || self.is_edit)
                    .aria_label(tr_shared("integrations_field_id", &[]))
                    .into_any_element(),
            ))
            .child(field(
                tr_shared("integrations_field_name", &[]),
                None,
                Input::new(&self.name_input)
                    .small()
                    .disabled(off)
                    .aria_label(tr_shared("integrations_field_name", &[]))
                    .into_any_element(),
            ));

        if self.preset.is_none() {
            let transport_row = div()
                .flex()
                .gap_2()
                .children([
                    (TransportKind::RemoteHttp, "integrations_transport_remote"),
                    (TransportKind::LocalStdio, "integrations_transport_local"),
                ].map(|(kind, key)| {
                    Button::new(key)
                        .outline()
                        .small()
                        .flex_1()
                        .selected(self.transport == kind)
                        .disabled(off)
                        .label(tr_shared(key, &[]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transport = kind;
                            if kind == TransportKind::LocalStdio {
                                this.auth_kind = AuthKindChoice::None;
                            } else if this.auth_kind == AuthKindChoice::None && !this.is_edit {
                                this.auth_kind = AuthKindChoice::OAuthDcr;
                            }
                            cx.notify();
                        }))
                }));
            body = body.child(field(
                tr_shared("integrations_field_transport", &[]),
                None,
                transport_row.into_any_element(),
            ));
        }

        let fixed = fixed_connection(self.original_auth.as_ref());
        match self.transport {
            _ if fixed => {}
            TransportKind::RemoteHttp => {
                body = body.child(field(
                    tr_shared("integrations_field_url", &[]),
                    None,
                    Input::new(&self.url_input)
                        .small()
                        .disabled(off || !self.url_editable)
                        .aria_label(tr_shared("integrations_field_url", &[]))
                        .into_any_element(),
                ));

                let auth_options = self.auth_options();
                let oauth_again = self.found.as_ref().is_some_and(|found| found.oauth_again)
                    && self.effective_auth() == AuthKindChoice::OAuthDcr;
                if auth_options.len() > 1 {
                    let radios = div().flex().flex_wrap().gap_2().children(auth_options.into_iter().map(
                        |choice| {
                            let id = SharedString::from(format!("integrations-form-auth-{choice:?}"));
                            Radio::new(id)
                                .label(auth_choice_label(choice))
                                .checked(self.effective_auth() == choice)
                                .disabled(off)
                                .on_change(cx.listener(move |this, _, _, cx| {
                                    this.auth_kind = choice;
                                    cx.notify();
                                }))
                        },
                    ));
                    body = body.child(field(
                        tr_shared("integrations_field_auth", &[]),
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(radios)
                            .when(oauth_again, |el| {
                                el.child(enter_again_line(tr_shared("integrations_found_oauth_again", &[])))
                            })
                            .into_any_element(),
                    ));
                }

                match self.effective_auth() {
                    AuthKindChoice::OAuthManualClient => {
                        let manual = self.reuse_google_credentials_from.is_none();
                        if !self.google_credential_sources.is_empty() {
                            let choices = div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    Radio::new("integrations-google-manual")
                                        .label(tr_shared("integrations_google_credential_manual", &[]))
                                        .checked(manual)
                                        .disabled(off)
                                        .on_change(cx.listener(|this, _, _, cx| {
                                            this.reuse_google_credentials_from = None;
                                            this.error = None;
                                            cx.notify();
                                        })),
                                )
                                .children(self.google_credential_sources.iter().map(|(id, name)| {
                                    let selected = self.reuse_google_credentials_from.as_ref() == Some(id);
                                    let element_id = SharedString::from(format!("integrations-google-source-{id}"));
                                    let label = format!("{name} ({id})");
                                    let source = id.clone();
                                    Radio::new(element_id)
                                        .label(label)
                                        .checked(selected)
                                        .disabled(off)
                                        .on_change(cx.listener(move |this, _, _, cx| {
                                            this.reuse_google_credentials_from = Some(source.clone());
                                            this.error = None;
                                            cx.notify();
                                        }))
                                }));
                            body = body.child(field(
                                tr_shared("integrations_google_credential_source", &[]),
                                None,
                                choices.into_any_element(),
                            ));
                        }
                        if manual {
                            body = body
                                .child(field(
                                    tr_shared("integrations_field_client_id", &[]),
                                    None,
                                    Input::new(&self.client_id_input)
                                        .small()
                                        .disabled(off)
                                        .aria_label(tr_shared("integrations_field_client_id", &[]))
                                        .into_any_element(),
                                ))
                                .child(field(
                                    tr_shared("integrations_field_client_secret", &[]),
                                    self.is_edit.then(|| tr_shared("integrations_secret_kept_hint", &[])),
                                    Input::new(&self.client_secret_input)
                                        .small()
                                        .mask_toggle()
                                        .disabled(off)
                                        .aria_label(tr_shared("integrations_field_client_secret", &[]))
                                        .into_any_element(),
                                ));
                        }
                        body = body.child(field(
                            format!(
                                "{} ({})",
                                tr_shared("integrations_field_scopes", &[]),
                                tr_shared("integrations_optional", &[])
                            ),
                            None,
                            Input::new(&self.scopes_input)
                                .small()
                                .disabled(off)
                                .aria_label(tr_shared("integrations_field_scopes", &[]))
                                .into_any_element(),
                        ));
                    }
                    AuthKindChoice::Bearer => {
                        let enter_again = self.found.as_ref().is_some_and(|found| found.bearer_to_enter);
                        let mut token = Input::new(&self.bearer_input)
                            .small()
                            .mask_toggle()
                            .disabled(off)
                            .aria_label(tr_shared("integrations_field_bearer", &[]));
                        if enter_again && self.bearer_input.read(cx).value().is_empty() {
                            token = token.border_color(theme::warning());
                        }
                        body = body.child(field(
                            tr_shared("integrations_field_bearer", &[]),
                            self.is_edit
                                .then(|| tr_shared("integrations_secret_kept_hint", &[])),
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(token)
                                .when(enter_again, |el| {
                                    el.child(enter_again_line(tr_shared("integrations_found_enter_again", &[])))
                                })
                                .into_any_element(),
                        ));
                    }
                    AuthKindChoice::OAuthDcr | AuthKindChoice::None => {}
                }

                let existing_headers: Vec<String> = self
                    .existing_headers
                    .iter()
                    .filter(|h| !self.removed_headers.contains(*h))
                    .cloned()
                    .collect();
                let headers_hint = (!existing_headers.is_empty()).then(|| {
                    format!(
                        "{} ({})",
                        tr_shared("integrations_secret_kept_hint", &[]),
                        existing_headers.join(", ")
                    )
                });
                let headers_label = if found_rows.is_none() {
                    format!("{} ({})", tr_shared("integrations_field_headers", &[]), tr_shared("integrations_optional", &[]))
                } else {
                    tr_shared("integrations_found_headers_heading", &[]).to_string()
                };
                body = body.child(field(
                    headers_label,
                    headers_hint,
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(found_rows)
                        .when(!existing_headers.is_empty(), |el| {
                            el.child(div().flex().flex_wrap().gap_1().children(existing_headers.into_iter().map(
                                |name| {
                                    let rm_name = name.clone();
                                    Button::new(SharedString::from(format!("integrations-rm-hdr-{name}")))
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::Trash)
                                        .label(name)
                                        .disabled(off)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.removed_headers.insert(rm_name.clone());
                                            cx.notify();
                                        }))
                                },
                            )))
                        })
                        .child(
                            Textarea::new(&self.headers_input)
                                .disabled(off)
                                .aria_label(tr_shared("integrations_field_headers", &[])),
                        )
                        .into_any_element(),
                ));
            }
            TransportKind::LocalStdio => {
                let existing_env: Vec<String> = self
                    .existing_env_keys
                    .iter()
                    .filter(|k| !self.removed_env_keys.contains(*k))
                    .cloned()
                    .collect();
                let env_hint = if !existing_env.is_empty() {
                    Some(format!(
                        "{} ({})",
                        tr_shared("integrations_secret_kept_hint", &[]),
                        existing_env.join(", ")
                    ))
                } else {
                    Some(tr_shared("integrations_field_env_hint", &[]))
                };
                body = body
                    .child(field(
                        tr_shared("integrations_field_command", &[]),
                        Some(tr_shared("integrations_field_command_hint", &[])),
                        Textarea::new(&self.command_input)
                            .disabled(off)
                            .aria_label(tr_shared("integrations_field_command", &[]))
                            .into_any_element(),
                    ))
                    .child(field(
                        format!(
                            "{} ({})",
                            tr_shared("integrations_field_cwd", &[]),
                            tr_shared("integrations_optional", &[])
                        ),
                        None,
                        Input::new(&self.cwd_input)
                            .small()
                            .disabled(off)
                            .aria_label(tr_shared("integrations_field_cwd", &[]))
                            .into_any_element(),
                    ))
                    .child(field(
                        if found_rows.is_none() {
                            format!("{} ({})", tr_shared("integrations_field_env", &[]), tr_shared("integrations_optional", &[]))
                        } else {
                            tr_shared("integrations_found_env_heading", &[]).to_string()
                        },
                        env_hint,
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(found_rows)
                            .when(!existing_env.is_empty(), |el| {
                                el.child(div().flex().flex_wrap().gap_1().children(existing_env.into_iter().map(
                                    |key| {
                                        let rm_key = key.clone();
                                        Button::new(SharedString::from(format!("integrations-rm-env-{key}")))
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .label(key)
                                            .disabled(off)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.removed_env_keys.insert(rm_key.clone());
                                                cx.notify();
                                            }))
                                    },
                                )))
                            })
                            .child(
                                Textarea::new(&self.env_input)
                                    .disabled(off)
                                    .aria_label(tr_shared("integrations_field_env", &[])),
                            )
                            .into_any_element(),
                    ));
            }
        }

        let policy_radios = div().flex().flex_col().gap_1().children([
            PermissionPolicy::ReadFreeAskWrite,
            PermissionPolicy::AllowAll,
            PermissionPolicy::ReadOnly,
        ].map(|pol| {
            let id = SharedString::from(format!("integrations-form-policy-{pol:?}"));
            Radio::new(id)
                .label(policy_label(pol, false))
                .checked(self.policy == pol)
                .disabled(off)
                .on_change(cx.listener(move |this, _, _, cx| {
                    this.policy = pol;
                    cx.notify();
                }))
        }));

        body = body
            .child(field(
                tr_shared("integrations_field_policy", &[]),
                None,
                policy_radios.into_any_element(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        Checkbox::new("integrations-form-pinned")
                            .small()
                            .label(tr_shared("integrations_field_pinned", &[]))
                            .checked(self.pinned)
                            .disabled(off)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.pinned = *on;
                                cx.notify();
                            })),
                    )
                    .child(muted(tr_shared("integrations_field_pinned_hint", &[])).text_size(px(12.))),
            )
            .child(field(
                format!(
                    "{} ({})",
                    tr_shared("integrations_field_projects", &[]),
                    tr_shared("integrations_optional", &[])
                ),
                Some(tr_shared("integrations_field_projects_hint", &[])),
                Textarea::new(&self.projects_input)
                    .disabled(off)
                    .aria_label(tr_shared("integrations_field_projects", &[]))
                    .into_any_element(),
            ));

        div()
            .id("integrations-form")
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .id("integrations-form-scroll")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .pr_1()
                    .child(body),
            )
            .children(
                self.error
                    .clone()
                    .map(|err| alert("integrations-form-error", err)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        Button::new("integrations-form-cancel")
                            .ghost()
                            .small()
                            .label(tr_shared("integrations_cancel", &[]))
                            .disabled(off)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("integrations-form-save")
                            .primary()
                            .small()
                            .label(tr_shared(
                                if off { "integrations_saving" } else { "integrations_save" },
                                &[],
                            ))
                            .loading(off)
                            .disabled(off)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

/// Traduz códigos de erro HTTP das rotas `/api/integrations/*`.
pub(super) fn integrations_failure(error: &Failure) -> String {
    match error.code.as_deref() {
        Some("auth_required") => tr_shared("integrations_err_auth_required", &[]),
        Some("auth_expired") => tr_shared("integrations_err_auth_expired", &[]),
        Some("integration_owner_only") => tr_shared("integrations_err_owner_only", &[]),
        Some("integration_disabled") => tr_shared("integrations_err_disabled", &[]),
        Some("integration_already_exists") => tr_shared("integrations_err_already_exists", &[]),
        Some("integration_google_credentials_unavailable") => {
            tr_shared("integrations_google_credentials_unavailable", &[])
        }
        Some("integration_client_secret_required") => {
            tr_shared("integrations_client_secret_required", &[])
        }
        Some("integration_secrets_key_lost" | "integration_secrets_unavailable") => {
            tr_shared("integrations_err_keyring", &[])
        }
        Some("approval_not_found") => tr_shared("integrations_approval_lost", &[]),
        Some("approval_conflict") => {
            let lower = error.detail.to_ascii_lowercase();
            if lower.contains("atualizado") || lower.contains("stale") {
                tr_shared("integrations_err_stale", &[])
            } else {
                tr_shared("integrations_err_answered", &[])
            }
        }
        _ => Hangar::fetch_failure(error),
    }
}

/// Agentes de onde um MCP veio, na ordem da tela; agente desconhecido vai no fim, na ordem em que apareceu.
pub(crate) fn found_agents<'a>(sources: impl IntoIterator<Item = &'a FoundSource>) -> Vec<String> {
    let sources: Vec<&FoundSource> = sources.into_iter().collect();
    let mut agents: Vec<String> = FOUND_AGENTS
        .iter()
        .filter(|(id, _)| sources.iter().any(|source| source.agent == *id))
        .map(|(id, _)| (*id).to_owned())
        .collect();
    for source in sources {
        if !agents.contains(&source.agent) {
            agents.push(source.agent.clone());
        }
    }
    agents
}

fn agent_name(agent: &str) -> &str {
    FOUND_AGENTS.iter().find(|(id, _)| *id == agent).map_or(agent, |(_, name)| *name)
}

/// "Claude, Codex · 6 arquivos": o mesmo arquivo com o servidor no usuário e num projeto conta uma vez.
pub(crate) fn found_summary(sources: &[FoundSource]) -> String {
    let names = found_agents(sources).iter().map(|agent| agent_name(agent).to_owned()).collect::<Vec<_>>().join(", ");
    let files: BTreeSet<&str> = sources.iter().map(|source| source.file.as_str()).collect();
    if files.len() > 1 {
        format!("{names} · {}", tr_shared("integrations_found_files", &[("n", &files.len().to_string())]))
    } else {
        names
    }
}

/// A lista completa da dica da coluna "De": por agente, uma linha por lugar onde o MCP aparece.
fn found_detail(sources: &[FoundSource]) -> Vec<(String, Vec<String>)> {
    found_agents(sources)
        .into_iter()
        .map(|agent| {
            let lines = sources.iter().filter(|source| source.agent == agent).map(found_source_line).collect();
            (agent, lines)
        })
        .collect()
}

fn found_source_line(source: &FoundSource) -> String {
    let account = if source.account.is_empty() || source.account == "default" {
        tr_shared("integrations_found_default_account", &[])
    } else {
        source.account.clone()
    };
    let mut parts = vec![account, source.file.clone()];
    if let Some(project) = &source.project {
        parts.push(tr_shared("integrations_found_project", &[("path", project)]));
    }
    if source.disabled {
        parts.push(tr_shared("integrations_found_disabled", &[]));
    }
    parts.join(" · ")
}

fn found_detail_view(detail: &[(String, Vec<String>)]) -> Div {
    div().flex().flex_col().gap(px(4.)).text_size(px(12.)).children(detail.iter().map(|(agent, lines)| {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(chrome::provider_logo(agent, 12., theme::text()))
                    .child(agent_name(agent).to_owned()),
            )
            .children(lines.iter().map(|line| div().pl(px(18.)).text_color(theme::muted()).child(line.clone())))
    }))
}

/// Larguras das colunas fixas da tabela de achados (servidor, de onde veio, ação); o endereço estica no que sobra.
pub(crate) const FOUND_WIDTHS: [f32; 3] = [200., 250., 130.];

/// Cabeçalho da seção "Encontradas nos seus agentes"; o seletor de agente, quando há, fica à direita.
pub(crate) fn found_head(picker: Option<AnyElement>) -> Div {
    section_head(
        IconName::Bot,
        tr_shared("integrations_found_heading", &[]),
        Some(tr_shared("integrations_found_hint", &[])),
        picker,
        px(0.),
    )
}

/// A face do "Mostrar de", com o agente escolhido ou todos; o menu é a tela que liga.
pub(crate) fn found_filter_face(current: Option<&str>) -> Button {
    let choice = match current {
        Some(agent) => div()
            .flex()
            .items_center()
            .gap(px(6.))
            .children(chrome::provider_logo(agent, 12., theme::text()))
            .child(agent_name(agent).to_owned()),
        None => div().child(tr_shared("integrations_found_filter_all", &[])),
    };
    Button::new("integrations-found-filter")
        .outline()
        .xsmall()
        .accessibility_label(tr_shared("integrations_found_filter", &[]))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(format!("{}:", tr_shared("integrations_found_filter", &[])))
                .child(choice),
        )
        .dropdown_caret(true)
}

/// A tabela de achados: a linha dos títulos das colunas e as linhas já montadas.
pub(crate) fn found_table_view(widths: [f32; 3], rows: impl IntoIterator<Item = AnyElement>) -> Stateful<Div> {
    let head = found_columns(widths, [
        tr_shared("integrations_found_col_server", &[]).into_any_element(),
        tr_shared("integrations_found_col_address", &[]).into_any_element(),
        tr_shared("integrations_found_col_from", &[]).into_any_element(),
        div().into_any_element(),
    ])
    .h(px(32.))
    .text_size(px(11.5))
    .text_color(theme::faint())
    .border_b_1()
    .border_color(theme::border());
    settings_box()
        .id("integrations-found")
        .role(Role::List)
        .aria_label(tr_shared("integrations_found_heading", &[]))
        .child(head)
        .children(rows)
}

/// Ícone e nome do achado; já adicionado ou não suportado fica esmaecido.
pub(crate) fn found_name_cell(server: &FoundServer) -> Div {
    let stdio = matches!(server.transport, Some(FoundTransport::LocalStdio { .. }));
    let quiet = server.added_as.is_some() || server.transport.is_none();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .when(quiet, |el| el.opacity(0.55))
        .child(integration_icon(None, &server.name, stdio, 18.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(server.name.clone()),
        )
}

/// O Adicionar do achado, sem o clique: quem desenha decide o que ele faz.
pub(crate) fn found_add_button(server: &FoundServer) -> Button {
    Button::new(SharedString::from(format!("integrations-found-add-{}", server.suggested_id)))
        .outline()
        .xsmall()
        .label(tr_shared("integrations_found_add", &[]))
        .accessibility_label(format!("{} · {}", tr_shared("integrations_found_add", &[]), server.name))
}

/// Linha do achado: já adicionado ou não suportado fica esmaecido, com o motivo na dica em vez do botão. `add` recebe
/// o Adicionar sem clique.
pub(crate) fn found_row_view(
    ix: usize,
    server: &FoundServer,
    widths: [f32; 3],
    add: impl FnOnce(Button) -> AnyElement,
) -> Stateful<Div> {
    let key = server.suggested_id.clone();
    let quiet = server.added_as.is_some() || server.transport.is_none();
    let address = match &server.transport {
        Some(FoundTransport::RemoteHttp { url, .. }) => url.clone(),
        Some(FoundTransport::LocalStdio { command, .. }) => command.join(" "),
        None => server.unsupported.as_deref().unwrap_or_default().to_uppercase(),
    };
    let name_cell = found_name_cell(server);
    let address_cell = div()
        .font_family(theme::MONO)
        .text_size(px(12.))
        .text_color(theme::muted())
        .truncate()
        .child(address);
    let detail = found_detail(&server.sources);
    let from_cell = div()
        .id(SharedString::from(format!("integrations-found-from-{key}")))
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .text_size(px(12.))
        .text_color(theme::muted())
        .when(quiet, |el| el.opacity(0.55))
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .gap(px(3.))
                .children(found_agents(&server.sources).iter().filter_map(|agent| chrome::provider_logo(agent, 12., theme::muted()))),
        )
        .child(div().min_w_0().truncate().child(found_summary(&server.sources)))
        .tooltip(move |window, cx| {
            let detail = detail.clone();
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| found_detail_view(&detail)).build(window, cx)
        });
    let action = match (&server.transport, &server.added_as) {
        (None, _) => {
            let tip = (server.unsupported.as_deref() == Some("sse"))
                .then(|| tr_shared("integrations_found_unsupported_sse", &[]));
            div()
                .id(SharedString::from(format!("integrations-found-unsupported-{key}")))
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(12.))
                .text_color(theme::muted())
                .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(theme::warning()))
                .child(tr_shared("integrations_found_unsupported", &[]))
                .when_some(tip, |el, tip| {
                    el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                })
                .into_any_element()
        }
        (Some(_), Some(id)) => {
            let tip = tr_shared("integrations_found_added_as", &[("id", id)]);
            div()
                .id(SharedString::from(format!("integrations-found-added-{key}")))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(theme::muted())
                .child(chrome::small_icon(IconName::Check, 12., theme::muted()))
                .child(tr_shared("integrations_found_added", &[]))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .into_any_element()
        }
        (Some(_), None) => add(found_add_button(server)),
    };
    found_columns(widths, [
        name_cell.into_any_element(),
        address_cell.into_any_element(),
        from_cell.into_any_element(),
        action,
    ])
    .id(SharedString::from(format!("integrations-found-row-{key}")))
    .role(Role::ListItem)
    .aria_label(server.name.clone())
    .min_h(px(44.))
    .py(px(6.))
    .when(ix > 0, |el| el.border_t_1().border_color(theme::border()))
}

/// A nota do topo do formulário preenchido: de onde o MCP veio e o que ficou de fora.
pub(crate) fn found_note_view(agents: &[String], summary: &str, dropped: &[String]) -> Stateful<Div> {
    // A origem entra no meio da frase, com os ícones dos agentes antes do resumo.
    let marker = "\u{1}";
    let note = tr_shared("integrations_found_from_note", &[("from", marker)]);
    let (before, after) = note.split_once(marker).unwrap_or((note.as_str(), ""));
    div()
        .id("integrations-form-found-note")
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(px(9.))
        .py(px(7.))
        .rounded(px(6.))
        .bg(theme::inset())
        .text_size(px(12.))
        .text_color(theme::muted())
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(before.trim_end().to_owned())
                .children(agents.iter().filter_map(|agent| chrome::provider_logo(agent, 12., theme::muted())))
                // Palavra por palavra: a frase longa quebra junto dos ícones, não numa linha própria.
                .children(format!("{summary}{after}").split_whitespace().map(str::to_owned).collect::<Vec<_>>()),
        )
        .when(!dropped.is_empty(), |el| {
            el.child(
                div()
                    .whitespace_normal()
                    .child(tr_shared("integrations_found_dropped", &[("settings", &dropped.join(", "))])),
            )
        })
}

/// Uma variável ou cabeçalho achado: o nome, o campo e, na chave que o agente não entrega, o aviso.
pub(crate) fn found_value_row(name: String, control: impl IntoElement, to_enter: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .w(px(140.))
                        .flex_shrink_0()
                        .px(px(9.))
                        .py(px(5.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::inset())
                        .font_family(theme::MONO)
                        .text_size(px(12.))
                        .truncate()
                        .child(name),
                )
                .child(control),
        )
        .when(to_enter, |el| {
            el.child(enter_again_line(tr_shared("integrations_found_enter_again", &[])).pl(px(146.)))
        })
}

/// Um campo do formulário de integração: rótulo, controle e a dica embaixo.
pub(crate) fn form_field(label: String, hint: Option<String>, control: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(div().font_weight(FontWeight::MEDIUM).child(label))
        .child(control)
        .when_some(hint, |el, h| el.child(muted(h).text_size(px(12.))))
}

/// As quatro colunas da tabela de achados: servidor, endereço (estica), de onde veio e a ação.
fn found_columns([server_w, from_w, action_w]: [f32; 3], [server, address, from, action]: [AnyElement; 4]) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(16.))
        .child(div().w(px(server_w)).flex_shrink_0().min_w_0().child(server))
        .child(div().flex_1().min_w_0().child(address))
        .child(div().w(px(from_w)).flex_shrink_0().min_w_0().child(from))
        .child(div().w(px(action_w)).flex_shrink_0().flex().justify_end().child(action))
}

/// Junta os valores achados ao texto digitado, no formato do campo (`NOME=valor`, `Nome: valor`). Campo vazio fica
/// de fora; o digitado vem depois e vence a mesma chave.
fn found_lines(transport: TransportKind, found: &[(String, String)], typed: &str) -> String {
    if found.is_empty() {
        return typed.to_owned();
    }
    let separator = match transport {
        TransportKind::LocalStdio => "=",
        TransportKind::RemoteHttp => ": ",
    };
    found
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(name, value)| format!("{name}{separator}{value}"))
        .chain((!typed.trim().is_empty()).then(|| typed.to_owned()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Aviso sob um campo que o agente não entrega (chave escrita no arquivo, login OAuth).
fn enter_again_line(text: String) -> Div {
    div().text_size(px(12.)).text_color(theme::warning_text()).whitespace_normal().child(text)
}

/// Ícone da integração: o logo do serviço sobre a cor da marca; sem marca, a inicial do nome, ou o terminal se for
/// processo local.
fn integration_icon(brand: Option<&Brand>, name: &str, local: bool, size: f32) -> Div {
    let tile = div().size(px(size)).flex_shrink_0().rounded(px(size * 0.26)).flex().items_center().justify_center();
    let logo = brand
        .filter(|b| LOGOS.contains(&b.icon.as_str()))
        .and_then(|b| brand_color(&b.color).map(|color| (b.icon.clone(), color)));
    match logo {
        Some((icon, color)) => tile
            .bg(color)
            .child(svg().path(SharedString::from(format!("integrations/{icon}.svg"))).size(px(size * 0.56)).text_color(gpui::white())),
        None if local => tile
            .bg(theme::inset())
            .border_1()
            .border_color(theme::border())
            .child(chrome::small_icon(IconName::SquareTerminal, size * 0.5, theme::muted())),
        None => tile
            .bg(theme::accent_dim())
            .text_color(theme::accent_text())
            .text_size(px(size * 0.44))
            .font_weight(FontWeight::SEMIBOLD)
            .child(name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
    }
}

/// A cor da marca é dado do catálogo (`#RRGGBB`), não tema: vale igual no claro e no escuro, com o logo em branco por cima.
fn brand_color(hex: &str) -> Option<Hsla> {
    let value = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
    Some(gpui::rgb(value).into())
}

/// Cor da bolinha de estado no canto do ícone; o nome do estado continua no selo ao lado.
fn status_dot(status: IntegrationStatus) -> Hsla {
    match status {
        IntegrationStatus::Ready => theme::success(),
        IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired => theme::warning(),
        IntegrationStatus::Error => theme::danger(),
        IntegrationStatus::Disabled => theme::faint(),
    }
}

pub(super) fn status_presentation(status: IntegrationStatus) -> (String, Hsla, Hsla) {
    match status {
        IntegrationStatus::Ready => (
            tr_shared("integrations_status_ready", &[]),
            theme::success_text(),
            theme::success().opacity(0.14),
        ),
        IntegrationStatus::AuthRequired => (
            tr_shared("integrations_status_auth_required", &[]),
            theme::warning_text(),
            theme::warning().opacity(0.14),
        ),
        IntegrationStatus::AuthExpired => (
            tr_shared("integrations_status_auth_expired", &[]),
            theme::warning_text(),
            theme::warning().opacity(0.14),
        ),
        IntegrationStatus::Disabled => (
            tr_shared("integrations_status_disabled", &[]),
            theme::muted(),
            theme::inset(),
        ),
        IntegrationStatus::Error => (
            tr_shared("integrations_status_error", &[]),
            theme::danger_text(),
            theme::danger().opacity(0.14),
        ),
    }
}

pub(super) fn policy_label(policy: PermissionPolicy, short: bool) -> String {
    match policy {
        PermissionPolicy::ReadFreeAskWrite => tr_shared(
            if short {
                "integrations_policy_read_free_ask_write_short"
            } else {
                "integrations_policy_read_free_ask_write"
            },
            &[],
        ),
        PermissionPolicy::AllowAll => tr_shared("integrations_policy_allow_all", &[]),
        PermissionPolicy::ReadOnly => tr_shared("integrations_policy_read_only", &[]),
    }
}

pub(super) fn tool_access_label(access: ToolAccess) -> (String, Hsla) {
    match access {
        ToolAccess::Read => (tr_shared("integrations_tool_access_read", &[]), theme::success_text()),
        ToolAccess::AllowedAlways => (
            tr_shared("integrations_tool_access_allowed_always", &[]),
            theme::accent_text(),
        ),
        ToolAccess::AskWrite => (
            tr_shared("integrations_tool_access_ask_write", &[]),
            theme::warning_text(),
        ),
        ToolAccess::Blocked => (tr_shared("integrations_tool_access_blocked", &[]), theme::danger_text()),
    }
}

pub(super) fn auth_choice_label(choice: AuthKindChoice) -> String {
    match choice {
        AuthKindChoice::OAuthDcr => tr_shared("integrations_auth_oauth_dcr", &[]),
        AuthKindChoice::OAuthManualClient => tr_shared("integrations_auth_oauth_manual", &[]),
        AuthKindChoice::Bearer => tr_shared("integrations_auth_bearer", &[]),
        AuthKindChoice::None => tr_shared("integrations_auth_none", &[]),
    }
}

pub(super) fn preset_auth_summary(kind: PresetAuthKind) -> String {
    match kind {
        PresetAuthKind::None => tr_shared("integrations_auth_none", &[]),
        PresetAuthKind::Bearer => tr_shared("integrations_auth_bearer", &[]),
        PresetAuthKind::OAuthDcr => tr_shared("integrations_auth_oauth_dcr", &[]),
        PresetAuthKind::OAuthManualClient => tr_shared("integrations_auth_oauth_manual", &[]),
        PresetAuthKind::OAuthDcrOrBearer => format!(
            "{} · {}",
            tr_shared("integrations_auth_oauth_dcr", &[]),
            tr_shared("integrations_auth_bearer", &[])
        ),
        PresetAuthKind::OAuthHangarApp => tr_shared("integrations_auth_hangar_app", &[]),
        PresetAuthKind::Unknown => tr_shared("integrations_unknown_kind", &[]),
    }
}

pub(crate) const SLACK_APP_PRESET: &str = "slack-app";
pub(crate) const GMAIL_APP_PRESET: &str = "google-gmail-app";

/// O "Conectar" do cartão, sem ação: a página liga o clique e a novidade só o desenha.
/// Presets da grade de adicionar: os escondidos ficam só para editar as integrações antigas.
fn addable_presets(presets: &[CatalogPreset]) -> impl Iterator<Item = &CatalogPreset> {
    presets.iter().filter(|preset| !preset.hidden)
}

/// O aviso do cartão antes de conectar pelo app do Hangar: o que o provedor vai mostrar no login.
fn preset_warning_key(preset: &CatalogPreset) -> Option<&'static str> {
    if preset.id == SLACK_APP_PRESET {
        Some("integrations_slack_app_warning")
    } else if is_google_hangar_app(Some(&preset.id), preset.auth_kind == PresetAuthKind::OAuthHangarApp) {
        Some("integrations_google_app_warning")
    } else {
        None
    }
}

fn preset_connect_button(preset: &CatalogPreset, connected: bool) -> Button {
    let connect = Button::new(SharedString::from(format!("integrations-connect-{}", preset.id)))
        .small()
        .label(tr_shared(if connected { "integrations_add_account" } else { "integrations_connect" }, &[]));
    if connected { connect.outline() } else { connect.primary() }
}

/// O desenho do cartão do catálogo, o mesmo na página e na novidade; `details` = descrição e aviso do serviço.
fn preset_card_view(preset: &CatalogPreset, connected: bool, details: bool, connect: AnyElement) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("integrations-preset-{}", preset.id)))
        .role(Role::ListItem)
        .aria_label(preset.name.clone())
        .p_4()
        .rounded(px(12.))
        .border_1()
        .border_color(theme::settings_card_border())
        .bg(theme::settings_card())
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(integration_icon(preset.brand.as_ref(), &preset.name, false, 40.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(div().font_weight(FontWeight::MEDIUM).truncate().child(preset.name.clone()))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .child(chip(preset_auth_summary(preset.auth_kind), theme::muted(), theme::inset()))
                                // "Adicionada", não "Conectada": o estado de cada conta (token, login) fica no card dela.
                                .when(connected, |el| {
                                    el.child(chip(tr_shared("integrations_added", &[]), theme::accent_text(), theme::accent_dim()))
                                }),
                        ),
                ),
        )
        .when(details, |el| {
            el.child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .text_color(theme::muted())
                    .whitespace_normal()
                    .line_clamp(3)
                    .text_ellipsis()
                    .child(preset.description.clone()),
            )
            .when_some(preset_warning_key(preset), |el, key| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme::warning_text())
                        .whitespace_normal()
                        .child(tr_shared(key, &[])),
                )
            })
        })
        .child(div().flex().justify_end().child(connect))
}

impl CatalogPreset {
    /// Preset de um clique (app do Hangar) com só o que o cartão desenha, para as novidades.
    pub(crate) fn one_click_demo(id: &str, name: &str, description: String, brand: Brand) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category: String::new(),
            description,
            url: String::new(),
            url_editable: false,
            auth_kind: PresetAuthKind::OAuthHangarApp,
            default_scopes: Vec::new(),
            requires_loopback_redirect: false,
            setup_guide: None,
            brand: Some(brand),
            hangar_app: None,
            hidden: false,
        }
    }
}

/// O cartão de `preset` como no catálogo, com o mesmo aviso do cartão real, para as novidades; `decorate` enfeita o
/// botão.
pub(crate) fn demo_card_view(
    preset: &CatalogPreset,
    connected: bool,
    details: bool,
    decorate: impl FnOnce(Button) -> AnyElement,
) -> Stateful<Div> {
    let connect = decorate(preset_connect_button(preset, connected));
    preset_card_view(preset, connected, details, connect)
}

/// Criação pelo app do Hangar: o preset dá tudo, a pessoa só aperta "Conectar". Com `hangar_app.service`, o serviço
/// nativo; sem `hangar_app`, só nos do Google (o `/catalog` não o manda neles), o MCP remoto no endereço do preset.
/// Outro preset assim é de um servidor mais novo: fica sem criar, e o cartão pede para atualizar o app.
pub(super) fn hangar_app_create_body(preset: &CatalogPreset, existing: &[IntegrationItem]) -> Option<Value> {
    let hangar_app = preset.auth_kind == PresetAuthKind::OAuthHangarApp;
    let transport = match &preset.hangar_app {
        Some(app) => json!({ "kind": "builtin", "service": app.service }),
        None if is_google_hangar_app(Some(&preset.id), hangar_app) => json!({ "kind": "remote_http", "url": preset.url }),
        None => return None,
    };
    Some(json!({
        "id": suggest_preset_id(&preset.id, existing),
        "name": preset.name,
        "preset": preset.id,
        "transport": transport,
        "auth": { "kind": "oauth_hangar_app" },
    }))
}

fn google_credential_sources(
    preset: &CatalogPreset,
    existing: &[IntegrationItem],
) -> Vec<(String, String)> {
    if preset.url_editable
        || preset.auth_kind != PresetAuthKind::OAuthManualClient
        || !matches!(preset.id.as_str(), "google-gmail" | "google-drive" | "google-calendar")
    {
        return Vec::new();
    }
    existing
        .iter()
        .filter(|item| item.can_reuse_google_credentials)
        .map(|item| (item.id.clone(), item.name.clone()))
        .collect()
}

pub(super) fn suggest_preset_id(preset_id: &str, existing: &[IntegrationItem]) -> String {
    let taken = |candidate: &str| existing.iter().any(|item| item.id == candidate);
    if !taken(preset_id) {
        return preset_id.to_owned();
    }
    for suffix in 2..=99 {
        let candidate = format!("{preset_id}-{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("{preset_id}-new")
}

fn should_auto_start_oauth(created: bool, item: &IntegrationItem) -> bool {
    created && item.enabled && item.is_oauth()
}

/// Conexão que vem do preset (app do Hangar, nativo ou MCP remoto; o servidor não aceita o serviço nativo sem ele): a
/// edição só mexe em nome, política, fixar e projetos. Sem isso, editar um Google do app trocaria o login por "Sem
/// autenticação".
fn fixed_connection(auth: Option<&AuthConfig>) -> bool {
    matches!(auth, Some(AuthConfig::OAuthHangarApp))
}

fn is_google_preset(preset: Option<&str>) -> bool {
    preset.is_some_and(|id| id.starts_with("google-"))
}

/// Google pelo app do Hangar, sem verificação: o login passa pelo aviso de "app não verificado". O mesmo que
/// `isGoogleHangarApp` do `@hangar/core`.
fn is_google_hangar_app(preset: Option<&str>, hangar_app: bool) -> bool {
    hangar_app && is_google_preset(preset)
}

/// Aviso do Google à espera de login: no app do Hangar, o do "app não verificado" e a saída pelo projeto próprio; no
/// projeto próprio vencido, o do modo Testing. A mesma regra do Expo (`IntegrationSheets`).
fn google_hint_key(preset: Option<&str>, hangar_app: bool, status: IntegrationStatus) -> Option<&'static str> {
    if is_google_hangar_app(preset, hangar_app) {
        return matches!(status, IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired)
            .then_some("integrations_google_app_warning");
    }
    (is_google_preset(preset) && status == IntegrationStatus::AuthExpired).then_some("integrations_google_testing_hint")
}

pub(super) fn validate_slug(value: &str) -> bool {
    let mut bytes = value.bytes();
    !value.is_empty()
        && value.len() <= MAX_SLUG_BYTES
        && bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub(super) fn validate_http_url(url: &str) -> bool {
    if url.is_empty()
        || url.len() > MAX_URL_BYTES
        || url.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((host, tail)) = after_open.split_once(']') else {
            return false;
        };
        if host.is_empty()
            || !host.chars().all(|ch| ch.is_ascii_hexdigit() || ch == ':' || ch == '.')
        {
            return false;
        }
        return valid_optional_port(tail);
    }
    match authority.split_once(':') {
        Some((host, port)) => valid_hostname(host) && valid_port(port),
        None => valid_hostname(authority),
    }
}

pub(super) fn safe_authorize_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    validate_http_url(trimmed)
        .then(|| url::Url::parse(trimmed).ok())
        .flatten()
        .filter(|parsed| matches!(parsed.scheme(), "http" | "https"))
        .map(|parsed| parsed.to_string())
}

pub(super) fn oauth_start_body(api: &Api) -> Value {
    if api.is_loopback() {
        return json!({ "origin_client": "desktop" });
    }
    let route = api.route();
    let public_base_url = (route.scheme() == "https"
        && route.has_host()
        && route.username().is_empty()
        && route.password().is_none())
    .then(|| format!("{}{}", route.origin().ascii_serialization(), route.path().trim_end_matches('/')));
    match public_base_url {
        Some(url) => json!({ "origin_client": "remote_desktop", "public_base_url": url }),
        None => json!({ "origin_client": "remote_desktop" }),
    }
}

/// Divide o comando local em argumentos: várias linhas = 1 argumento por linha; linha única = espaço com aspas simples/duplas.
pub(super) fn parse_command_args(raw: &str) -> Result<Vec<String>, String> {
    let lines: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    if lines.len() > 1 {
        return Ok(lines);
    }
    let Some(single) = lines.into_iter().next() else {
        return Ok(Vec::new());
    };
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        Single,
        Double,
        AnsiSingle,
    }

    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<Quote> = None;
    let mut chars = single.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(Quote::Double) => match ch {
                // Em aspas duplas comuns, só escapa `"` e `\` para preservar caminhos Windows (`"C:\nodejs\npx.cmd"`).
                '\\' if matches!(chars.peek(), Some('"' | '\\')) => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                '"' => quote = None,
                _ => current.push(ch),
            },
            Some(Quote::AnsiSingle) => match ch {
                '\\' if matches!(chars.peek(), Some('\'' | '\\' | 'n' | 'r')) => {
                    if let Some(next) = chars.next() {
                        match next {
                            'n' => current.push('\n'),
                            'r' => current.push('\r'),
                            other => current.push(other),
                        }
                    }
                }
                '\'' => quote = None,
                _ => current.push(ch),
            },
            Some(Quote::Single) => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None if ch == '$' && chars.peek() == Some(&'\'') => {
                let _ = chars.next();
                quote = Some(Quote::AnsiSingle);
                in_token = true;
            }
            None if ch == '\'' => {
                quote = Some(Quote::Single);
                in_token = true;
            }
            None if ch == '"' => {
                quote = Some(Quote::Double);
                in_token = true;
            }
            None if ch.is_whitespace() => {
                if in_token {
                    args.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            None => {
                current.push(ch);
                in_token = true;
            }
        }
    }
    if quote.is_some() {
        return Err(tr_shared("integrations_validation_command_quotes", &[]));
    }
    if in_token {
        args.push(current);
    }
    Ok(args)
}

pub(super) fn validate_draft(draft: &FormDraft) -> Result<(), String> {
    if !draft.is_edit && !validate_slug(draft.id.trim()) {
        return Err(tr_shared("integrations_validation_id", &[]));
    }
    let name = draft.name.trim();
    if name.is_empty() || name.len() > MAX_NAME_BYTES || name.contains('\0') {
        return Err(tr_shared("integrations_validation_name", &[]));
    }
    if fixed_connection(draft.original_auth.as_ref()) {
        return Ok(());
    }
    match draft.transport {
        TransportKind::RemoteHttp => {
            let url = draft.url.trim();
            if !validate_http_url(url) {
                return Err(tr_shared("integrations_validation_url", &[]));
            }
            let new_headers = parse_headers_input(&draft.new_headers_raw)?;
            let has_kept_headers = draft
                .existing_headers
                .iter()
                .any(|header| !draft.removed_headers.contains(header.as_str()));
            let sends_credentials = draft.auth_kind != AuthKindChoice::None
                || has_kept_headers
                || !new_headers.is_empty();
            if sends_credentials && url.starts_with("http://") && !is_loopback_http_url(url) {
                return Err(tr_shared("integrations_validation_url_insecure", &[]));
            }
        }
        TransportKind::LocalStdio => {
            let args = resolve_draft_command(draft)?;
            if args.is_empty()
                || args[0].trim().is_empty()
                || args.iter().any(|part| part.is_empty() || part.contains('\0'))
            {
                return Err(tr_shared("integrations_validation_command", &[]));
            }
            let _ = parse_env_input(&draft.new_env_raw)?;
        }
    }
    if draft.transport == TransportKind::RemoteHttp
        && draft.auth_kind == AuthKindChoice::OAuthManualClient
        && draft.reuse_google_credentials_from.is_none()
        && draft.client_id.trim().is_empty()
    {
        return Err(tr_shared("integrations_validation_client_id", &[]));
    }
    Ok(())
}

pub(super) fn build_create_body(draft: &FormDraft) -> Result<Value, String> {
    validate_draft(draft)?;
    let (transport, secrets) = build_transport_and_secrets(draft)?;
    let auth = build_auth_config(draft);
    let mut body = json!({
        "id": draft.id.trim(),
        "name": draft.name.trim(),
        "preset": draft.preset,
        "enabled": draft.enabled,
        "transport": transport,
        "auth": auth,
        "policy": draft.policy,
        "pinned": draft.pinned,
        "projects": parse_projects(&draft.projects_raw),
    });
    if let Some(source_id) = &draft.reuse_google_credentials_from {
        body["reuse_google_credentials_from"] = json!(source_id);
    }
    if !secrets.is_empty() {
        body["secrets"] = Value::Object(secrets);
    }
    Ok(body)
}

pub(super) fn build_patch_body(draft: &FormDraft) -> Result<Value, String> {
    validate_draft(draft)?;
    if fixed_connection(draft.original_auth.as_ref()) {
        let mut body = json!({
            "name": draft.name.trim(),
            "enabled": draft.enabled,
            "pinned": draft.pinned,
            "projects": parse_projects(&draft.projects_raw),
        });
        if draft.original_policy != Some(draft.policy) {
            body["policy"] = json!(draft.policy);
        }
        return Ok(body);
    }
    let (transport, secrets) = build_transport_and_secrets(draft)?;
    let auth = build_auth_config(draft);
    let mut body = json!({
        "name": draft.name.trim(),
        "enabled": draft.enabled,
        "auth": auth,
        "pinned": draft.pinned,
        "projects": parse_projects(&draft.projects_raw),
    });
    // Só envia `policy` quando alterada para não reverter mudanças concorrentes feitas em outro cliente.
    if draft.original_policy != Some(draft.policy) {
        body["policy"] = json!(draft.policy);
    }
    // Só envia `transport` se algo nele mudou; evita reiniciar o cliente MCP ou limpar aprovações sem necessidade.
    let transport_unchanged = draft
        .original_transport
        .as_ref()
        .is_some_and(|orig| transport_matches(orig, &transport));
    if !transport_unchanged {
        body["transport"] = json!(transport);
    }
    if !secrets.is_empty() {
        body["secrets"] = Value::Object(secrets);
    }
    Ok(body)
}

pub(super) fn build_tool_toggle_patch(tool_name: &str, allow: bool) -> Value {
    if allow {
        json!({ "add_allowed_tools": [tool_name] })
    } else {
        json!({ "remove_allowed_tools": [tool_name] })
    }
}

fn default_true() -> bool {
    true
}

fn valid_hostname(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
}

fn valid_optional_port(tail: &str) -> bool {
    if tail.is_empty() {
        return true;
    }
    tail.strip_prefix(':').is_some_and(valid_port)
}

fn valid_port(port: &str) -> bool {
    !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_loopback_http_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    match parsed.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn is_http_tchar(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
        )
}

fn quote_command_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '\\'))
    {
        return arg.to_owned();
    }
    // Quebras de linha usam ANSI-C quoting ($'...') para manter linha única sem colidir com caminhos Windows em "...".
    if arg.contains('\n') || arg.contains('\r') {
        let escaped = arg
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        return format!("$'{escaped}'");
    }
    if !arg.contains('"') && !arg.contains('\\') {
        return format!("\"{arg}\"");
    }
    if !arg.contains('\'') {
        return format!("'{arg}'");
    }
    let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

pub(crate) fn format_command_for_input(command: &[String]) -> String {
    command
        .iter()
        .map(|part| quote_command_arg(part))
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_draft_command(draft: &FormDraft) -> Result<Vec<String>, String> {
    if let Some((initial_raw, original)) = &draft.original_command
        && draft.command_raw == *initial_raw
    {
        return Ok(original.clone());
    }
    parse_command_args(&draft.command_raw)
}

fn parse_scopes(raw: &str) -> Vec<String> {
    raw.split(|ch: char| ch == ',' || ch.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_projects(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_headers_input(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name, value)) = trimmed.split_once(':') else {
            return Err(tr_shared("integrations_field_headers", &[]));
        };
        let raw_name = name.trim();
        let key = raw_name.to_ascii_lowercase();
        let val = value.trim();
        if raw_name.is_empty() {
            return Err(tr_shared("integrations_field_headers", &[]));
        }
        if key.len() > 256
            || !key.bytes().all(is_http_tchar)
            || RESERVED_HTTP_HEADERS.contains(&key.as_str())
        {
            return Err(tr_shared(
                "integrations_validation_header_name",
                &[("name", raw_name)],
            ));
        }
        if val.is_empty() || val.chars().any(|c| c == '\0' || (c.is_control() && c != '\t')) {
            return Err(tr_shared("integrations_field_headers", &[]));
        }
        map.insert(key, val.to_owned());
    }
    Ok(map)
}

fn parse_env_input(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(tr_shared("integrations_field_env", &[]));
        };
        let key = key.trim();
        if key.is_empty()
            || key.len() > 256
            || key.contains('=')
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
            || value.contains('\0')
        {
            return Err(tr_shared("integrations_field_env", &[]));
        }
        map.insert(key.to_owned(), value.to_owned());
    }
    Ok(map)
}

fn transport_matches(a: &Transport, b: &Transport) -> bool {
    match (a, b) {
        (
            Transport::RemoteHttp {
                url: url_a,
                header_names: hdr_a,
            },
            Transport::RemoteHttp {
                url: url_b,
                header_names: hdr_b,
            },
        ) => {
            let set_a: BTreeSet<String> = hdr_a.iter().map(|h| h.to_ascii_lowercase()).collect();
            let set_b: BTreeSet<String> = hdr_b.iter().map(|h| h.to_ascii_lowercase()).collect();
            url_a.trim() == url_b.trim() && set_a == set_b
        }
        (
            Transport::LocalStdio {
                command: cmd_a,
                cwd: cwd_a,
                env_keys: env_a,
            },
            Transport::LocalStdio {
                command: cmd_b,
                cwd: cwd_b,
                env_keys: env_b,
            },
        ) => {
            fn norm_cwd(c: &Option<String>) -> Option<&str> {
                c.as_deref().map(str::trim).filter(|s| !s.is_empty())
            }
            let set_a: BTreeSet<&str> = env_a.iter().map(String::as_str).collect();
            let set_b: BTreeSet<&str> = env_b.iter().map(String::as_str).collect();
            cmd_a == cmd_b && norm_cwd(cwd_a) == norm_cwd(cwd_b) && set_a == set_b
        }
        _ => false,
    }
}

fn build_transport_and_secrets(
    draft: &FormDraft,
) -> Result<(Transport, serde_json::Map<String, Value>), String> {
    let mut secrets = serde_json::Map::new();
    let transport = match draft.transport {
        TransportKind::RemoteHttp => {
            let new_headers = parse_headers_input(&draft.new_headers_raw)?;
            let mut header_names: BTreeSet<String> = draft
                .existing_headers
                .iter()
                .filter(|name| !draft.removed_headers.contains(name.as_str()))
                .cloned()
                .collect();
            let mut headers_patch = serde_json::Map::new();
            for removed in &draft.removed_headers {
                headers_patch.insert(removed.clone(), Value::Null);
            }
            for (k, v) in new_headers {
                header_names.insert(k.clone());
                headers_patch.insert(k, Value::String(v));
            }
            if !headers_patch.is_empty() {
                secrets.insert("headers".into(), Value::Object(headers_patch));
            }
            Transport::RemoteHttp {
                url: draft.url.trim().to_owned(),
                header_names: header_names.into_iter().collect(),
            }
        }
        TransportKind::LocalStdio => {
            let new_env = parse_env_input(&draft.new_env_raw)?;
            let mut env_keys: BTreeSet<String> = draft
                .existing_env_keys
                .iter()
                .filter(|key| !draft.removed_env_keys.contains(key.as_str()))
                .cloned()
                .collect();
            let mut env_patch = serde_json::Map::new();
            for removed in &draft.removed_env_keys {
                env_patch.insert(removed.clone(), Value::Null);
            }
            for (k, v) in new_env {
                env_keys.insert(k.clone());
                env_patch.insert(k, Value::String(v));
            }
            if !env_patch.is_empty() {
                secrets.insert("env".into(), Value::Object(env_patch));
            }
            let cwd = draft.cwd.trim();
            Transport::LocalStdio {
                command: resolve_draft_command(draft)?,
                cwd: (!cwd.is_empty()).then(|| cwd.to_owned()),
                env_keys: env_keys.into_iter().collect(),
            }
        }
    };

    match draft.auth_kind {
        AuthKindChoice::Bearer if draft.transport == TransportKind::RemoteHttp => {
            let tok = draft.bearer_token.trim();
            if !tok.is_empty() {
                secrets.insert("bearer_token".into(), Value::String(tok.to_owned()));
            }
        }
        AuthKindChoice::OAuthManualClient
            if draft.transport == TransportKind::RemoteHttp
                && draft.reuse_google_credentials_from.is_none() =>
        {
            let sec = draft.client_secret.trim();
            if !sec.is_empty() {
                secrets.insert("oauth_client_secret".into(), Value::String(sec.to_owned()));
            }
        }
        _ => {}
    }

    Ok((transport, secrets))
}

fn build_auth_config(draft: &FormDraft) -> AuthConfig {
    if draft.transport == TransportKind::LocalStdio {
        return AuthConfig::None;
    }
    match draft.auth_kind {
        AuthKindChoice::None => AuthConfig::None,
        AuthKindChoice::Bearer => AuthConfig::Bearer,
        AuthKindChoice::OAuthDcr => AuthConfig::OAuthDcr,
        AuthKindChoice::OAuthManualClient => AuthConfig::OAuthManualClient {
            client_id: if draft.reuse_google_credentials_from.is_some() {
                String::new()
            } else {
                draft.client_id.trim().to_owned()
            },
            scopes: parse_scopes(&draft.scopes_raw),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample_draft() -> FormDraft {
        FormDraft {
            is_edit: false,
            id: "gmail-pessoal".into(),
            name: "Gmail Pessoal".into(),
            preset: Some("google-gmail".into()),
            enabled: true,
            transport: TransportKind::RemoteHttp,
            url: "https://gmailmcp.googleapis.com/mcp/v1".into(),
            existing_headers: Vec::new(),
            removed_headers: BTreeSet::new(),
            new_headers_raw: String::new(),
            command_raw: String::new(),
            cwd: String::new(),
            existing_env_keys: Vec::new(),
            removed_env_keys: BTreeSet::new(),
            new_env_raw: String::new(),
            auth_kind: AuthKindChoice::OAuthManualClient,
            client_id: "client-123.apps.googleusercontent.com".into(),
            client_secret: "super-secret-value".into(),
            reuse_google_credentials_from: None,
            scopes_raw: "https://www.googleapis.com/auth/gmail.readonly".into(),
            bearer_token: String::new(),
            policy: PermissionPolicy::ReadFreeAskWrite,
            pinned: true,
            projects_raw: "/home/user/proj-a\n/home/user/proj-b".into(),
            original_command: None,
            original_transport: None,
            original_auth: None,
            original_policy: None,
        }
    }

    #[test]
    fn google_reuse_sends_the_source_without_the_manually_entered_pair() {
        let mut draft = sample_draft();
        draft.url = "https://gmailmcp.googleapis.com/mcp/v1self".into();
        draft.reuse_google_credentials_from = Some("agenda-pessoal".into());

        let create = build_create_body(&draft).unwrap();
        assert_eq!(create["reuse_google_credentials_from"], "agenda-pessoal");
        assert_eq!(create["auth"]["client_id"], "");
        assert_eq!(create["auth"]["scopes"], json!(["https://www.googleapis.com/auth/gmail.readonly"]));
        assert!(create.get("secrets").is_none());

        draft.reuse_google_credentials_from = None;
        let manual = build_create_body(&draft).unwrap();
        assert!(manual.get("reuse_google_credentials_from").is_none());
        assert_eq!(manual["auth"]["client_id"], "client-123.apps.googleusercontent.com");
    }

    #[test]
    fn validates_slug_url_command_and_client_id() {
        assert!(validate_slug("gmail-pessoal"));
        assert!(validate_slug("a1-b2"));
        assert!(!validate_slug(""));
        assert!(!validate_slug("1abc"));
        assert!(!validate_slug("Gmail"));
        assert!(!validate_slug("gmail_pessoal"));

        assert!(validate_http_url("https://mcp.linear.app/mcp"));
        assert!(validate_http_url("http://127.0.0.1:8765/mcp"));
        assert!(!validate_http_url("ftp://example.com/mcp"));
        assert!(!validate_http_url("https://user:pass@example.com/mcp"));
        assert!(!validate_http_url("not a url"));

        assert_eq!(
            parse_command_args("npx -y @pkg/mcp-server \"/tmp/my dir\"").unwrap(),
            vec!["npx", "-y", "@pkg/mcp-server", "/tmp/my dir"]
        );
        assert_eq!(
            parse_command_args("node\n/opt/mcp/server.js\n--port\n3000").unwrap(),
            vec!["node", "/opt/mcp/server.js", "--port", "3000"]
        );
        assert_eq!(
            parse_command_args("npx \"unclosed"),
            Err(tr_shared("integrations_validation_command_quotes", &[]))
        );
        assert_eq!(
            parse_command_args("npx 'unclosed"),
            Err(tr_shared("integrations_validation_command_quotes", &[]))
        );

        let mut bad_slug = sample_draft();
        bad_slug.id = "Gmail_1".into();
        assert!(validate_draft(&bad_slug).is_err());

        let mut bad_url = sample_draft();
        bad_url.url = "http://user:pass@host/mcp".into();
        assert!(validate_draft(&bad_url).is_err());

        let mut bad_client = sample_draft();
        bad_client.client_id = "   ".into();
        assert!(validate_draft(&bad_client).is_err());

        let mut local_empty = sample_draft();
        local_empty.preset = None;
        local_empty.transport = TransportKind::LocalStdio;
        local_empty.auth_kind = AuthKindChoice::None;
        local_empty.command_raw = "   ".into();
        assert!(validate_draft(&local_empty).is_err());
    }

    #[test]
    fn command_formatting_round_trips_spaces_quotes_and_backslashes() {
        for command in [
            vec!["/opt/My Tools/server".to_owned()],
            vec![
                "node".to_owned(),
                "/opt/My Tools/server.js".to_owned(),
                "--label".to_owned(),
                "a \"b\" and 'c' \\ d".to_owned(),
            ],
            vec![
                "C:\\Program Files\\MCP\\server.exe".to_owned(),
                "--dir".to_owned(),
                "C:\\Users\\Alice".to_owned(),
            ],
        ] {
            let formatted = format_command_for_input(&command);
            let reparsed = parse_command_args(&formatted).expect("comando formatado válido");
            assert_eq!(reparsed, command);
        }
    }

    #[test]
    fn env_and_header_parsers_and_url_security_match_server_rules() {
        let env = parse_env_input("  \n  LABEL =production \r\nFOO= bar  ").unwrap();
        assert_eq!(env.get("LABEL").map(String::as_str), Some("production "));
        assert_eq!(env.get("FOO").map(String::as_str), Some(" bar  "));

        assert_eq!(
            parse_headers_input("X(Key): secret"),
            Err(tr_shared("integrations_validation_header_name", &[("name", "X(Key)")]))
        );
        assert_eq!(
            parse_headers_input("Authorization: Bearer abc"),
            Err(tr_shared("integrations_validation_header_name", &[("name", "Authorization")]))
        );
        assert_eq!(
            parse_headers_input("X-Api-Key: secret").unwrap().get("x-api-key").map(String::as_str),
            Some("secret")
        );

        let mut insecure_bearer = sample_draft();
        insecure_bearer.preset = None;
        insecure_bearer.auth_kind = AuthKindChoice::Bearer;
        insecure_bearer.url = "http://mcp.example.com/mcp".into();
        assert_eq!(
            validate_draft(&insecure_bearer),
            Err(tr_shared("integrations_validation_url_insecure", &[]))
        );

        let mut insecure_headers = sample_draft();
        insecure_headers.preset = None;
        insecure_headers.auth_kind = AuthKindChoice::None;
        insecure_headers.url = "http://mcp.example.com/mcp".into();
        insecure_headers.new_headers_raw = "X-Api-Key: secret".into();
        assert_eq!(
            validate_draft(&insecure_headers),
            Err(tr_shared("integrations_validation_url_insecure", &[]))
        );

        for loopback in [
            "http://localhost:8080/mcp",
            "http://127.0.0.1:8765/mcp",
            "http://[::1]:8765/mcp",
        ] {
            let mut local_http = insecure_bearer.clone();
            local_http.url = loopback.into();
            assert!(validate_draft(&local_http).is_ok(), "{loopback} deve aceitar HTTP");
        }

        let mut open_http = sample_draft();
        open_http.preset = None;
        open_http.auth_kind = AuthKindChoice::None;
        open_http.url = "http://192.168.1.50:3000/mcp".into();
        assert!(validate_draft(&open_http).is_ok(), "http sem credenciais nem cabeçalhos fica liberado");
    }

    #[test]
    fn create_and_edit_payloads_never_leak_secrets_when_empty_or_saved() {
        let create = build_create_body(&sample_draft()).expect("payload criação válido");
        assert_eq!(create["id"], "gmail-pessoal");
        assert_eq!(create["auth"]["kind"], "oauth_manual_client");
        assert_eq!(create["secrets"]["oauth_client_secret"], "super-secret-value");
        assert_eq!(create["projects"], json!(["/home/user/proj-a", "/home/user/proj-b"]));

        // Na edição sem digitar segredos novos, `secrets` é omitido e `header_names`/`env_keys` salvos são preservados.
        let mut edit = sample_draft();
        edit.is_edit = true;
        edit.client_secret.clear();
        edit.existing_headers = vec!["x-tenant".into()];
        let patch = build_patch_body(&edit).expect("payload edição válido");
        assert!(patch.get("secrets").is_none(), "edição sem segredos novos não envia secrets");
        assert_eq!(patch["transport"]["header_names"], json!(["x-tenant"]));

        // Deserialização da resposta pública nunca retém campos secretos no estado em memória.
        let view: IntegrationItem = serde_json::from_value(json!({
            "id": "gmail-pessoal",
            "name": "Gmail Pessoal",
            "preset": "google-gmail",
            "enabled": true,
            "transport": { "kind": "remote_http", "url": "https://gmailmcp.googleapis.com/mcp/v1", "header_names": ["x-tenant"] },
            "auth": { "kind": "oauth_manual_client", "client_id": "cid", "scopes": [] },
            "policy": "read_free_ask_write",
            "pinned": false,
            "projects": [],
            "allowed_tools": [],
            "created_at": 1.0,
            "updated_at": 1.0,
            "status": "ready",
            "bearer_token": "should-never-be-kept"
        }))
        .expect("IntegrationItem válido");
        assert_eq!(view.status, IntegrationStatus::Ready);
        assert_eq!(
            view.transport,
            Transport::RemoteHttp {
                url: "https://gmailmcp.googleapis.com/mcp/v1".into(),
                header_names: vec!["x-tenant".into()]
            }
        );
    }

    #[test]
    fn edit_patch_omits_unchanged_transport_and_preserves_original_command_on_cwd_or_env_change() {
        let orig_cmd = vec!["/opt/My Tools/server".to_owned(), "--flag".to_owned()];
        let item = IntegrationItem {
            id: "local-mcp".into(),
            name: "Local MCP".into(),
            preset: None,
            enabled: true,
            transport: Transport::LocalStdio {
                command: orig_cmd.clone(),
                cwd: Some("/work/a".into()),
                env_keys: vec!["API_KEY".into()],
            },
            auth: AuthConfig::None,
            policy: PermissionPolicy::ReadFreeAskWrite,
            pinned: false,
            projects: vec![],
            allowed_tools: BTreeSet::new(),
            created_at: 1.0,
            updated_at: 1.0,
            status: IntegrationStatus::Ready,
            last_error: None,
            brand: None,
            can_reuse_google_credentials: false,
            account_label: None,
        };
        let initial = InitialFormValues::from_mode(FormMode::Edit(item, None), &[]);
        let base_draft = FormDraft {
            is_edit: initial.is_edit,
            id: initial.id,
            name: "Local MCP v2".into(),
            preset: initial.preset,
            enabled: initial.enabled,
            transport: initial.transport,
            url: initial.url,
            existing_headers: initial.existing_headers,
            removed_headers: BTreeSet::new(),
            new_headers_raw: String::new(),
            command_raw: initial.command,
            cwd: initial.cwd,
            existing_env_keys: initial.existing_env_keys,
            removed_env_keys: BTreeSet::new(),
            new_env_raw: String::new(),
            auth_kind: initial.auth_kind,
            client_id: initial.client_id,
            client_secret: String::new(),
            reuse_google_credentials_from: None,
            scopes_raw: initial.scopes,
            bearer_token: String::new(),
            policy: initial.policy,
            pinned: initial.pinned,
            projects_raw: initial.projects,
            original_command: initial.original_command,
            original_transport: initial.original_transport,
            original_auth: initial.original_auth,
            original_policy: initial.original_policy,
        };

        let no_transport_change = build_patch_body(&base_draft).expect("patch válido");
        assert!(no_transport_change.get("transport").is_none());
        assert!(
            no_transport_change.get("policy").is_none(),
            "editar sem mudar policy deve omitir policy no PATCH"
        );
        let multiline = format_command_for_input(&[
            "mcp-server".into(),
            "--label".into(),
            "linha 1\nlinha 2".into(),
            "--quiet".into(),
        ]);
        let edited_multiline = multiline.replace("--quiet", "--verbose");
        assert_eq!(
            parse_command_args(&edited_multiline).unwrap(),
            vec!["mcp-server", "--label", "linha 1\nlinha 2", "--verbose"]
        );
        assert_eq!(
            parse_command_args(r#""C:\nodejs\npx.cmd" --yes pacote"#).unwrap(),
            vec![r"C:\nodejs\npx.cmd", "--yes", "pacote"]
        );

        let mut cwd_change = base_draft.clone();
        cwd_change.cwd = "/work/b".into();
        let patch_cwd = build_patch_body(&cwd_change).expect("patch cwd válido");
        assert_eq!(patch_cwd["transport"]["command"], json!(orig_cmd));
        assert_eq!(patch_cwd["transport"]["cwd"], "/work/b");

        let mut secret_value_only = base_draft;
        secret_value_only.new_env_raw = "API_KEY=rotated ".into();
        let patch_env_secret = build_patch_body(&secret_value_only).expect("patch env válido");
        assert!(patch_env_secret.get("transport").is_none());
        assert_eq!(patch_env_secret["secrets"]["env"]["API_KEY"], "rotated ");

        assert_eq!(
            build_tool_toggle_patch("create_issue", true),
            json!({ "add_allowed_tools": ["create_issue"] })
        );
        assert_eq!(
            build_tool_toggle_patch("create_issue", false),
            json!({ "remove_allowed_tools": ["create_issue"] })
        );
    }

    #[test]
    fn display_helpers_and_preset_id_suggestions_work() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(status_presentation(IntegrationStatus::Ready).0, "Conectada");
        assert_eq!(status_presentation(IntegrationStatus::AuthExpired).0, "Token expirado");
        assert_eq!(policy_label(PermissionPolicy::ReadFreeAskWrite, true), "Leitura livre");
        assert_eq!(tool_access_label(ToolAccess::AllowedAlways).0, "Sempre liberada");

        let item = |id: &str| IntegrationItem {
            id: id.into(),
            name: id.into(),
            preset: Some("google-gmail".into()),
            enabled: true,
            transport: Transport::RemoteHttp {
                url: "https://gmailmcp.googleapis.com/mcp/v1".into(),
                header_names: vec![],
            },
            auth: AuthConfig::OAuthManualClient {
                client_id: "c".into(),
                scopes: vec![],
            },
            policy: PermissionPolicy::ReadFreeAskWrite,
            pinned: false,
            projects: vec![],
            allowed_tools: BTreeSet::new(),
            created_at: 0.0,
            updated_at: 0.0,
            status: IntegrationStatus::Ready,
            last_error: None,
            brand: None,
            can_reuse_google_credentials: false,
            account_label: None,
        };
        assert_eq!(suggest_preset_id("google-gmail", &[]), "google-gmail");
        assert_eq!(suggest_preset_id("google-gmail", &[item("google-gmail")]), "google-gmail-2");
        assert_eq!(
            suggest_preset_id("google-gmail", &[item("google-gmail"), item("google-gmail-2")]),
            "google-gmail-3"
        );

        let preset: CatalogPreset = serde_json::from_value(json!({
            "id": "google-drive", "name": "Google Drive", "auth_kind": "oauth_manual_client",
            "url": "https://drivemcp.googleapis.com/mcp/v1self"
        })).unwrap();
        let sources = [
            IntegrationItem { can_reuse_google_credentials: true, ..item("gmail-pessoal") },
            item("cadastro-antigo"),
            IntegrationItem { can_reuse_google_credentials: true, ..item("agenda-trabalho") },
        ];
        let ids: Vec<_> = google_credential_sources(&preset, &sources)
            .into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, vec!["gmail-pessoal", "agenda-trabalho"]);
    }

    #[test]
    fn oauth_start_body_distinguishes_local_desktop_from_remote_connections() {
        let local = Api::new("http://127.0.0.1:8765", "t").unwrap();
        assert_eq!(oauth_start_body(&local), json!({ "origin_client": "desktop" }));

        let remote_https = Api::new("https://casa.tail.ts.net/", "t").unwrap();
        assert_eq!(
            oauth_start_body(&remote_https),
            json!({
                "origin_client": "remote_desktop",
                "public_base_url": "https://casa.tail.ts.net"
            })
        );

        let remote_lan = Api::new("http://192.168.0.7:8765", "t").unwrap();
        assert_eq!(
            oauth_start_body(&remote_lan),
            json!({ "origin_client": "remote_desktop" })
        );
    }

    #[test]
    fn should_auto_start_oauth_matches_newly_created_oauth_remote_integrations() {
        let mk = |auth: AuthConfig, transport: Transport, enabled: bool| IntegrationItem {
            id: "figma".into(),
            name: "Figma".into(),
            preset: Some("figma".into()),
            enabled,
            transport,
            auth,
            policy: PermissionPolicy::ReadFreeAskWrite,
            pinned: false,
            projects: vec![],
            allowed_tools: BTreeSet::new(),
            created_at: 0.0,
            updated_at: 0.0,
            status: IntegrationStatus::AuthRequired,
            last_error: None,
            brand: None,
            can_reuse_google_credentials: false,
            account_label: None,
        };
        let remote = Transport::RemoteHttp {
            url: "https://mcp.figma.com/mcp".into(),
            header_names: vec![],
        };
        let stdio = Transport::LocalStdio {
            command: vec!["npx".into()],
            cwd: None,
            env_keys: vec![],
        };

        assert!(should_auto_start_oauth(true, &mk(AuthConfig::OAuthDcr, remote.clone(), true)));
        assert!(should_auto_start_oauth(
            true,
            &mk(
                AuthConfig::OAuthManualClient {
                    client_id: "cid".into(),
                    scopes: vec![],
                },
                remote.clone(),
                true
            )
        ));
        assert!(!should_auto_start_oauth(false, &mk(AuthConfig::OAuthDcr, remote.clone(), true)));
        assert!(!should_auto_start_oauth(true, &mk(AuthConfig::Bearer, remote.clone(), true)));
        assert!(!should_auto_start_oauth(true, &mk(AuthConfig::OAuthDcr, remote, false)));
        assert!(!should_auto_start_oauth(true, &mk(AuthConfig::OAuthDcr, stdio, true)));
        // App do Hangar: o "Conectar" do cartão cria e já abre o login.
        let builtin = Transport::Builtin { service: "slack".into() };
        assert!(should_auto_start_oauth(true, &mk(AuthConfig::OAuthHangarApp, builtin, true)));
    }

    fn slack_preset() -> CatalogPreset {
        serde_json::from_value(json!({
            "id": "slack-app",
            "name": "Slack",
            "category": "productivity",
            "description": "Busca de mensagens.",
            "url": "https://slack.com",
            "auth_kind": "oauth_hangar_app",
            "hangar_app": { "client_id": "12894633499463.12909866880946", "service": "slack" }
        }))
        .expect("preset do app do Hangar")
    }

    #[test]
    fn hangar_app_card_creates_the_builtin_integration_with_the_app_login() {
        let body = hangar_app_create_body(&slack_preset(), &[]).expect("Slack conhecido");
        assert_eq!(
            body,
            json!({
                "id": "slack-app",
                "name": "Slack",
                "preset": "slack-app",
                "transport": { "kind": "builtin", "service": "slack" },
                "auth": { "kind": "oauth_hangar_app" },
            })
        );
        let mut manual = slack_preset();
        manual.hangar_app = None;
        assert_eq!(hangar_app_create_body(&manual, &[]), None, "fora do Google, sem `hangar_app` o app pede atualização");
        manual.auth_kind = PresetAuthKind::OAuthManualClient;
        assert_eq!(hangar_app_create_body(&manual, &[]), None);
    }

    fn gmail_app_preset() -> CatalogPreset {
        // Formato do `/catalog` para os Google de um clique: sem `hangar_app`.
        serde_json::from_value(json!({
            "id": "google-gmail-app",
            "name": "Gmail",
            "url": "https://gmailmcp.googleapis.com/mcp/v1self",
            "auth_kind": "oauth_hangar_app",
            "requires_loopback_redirect": true
        }))
        .expect("preset do Google pelo app do Hangar")
    }

    #[test]
    fn google_app_card_creates_the_remote_integration_at_the_preset_address() {
        let body = hangar_app_create_body(&gmail_app_preset(), &[]).expect("Google do app do Hangar");
        assert_eq!(
            body,
            json!({
                "id": "google-gmail-app",
                "name": "Gmail",
                "preset": "google-gmail-app",
                "transport": { "kind": "remote_http", "url": "https://gmailmcp.googleapis.com/mcp/v1self" },
                "auth": { "kind": "oauth_hangar_app" },
            })
        );
        assert_eq!(preset_warning_key(&gmail_app_preset()), Some("integrations_google_app_warning"));
        let mut manual = gmail_app_preset();
        manual.id = "google-gmail".into();
        manual.auth_kind = PresetAuthKind::OAuthManualClient;
        assert_eq!(preset_warning_key(&manual), None, "o projeto próprio não passa pelo app do Hangar");
    }

    #[test]
    fn google_app_integration_opens_the_login_right_after_the_card_creates_it() {
        let item: IntegrationItem = serde_json::from_value(json!({
            "id": "google-gmail-app", "name": "Gmail", "preset": "google-gmail-app", "status": "auth_required",
            "transport": { "kind": "remote_http", "url": "https://gmailmcp.googleapis.com/mcp/v1self" },
            "auth": { "kind": "oauth_hangar_app" },
            "account_label": "pessoa@gmail.com"
        }))
        .expect("integração do Google pelo app");
        assert!(item.is_oauth());
        assert!(should_auto_start_oauth(true, &item), "o Conectar do cartão já abre o login");
    }

    #[test]
    fn editing_a_google_app_integration_never_sends_transport_auth_or_secrets() {
        let mut draft = sample_draft();
        draft.is_edit = true;
        draft.preset = Some("google-gmail-app".into());
        draft.auth_kind = AuthKindChoice::None;
        draft.original_transport = Some(Transport::RemoteHttp {
            url: "https://gmailmcp.googleapis.com/mcp/v1self".into(),
            header_names: Vec::new(),
        });
        draft.original_auth = Some(AuthConfig::OAuthHangarApp);
        draft.original_policy = Some(PermissionPolicy::ReadFreeAskWrite);
        let body = build_patch_body(&draft).expect("edição do Gmail do app");
        assert_eq!(body.get("transport"), None);
        assert_eq!(body.get("auth"), None);
        assert_eq!(body.get("secrets"), None);
        assert_eq!(body["name"], json!("Gmail Pessoal"));
    }

    #[test]
    fn setup_guide_reads_the_optional_video() {
        let guide: SetupGuide = serde_json::from_value(json!({
            "title": "Criar o acesso", "steps": ["um"],
            "video_url": "https://hangar.dev.br/assets/media/google-projeto-proprio-v1.mp4"
        }))
        .expect("guia com vídeo");
        assert_eq!(guide.video_url.as_deref(), Some("https://hangar.dev.br/assets/media/google-projeto-proprio-v1.mp4"));
        let old: SetupGuide = serde_json::from_value(json!({ "title": "Criar o acesso", "steps": [] })).expect("guia sem vídeo");
        assert_eq!(old.video_url, None);
    }

    #[test]
    fn google_hint_follows_the_same_rule_as_expo() {
        use IntegrationStatus::{AuthExpired, AuthRequired, Ready};
        assert_eq!(google_hint_key(Some("google-gmail-app"), true, AuthRequired), Some("integrations_google_app_warning"));
        assert_eq!(google_hint_key(Some("google-gmail-app"), true, Ready), None);
        assert_eq!(google_hint_key(Some("google-gmail"), false, AuthRequired), None, "os 7 dias só depois de vencer");
        assert_eq!(google_hint_key(Some("google-gmail"), false, AuthExpired), Some("integrations_google_testing_hint"));
        assert_eq!(google_hint_key(Some("slack-app"), true, AuthExpired), None);
    }

    #[test]
    fn unknown_kinds_from_a_newer_server_keep_the_list_and_the_catalog() {
        let list: IntegrationsListResponse = serde_json::from_value(json!({ "integrations": [
            {
                "id": "slack-app", "name": "Slack", "preset": "slack-app", "status": "ready",
                "transport": { "kind": "builtin", "service": "slack" },
                "auth": { "kind": "oauth_hangar_app" },
                "account_label": "Hangar Teste · contato"
            },
            {
                "id": "futura", "name": "Futura", "status": "ready",
                "transport": { "kind": "websocket", "url": "wss://x" },
                "auth": { "kind": "passkey" }
            }
        ]}))
        .expect("lista com tipo desconhecido");
        assert_eq!(list.integrations[0].account_label.as_deref(), Some("Hangar Teste · contato"));
        assert!(!list.integrations[0].is_unknown());
        assert!(list.integrations[1].is_unknown());

        let catalog: CatalogResponse = serde_json::from_value(json!({ "presets": [
            { "id": "novo", "name": "Novo", "url": "https://x", "auth_kind": "magic_link" }
        ]}))
        .expect("catálogo com tipo desconhecido");
        assert_eq!(catalog.presets[0].auth_kind, PresetAuthKind::Unknown);
    }

    #[test]
    fn add_token_is_offered_only_for_a_known_bearer_integration_without_token() {
        let list: IntegrationsListResponse = serde_json::from_value(json!({ "integrations": [
            { "id": "github", "name": "GitHub", "status": "auth_required",
              "transport": { "kind": "remote_http", "url": "https://x" }, "auth": { "kind": "bearer" } },
            { "id": "futura", "name": "Futura", "status": "auth_required",
              "transport": { "kind": "websocket", "url": "wss://x" }, "auth": { "kind": "bearer" } }
        ]}))
        .expect("lista com bearer conhecida e desconhecida");
        assert!(list.integrations[0].offers_token());
        assert!(!list.integrations[1].offers_token(), "tipo desconhecido não abre a edição do token");
    }

    #[test]
    fn hidden_preset_is_kept_for_editing_but_left_out_of_the_add_grid() {
        let catalog: CatalogResponse = serde_json::from_value(json!({ "presets": [
            { "id": "slack", "name": "Slack", "url": "https://mcp.slack.com/mcp",
              "auth_kind": "oauth_manual_client", "hidden": true },
            { "id": "slack-app", "name": "Slack", "url": "https://slack.com", "auth_kind": "oauth_hangar_app" }
        ]}))
        .expect("catálogo com preset escondido");

        assert!(catalog.presets[0].hidden);
        let addable: Vec<&str> = addable_presets(&catalog.presets).map(|preset| preset.id.as_str()).collect();
        assert_eq!(addable, ["slack-app"]);
    }

    #[test]
    fn editing_a_hangar_app_integration_never_sends_transport_auth_or_secrets() {
        let mut draft = sample_draft();
        draft.is_edit = true;
        draft.preset = Some("slack-app".into());
        draft.url = String::new();
        draft.client_id = String::new();
        draft.original_transport = Some(Transport::Builtin { service: "slack".into() });
        draft.original_auth = Some(AuthConfig::OAuthHangarApp);
        draft.original_policy = Some(PermissionPolicy::ReadFreeAskWrite);
        let body = build_patch_body(&draft).expect("edição do Slack");
        assert_eq!(body.get("transport"), None);
        assert_eq!(body.get("auth"), None);
        assert_eq!(body.get("secrets"), None);
        assert_eq!(body["name"], json!("Gmail Pessoal"));
        assert_eq!(body["projects"], json!(["/home/user/proj-a", "/home/user/proj-b"]));
    }

    fn contract_scan() -> AgentScan {
        serde_json::from_value(json!({
            "servers": [
                {
                    "name": "rea",
                    "suggested_id": "rea",
                    "transport": {
                        "kind": "local_stdio",
                        "command": ["node", "/opt/rea/server.js", "--root", "my dir"],
                        "cwd": "/opt/rea",
                        "env": [
                            {"name": "REA_TOKEN", "value": "", "to_enter": true},
                            {"name": "REA_HOME", "value": "${REA_HOME}", "to_enter": false}
                        ]
                    },
                    "dropped": ["timeout"],
                    "sources": [
                        {"agent": "codex", "account": "default", "file": "~/.codex/config.toml"},
                        {"agent": "claude", "account": "default", "file": "~/.claude.json"},
                        {"agent": "claude", "account": "default", "file": "~/.claude.json", "project": "/w/site", "disabled": true},
                        {"agent": "claude", "account": "jefferson", "file": "~/.claude-jefferson/.claude.json"}
                    ]
                },
                {
                    "name": "github",
                    "suggested_id": "github",
                    "transport": {
                        "kind": "remote_http",
                        "url": "https://api.githubcopilot.com/mcp/",
                        "headers": [{"name": "X-Org", "value": "", "to_enter": true}],
                        "bearer": {"name": "Authorization", "value": "${GITHUB_TOKEN}", "to_enter": false},
                        "oauth": false
                    },
                    "dropped": [],
                    "sources": [{"agent": "kimi", "account": "default", "file": "~/.kimi-code/config.toml"}],
                    "added_as": "github-2"
                },
                {
                    "name": "legacy",
                    "suggested_id": "legacy",
                    "unsupported": "sse",
                    "dropped": [],
                    "sources": [{"agent": "newagent", "account": "default", "file": "~/.new/mcp.json"}]
                }
            ],
            "unreadable": [{"agent": "pi", "account": "default", "file": "~/.pi/agent/mcp.json", "reason": "invalid"}]
        }))
        .unwrap()
    }

    #[test]
    fn agent_scan_reads_the_contract_response() {
        let scan = contract_scan();
        assert_eq!(scan.servers.len(), 3);
        assert_eq!(scan.unreadable, vec![UnreadableAgentFile { file: "~/.pi/agent/mcp.json".into() }]);
        let rea = &scan.servers[0];
        assert_eq!(rea.dropped, vec!["timeout".to_owned()]);
        assert_eq!(rea.added_as, None);
        assert!(rea.sources[2].disabled && rea.sources[2].project.as_deref() == Some("/w/site"));
        let Some(FoundTransport::LocalStdio { command, cwd, env }) = &rea.transport else { panic!("stdio esperado") };
        assert_eq!(command.len(), 4);
        assert_eq!(cwd.as_deref(), Some("/opt/rea"));
        assert!(env[0].to_enter && env[0].value.is_empty());
        let github = &scan.servers[1];
        assert_eq!(github.added_as.as_deref(), Some("github-2"));
        let Some(FoundTransport::RemoteHttp { bearer, oauth_client_id, oauth, .. }) = &github.transport else {
            panic!("http esperado")
        };
        assert_eq!(bearer.as_ref().map(|b| b.value.as_str()), Some("${GITHUB_TOKEN}"));
        assert!(oauth_client_id.is_none() && !oauth);
        let legacy = &scan.servers[2];
        assert!(legacy.transport.is_none());
        assert_eq!(legacy.unsupported.as_deref(), Some("sse"));
        assert_eq!(serde_json::from_value::<AgentScan>(json!({})).unwrap(), AgentScan::default());
    }

    #[test]
    fn found_origin_orders_agents_and_counts_each_file_once() {
        let scan = contract_scan();
        let rea = &scan.servers[0].sources;
        assert_eq!(found_agents(rea), ["claude", "codex"]);
        let files = tr_shared("integrations_found_files", &[("n", "3")]);
        assert_eq!(found_summary(rea), format!("Claude, Codex · {files}"));
        assert_eq!(found_summary(&scan.servers[1].sources), "Kimi");
        assert_eq!(found_agents(&scan.servers[2].sources), ["newagent"]);

        let detail = found_detail(rea);
        assert_eq!(detail.iter().map(|(agent, _)| agent.as_str()).collect::<Vec<_>>(), ["claude", "codex"]);
        let default = tr_shared("integrations_found_default_account", &[]);
        let project = tr_shared("integrations_found_project", &[("path", "/w/site")]);
        let disabled = tr_shared("integrations_found_disabled", &[]);
        assert_eq!(
            detail[0].1,
            [
                format!("{default} · ~/.claude.json"),
                format!("{default} · ~/.claude.json · {project} · {disabled}"),
                "jefferson · ~/.claude-jefferson/.claude.json".to_owned(),
            ]
        );
    }

    #[test]
    fn found_stdio_server_prefills_the_local_creation_form() {
        let server = contract_scan().servers.remove(0);
        let values = InitialFormValues::from_mode(FormMode::Found(server), &[]);
        assert!(!values.is_edit);
        assert_eq!((values.id.as_str(), values.name.as_str()), ("rea", "rea"));
        assert_eq!(values.preset, None);
        assert_eq!(values.transport, TransportKind::LocalStdio);
        assert_eq!(values.command, "node /opt/rea/server.js --root \"my dir\"");
        assert_eq!(
            values.original_command.as_ref().map(|(_, argv)| argv.clone()),
            Some(vec!["node".into(), "/opt/rea/server.js".into(), "--root".into(), "my dir".into()])
        );
        assert_eq!(values.cwd, "/opt/rea");
        assert_eq!(values.auth_kind, AuthKindChoice::None);
        assert_eq!(values.policy, PermissionPolicy::ReadFreeAskWrite);
        assert!(!values.pinned && values.enabled);
        let found = values.found.unwrap();
        assert_eq!(found.agents, ["claude", "codex"]);
        assert_eq!(found.dropped, ["timeout"]);
        assert_eq!(found.values.iter().map(|v| (v.name.as_str(), v.value.as_str(), v.to_enter)).collect::<Vec<_>>(), [
            ("REA_TOKEN", "", true),
            ("REA_HOME", "${REA_HOME}", false)
        ]);
    }

    #[test]
    fn found_remote_server_maps_token_client_id_and_oauth() {
        let remote = |transport: Value| -> InitialFormValues {
            let server: FoundServer = serde_json::from_value(json!({
                "name": "svc", "suggested_id": "svc-2", "transport": transport, "sources": []
            }))
            .unwrap();
            InitialFormValues::from_mode(FormMode::Found(server), &[])
        };
        let base = || json!({"kind": "remote_http", "url": "https://mcp.example.com/mcp", "headers": [], "oauth": false});

        let mut with_token = base();
        with_token["bearer"] = json!({"name": "Authorization", "value": "", "to_enter": true});
        with_token["oauth"] = json!(true);
        let token = remote(with_token);
        assert_eq!(token.id, "svc-2");
        assert_eq!(token.transport, TransportKind::RemoteHttp);
        assert_eq!(token.url, "https://mcp.example.com/mcp");
        assert_eq!(token.auth_kind, AuthKindChoice::Bearer);
        assert!(token.bearer.is_empty() && token.found.as_ref().unwrap().bearer_to_enter);

        let mut reference = base();
        reference["bearer"] = json!({"name": "Authorization", "value": "${GITHUB_TOKEN}", "to_enter": false});
        let reference = remote(reference);
        assert_eq!(reference.bearer, "${GITHUB_TOKEN}");
        assert!(!reference.found.unwrap().bearer_to_enter);

        let mut manual = base();
        manual["oauth_client_id"] = json!("cid");
        manual["oauth"] = json!(true);
        let manual = remote(manual);
        assert_eq!(manual.auth_kind, AuthKindChoice::OAuthManualClient);
        assert_eq!(manual.client_id, "cid");
        assert!(!manual.found.unwrap().oauth_again);

        let mut dcr = base();
        dcr["oauth"] = json!(true);
        let dcr = remote(dcr);
        assert_eq!(dcr.auth_kind, AuthKindChoice::OAuthDcr);
        assert!(dcr.found.unwrap().oauth_again);

        assert_eq!(remote(base()).auth_kind, AuthKindChoice::None);
    }

    #[test]
    fn found_values_join_the_typed_ones_and_empty_secrets_stay_out() {
        let found = vec![("REA_TOKEN".to_owned(), String::new()), ("REA_HOME".to_owned(), "${REA_HOME}".to_owned())];
        assert_eq!(found_lines(TransportKind::LocalStdio, &found, ""), "REA_HOME=${REA_HOME}");
        assert_eq!(
            found_lines(TransportKind::LocalStdio, &found, "REA_HOME=/tmp\n"),
            "REA_HOME=${REA_HOME}\nREA_HOME=/tmp\n"
        );
        assert_eq!(found_lines(TransportKind::RemoteHttp, &[("X-Org".into(), "acme".into())], ""), "X-Org: acme");
        assert_eq!(found_lines(TransportKind::LocalStdio, &[], " typed "), " typed ");

        let mut draft = sample_draft();
        draft.preset = None;
        draft.transport = TransportKind::LocalStdio;
        draft.command_raw = "node server.js".into();
        draft.new_env_raw = found_lines(TransportKind::LocalStdio, &found, "REA_HOME=/tmp");
        let body = build_create_body(&draft).unwrap();
        assert_eq!(body["secrets"]["env"], json!({ "REA_HOME": "/tmp" }));
        assert_eq!(body["transport"]["env_keys"], json!(["REA_HOME"]));
    }
}
