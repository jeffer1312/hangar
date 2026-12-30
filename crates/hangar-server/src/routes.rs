// crates/hangar-server/src/routes.rs
//! Rotas do hangar-server: saúde, custos, lista de sessões, histórico e chat ao vivo do Claude e do
//! Codex para o dono, e o resto das rotas do servidor. Caminho sem handler é 404 do dono e recusa de
//! quem não é; falha numa rota é 503 com código.
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::rejection::PathRejection;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use bytes::Bytes;
use futures_util::StreamExt;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};

use crate::auth::{self, Auth};
use crate::config::Config;
use crate::proxy::Forward;
use hangar_runtime::live_delta::LiveSent;
use crate::share::caller::{Caller, SessionPath};
use crate::share::pair_routes::PairState;
use crate::side::{Binding, Hub, Hubs, Lease, Out, Queued, SideCtx};
use crate::tail::{self, Watchers};
use crate::transcript::{InternalInfo, SKIPPED_LINES, history_etag, merged_history_resumable};

const PING_EVERY: Duration = Duration::from_secs(10);
const COMMENT_EVERY: Duration = Duration::from_secs(15);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

pub struct AppState {
    pub scheduled_tasks: Arc<crate::scheduled_tasks::Service>,
    pub desktop_theme: Arc<hangar_desktop_theme::DesktopTheme>,
    pub startup: crate::startup::Readiness,
    pub startup_producers: Arc<crate::startup::Producers>,
    settings_snapshot: std::sync::OnceLock<Arc<crate::machine_peers::dotenv::SettingsSnapshot>>,
    pub login_guests: Arc<crate::login_guests::Service>,
    pub omp_sync: Arc<std::sync::OnceLock<Arc<crate::omp_sync::Service>>>,
    pub codex_setup: Arc<std::sync::OnceLock<Result<Arc<crate::codex_setup::service::Service>, String>>>,
    pub harness_installer: Arc<crate::harness_setup::installer::Installer>,
    pub harness_probe: crate::cli_probe::Probe,
    pub interactions: Arc<crate::interactions::InteractionStore>,
    pub dictation_models: Arc<crate::dictation::catalog::Models>,
    pub agent_models: Arc<crate::agent_models::Store>,
    /// Vagas para processos e chamadas de organização do ditado (catálogo sem cache e execução).
    pub dictation_slots: Arc<tokio::sync::Semaphore>,
    pub transcription: Arc<crate::transcription::service::TranscriptionService>,
    pub transcription_slots: Arc<tokio::sync::Semaphore>,
    pub accounts: crate::accounts::AccountService,
    pub command_catalog: Arc<crate::commands::Service>,
    pub local_commands: Arc<dyn hangar_core::process::Commands>,
    pub cfg: Config,
    pub auth: Auth,
    pub remote_browser: Arc<crate::remote_browser::layout::Layouts>,
    /// Apps de outra máquina que emprestam o navegador às sessões daqui (`/api/browser-host`).
    pub browser_host: Arc<hangar_browser_host::Registry>,
    pub side: SideCtx,
    pub terminal: crate::terminal_control::TerminalPool,
    /// Segundo socket da porta pública, em `[::]` dual-stack; atende como o primeiro.
    pub public_v6: Option<TcpListener>,
    /// A porta do front (`front_address`), decidida só na subida real (`main.rs`).
    pub front: Option<SocketAddr>,
    /// A entrada do Connect (`config::connect_listen`), decidida só na subida real (`main.rs`).
    pub connect: Option<SocketAddr>,
    /// A porta da prévia (`config::preview_listen`), decidida só na subida real (`main.rs`).
    pub preview: Option<SocketAddr>,
    /// A porta dos webhooks (`config::webhook_listen`), decidida só na subida real (`main.rs`).
    pub webhook: Option<SocketAddr>,
    /// A prévia de porta aberta e quem entrou nela.
    pub connect_previews: Arc<crate::connect::preview::Previews>,
    /// A porta local da página de rascunho, aberta na primeira vez que o app de outra máquina a pede.
    pub draft_port: tokio::sync::OnceCell<SocketAddr>,
    /// A conferência de fora da primeira prévia; o teste troca o DNS e a internet.
    pub connect_preview_reach: Arc<crate::share::owner_routes::Reach>,
    /// Pontes de webhook pelo Connect (`~/.hangar/webhooks.json` + buffer do inspetor em memória).
    pub webhooks: Arc<hangar_webhooks::Webhooks>,
    /// A conferência de fora do site `--hook` no primeiro webhook; o teste troca o DNS e a internet.
    pub connect_webhook_reach: Arc<crate::share::owner_routes::Reach>,
    /// Credenciais de dono por aparelho (`~/.hangar/connect`); o teste troca por uma pasta temporária.
    pub connect_devices: Arc<crate::connect::devices::Store>,
    /// Túnel e Caddy da ligação desta máquina; liga só na subida real (`main.rs`) ou pela rota.
    pub connect_supervisor: Arc<crate::connect::supervisor::Supervisor>,
    pub workspace_slots: Arc<tokio::sync::Semaphore>,
    pub workspace_read_slots: Arc<tokio::sync::Semaphore>,
    pub workspace_meta_slots: Arc<tokio::sync::Semaphore>,
    pub diag: crate::diag::DiagClient,
    pub costs: Arc<crate::costs::collect::Collector>,
    /// Índice de conversas da busca e do Arquivo; o produtor liga só na subida real (`main.rs`).
    pub search: crate::search::Index,
    /// O `claude -p` do Perguntar; `None` = o CLI do PATH (o teste troca por um falso).
    pub claude_p: Option<Arc<dyn crate::claude_p::Runner>>,
    pub fx:Arc<crate::costs::fx::Fx>,
    pub reports: Arc<crate::costs::ReportCache>,
    pub origins_home: std::path::PathBuf,
    /// `~/.hangar`: etapas de ferramenta e cofre de anexos; o teste troca por uma pasta temporária.
    pub hangar_dir: std::path::PathBuf,
    /// O que a memória guarda entre os usos ([`AppState::memory_state`]).
    pub(crate) memory: hangar_memory_service::Services,
    /// Relógio e sufixo dos nomes do cofre de anexos; o teste de contrato fixa os da referência.
    pub upload_naming: crate::uploads::store::Naming,
    /// Quadros e fala dos vídeos subidos com `media=later`.
    pub upload_media: crate::uploads::media::MediaJobs,
    pub origins: std::sync::Mutex<indexmap::IndexMap<std::path::PathBuf, crate::costs::origins::Origins>>,
    pub list: Arc<crate::list::bridge::ListBridge>,
    /// Produtor único da lista do dono; liga com a primeira lista aberta.
    pub hub: Arc<crate::list::hub::ListHub>,
    /// Aparelhos que já abriram a lista do dono (`~/.hangar/devices.json`); o teste troca por uma pasta temporária.
    pub devices: Arc<crate::devices::Registry>,
    /// Painéis de terminal real de todas as portas.
    pub term: Arc<crate::term::Terms>,
    /// O que os `Monitor`s de estado compartilham (Claude com terminal).
    pub state: Arc<crate::state::live::StateEnv>,
    /// Interface dos mods das sessões sem terminal do Rust: o ator publica, as rotas consultam.
    pub mods: crate::mods::state::Mods,
    pub plugin: Arc<crate::plugin::Store>,
    /// Páginas HTML publicadas pelas sessões (`~/.hangar/paginas`); o teste troca por uma pasta temporária.
    pub pages: Arc<crate::pages::store::Store>,
    /// Diagramas Mermaid já desenhados (`~/.hangar/mermaid`); o teste troca por uma pasta temporária.
    pub mermaid: Arc<crate::mermaid::cache::Cache>,
    /// Metadados passivos dos artefatos Claude, com leitura incremental por conversa.
    pub artifacts: Arc<crate::artifacts::Catalogs>,
    /// Onde está o Chromium do servidor, perguntado a cada medição; o teste força "ausente".
    pub chromium: fn() -> Option<std::path::PathBuf>,
    /// Units do CLIProxy que o sistema pode ter, a partir da HOME; o teste troca por uma lista sem as do sistema.
    pub cliproxy_units: fn(&std::path::Path) -> Vec<std::path::PathBuf>,
    /// Quanto uma escrita espera a porta de entrada da sessão reabrir (os testes encurtam).
    pub write_gate_wait: std::time::Duration,
    /// O `claude` e o `hangar-engine` do fork do `/btw` (os testes trocam por falsos).
    pub btw_programs: crate::session_write::btw::Programs,
    /// Grupos de sessões em `.hangar-pair`; `None` sem as pastas da lista (as rotas respondem 503).
    pub groups: Option<Arc<crate::groups::service::GroupService>>,
    /// Outras máquinas do dono (`peers.json`), para os grupos entre máquinas.
    pub peers: Arc<crate::groups::peers::PeerClient>,
    /// Abertura do navegador do login Claude e escuta do retorno nesta máquina.
    pub login_browser: Arc<crate::accounts::login_browser::LoginBrowser>,
    /// Id desta máquina entre as do dono (`CP_SERVER_ID`); vazio = sem id.
    pub server_id: String,
    pub machine_identity: std::sync::RwLock<Option<String>>,
    /// Voz ao vivo; o teste troca por um hub com pastas temporárias.
    pub voice: Arc<crate::voice::hub::VoiceHub>,
    pub speech: Arc<crate::speech::Service>,
    /// Convites e par externo; `None` sem `HANGAR_SHARES_FILE` (sem convites nem par) ou com
    /// [`AppState::share_unavailable`].
    pub share: Option<Arc<crate::share::ShareState>>,
    /// Vínculos `org_invite_id -> share_id` compartilhados entre todas as entradas HTTP e persistidos em disco.
    pub org_shares: Arc<crate::orgs::LocalShareStore>,
    /// A configuração de convites existe mas não se carregou: `share` é `None` sem provar que não há convite nem par.
    pub share_unavailable: bool,
    /// A porta do convidado já está escutando; a saúde anuncia.
    pub guest_bound: std::sync::atomic::AtomicBool,
    /// Reservas pré-aquecidas do Claude sem terminal (tela de nova conversa aberta).
    pub prewarm: Arc<crate::prewarm::Store>,
    /// Base das releases do pacote que o `GET /api/atualizacao` consulta; o teste troca.
    pub update_release_base: String,
    /// Base do worker do "Reportar problema" (`/api/relatorio`); o teste troca por um falso.
    pub diag_report_base: String,
    /// Cofre de senhas desta máquina; o teste troca o chaveiro por um falso.
    pub vault: Arc<crate::vault::Vault>,
    /// Pedidos do cofre (aprovação e cadastro) na memória; o `hub` publica o evento `vault` deles.
    pub vault_requests: Arc<crate::vault::requests::Requests>,
    /// Integrações MCP externas (catálogo, segredos isolados, OAuth e fila de aprovações).
    pub integrations: Arc<crate::integrations::IntegrationsService>,
    /// Cadeado das mudanças em plugins do Claude e o último `check` bem-sucedido.
    pub claude_plugins: Arc<crate::plugins::Service>,
    /// Host dos conectores (`hangar-connectors`): catálogo em `~/.hangar/connectors.json`, processos sob demanda.
    pub connectors: Arc<hangar_connectors::Host>,
    /// Mission Control (`hangar-mission`): etapas, vínculos e evidências em `~/.hangar/mission/`.
    pub mission: Arc<hangar_mission::Store>,
    /// Avisos do Mission Control à sessão, pelo handler da rota de entrada; o estado entra quando o roteador nasce.
    pub mission_notify: Arc<crate::mission_notify::SessionNotify>,
    pub ticket_actions: std::sync::OnceLock<Arc<hangar_ticket_actions::Engine>>,
    /// WhatsApp: leitura e envio de rascunho aprovado (`hangar-whatsapp`); nasce com o roteador, pela pasta pessoal das contas.
    pub whatsapp: std::sync::OnceLock<Arc<hangar_whatsapp::WhatsApp>>,
    /// O zap do número de agente do Assistente (`hangar-zap`); nasce com o roteador ou com o relógio da atualização.
    pub zap: std::sync::OnceLock<Arc<hangar_zap::ZapManager>>,
    pub central_widgets: std::sync::OnceLock<Arc<crate::central::CentralWidgetService>>,
    /// Continuar sozinho depois de parada passageira: a agenda e o registro, ligados na subida com o runtime.
    pub auto_continue: std::sync::OnceLock<Arc<crate::auto_continue::AutoContinue>>,
    /// Modo noite: as perguntas à espera do prazo e quem o dono procurou durante a noite.
    pub night: Arc<crate::night::Mode>,
    /// Tela Status: hub do retrato e amostrador do processo; o teste troca a coleta.
    pub status: Arc<crate::status::Status>,
    /// Revisão do trabalho (`work_review/v1`) das sessões ligadas a um ticket.
    pub work_review: Arc<hangar_work_review::Engine>,
    /// A bancada de agentes: a rodada é do servidor (`hangar-bench`), não da página.
    pub bench: Arc<hangar_bench::Service>,
    /// Prints de antes e depois da página aberta no navegador da sessão (`~/.hangar/visual`).
    pub visual: Arc<crate::visual::Visual>,
    /// Uma vez por sessão: os verbos do navegador dela não se misturam (MCP e prints automáticos).
    pub nav_locks: std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Telemetria anônima; só a subida real (`main.rs`) liga, e `None` quando o estado não se lê.
    pub telemetry: Option<Arc<hangar_telemetry::Telemetry>>,
    /// Pasta → máquina das aberturas balanceadas dos últimos 30 s.
    pub placement_reservations: Arc<crate::placement::context::Reservations>,
    /// Cache em memória + disco da frota de máquinas do dono.
    pub fleet: Arc<crate::fleet::Fleet>,
    /// A máquina principal: o papel desta e o andamento da rodada com ela.
    pub main_machine: Arc<crate::main_machine::MainMachine>,
    /// Cache de `TerminalEnv::local` para evitar chamar `systemctl --user` a cada abertura de sessão.
    pub terminal_env: Arc<crate::session_open::server::TerminalEnvCache>,
    /// O Assistente: o banco e o token de cada rodada em curso (`/mcp/assistant/`).
    pub assistant: Arc<crate::assistant::Assistant>,
    /// Estado em memória do Beta "Nova coordenação" (inicializado do disco no boot e atualizado pelo PUT/GET).
    pub coordination_beta: Arc<std::sync::atomic::AtomicBool>,
    /// A ligação do número de agente pelo `agy` e o token dela (`/mcp/call/`).
    pub agent_call: Arc<crate::agent_call::AgentCalls>,
}

impl AppState {
    /// A telemetria só quando ela conta: desligada, os ganchos nem montam as dimensões.
    pub fn counting(&self) -> Option<&hangar_telemetry::Telemetry> {
        if crate::telemetry_hooks::NO_TELEMETRY.try_with(|_| ()).is_ok() { return None; }
        self.telemetry.as_deref().filter(|t| t.enabled())
    }

    /// O boot inicializa antes de servir; o lazy permite injetar contas nas provas isoladas.
    /// Só a leitura que deu certo fica guardada: a que falhou é refeita no próximo uso.
    pub fn settings_snapshot(&self)->Result<Arc<crate::machine_peers::dotenv::SettingsSnapshot>,String>{
        if let Some(snapshot)=self.settings_snapshot.get(){return Ok(snapshot.clone());}
        let read=crate::machine_peers::dotenv::SettingsSnapshot::capture(
            &self.accounts.env.home,crate::session_open::cli::backend_dir_for_home(&self.accounts.env.home).as_deref(),
            crate::machine_peers::dotenv::SettingsEnvironment::from_pairs(self.accounts.env.ordered_pairs()),
        );
        match read {
            Ok(snapshot)=>Ok(self.settings_snapshot.get_or_init(||Arc::new(snapshot)).clone()),
            Err(error)=>{
                if crate::warn_limit::allow(Some("settings"),"settings_snapshot_unreadable") {
                    tracing::warn!(code="settings_snapshot_unreadable",%error,"arquivo de ajustes do servidor não se leu; nova leitura no próximo uso");
                }
                Err(error)
            }
        }
    }

    /// Ligação concreta das fontes das nove rotas do plugin.
    pub fn plugin_route_state(self: &Arc<Self>) -> Arc<crate::plugin::routes::RouteState> {
        Arc::new(crate::plugin::routes::RouteState { store: self.plugin.clone(), secret: self.cfg.auth_token.clone(),
            trusted: self.cfg.trusted.clone(), sources: Arc::new(crate::plugin::sources::NativeSources::new(self)) })
    }

    /// A borda que as rotas de crate próprio recebem: proxies confiáveis, autenticação e diário.
    pub(crate) fn edge(&self) -> hangar_core::edge::Edge {
        hangar_core::edge::Edge { trusted: self.cfg.trusted.clone(), auth: self.auth.clone(), diag: self.diag.clone() }
    }

    /// O servidor no papel de `Host` das rotas de atalhos, pelo roteador e pelo caminho com `%2F` ou `//`.
    pub(crate) fn shortcut_host(self: &Arc<Self>) -> Arc<crate::shortcut_transfer::ServerHost> {
        Arc::new(crate::shortcut_transfer::ServerHost(self.clone()))
    }

    /// O cofre com o que ele pede a este servidor. Montado na hora: os testes trocam os campos antes.
    pub(crate) fn vault_service(self: &Arc<Self>) -> Arc<crate::vault::Service> {
        Arc::new(crate::vault::Service {
            edge: self.edge(), vault: self.vault.clone(), vault_requests: self.vault_requests.clone(), peers: self.peers.clone(),
            hangar_dir: self.hangar_dir.clone(), server_id: self.server_id.clone(), host: Arc::new(crate::vault_host::ServerHost(self.clone())),
        })
    }

    pub fn new(cfg: Config) -> AppState {
        Self::with_server_id(cfg, String::new())
    }

    /// Identidade publicada nesta vida do servidor.
    pub fn current_server_id(&self) -> String {
        self.machine_identity.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| self.server_id.clone())
    }

    pub fn set_server_id(&self, id: String) {
        if let Some(groups) = &self.groups { groups.set_server_id(id.clone()); }
        self.hub.tags.bind(self.accounts.clone(), id.clone());
        self.hub.notice_ignores.bind(self.accounts.env.home.to_path_buf());
        self.hub.hide_children.bind(self.accounts.env.home.to_path_buf());
        *self.machine_identity.write().unwrap_or_else(|e| e.into_inner()) = Some(id);
    }

    pub fn with_server_id(cfg: Config, server_id: String) -> AppState {
        Self::build(cfg, crate::terminal_control::TerminalPool::new(), server_id)
    }

    pub fn with_terminal_pool(cfg: Config, terminal: crate::terminal_control::TerminalPool) -> AppState {
        Self::build(cfg, terminal, String::new())
    }

    fn build(cfg: Config, terminal: crate::terminal_control::TerminalPool, server_id: String) -> AppState {
        let env = crate::accounts::environment::AccountEnvironment::capture();
        let list_env = crate::list::bridge::ListEnv::from_env();
        let scopes = list_env.dirs.clone().zip(crate::install_root::root(&env.home))
            .map(|(dirs, repo)| crate::costs::scopes::NativeScopes::new(env, dirs, crate::list::links::resolve_lenient(&repo)));
        let costs = Arc::new(crate::costs::collect::Collector::new(
            crate::costs::index::default_dir(), crate::costs::pricing::default_dir(),
            crate::costs::areas::default_map_file(),
            Arc::new(scopes),
        ));
        Self::with_parts_env(cfg, terminal, costs, Arc::new(crate::costs::fx::Fx::new()), server_id, list_env)
    }

    pub fn with_parts(cfg: Config, terminal: crate::terminal_control::TerminalPool,
                      costs: Arc<crate::costs::collect::Collector>, fx: Arc<crate::costs::fx::Fx>, server_id: String) -> AppState {
        Self::with_parts_env(cfg, terminal, costs, fx, server_id, crate::list::bridge::ListEnv::from_env())
    }

    fn with_parts_env(cfg: Config, terminal: crate::terminal_control::TerminalPool,
                      costs: Arc<crate::costs::collect::Collector>, fx: Arc<crate::costs::fx::Fx>, server_id: String,
                      list_env: crate::list::bridge::ListEnv) -> AppState {
        crate::transcript::set_orq_parser(crate::orchestration::timeline::parse_obj);
        let mission_notify = Arc::new(crate::mission_notify::SessionNotify { state: Default::default() });
        let mods = crate::mods::state::Mods::default();
        let interactions = Arc::new(crate::interactions::InteractionStore::default());
        let plugin = Arc::new(crate::plugin::Store::new(interactions.clone()));
        let facts = crate::list::facts::FactsClient::new();
        let list = Arc::new(crate::list::bridge::ListBridge::new(list_env, facts));
        list.set_costs(costs.clone());
        let mut side = SideCtx {
            watchers: Watchers::default(),
            hubs: Hubs::default(),
            locate: Arc::new(crate::locate::ListLocate { list: list.clone() }),
            monitors: None,
            mods: mods.clone(),
            runtime: Default::default(),
            queue_dir: list.env().dirs.as_ref().map(|dirs| dirs.claude.join(".hangar-queue")),
            problem_hold: crate::problem_gate::HOLD,
            shown_problems: list.shown_problems(),
            hub_idle_ttl: crate::side::HUB_IDLE_TTL,
            diag: crate::diag::DiagClient::new(),
        };
        mods.bind_hubs(side.hubs.downgrade());
        let diag = side.diag.clone();
        let state = Arc::new(crate::state::live::StateEnv::new(terminal.clone(), list.clone(), diag.clone()));
        list.set_permissions(state.permissions.clone());
        side.monitors = Some(crate::state::live::spawner(state.clone()));
        // O mesmo `~` do app nativo e do Python (USERPROFILE no Windows), que gravam `~/.hangar/nav`.
        let hangar_dir = std::env::home_dir().unwrap_or_default().join(".hangar");
        let connector_registry=hangar_connectors::registry::Registry::new(hangar_dir.join("connectors.json"));
        let connectors = hangar_connectors::Host::new(connector_registry, Default::default());
        let connect_devices = Arc::new(crate::connect::devices::Store::new(hangar_dir.join("connect"), None));
        let connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(hangar_dir.join("connect"),
            crate::runtime::local_policy::log_base().unwrap_or_else(|| hangar_dir.join("logs")), connect_devices.clone(), cfg.listen.port())
            .with_reach(crate::connect::routes::outside_check()));
        let (share, share_unavailable) = match crate::config::GuestEnv::from_env() {
            Ok(guest) => {
                let configured = guest.shares_file.is_some();
                let share = crate::share::from_env(guest.shares_file, list.env().dirs.as_ref(), list.env().capture_program.clone(), Some(connect_supervisor.clone()));
                let unavailable = configured && share.is_none();
                (share, unavailable)
            }
            Err(e) => { tracing::error!("{e}"); (None, true) }
        };
        if let Some(share) = &share { list.set_shares(share.clone()); }
        let mission=Arc::new(hangar_mission::Store::new(hangar_dir.join("mission")));
        let work_review = crate::work_review_watch::engine(connectors.clone(), mission.clone(), mission_notify.clone(), diag.clone(), hangar_dir.join("work-review-drafts"));
        let _ = list.work_review.set(work_review.clone());
        let groups = crate::groups::from_env(list.env().dirs.as_ref(), server_id.clone(),
            Arc::new(crate::groups::orq::OrqVault::new()
                .with_paths(list.env().dirs.as_ref().map(|d| d.home.clone()).unwrap_or_default(),
                    list.env().dirs.as_ref().map(|d| d.claude.join(".hangar-pair")).unwrap_or_default())
                .with_mux(list.env().capture_program.to_string_lossy().into_owned())), list.clone(), diag.clone(), mission.clone());
        let vault_requests = Arc::new(crate::vault::requests::Requests::default());
        let integrations = Arc::new(crate::integrations::IntegrationsService::system(&hangar_dir));
        let accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::capture());
        let search = crate::search::Index::server(crate::search_host::agents(&accounts.env));
        let nav_home = accounts.env.home.clone();
        let webhooks = Arc::new(hangar_webhooks::Webhooks::open(hangar_dir.join("webhooks.json")));
        // O build de demonstração já nasce com as sessões simuladas e o ritmo delas.
        #[cfg(feature = "bench-demo")]
        let bench = hangar_bench::Service::demo(hangar_dir.join("bench"));
        #[cfg(not(feature = "bench-demo"))]
        let bench = hangar_bench::Service::new(hangar_dir.join("bench"));
        let coordination_beta = Arc::new(std::sync::atomic::AtomicBool::new(
            hangar_delegation::coord_beta::is_enabled(&accounts.env.home),
        ));
        AppState { assistant: Arc::default(), agent_call: Arc::default(), coordination_beta, scheduled_tasks: Arc::default(), desktop_theme: Arc::new(hangar_desktop_theme::DesktopTheme::system()), local_commands: Arc::new(crate::auxiliary::NativeCommands(accounts.env.clone())), startup: Default::default(), startup_producers: Arc::default(), settings_snapshot: std::sync::OnceLock::new(), login_guests: Arc::new(crate::login_guests::Service::uninitialized(&accounts.env.home,&accounts.env.claude_base)), accounts, search, claude_p: None, command_catalog: Arc::default(), groups, server_id, machine_identity: std::sync::RwLock::new(None), peers: Arc::new(crate::groups::peers_from_env().with_connect_route()), auth: Auth::configured(&cfg.auth_token), side, cfg, terminal, public_v6: None, front: None, connect: None, preview: None, webhook: None, connect_previews: Arc::default(), draft_port: tokio::sync::OnceCell::new(), connect_preview_reach: Arc::new(crate::share::owner_routes::Reach::preview()), webhooks, connect_webhook_reach: Arc::new(crate::share::owner_routes::Reach::preview()), diag,
            workspace_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            login_browser: Arc::default(),
            interactions, plugin,
            remote_browser: Arc::default(),
            // O navegador passa ao app desta máquina só com ele aberto: o `_srv.json` com o pid vivo.
            browser_host: Arc::new(hangar_browser_host::Registry::with_local(move |session| hangar_browser_host::Local {
                open: matches!(hangar_nav_client::local_app(&nav_home), Ok(true)), focus: hangar_nav_client::local_focus(&nav_home, session) })),
            transcription: Arc::default(),
            omp_sync: Arc::default(),
            codex_setup: Arc::default(),
            harness_installer: Arc::default(),
            harness_probe: Default::default(),
            dictation_models: Arc::default(),
            agent_models: Arc::default(),
            dictation_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            transcription_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            workspace_read_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            workspace_meta_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            costs, fx, reports: Arc::new(crate::costs::ReportCache::default()),
            origins_home: std::path::PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default()),
            prewarm: Arc::new(crate::prewarm::Store::server(&hangar_dir)),
            devices: Arc::new(crate::devices::Registry::new(hangar_dir.join("devices.json"))),
            org_shares: Arc::new(crate::orgs::LocalShareStore::open(hangar_dir.join("org_local_shares.json"))),
            connect_devices,
            connect_supervisor,
            fleet: Arc::default(),
            main_machine: Arc::default(),
            update_release_base: crate::update::RELEASE_BASE.to_owned(),
            diag_report_base: crate::diag_report::WORKER_BASE.to_owned(),
            vault: Arc::new(crate::vault::Vault::system()),
            hub: {
                let hub = Arc::new(crate::list::hub::ListHub::with_feeds(vault_requests.feed(), integrations.approvals.feed()));
                hub.bind_bench(bench.subscribe());
                hub
            },
            integrations,
            vault_requests,
            claude_plugins: Arc::default(),
            connectors,
            mission,
            mission_notify,
            ticket_actions: Default::default(),
            whatsapp: Default::default(),
            zap: Default::default(),
            central_widgets: Default::default(),
            auto_continue: Default::default(),
            night: Arc::default(),
            status: Arc::default(),
            work_review,
            bench,
            visual: Arc::new(crate::visual::Visual::new(hangar_dir.join("visual"))),
            nav_locks: Default::default(),
            telemetry: None,
            placement_reservations: Arc::default(),
            terminal_env: Arc::default(),
            hangar_dir,
            memory: Default::default(),
            upload_naming: Default::default(),
            upload_media: Default::default(),
            origins: std::sync::Mutex::new(indexmap::IndexMap::new()),
            list, state,
            term: Arc::default(),
            mods,
            pages: Arc::new(crate::pages::store::Store::new(crate::pages::store::Store::default_root())),
            mermaid: Arc::new(crate::mermaid::cache::Cache::new(crate::mermaid::cache::Cache::default_root())),
            artifacts: Arc::default(),
            chromium: crate::pages::chrome::find,
            cliproxy_units: hangar_cliproxy_setup::detect::system_units,
            write_gate_wait: std::time::Duration::from_secs(30),
            btw_programs: Default::default(),
            voice: Arc::new(crate::voice::hub::VoiceHub::new()),
            speech: Arc::default(),
            share, share_unavailable, guest_bound: Default::default() }
    }

    pub(crate) fn skill_origins(&self, repo: &std::path::Path) -> crate::costs::origins::Origins {
        let mut origins = self.origins.lock().unwrap();
        let cache = origins.shift_remove(repo).unwrap_or_else(|| crate::costs::origins::Origins::new(self.origins_home.clone(), repo.to_owned()));
        origins.insert(repo.to_owned(), cache.clone());
        while origins.len() > 8 { origins.shift_remove_index(0); }
        cache
    }

    /// Qual conversa é a da sessão, pela descoberta do Rust. `Ok(None)`: sessão inexistente.
    pub(crate) async fn info(&self, name: &str) -> Result<Option<InternalInfo>, InfoFailed> {
        let found = self.side.info(name).await;
        if let Err(InfoFailed(code)) = found {
            tracing::warn!(session = %name, code, "descoberta da sessão falhou");
        }
        found
    }

    /// Abrir a conversa reabre a sessão em erro, aqui no registro do runtime.
    pub(crate) fn request_reopen(&self, name: &str) {
        if let Some(runtime) = self.state.runtime.get() { runtime.request_reopen(name); }
    }
}

pub(crate) use crate::locate::InfoFailed;

pub(crate) fn route_failed(st: &AppState, req: &HeaderMap, event: &'static str, name: &str, code: &'static str, reason: &'static str) -> Response {
    hangar_core::edge::route_failed(&st.diag, req, event, name, code, reason)
}

pub(crate) const INFO_REASON: &str = "o backend não devolveu os dados da sessão";

pub async fn serve(listener: TcpListener, cfg: Config) -> std::io::Result<()> {
    serve_with_terminal_pool(listener, cfg, crate::terminal_control::TerminalPool::new()).await
}

pub async fn serve_with_terminal_pool(listener: TcpListener, cfg: Config, pool: crate::terminal_control::TerminalPool) -> std::io::Result<()> {
    serve_with_state(listener, AppState::with_terminal_pool(cfg, pool)).await
}

pub async fn serve_with_state(listener: TcpListener, state: AppState) -> std::io::Result<()> {
    serve_with_guest(listener, state, None).await
}

/// `guest`: endereço da porta do convidado. Ocupada não derruba a principal: tenta até soltar.
pub async fn serve_with_guest(listener: TcpListener, mut state: AppState, guest: Option<SocketAddr>) -> std::io::Result<()> {
    crate::omp_sync::validate_environment(&crate::push::server_env()).map_err(std::io::Error::other)?;
    let guest = guest.filter(|addr| state.share.is_some() || {
        tracing::error!(listen = %addr, "porta do convidado pedida sem HANGAR_SHARES_FILE: fica fechada");
        false
    });
    let plugin = crate::plugin_listener::bind(&listener).await?;
    let local_addr = listener.local_addr()?;
    // Guarda a porta real vinculada (mesmo quando cfg.listen usa :0) para o callback OAuth.
    state.integrations.set_local_port(local_addr.port());
    state.voice.set_self(local_addr, &state.cfg.auth_token);
    crate::bench_service::bind(&state, local_addr);
    let reserved_ports: Vec<u16> = [local_addr.port()].into_iter()
        .chain(plugin.as_ref().and_then(|plugin| plugin.local_addr().ok()).map(|addr| addr.port()))
        .chain([guest, state.front, state.connect, state.preview, state.webhook].into_iter().flatten().map(|addr| addr.port()))
        .collect();
    state.connect_previews.reserve(reserved_ports.iter().copied());
    state.webhooks.reserve(reserved_ports);
    let public_v6 = state.public_v6.take();
    let state = Arc::new(state);
    if let Some(registry) = state.side.runtime.get() {
        let mut other = crate::runtime::other_terminal::OtherOptions::new(state.terminal.clone(),
            crate::provider_models::inbox::INBOX.clone(), state.list.env().procs.clone(), state.interactions.clone());
        other.preview = Some(std::sync::Arc::new(crate::state::other_preview::RuntimePreview::new(state.side.hubs.downgrade())));
        other.after_closed = Some(crate::session_write::bridge::other_cleanup(std::sync::Arc::downgrade(&state)));
        registry.bind_other(other, crate::runtime::other_terminal::discovery(state.list.clone())).map_err(std::io::Error::other)?;
    }
    let main_startup = state.startup.prepares();
    let producers = state.startup_producers.clone();
    let _producer_scope = producers.register(tokio::spawn({
        let state = state.clone();
        async move {
            state.startup.wait().await;
            let _maintenance = main_startup.then(|| crate::AbortOnDrop(tokio::spawn(crate::startup::maintenance(state.clone()))));
    // Ligado com o estado final: o evento lê as mesmas contas que a rota `/api/tags`.
    state.hub.tags.bind(state.accounts.clone(), state.server_id.clone());
    state.hub.notice_ignores.bind(state.accounts.env.home.to_path_buf());
    state.hub.hide_children.bind(state.accounts.env.home.to_path_buf());
    let has_runtime = crate::config::Config::runtime_instance().ok().flatten().is_some();
    let omp_sync = has_runtime.then(|| {
        let service = crate::omp_sync::start(state.clone());
        let _ = state.omp_sync.set(service.clone());
        crate::provider_models::warm();
        service
    });
    // Preparações independentes rodam juntas antes do `restore` e dos serviços que dependem delas.
    let omp_ready = async {
        if let Some(omp_sync) = omp_sync {
            omp_sync.ready().await;
        }
    };
    let inbox_endpoint = async {
        if has_runtime {
            crate::provider_models::install_endpoint(state.clone()).await;
        }
    };
    let policy_migrate = async {
        if has_runtime {
            let policy_home = state.accounts.env.home.clone();
            let policy_claude = state.accounts.env.claude_base.clone();
            tokio::task::spawn_blocking(move || crate::orchestration::policy::migrate(&policy_home, &policy_claude))
                .await
                .unwrap_or_else(|error| { tracing::warn!(%error, "migração de política interrompida"); false });
        }
    };
    // Antes do restore: a sessão que abria aqui vinda de outra máquina não volta pelo spec, e a que saía não revive.
    let ((), (), (), (), ()) = tokio::join!(
        omp_ready,
        inbox_endpoint,
        policy_migrate,
        crate::machine_move::incoming::recover(&state),
        crate::machine_move::outgoing::recover_at_start(&state),
    );
    let _worktree_sweep=crate::AbortOnDrop(crate::worktree_policy::spawn(state.clone()));
    let _keyring_watch = crate::AbortOnDrop(crate::keyring::spawn(state.hub.keyring.clone()));
    // A curva da última hora da tela Status existe com ou sem tela aberta.
    let _status_sampler = crate::AbortOnDrop(crate::status::spawn_sampler(&state));
    let _fleet_refresh = crate::AbortOnDrop(crate::fleet::spawn(state.clone()));
    let _vault_backup = crate::AbortOnDrop(crate::vault::backup::spawn(state.vault_service()));
    let _vault_files = crate::AbortOnDrop(tokio::spawn(crate::vault::files::sweep_at_start()));
    let _auto_report = crate::AbortOnDrop(crate::diag_report::auto::spawn(state.clone()));
    let _telemetry: Vec<crate::AbortOnDrop> = crate::telemetry_routes::spawn(&state).into_iter().map(crate::AbortOnDrop).collect();
    let _telemetry_hooks = crate::telemetry_hooks::spawn(&state).map(crate::AbortOnDrop);
    // O Connect gravado volta junto com o servidor: é o evento "Connect ligado" da subida.
    crate::machine_peers::connect_route::spawn(&state, None);
    let _connect_publish_starts = crate::AbortOnDrop(crate::connect::routes::spawn_announce_publish_starts(&state));
    let _connect_resumed = crate::AbortOnDrop(crate::connect::routes::spawn_announce_resumed(&state));
    // Abortada na saída: a tarefa segura o estado do servidor, que sobreviveria a ele.
    // As sessões com terminal que o multiplexador perdeu voltam pelo spec; antes da varredura de grupos, que
    // conta como vivos os nomes à espera dele.
    let restoration=crate::startup::Readiness::pending();
    let _session_restore = crate::session_open::restore::spawn(state.clone(),restoration.clone()).map(crate::AbortOnDrop);
    if _session_restore.is_none() {restoration.finish();}
    let _bench = crate::AbortOnDrop(crate::bench_service::spawn(state.clone(), restoration.clone()));
    let _night = crate::AbortOnDrop(crate::night::spawn(state.clone(), restoration.clone()));
    let _scheduled_tasks=crate::AbortOnDrop(crate::scheduled_tasks::spawn(state.clone(),restoration));
    let _scheduled_watch=crate::AbortOnDrop(crate::scheduled_tasks::watch::spawn(state.clone()));
    let _dream_clock = crate::AbortOnDrop(crate::dream::spawn(state.memory_state()));
    let _memory_sync = crate::AbortOnDrop(crate::memory::replication::spawn(state.memory_state()));
    let _hide_children = crate::AbortOnDrop(crate::hide_children::spawn(state.clone()));
    let _main_machine = crate::AbortOnDrop(crate::main_machine::cycle::spawn(state.clone()));
    let _memory_embeddings = crate::AbortOnDrop(crate::memory::embedding::spawn(state.memory_state()));
    let _memory_summary = crate::AbortOnDrop(crate::memory::summary::spawn(state.memory_state()));
    let _memory_habits = crate::AbortOnDrop(crate::memory::habits::spawn(state.memory_state()));
    let _group_sweep = crate::groups::sweep::spawn(state.clone()).map(crate::AbortOnDrop);
    let _link_return = crate::groups::link_return::spawn(state.clone()).map(crate::AbortOnDrop);
    let _idle_parent = crate::AbortOnDrop(crate::groups::idle_parent::spawn(state.clone()));
    let _child_hold = crate::AbortOnDrop(crate::groups::child_hold::spawn(state.clone()));
    let _notice_fixes = crate::AbortOnDrop(crate::notice_actions::spawn(state.clone()));
    let _work_review_watch = crate::AbortOnDrop(crate::work_review_watch::spawn(state.clone()));
    let _session_sleep = crate::AbortOnDrop(crate::session_sleep::spawn(state.clone()));
    let _federation = crate::groups::federation::spawn(state.clone()).map(crate::AbortOnDrop);
    // Rascunhos de WhatsApp: a recusa dos que ficaram de antes, o evento e o aviso ao celular.
    let _whatsapp_outbox = crate::AbortOnDrop(crate::whatsapp_outbox::spawn(state.clone()));
    // O aviso no celular é decidido aqui, com ou sem lista aberta.
    let _push_watch: Vec<crate::AbortOnDrop> = crate::push::start(state.clone()).into_iter().map(crate::AbortOnDrop).collect();
    let _assistant = crate::AbortOnDrop(crate::assistant::spawn(state.clone()));
    let _assistant_enable = crate::AbortOnDrop(crate::assistant::enable::spawn(state.clone()));
    // Assina as transições depois do vigia de avisos, que as publica.
    let _loop_watch: Vec<crate::AbortOnDrop> = crate::loops::watch::start(state.clone()).into_iter().map(crate::AbortOnDrop).collect();
    // Antes da troca de conta no limite: ela usa o mesmo registro de continuações.
    let _auto_continue: Vec<crate::AbortOnDrop> = crate::auto_continue::spawn(state.clone()).into_iter().map(crate::AbortOnDrop).collect();
    let _limit_switch = crate::session_write::limit_switch::spawn(state.clone()).map(crate::AbortOnDrop);
    // A varredura só revoga com ausência confirmada (ver `life::sweep`); o túnel religa já.
    let _share_sweep = state.share.clone().map(|share| {
        let app = state.clone();
        crate::AbortOnDrop(tokio::spawn(
            crate::share::owner_routes::sweep_loop(app, share, crate::share::owner_routes::SWEEP_EVERY),
        ))
    });
    let _pair_reach = state.share.clone().map(|share| crate::AbortOnDrop(tokio::spawn(crate::share::peer_reach::watch(share))));
            std::future::pending::<()>().await;
        }
    }));
    let v6_state = state.clone();
    let plugin_state = state.clone();
    let guest_state = state.clone();
    let (front_state, front) = (state.clone(), state.front);
    let (connect_state, connect) = (state.clone(), state.connect);
    let (preview_state, preview) = (state.clone(), state.preview);
    let (webhook_state, webhook) = (state.clone(), state.webhook);
    // Uma só para as portas: convite e par veem as mesmas lojas e a mesma conferência.
    let pair = pair_state(&state);
    let guest_pair = pair.clone();
    let front_pair = pair.clone();
    let connect_pair = pair.clone();
    let result = tokio::select! {
        // Nunca terminam, como a do front: sem elas, a 8765 e o Tailscale seguem de pé.
        () = keep_listening(connect, "connect_port_failed",
            |addr| serve_connect(addr, connect_state.clone(), connect_pair.clone()),
            |addr, e| connect_state.connect_supervisor.port_failed(format!("porta do Connect {} indisponível ({e})", addr.port()))) => Ok(()),
        () = keep_listening(preview, "connect_preview_port_failed",
            |addr| serve_preview(addr, preview_state.clone()),
            |addr, e| preview_state.connect_supervisor.preview_port_failed(format!("porta {} indisponível ({e})", addr.port()))) => Ok(()),
        () = keep_listening(webhook, "connect_hook_port_failed",
            |addr| serve_webhook(addr, webhook_state.clone()),
            |addr, e| webhook_state.connect_supervisor.hook_port_failed(format!("porta {} indisponível ({e})", addr.port()))) => Ok(()),
        // Nunca termina: a porta do front é extra, e cair nela não derruba o servidor.
        () = async {
            let Some(addr) = front else { return std::future::pending().await };
            let listener = bind_when_free(addr).await;
            tracing::info!(listen = %addr, "porta do front servida pelo hangar-server");
            if let Err(e) = axum::serve(listener.tap_io(crate::nodelay), router_with(front_state.clone(), front_pair.as_ref())
                .into_make_service_with_connect_info::<SocketAddr>()).await {
                tracing::warn!(listen = %addr, "porta do front parou: {e}");
            }
            std::future::pending().await
        } => Ok(()),
        result = async {
            match guest {
                Some(addr) => serve_guest(addr, guest_state, guest_pair).await,
                None => std::future::pending::<std::io::Result<()>>().await,
            }
        } => result,
        result = axum::serve(listener.tap_io(crate::nodelay), router_with(state.clone(), pair.as_ref()).into_make_service_with_connect_info::<SocketAddr>()) => result,
        result = async {
            match public_v6 {
                Some(v6) => axum::serve(v6.tap_io(crate::nodelay), router_with(v6_state, pair.as_ref()).layer(axum::middleware::map_request(ipv4_peer))
                    .into_make_service_with_connect_info::<SocketAddr>()).await,
                None => std::future::pending::<std::io::Result<()>>().await,
            }
        } => result,
        result = async {
            match plugin {
                Some(plugin) => axum::serve(plugin.tap_io(crate::nodelay), plugin_router(plugin_state).into_make_service_with_connect_info::<SocketAddr>()).await,
                None => std::future::pending::<std::io::Result<()>>().await,
            }
        } => result,
    };
    state.integrations.shutdown().await;
    result
}

/// A porta fixa do `vite preview`; no serviço antigo da tela o `CP_FRONT_PORT` só montava o endereço do QR.
pub(crate) const VITE_PORT: u16 = 5173;

/// A porta do front (`CP_FRONT_PORT`) de quem servia a tela pelo `vite preview`, que também repassava a
/// API: o aparelho pareado por ela e o `tailscale serve` apontado para ela seguem atendidos.
pub fn front_address(home: &std::path::Path, listen: SocketAddr) -> Option<SocketAddr> {
    let backend = crate::install_root::root(home).map(|root| root.join("backend"));
    let env_port = |key: &str| crate::user_data::env_port(home, backend.as_deref(), key)
        .inspect_err(|e| tracing::warn!("porta do front ilegível: {e}")).ok();
    // Vazia ou 0 é o jeito de desligar a porta à mão, e vence o serviço antigo no disco.
    let off = crate::user_data::env_value(home, backend.as_deref(), "CP_FRONT_PORT").ok().flatten().is_some_and(|value| matches!(value.trim(), "" | "0"));
    if off { return None; }
    let port = if crate::update::migrate::vite_served_front(home) { VITE_PORT } else { env_port("CP_FRONT_PORT").flatten()? };
    // Um segundo servidor na mesma HOME não toma a porta do servidor da máquina.
    let installed = env_port("CP_PORT")?.unwrap_or(8765);
    if installed != listen.port() {
        tracing::warn!(code = "front_port_other_server", port, installed, "a porta do front fica com o servidor da CP_PORT do .env");
        return None;
    }
    // Se o front ganhasse a porta, o Caddy entregaria a internet com o par real, que é local.
    if port == crate::connect::CONNECT_PORT {
        tracing::warn!(code = "front_port_is_connect", port, "CP_FRONT_PORT é a porta do Connect: a porta do front fica fechada");
        return None;
    }
    (port != 0 && port != listen.port()).then(|| SocketAddr::new(listen.ip(), port))
}

/// Serve a porta para sempre: cai, avisa quem precisa saber e tenta de novo. Porta que chegou a servir
/// volta a tentar logo; a espera longa é só para quem nem abriu.
async fn keep_listening<F, Fut>(addr: Option<SocketAddr>, code: &'static str, mut serve: F, failed: impl Fn(SocketAddr, &std::io::Error))
where F: FnMut(SocketAddr) -> Fut, Fut: std::future::Future<Output = std::io::Result<()>> {
    let Some(addr) = addr else { return std::future::pending().await };
    let mut wait = Duration::from_millis(250);
    let mut failing = false;
    loop {
        let tried = Instant::now();
        if let Err(e) = serve(addr).await {
            failed(addr, &e);
            if !failing {
                tracing::warn!(code, listen = %addr, "porta indisponível, tentando de novo: {e}");
                failing = true;
            }
        }
        if tried.elapsed() > Duration::from_secs(5) { wait = Duration::from_millis(250); }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(5));
    }
}

/// Liga quando a porta solta: o `vite` legado pode ainda segurá-la por instantes.
async fn bind_when_free(addr: SocketAddr) -> TcpListener {
    let mut warned = false;
    loop {
        match listen_socket(addr).and_then(|socket| { socket.bind(addr)?; socket.listen(1024) }) {
            Ok(listener) => return listener,
            Err(e) => {
                if !warned { tracing::warn!(listen = %addr, "porta do front ocupada, tentando de novo: {e}"); warned = true; }
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            }
        }
    }
}

/// No socket dual-stack o cliente IPv4 chega como `::ffff:a.b.c.d`; quem decide "local" e proxy confiável compara IPv4.
async fn ipv4_peer(mut req: axum::extract::Request) -> axum::extract::Request {
    if let Some(ConnectInfo(peer)) = req.extensions_mut().get_mut::<ConnectInfo<SocketAddr>>()
        && let std::net::IpAddr::V6(ip) = peer.ip()
        && let Some(v4) = ip.to_ipv4_mapped() {
        peer.set_ip(v4.into());
    }
    req
}

/// O roteador do dono atrás de `rewrite_peer`. Só em loopback: quem fala com ela é o Caddy desta máquina.
pub async fn serve_connect(addr: SocketAddr, state: Arc<AppState>, pair: Option<Arc<PairState>>) -> std::io::Result<()> {
    if !addr.ip().is_loopback() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "entrada do Connect fora do loopback"));
    }
    let listener = guest_socket(addr)?;
    state.connect_supervisor.port_opened();
    tracing::info!(listen = %addr, "entrada do Connect de pé");
    axum::serve(listener, router_with(state, pair.as_ref())
        .layer(axum::middleware::map_request(crate::connect::gate::rewrite_peer))
        .into_make_service_with_connect_info::<crate::connect::gate::ConnectConn>()).await
}

/// A prévia não usa nada do servidor. O site do Caddy só entra depois que esta porta abriu aqui.
pub async fn serve_preview(addr: SocketAddr, state: Arc<AppState>) -> std::io::Result<()> {
    if !addr.ip().is_loopback() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "prévia do Connect fora do loopback"));
    }
    let listener = guest_socket(addr)?;
    state.connect_supervisor.preview_port_opened();
    tracing::info!(listen = %addr, "porta da prévia de pé");
    axum::serve(listener, crate::connect::preview::router(state.connect_previews.clone()).into_make_service()).await
}

/// Listener dedicado de webhooks (`127.0.0.1:8770`), fora de `hangar_auth`. O site `--hook` só entra
/// no Caddyfile depois que esta porta abriu neste servidor.
pub async fn serve_webhook(addr: SocketAddr, state: Arc<AppState>) -> std::io::Result<()> {
    if !addr.ip().is_loopback() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "listener de webhooks fora do loopback"));
    }
    let listener = guest_socket(addr)?;
    state.connect_supervisor.hook_port_opened();
    tracing::info!(listen = %addr, "porta de webhooks de pé");
    axum::serve(
        listener,
        hangar_webhooks::router(state.webhooks.clone()).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
}

async fn serve_guest(addr: SocketAddr, state: Arc<AppState>, pair: Option<Arc<PairState>>) -> std::io::Result<()> {
    let listener = bind_guest(addr).await;
    state.guest_bound.store(true, Ordering::Relaxed);
    state.connect_supervisor.guest_port_opened();
    axum::serve(listener, guest_router_with(state, pair).into_make_service_with_connect_info::<crate::share::gate::GuestConn>()).await
}

/// O filho anterior pode ainda segurar a porta: tenta para sempre, um aviso por mudança de estado.
async fn bind_guest(addr: SocketAddr) -> TcpListener {
    let mut wait = Duration::from_millis(250);
    let mut failing = false;
    loop {
        match guest_socket(addr) {
            Ok(listener) => {
                tracing::info!(listen = %addr, "porta do convidado de pé");
                return listener;
            }
            Err(e) => {
                if !failing {
                    tracing::warn!(listen = %addr, "porta do convidado indisponível, tentando de novo: {e}");
                    failing = true;
                }
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(Duration::from_secs(5));
            }
        }
    }
}

/// Socket de escuta das portas do servidor. No Windows a porta é exclusiva: sem isso outro programa abre
/// `127.0.0.1` (ou o IP da rede) no mesmo número por cima do `0.0.0.0` e passa a receber as conexões
/// daquele endereço, inclusive a saúde que o lançador confere.
pub fn listen_socket(addr: SocketAddr) -> std::io::Result<tokio::net::TcpSocket> {
    let socket = if addr.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOCKET_ERROR, SOL_SOCKET, setsockopt};
        let on: i32 = 1;
        // SAFETY: socket aberto acima; `optval` aponta para um i32 vivo do tamanho informado.
        let rc = unsafe { setsockopt(socket.as_raw_socket() as usize, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&raw const on).cast(), size_of::<i32>() as i32) };
        if rc == SOCKET_ERROR { return Err(std::io::Error::last_os_error()); }
    }
    Ok(socket)
}

fn guest_socket(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let socket = listen_socket(addr)?;
    // ponytail: `GuestConn` e `ConnectConn` só casam com `TcpListener` puro (sem `tap_io`); a conexão aceita herda
    // o TCP_NODELAY do listener. Sistema que não herdar precisa de laço de accept próprio.
    socket.set_nodelay(true)?;
    socket.bind(addr)?;
    socket.listen(1024)
}

/// Roteador da 8766: tudo passa pelo porteiro, nada pergunta `gate`/`is_owner`.
pub fn guest_router(state: Arc<AppState>) -> Router {
    let pair = pair_state(&state);
    guest_router_with(state, pair)
}

fn guest_router_with(state: Arc<AppState>, pair: Option<Arc<PairState>>) -> Router {
    let Some(pair) = pair else {
        return Router::new().fallback(|headers: HeaderMap| async move { not_found(&headers) }).with_state(state);
    };
    let share = pair.owner.share.clone();
    // Os handlers do dono que também servem o convidado; o resto leva a recusa do caminho sem rota.
    session_routes(pass_registered).fallback(pass_any).with_state(state.clone())
        .merge(crate::share::guest_routes::guest_router(share.clone(), crate::share::guest_routes::owner_name()))
        .merge(crate::share::pair_routes::guest_pair_router(pair))
        .merge(crate::memory::team::guest_router(state.memory_state()))
        .layer(axum::middleware::from_fn_with_state(Arc::new(crate::share::gate::Gate::new(share)), crate::share::gate::guard))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::startup::guard))
        .layer(axum::middleware::from_fn_with_state(state, guest_edge_rules))
}

/// Lojas, porta do dono e conferência pela internet que convite e par compartilham; `None` sem
/// `HANGAR_SHARES_FILE`.
fn pair_state(state: &Arc<AppState>) -> Option<Arc<PairState>> {
    use crate::share::{owner_routes, pair_routes};
    let share = state.share.clone()?;
    let owner = Arc::new(owner_routes::OwnerShareState { share, owner_port: state.cfg.listen.port(),
        bind_ip: state.cfg.listen.ip().to_string(), net: Arc::new(owner_routes::RealNet), reach: owner_routes::Reach::production() });
    Some(Arc::new(pair_routes::PairState { app: state.clone(), owner, remote: Arc::new(pair_routes::Direct) }))
}

/// Convites, par externo, empresas e webhooks do dono na 8765; quem não é o dono recebe a recusa do Rust (401 ou 403).
fn owner_share_router(state: &Arc<AppState>, pair: Option<&Arc<PairState>>) -> Router {
    let orgs = crate::orgs::router(Arc::new(crate::orgs::OrgState::new(state.clone(), pair.cloned())));
    let webhooks = crate::webhooks::router(state.clone());
    let combined = match pair {
        Some(pair) => crate::share::owner_routes::owner_router(pair.owner.clone())
            .merge(crate::share::pair_routes::owner_pair_router(pair.clone()))
            .merge(orgs)
            .merge(webhooks),
        None => orgs.merge(webhooks),
    };
    combined
        .merge(crate::memory::router(state.memory_state()))
        .merge(crate::api_keys::routes::router(state.memory_state()))
        .merge(crate::opencode_providers::router(state.clone()))
        .layer(axum::middleware::from_fn_with_state(state.clone(), owner_only))
}

pub(crate) async fn owner_only(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request,
                    next: axum::middleware::Next) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    // Quem não é o dono recebe a recusa do `pass`; o preflight o porteiro do login já respondeu.
    if !owner || req.method() == Method::OPTIONS {
        return pass(&st, req, &fwd).await;
    }
    let headers = req.headers().clone();
    let mut resp = next.run(req).await;
    cors(&headers, resp.headers_mut());
    resp
}

/// Rotas cujo handler sabe atender o dono e o convidado; `fallback` é o repasse de cada porta. Outro
/// método no `term` e no `nav-remoto` vai ao `pass_any`, que dá a recusa do caminho sem rota.
fn session_routes<H, T>(fallback: H) -> Router<Arc<AppState>>
where H: axum::handler::Handler<T, Arc<AppState>>, T: 'static {
    Router::new()
        .route("/api/sessions/{name}/term", get(crate::term::session_ws).fallback(pass_any))
        .route("/api/sessions/{name}/nav-remoto", get(crate::remote_browser::ws::public).head(pass_any).fallback(pass_any))
        // Outro método nessas rotas (preflight OPTIONS, HEAD) vai ao `fallback` da porta.
        .route("/api/whoami", get(crate::mcp::identity::route).fallback(fallback.clone()))
        .route("/api/sessions", get(crate::list::hub::list).post(crate::session_open::create).fallback(fallback.clone()))
        .route("/api/sessions/events", get(crate::list::hub::events).fallback(fallback.clone()))
        .route("/api/sessions/{name}/history", get(history).fallback(fallback.clone()))
        .route("/api/sessions/{name}/peek", get(peek).fallback(fallback.clone()))
        .route("/api/sessions/{name}/events", get(events).fallback(fallback.clone()))
        .route("/api/sessions/{name}/shell", axum::routing::any(crate::session_tools::public))
        .route("/api/sessions/{name}/shell/", axum::routing::any(crate::session_tools::public))
        .route("/api/sessions/{name}/open-editor", axum::routing::any(crate::session_tools::public))
        .route("/api/sessions/{name}/open-editor/", axum::routing::any(crate::session_tools::public))
        .route("/api/sessions/{name}/workflows", axum::routing::any(workflows))
        .route("/api/sessions/{name}/workflows/", axum::routing::any(workflows))
        .route("/api/sessions/{name}/workflows/{*rest}", axum::routing::any(workflows))
        // Interface dos mods: o Rust atende a sessão sem terminal dele; outro método vai ao `fallback`.
        .route("/api/sessions/{name}/plugin/press", axum::routing::post(crate::mods::routes::press).fallback(fallback.clone()))
        .route("/api/sessions/{name}/plugin/close", axum::routing::post(crate::mods::routes::close).fallback(fallback.clone()))
        .route("/api/sessions/{name}/plugin/show", axum::routing::post(crate::mods::routes::show).fallback(fallback.clone()))
        .route("/api/sessions/{name}/plugin/input", axum::routing::post(crate::mods::routes::input).fallback(fallback.clone()))
        // Escritas Claude: o Rust decide por pedido e repassa o que não é dele (corpo intacto).
        .route("/api/sessions/{name}/input", axum::routing::post(crate::session_write::input::input).fallback(fallback.clone()))
        // Modo de permissão e modelo/esforço: o mesmo handler para o dono e o convidado que alcança a sessão.
        .route("/api/sessions/{name}/permission-modes", get(crate::session_write::permissions::modes).fallback(fallback.clone()))
        .route("/api/sessions/{name}/permission-mode", axum::routing::post(crate::session_write::permissions::set_mode).fallback(fallback.clone()))
        .route("/api/sessions/{name}/model-effort", axum::routing::post(crate::session_write::engine::effort).fallback(fallback.clone()))
        .route("/api/jev/delivery", get(crate::session_write::delivery_timing::availability).fallback(fallback.clone()))
        .route("/api/sessions/{name}/steer", axum::routing::post(crate::session_write::input::steer).fallback(fallback.clone()))
        .route("/api/sessions/{name}/interrupt", axum::routing::post(crate::session_write::control::interrupt).fallback(fallback.clone()))
        .route("/api/sessions/{name}/tasks/{task_id}/stop", axum::routing::post(crate::session_write::control::stop_task).fallback(fallback.clone()))
        .route("/api/sessions/{name}/select", axum::routing::post(crate::session_write::control::select).fallback(fallback.clone()))
        .route("/api/sessions/{name}/select/submit", axum::routing::post(crate::session_write::control::select_submit).fallback(fallback.clone()))
        .route("/api/sessions/{name}/answer", axum::routing::post(crate::session_write::answer::answer).fallback(fallback.clone()))
        .route("/api/sessions/{name}/keys", axum::routing::post(crate::session_write::control::keys).fallback(fallback.clone()))
        .route("/api/sessions/{name}/term-input", axum::routing::post(crate::session_write::control::term_input).fallback(fallback.clone()))
        // Espelho do terminal: dono e convidado da sessão, nas duas portas.
        .route("/api/sessions/{name}/pane", get(crate::state::pane::route).fallback(fallback.clone()))
        // Sem chamador desde que o `hangar-send` parou de pedir (decisão 9): sai como rota inexistente.
        .route("/api/sessions/{name}/peer-address", axum::routing::any(peer_address_gone))
        // Pergunta lateral: inteira no Rust, com e sem terminal; o convidado completo também.
        // Trocar o nome da sessão: inteiro no Rust; o convidado com acesso completo também.
        .route("/api/sessions/{name}/rename", axum::routing::post(crate::session_rename::route).fallback(pass_any))
        .route("/api/sessions/{name}/reopen", axum::routing::post(crate::session_open::fallen::reopen_route).fallback(fallback.clone()))
        .route("/api/sessions/{name}/dismiss", axum::routing::post(crate::session_open::fallen::dismiss_route).fallback(fallback.clone()))
        // Relançar, retomar e trocar de conta: o convidado completo recarrega (decisão 2); modo, retomada e
        // conta são só do dono, e o handler recusa o convidado nas duas portas.
        .route("/api/sessions/{name}/resume", axum::routing::post(crate::session_write::resume::route).fallback(fallback.clone()))
        .route("/api/sessions/{name}/modo-execucao", axum::routing::post(crate::session_write::relaunch::mode).fallback(fallback.clone()))
        .route("/api/sessions/{name}/recarregar", axum::routing::post(crate::session_write::relaunch::reload).fallback(fallback.clone()))
        .route("/api/sessions/{name}/notice/fix/preview", axum::routing::post(crate::notice_actions::preview))
        .route("/api/sessions/{name}/notice/fix", axum::routing::post(crate::notice_actions::start))
        .route("/api/sessions/{name}/conta", get(crate::session_write::account::targets_route).fallback(fallback.clone()))
        .route("/api/sessions/{name}/conta", axum::routing::post(crate::session_write::account::switch_route).delete(crate::session_write::handoff::cancel_route))
        .route("/api/sessions/{name}/btw", axum::routing::post(crate::session_write::btw::ask).get(crate::session_write::btw::list).fallback(fallback.clone()))
        // Painel da fila. `reorder` é caminho fixo: o DELETE e o PATCH dele valem como os de um id de mesmo nome.
        .route("/api/sessions/{name}/queue/reorder", axum::routing::post(crate::session_write::control::queue_reorder)
            .delete(crate::session_write::control::queue_remove).patch(crate::session_write::control::queue_edit).fallback(fallback.clone()))
        .route("/api/sessions/{name}/queue/{entry_id}", axum::routing::delete(crate::session_write::control::queue_remove)
            .patch(crate::session_write::control::queue_edit).fallback(fallback.clone()))
        .route("/api/sessions/{name}/queue/{entry_id}/steer", axum::routing::post(crate::session_write::control::queue_steer).fallback(fallback.clone()))
        // Rotas só do Codex: o Rust atende a sessão sem terminal dele; outro método vai ao `fallback`.
        .route("/api/sessions/{name}/models", get(crate::session_write::codex::models).fallback(fallback.clone()))
        .route("/api/sessions/{name}/model", axum::routing::post(crate::session_write::codex::model).fallback(fallback.clone()))
        .route("/api/sessions/{name}/service-tier", axum::routing::post(crate::session_write::engine::service_tier).fallback(fallback.clone()))
        .route("/api/sessions/{name}/codex/mode", axum::routing::post(crate::session_write::codex::mode).fallback(fallback.clone()))
        .route("/api/sessions/{name}/limits", get(crate::session_write::codex::limits).fallback(fallback.clone()))
        .route("/api/sessions/{name}/question/skip", axum::routing::post(crate::session_write::codex::skip_question).fallback(fallback.clone()))
        .route("/api/sessions/{name}/codex/terminate", axum::routing::post(crate::session_write::codex::terminate).fallback(fallback.clone()))
        // Também na 8766: o Python não tem mais a rota, e o convidado completo inicia o plano por aqui.
        .route("/api/sessions/{name}/codex/plan/implement", axum::routing::post(crate::session_write::codex::plan_implement).fallback(fallback.clone()))
        .route("/api/sessions/{name}/navegador", get(crate::remote_browser::url::route).head(pass_any).fallback(pass_any))
        .route("/api/sessions/{name}/commands", get(crate::commands::route).fallback(fallback.clone()))
        .route("/api/sessions/{name}/codex-permissions", get(crate::session_write::codex::permissions).fallback(fallback.clone()))
        // Mesmo caminho: o axum junta o POST à rota de cima (um repasse só, o dela).
        .route("/api/sessions/{name}/codex-permissions", axum::routing::post(crate::session_write::codex::set_permission))
        .route("/api/sessions/{name}/transcribe", axum::routing::post(crate::uploads::transcribe::route).fallback(fallback.clone()))
        .route("/api/sessions/{name}/bash-output", axum::routing::post(crate::session_media::bash_output_route).fallback(fallback.clone()))
        .route("/api/sessions/{name}/tool-progress/{id}", get(crate::session_media::tool_progress).fallback(fallback.clone()))
        .route("/api/sessions/{name}/transcript-image/{uuid}/{idx}", get(crate::session_media::transcript_image).fallback(fallback.clone()))
        .route("/api/sessions/{name}/cost", get(crate::costs_routes::session_cost).fallback(fallback))
}

pub fn router(state: Arc<AppState>) -> Router {
    let pair = pair_state(&state);
    router_with(state, pair.as_ref())
}

fn router_with(state: Arc<AppState>, pair: Option<&Arc<PairState>>) -> Router {
    let api = public_routes(state.clone(), pair);
    let _ = state.mission_notify.state.set(Arc::downgrade(&state));
    crate::integrations::sync::install(state.clone());
    // O MCP chama as tools pelas mesmas rotas que o `hangar-send` chama: o roteador público inteiro.
    // Um cliente HTTP só para as tools do Hangar que o Assistente chama, na rodada e no Aprovar.
    let assistant_tools = Arc::new(crate::mcp::tools::Tools::new(state.clone(), api.clone()));
    let assistant = crate::assistant::mcp::router(state.clone(), api.clone(), assistant_tools.clone());
    let agent_call = crate::agent_call::router(state.clone(), crate::assistant::mcp::router(state.clone(), api.clone(), assistant_tools.clone()));
    let assistant_routes = crate::assistant::http::router(state.clone(), api.clone(), assistant_tools);
    api.clone().merge(crate::mcp::router(state.clone(), api)).merge(assistant).merge(agent_call).merge(assistant_routes)
        // Por dentro do porteiro: o login do convidado e a marca `NotOwner` já estão no pedido.
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::telemetry_hooks::count_feature))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::login_guests::gate::guard))
        .layer(axum::middleware::from_fn(request_auth))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::login_guests::body_limit))
        .layer(axum::middleware::from_fn(crate::login_guests::public_contract))
        .layer(axum::middleware::from_fn(crate::config_sync::runtime_http::cors_layer))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::connect::gate::device_token_layer))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::startup::guard))
        .layer(axum::middleware::from_fn_with_state(state, edge_rules))
}

/// Regras de toda porta pública, antes do login: preflight de qualquer caminho, teto do corpo e a
/// linha `api.servidor` do pedido que falhou no servidor ou demorou. O preflight é o que as rotas
/// `/api/*` já davam (`share::gate::preflight`): recusa rede privada e aceita qualquer método pedido.
async fn edge_rules(State(st): State<Arc<AppState>>, req: Request, next: axum::middleware::Next) -> Response {
    if let Some(response) = crate::share::gate::preflight(&req) { return response; }
    let cap = crate::uploads::http::body_cap(&req);
    body_cap_and_access_line(&st, req, next, cap).await
}

/// A 8766 tem o preflight do porteiro dela (`share::gate::preflight`); a linha é a mesma, e o teto é sempre o comum.
async fn guest_edge_rules(State(st): State<Arc<AppState>>, req: Request, next: axum::middleware::Next) -> Response {
    body_cap_and_access_line(&st, req, next, crate::http_body_limit::MAX_BYTES).await
}

fn capped(req: Request, cap: usize) -> Request {
    let mut req = req.map(|body| Body::new(http_body_util::Limited::new(body, cap)));
    req.extensions_mut().insert(crate::uploads::http::AppliedCap(cap as u64));
    req
}

async fn body_cap_and_access_line(st: &AppState, req: Request, next: axum::middleware::Next, cap: usize) -> Response {
    if crate::http_body_limit::precheck_with_limit(req.headers(), cap).is_some() {
        return declared_too_large(req, cap);
    }
    let (method, path, correlation) = (req.method().clone(), req.uri().path().to_owned(), diag_req(&req));
    // Corpo em partes acima do teto: o leitor recebe o erro de limite, que vira 413.
    let req = capped(req, cap);
    let started = Instant::now();
    let response = next.run(req).await;
    access_line(st, &method, &path, &correlation, response, started.elapsed()).await
}

/// Corpo declarado acima do teto: a recusa tem o formato que a rota dava (anexo, o do Assistente também, e
/// transcrição em JSON, o resto em texto), com tamanho fixo. O resto do corpo é lido e descartado por um tempo
/// curto: fechar com dados ainda chegando vira RST, e o cliente perde a resposta.
fn declared_too_large(req: Request, cap: usize) -> Response {
    let path = req.uri().path();
    let file = *req.method() == Method::POST
        && (crate::uploads::http::tail(path).is_some_and(|(_, tail)| matches!(tail, "upload" | "transcribe"))
            || matches!(path, "/api/assistant/uploads" | "/api/assistant/uploads/"));
    let mut response = if file {
        crate::uploads::http::too_large(cap as u64)
    } else {
        hangar_core::http::too_large(req.headers())
    };
    crate::http_cors::apply(req.headers(), &mut response);
    drain(req.into_body());
    response
}

/// Lê e descarta por um tempo curto o corpo de um pedido recusado, para a resposta chegar.
pub(crate) fn drain(mut body: Body) {
    tokio::spawn(tokio::time::timeout(Duration::from_secs(2), async move {
        use http_body_util::BodyExt;
        while let Some(Ok(_)) = body.frame().await {}
    }));
}

/// A linha `api.servidor` de todo pedido: só 5xx ou 1 s até os cabeçalhos. O diário da tela fica de
/// fora; quem já grava a própria linha também.
async fn access_line(st: &AppState, method: &Method, path: &str, correlation: &str, response: Response, elapsed: Duration) -> Response {
    let status = response.status();
    let logs_itself = (*method == Method::POST && path == "/api/sessions")
        || (*method == Method::POST && path.starts_with("/api/archive/") && path.ends_with("/resume"))
        || path.strip_prefix("/api/sessions/").and_then(|rest| rest.split_once('/')).is_some_and(|(_, tail)| tail.starts_with("plugin/"));
    let slow = elapsed >= Duration::from_secs(1) && !waits_on_purpose(method, path);
    if !(status.is_server_error() || slow) || reads_the_diary(path) || logs_itself {
        return response;
    }
    let (response, cause) = error_code(response).await;
    let mut line = serde_json::json!({"evento": "api.servidor",
        "nivel": if status.is_server_error() { "erro" } else if status.is_client_error() { "aviso" } else { "ok" },
        "codigo": status.as_u16().to_string(), "detalhe": format!("{method} {}", masked_route(path)),
        "ms": u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX), "etapa": "cabecalhos"});
    if !correlation.is_empty() { line["req"] = serde_json::json!(correlation); }
    if let Some(cause) = cause { line["causa"] = serde_json::json!(cause); }
    st.diag.record_line(line);
    response
}

/// Rotas que leem o diário de uso fora da linha `api.servidor`: a tela Status soma a lentidão e os
/// 5xx dessa linha, e a própria espera dela (peers, retrato que não ficou pronto) não pode se medir.
fn reads_the_diary(path: &str) -> bool {
    path.starts_with("/api/diag") || matches!(path, "/api/status" | "/api/status/events")
}

/// Esperas longas de propósito (long-poll do plugin, chamada de tool MCP pelo `/mcp/` que os
/// clientes usam): demorar não é lentidão, só o 5xx delas vai ao diário.
fn waits_on_purpose(method: &Method, path: &str) -> bool {
    hangar_status::diary::waits_on_purpose(method.as_str(), path)
}

/// `detail.code` ou `code` do corpo de erro JSON pequeno; o corpo segue igual e nunca vai ao diário.
async fn error_code(response: Response) -> (Response, Option<String>) {
    use axum::body::HttpBody;
    let json = response.headers().get(header::CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if !json || !response.body().size_hint().exact().is_some_and(|n| n <= 8192) { return (response, None); }
    let (mut parts, body) = response.into_parts();
    let bytes = match axum::body::to_bytes(body, 8192).await {
        Ok(bytes) => bytes,
        Err(error) => {
            // O corpo se perdeu na leitura: a resposta segue com o status e sem corpo, nunca com o tamanho antigo.
            tracing::warn!(code = "access_line_body_unreadable", "o corpo do erro não pôde ser lido para o diário: {error}");
            parts.headers.remove(header::CONTENT_LENGTH);
            return (Response::from_parts(parts, Body::empty()), None);
        }
    };
    let code = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|value| {
        let code = match value.get("detail") { Some(detail) if detail.is_object() => detail.get("code"), _ => value.get("code") };
        code.and_then(serde_json::Value::as_str).map(|code| code.chars().take(64).collect())
    });
    (Response::from_parts(parts, Body::from(bytes)), code)
}

/// Famílias do roteador cujo segmento seguinte é nome ou id escolhido por alguém: (família, segmentos
/// fixos depois dela, segmentos de nome). A mais longa que casa vale.
const NAMED_SEGMENTS: &[(&[&str], usize, usize)] = &[
    (&["api", "sessions"], 0, 1), (&["api", "archive"], 0, 2), (&["api", "credenciais"], 1, 1),
    (&["api", "engines"], 0, 1), (&["api", "plugins", "marketplaces"], 0, 1), (&["api", "plugins"], 0, 1),
    (&["api", "codex-contas"], 0, 1), (&["api", "antigravity-contas"], 0, 1), (&["api", "claude-configs"], 0, 1), (&["api", "guests"], 0, 1),
    (&["api", "external-pairs"], 0, 1), (&["api", "peers"], 0, 1), (&["api", "groups"], 0, 1),
    (&["api", "connect", "devices"], 0, 1), (&["api", "connect", "peers"], 0, 1), (&["api", "hangar-terminals"], 0, 1),
    (&["api", "scheduled-tasks"], 0, 1), (&["api", "dream", "runs"], 0, 1), (&["api", "mission", "actions"], 0, 1),
    (&["api", "orq"], 0, 1), (&["api", "harness", "conserto"], 0, 1),
    (&["api", "orgs"], 0, 1), (&["api", "webhooks"], 0, 1),
];
/// Coleções dentro da sessão cujo segmento seguinte é id (`queue/{entry_id}`, `workflows/{run}/agents/{id}`).
const SESSION_IDS: &[&str] = &["queue", "pages", "share", "subagents", "tasks", "tool-progress", "transcript-image",
    "workflows", "agents", "shortcut-terminals", "uploads"];

/// O caminho no diário sem nome nem id: some o segmento de nome das famílias acima e todo segmento que
/// não é palavra de rota (minúscula, sem dígito).
fn masked_route(path: &str) -> String {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let mut named = vec![false; parts.len()];
    if let Some((family, skip, count)) = NAMED_SEGMENTS.iter().filter(|(family, ..)| parts.starts_with(family))
        .max_by_key(|(family, ..)| family.len()) {
        let start = family.len() + skip;
        for flag in named.iter_mut().skip(start).take(*count) { *flag = true; }
        if **family == ["api", "sessions"] {
            for i in start + 2..parts.len() { named[i] |= SESSION_IDS.contains(&parts[i - 1]); }
        }
        if **family == ["api", "orgs"] {
            if matches!(parts.as_slice(), ["api", "orgs", "profile" | "join" | "invites"] | ["api", "orgs", "profile", "avatar"]) {
                named[2] = false;
            } else if parts.len() >= 4 && parts[2] == "invites" && !matches!(parts[3], "members" | "join-invites") {
                named[2] = false;
                named[3] = true;
            } else {
                for i in start + 2..parts.len() { named[i] |= matches!(parts[i - 1], "members" | "join-invites"); }
            }
        }
        if **family == ["api", "webhooks"] {
            for i in start + 2..parts.len() { named[i] |= parts[i - 1] == "requests"; }
        }
    }
    let masked: Vec<&str> = parts.iter().zip(named).map(|(part, named)| {
        let word = part.len() <= 24 && part.bytes().all(|b| b.is_ascii_lowercase() || b == b'-' || b == b'_');
        if part.is_empty() || (word && !named) { part } else { "*" }
    }).collect();
    format!("/{}", masked.join("/")).chars().take(120).collect()
}

fn public_routes(state: Arc<AppState>, pair: Option<&Arc<PairState>>) -> Router {
    let search = state.search_host();
    session_routes(pass_registered)
        .route("/api/credenciais/cookie", axum::routing::any(crate::auxiliary::handle))
        .route("/api/credenciais/cookie/", axum::routing::any(crate::auxiliary::handle))
        .route("/api/deploy/github-webhook", axum::routing::any(crate::auxiliary::handle))
        .route("/api/deploy/github-webhook/", axum::routing::any(crate::auxiliary::handle))
        .route("/api/preview", axum::routing::any(crate::auxiliary::handle))
        .route("/api/preview/", axum::routing::any(crate::auxiliary::handle))
        .route("/api/me", axum::routing::any(crate::login_guests::route))
        .route("/api/guests", axum::routing::any(crate::login_guests::route))
        .route("/api/guests/{*rest}", axum::routing::any(crate::login_guests::route))
        .route("/api/guest-accounts", axum::routing::any(crate::login_guests::route))
        .route("/api/guest-accounts/{*rest}", axum::routing::any(crate::login_guests::route))
        .route("/api/sync/{*rest}", axum::routing::any(crate::login_guests::route))
        .route("/api/hangar-terminals/{ident}/term", get(crate::term::hangar_ws).fallback(pass_registered))
        .route("/api/port-tunnel", get(crate::port_tunnel::route).fallback(pass_any))
        // Parar o servidor de uma porta da sessão: só o dono, nunca na 8766.
        .route("/api/sessions/{name}/ports/{port}/stop", axum::routing::post(crate::port_stop::route).fallback(pass_any))
        .route("/__hangar_server/health", get(health))
        .route("/api/client-api", get(client_api).fallback(pass_any))
        // As rotas privadas não existem nesta porta.
        .route("/__hangar_server/{*rest}", axum::routing::any(|| async { StatusCode::NOT_FOUND }))
        .route("/api/sessions/{name}/artifacts", get(crate::artifacts::route).fallback(pass_registered))
        .route("/api/sessions/{name}/subagents", get(crate::subagents::public).fallback(pass_any))
        .route("/api/sessions/{name}/subagents/{agent_id}", get(crate::subagents::public).fallback(pass_any))
        .route("/api/sessions/{name}/subagents/{agent_id}/message", axum::routing::post(crate::subagents::message).fallback(pass_registered))
        .merge(plugin_routes(&state))
        // Páginas HTML da conversa: só o dono; o convidado recebe o 404 de hoje.
        .route("/api/sessions/{name}/pages/{id}", get(crate::pages::routes::page).fallback(pass_registered))
        .route("/api/sessions/{name}/pages/{id}/shot", get(crate::pages::routes::shot).fallback(pass_registered))
        // Diagramas Mermaid desenhados no Chromium do servidor: só o dono; os demais levam a recusa.
        .route("/api/mermaid", axum::routing::post(crate::mermaid::route).fallback(pass_any))
        // Encerrar a sessão: toda vida fecha aqui, pelo ator ou pelo nome.
        .route("/api/sessions/{name}", axum::routing::delete(crate::session_write::bridge::delete).fallback(pass_registered))
        .route("/api/sessions/creation-progress", get(crate::session_open::server::creation_progress).fallback(pass_registered))
        // Reserva pré-aquecida do Claude sem terminal: só o dono; outro método leva a recusa do caminho sem rota.
        .route("/api/sessions/prewarm", axum::routing::put(crate::prewarm::http::put).fallback(pass_any))
        .route("/api/sessions/prewarm/{id}", axum::routing::delete(crate::prewarm::http::delete).fallback(pass_any))
        // Navegador emprestado por app de outra máquina: só o dono pelo token, nunca na 8766.
        .route("/api/browser-host", get(crate::browser_host::host_ws).fallback(pass_any))
        .route("/api/sessions/{name}/browser-cmd", axum::routing::post(crate::browser_host::browser_cmd).fallback(pass_any))
        // Pedido de navegador do agente: só o dono.
        .route("/api/sessions/{name}/nav", axum::routing::post(crate::nav_requests::open).delete(crate::nav_requests::confirm).fallback(pass_registered))
        // Loop e `then`: a guarda delimita a sessão e a política permite cada operação.
        .route("/api/sessions/{name}/then", axum::routing::any(crate::loops::http::route))
        .route("/api/sessions/{name}/loop", axum::routing::any(crate::loops::http::route))
        .route("/api/sessions/{name}/loop/refine", axum::routing::any(crate::loops::http::route))
        .route("/api/sessions/{name}/loop/resolve", axum::routing::any(crate::loops::http::route))
        .route("/api/sessions/{name}/bastao", axum::routing::any(crate::session_open::baton::serve))
        .route("/api/sessions/{name}/bastao/dossie", axum::routing::any(crate::session_open::baton::serve))
        // Retomar do Arquivo e o `/resume` ao vivo: a abertura e a reabertura do Rust, com a conversa que já existe.
        .route("/api/archive/{project}/{session_id}/resume", axum::routing::post(crate::session_open::server::archive_resume).fallback(pass_registered))
        // Ler a conversa do Arquivo: só o dono; os demais levam a recusa.
        // O Arquivo (pastas, recentes, uma pasta, um cwd): só o dono; `recent` antes da pasta.
        .route("/api/archive", get(crate::archive_list::folders).with_state(search.clone()).fallback(pass_registered))
        .route("/api/archive/recent", get(crate::archive_list::recent).with_state(search.clone()).fallback(pass_registered))
        .route("/api/archive/{project}", get(crate::archive_list::folder).with_state(search.clone()).fallback(pass_registered))
        .route("/api/archive-por-cwd", get(crate::archive_list::by_cwd).with_state(search.clone()).fallback(pass_registered))
        .route("/api/archive/{project}/{session_id}/history", get(crate::archive_history::history).with_state(search.clone()).fallback(pass_registered))
        // Broadcast do dono para as sessões escolhidas.
        .route("/api/broadcast", axum::routing::post(crate::session_write::input::broadcast).fallback(pass_registered))
        .route("/api/sessions/{name}/engine/model", axum::routing::post(crate::session_write::engine::model).fallback(pass_registered))
        .route("/api/sessions/{name}/engine/provider", axum::routing::post(crate::session_write::engine::provider).fallback(pass_registered))
        .route("/api/costs", get(crate::costs_routes::costs).fallback(pass_registered))
        .route("/api/costs/week", get(crate::costs_routes::week).fallback(pass_registered))
        .route("/api/costs/week/local", get(crate::costs_routes::week_machine).fallback(pass_registered))
        .route("/api/cotacao", get(crate::costs_routes::cotacao).fallback(pass_registered))
        .route("/api/uso", get(crate::costs_routes::usage).fallback(pass_registered))
        .route("/api/search", get(crate::search::http::route).with_state(search.clone()).fallback(pass_registered))
        .route("/api/ask-history", axum::routing::post(crate::search::ask::route).with_state(search.clone()).fallback(pass_registered))
        .route("/api/search/context", get(crate::search_context::route).with_state(search.clone()).fallback(pass_registered))
        // Novidades e avisos da próxima atualização: só o dono, nunca repassado (o Python não tem a rota).
        .route("/api/update/notes", get(crate::update_notes::route))
        // O que as atualizações já trouxeram e cada aparelho ainda não viu: só o dono, nunca repassado.
        .route("/api/update/arrived", get(crate::update_arrived::unseen))
        .route("/api/update/arrived/seen", axum::routing::post(crate::update_arrived::seen))
        // Histórico das novidades e manual da versão em uso: só o dono, nunca repassados.
        .route("/api/news", get(crate::docs_routes::news))
        .route("/api/manual", get(crate::docs_routes::manual))
        .route("/api/claude/defaults", axum::routing::post(crate::claude_defaults::save).fallback(pass_registered))
        .route("/api/claude/code-mode", get(crate::claude_defaults::code_mode).fallback(pass_registered))
        .route("/api/session-defaults", axum::routing::get(crate::session_defaults::handle).put(crate::session_defaults::handle))
        .route("/api/session-options", axum::routing::get(crate::session_defaults::handle_options).put(crate::session_defaults::handle_options))
        .route("/api/own-assistant", axum::routing::get(crate::own_assistant::handle).put(crate::own_assistant::handle))
        .route("/api/coordination/beta", axum::routing::get(crate::coordination_beta::handle).put(crate::coordination_beta::handle))
        // Navegador Ardia (Beta): detecção, preferência e instalação automática (só do dono).
        .route("/api/ardia", axum::routing::get(crate::ardia::routes::handle).put(crate::ardia::routes::handle))
        .route("/api/ardia/install", axum::routing::post(crate::ardia::routes::handle_install))
        // Regras do balanceamento: só o dono, nunca repassadas (o Python não tem a rota).
        .route("/api/placement/config", axum::routing::get(crate::placement::routes::config).put(crate::placement::routes::config))
        // Configuração da troca automática por limite: só o dono, nunca na porta 8766.
        .route("/api/limit-switch/config", axum::routing::get(crate::session_write::limit_switch_routes::config).put(crate::session_write::limit_switch_routes::config))
        // Ordem das contas de cada agente: só o dono, nunca na porta 8766.
        .route("/api/accounts/order", axum::routing::get(crate::accounts::order_routes::order).put(crate::accounts::order_routes::order))
        // Modelos de cada conta dos agentes: só o dono, nunca na porta 8766.
        .route("/api/agent-models", get(crate::agent_models::list))
        .route("/api/placement/facts", get(crate::placement::facts::facts))
        .route("/api/placement/suggest", axum::routing::post(crate::placement::suggest::suggest))
        .route("/api/placement/clone", axum::routing::post(crate::placement::clone::clone))
        .route("/api/fleet", get(crate::fleet::fleet_route))
        .route("/api/machine/profile", axum::routing::get(crate::fleet::profile_route).put(crate::fleet::profile_route))
        // A sessão que chega de outra máquina do dono: só o dono, nunca na 8766 nem repassada.
        .route("/api/machine-moves/incoming", axum::routing::post(crate::machine_move::incoming::offer))
        .route("/api/machine-moves/incoming/{id}", get(crate::machine_move::incoming::state))
        .route("/api/machine-moves/incoming/{id}/package", axum::routing::put(crate::machine_move::incoming::package))
        .route("/api/machine-moves/incoming/{id}/open", axum::routing::post(crate::machine_move::incoming::open))
        .route("/api/machine-moves/incoming/{id}/commit", axum::routing::post(crate::machine_move::incoming::commit))
        .route("/api/machine-moves/incoming/{id}/abort", axum::routing::post(crate::machine_move::incoming::abort))
        // A sessão que sai daqui para outra máquina do dono: só o dono, nunca na 8766 nem repassada.
        .route("/api/sessions/{name}/move", axum::routing::post(crate::machine_move::outgoing::start_route).delete(crate::machine_move::outgoing::cancel_route))
        .route("/api/sessions/{name}/move/preview", get(crate::machine_move::preview::route))
        .route("/api/machine-moves/{id}", get(crate::machine_move::outgoing::state_route))
        .route("/api/machine-moves/{id}/back", axum::routing::post(crate::machine_move::outgoing::back_route))
        // O que já foi visto do tour do nativo: só o dono, nunca repassado (o Python não tem a rota).
        .merge(crate::scheduled_tasks::router())
        .route("/api/tour-progress", axum::routing::get(crate::tour_progress::handle).put(crate::tour_progress::handle))
        // Plugins do Claude da pasta principal: só o dono, nunca repassados (o Python não tem as rotas).
        .route("/api/resource-catalog", get(crate::mcp::resource_catalog))
        .route("/api/plugins", get(crate::plugins::state))
        .route("/api/plugins/check", axum::routing::post(crate::plugins::check))
        .route("/api/plugins/available", get(crate::plugins::available))
        .route("/api/plugins/marketplaces", axum::routing::post(crate::plugins::marketplace_add))
        .route("/api/plugins/marketplaces/{name}", axum::routing::delete(crate::plugins::marketplace_remove))
        .route("/api/plugins/marketplaces/{name}/update", axum::routing::post(crate::plugins::marketplace_update))
        .route("/api/plugins/marketplaces/{name}/auto-update", axum::routing::put(crate::plugins::auto_update))
        .route("/api/plugins/{id}", axum::routing::delete(crate::plugins::uninstall))
        .route("/api/plugins/{id}/details", get(crate::plugins::details))
        .route("/api/plugins/{id}/install", axum::routing::post(crate::plugins::install))
        .route("/api/plugins/{id}/update", axum::routing::post(crate::plugins::update))
        .route("/api/plugins/{id}/enable", axum::routing::post(crate::plugins::enable))
        .route("/api/plugins/{id}/disable", axum::routing::post(crate::plugins::disable))
        // Sugestão de nome da sessão genérica: só o dono, nunca repassada (o Python não tem a rota).
        .route("/api/sessions/{name}/rename-suggestion", axum::routing::post(crate::dictation::rename_suggestion::route).delete(crate::dictation::rename_suggestion::route))
        // Descrição da sessão no cabeçalho: só o dono, nunca repassada (o Python não tem a rota).
        .route("/api/sessions/{name}/description", axum::routing::put(crate::session_description::route).post(crate::session_description::route))
        // Prints de antes e depois da tela: só o dono, nunca repassados (o Python não tem as rotas).
        .route("/api/sessions/{name}/visual", get(crate::visual::session_route).put(crate::visual::session_route))
        .route("/api/sessions/{name}/visual/mark", axum::routing::post(crate::visual::mark_route))
        .route("/api/sessions/{name}/visual/{id}/masks", axum::routing::put(crate::visual::masks_route))
        .route("/api/sessions/{name}/visual/{id}/{file}", get(crate::visual::image_route))
        // Continuar sozinho depois de queda: interruptor e Cancelar, só do dono (o Python não tem a rota).
        .route("/api/sessions/{name}/auto-continue", axum::routing::put(crate::auto_continue::route).delete(crate::auto_continue::route))
        .route("/api/peers", axum::routing::any(crate::machine_peers::handle))
        .route("/api/peers/{*path}", axum::routing::any(crate::machine_peers::handle))
        .route("/api/alcance", axum::routing::any(crate::machine_peers::handle))
        .route("/api/alcance/pareamento", axum::routing::any(crate::machine_peers::handle))
        // Ocultar da lista: só o dono, nunca repassada (o Python não tem a rota).
        .route("/api/sessions/{name}/hidden", axum::routing::put(crate::session_visibility::route).delete(crate::session_visibility::route))
        .route("/api/sessions/{name}/notify-owner", axum::routing::post(crate::scheduled_tasks::watch::notify_owner_route).delete(crate::scheduled_tasks::watch::notify_owner_route))
        .route("/api/session-auto-hide", axum::routing::get(crate::session_visibility::auto::route).put(crate::session_visibility::auto::route))
        .route("/api/tags", axum::routing::get(crate::tags::handle).put(crate::tags::handle))
        .route("/api/hide-children", axum::routing::get(crate::hide_children::handle).put(crate::hide_children::handle))
        .route("/api/main-machine", axum::routing::get(crate::main_machine::routes::handle).put(crate::main_machine::routes::handle))
        .route("/api/main-machine/conflicts/seen", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/entries", get(crate::main_machine::routes::handle))
        .route("/api/main-machine/deposit", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/wake", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/heavy", get(crate::main_machine::routes::handle).post(crate::main_machine::routes::handle))
        .route("/api/main-machine/differences/sync", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/heavy/copy", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/differences/copy", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/differences/send", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/heavy/send", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/git-login", get(crate::main_machine::routes::handle).post(crate::main_machine::routes::handle))
        .route("/api/main-machine/git-login/deliver", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/differences/ignore", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/differences/ask", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/main-machine/undo", axum::routing::post(crate::main_machine::routes::handle))
        .route("/api/notice-ignores", axum::routing::get(crate::notice_ignores::handle).put(crate::notice_ignores::handle))
        // Temas do app nativo (tool `theme` do MCP): só o dono, nunca repassada (o Python não tem a rota).
        .route("/api/themes", axum::routing::get(crate::themes_routes::collection).post(crate::themes_routes::collection))
        .route("/api/themes/schema", get(crate::themes_routes::schema))
        .route("/api/themes/{id}", axum::routing::get(crate::themes_routes::item).delete(crate::themes_routes::item))
        .route("/api/themes/{id}/apply", axum::routing::post(crate::themes_routes::apply))
        .route("/api/themes/{id}/export", axum::routing::post(crate::themes_routes::export))
        // Tela Status: só o dono, nunca repassada (o Python não tem a rota).
        .route("/api/status", get(crate::status::snapshot))
        .route("/api/status/events", get(crate::status::events))
        .route("/api/status/peer/{id}", get(crate::status::peer))
        .route("/api/config-sync/manifest", axum::routing::get(crate::config_sync::http::handle))
        .route("/api/config-sync/bundle", axum::routing::get(crate::config_sync::http::handle))
        .route("/api/config-sync/apply", axum::routing::any(crate::config_sync::apply_http::handle))
        .route("/api/push/expo/subscribe", axum::routing::post(crate::push_expo::subscribe))
        .route("/api/push", axum::routing::any(crate::push::http::route))
        .route("/api/push/{*path}", axum::routing::any(crate::push::http::route))
        .route("/api/push/vapid", axum::routing::any(crate::push::http::route))
        .route("/api/push/settings", axum::routing::any(crate::push::http::route))
        .route("/api/push/mute", axum::routing::any(crate::push::http::route))
        .route("/api/push/quiet-hours", axum::routing::any(crate::push::http::route))
        .route("/api/presence", get(crate::presence::route).fallback(pass_registered))
        // Mesmo caminho: o axum junta o POST à rota de cima (um repasse só, o dela).
        .route("/api/presence", axum::routing::post(crate::presence::route))
        .route("/api/presence/heartbeat", axum::routing::post(crate::presence::route).fallback(pass_registered))
        .route("/api/presence/app", axum::routing::post(crate::presence::route).fallback(pass_registered))
        .route("/api/night", get(crate::night::route).post(crate::night::route).fallback(pass_registered))
        .route("/api/night/stop", axum::routing::post(crate::night::route).fallback(pass_registered))
        .route("/api/night/reports", get(crate::night::route).post(crate::night::route).fallback(pass_registered))
        .route("/api/presence/viewing", axum::routing::post(crate::presence::route).fallback(pass_registered))
        .route("/api/jev/aux/cliproxy", get(crate::jev_aux::cliproxy).fallback(pass_any))
        .route("/api/jev/aux/models", axum::routing::post(crate::jev_aux::models).fallback(pass_any))
        .route("/api/jev/aux/uso", get(crate::jev_aux_proxy::usage_route).fallback(pass_any))
        .route("/api/voice", get(crate::voice::routes::ws).options(crate::voice::routes::preflight))
        .route("/api/voice/settings", get(crate::voice::routes::settings_route).options(crate::voice::routes::preflight))
        // Mesmo caminho: o axum junta o PUT à rota de cima (um repasse só, o dela).
        .route("/api/voice/settings", axum::routing::put(crate::voice::routes::settings_route))
        .route("/api/voice/memory", get(crate::voice::routes::memory_route).options(crate::voice::routes::preflight))
        .route("/api/voice/memory/{id}", axum::routing::delete(crate::voice::routes::memory_route).options(crate::voice::routes::preflight))
        // Grupos (`/pair`, `/group-message`, `/pair/contract`, `/pair-remote`, `/unpair-remote`).
        .merge(crate::groups::routes::router())
        .merge(crate::connect::routes::router())
        // Planos e catálogo de plugins e skills: só o dono.
        .merge(crate::plans::routes::router())
        .merge(hangar_desktop_theme::router(state.edge(), state.desktop_theme.clone()))
        // Exportar, importar e verificar atalhos: só o dono, nunca repassados (o Python não tem as rotas).
        .merge(hangar_shortcut_transfer::router(state.edge(), state.shortcut_host()))
        // Conectores: só o dono, nunca repassados (o Python não tem as rotas).
        .merge(hangar_connectors::http::router(state.edge(), state.connectors.clone()))
        // Widgets da Central (Beta): cache/TTL sob demanda, só o dono.
        .merge(crate::central::router(
            state.edge(),
            state
                .central_widgets
                .get_or_init(|| {
                    let weak = Arc::downgrade(&state);
                    let repo_paths: crate::central::RepoPathsFn = Arc::new(move || {
                        let weak = weak.clone();
                        Box::pin(async move {
                            let st = weak.upgrade()?;
                            let ctx = crate::worktree_context::load(st).await.ok()?;
                            let mut dirs: Vec<std::path::PathBuf> = Vec::new();
                            let mut push = |raw: &str| {
                                if !raw.is_empty() {
                                    dirs.push(std::path::PathBuf::from(raw));
                                }
                            };
                            for s in &ctx.sessions {
                                if let Some(p) = s.worktree_path.as_deref() { push(p); }
                                if let Some(p) = s.git_cwd.as_deref() { push(p); }
                                if let Some(p) = s.cwd.as_deref() { push(p); }
                            }
                            for cwd in &ctx.cwds {
                                push(cwd);
                            }
                            Some(dirs)
                        })
                    });
                    crate::central::CentralWidgetService::new_with_repo_paths(
                        state.hangar_dir.clone(),
                        state.accounts.env.home.clone(),
                        state.connectors.clone(),
                        repo_paths,
                    )
                })
                .clone(),
        ))
        .merge(hangar_mission::http::router(state.edge(), state.mission.clone(), state.mission_notify.clone()))
        .merge(hangar_ticket_actions::http::router(state.edge(),
            state.ticket_actions.get_or_init(|| hangar_ticket_actions::Engine::new(hangar_ticket_actions::Ledger::new(state.hangar_dir.join("ticket-actions")),
                state.mission.clone(),state.connectors.clone(),state.mission_notify.clone())).clone()))
        .merge(hangar_work_review::http::router(state.edge(), state.work_review.clone()))
        // Bancada: só o dono, nunca repassada (o Python não tem as rotas).
        .merge(hangar_bench::http::router(state.edge(), state.bench.clone()))
        // WhatsApp: só o dono, nunca na porta do convidado (o Python não tem as rotas).
        .merge(hangar_whatsapp::router(state.edge(), {
            let wa = state.whatsapp.get_or_init(|| hangar_whatsapp::WhatsApp::new(&state.accounts.env.home)).clone();
            let weak = Arc::downgrade(&state);
            wa.on_install_change(Arc::new(move || {
                if let Some(st) = weak.upgrade() {
                    crate::harness_setup::sync_optional_skills_async(&st);
                }
            }));
            wa
        }))
        // WhatsApp do agente (zap): só o dono, nunca na porta do convidado.
        .merge(hangar_zap::router(state.edge(), crate::zap_update::manager(&state)))
        .route("/api/claude/customizations", get(crate::claude_customizations::catalog_route).fallback(pass_registered))
        .route("/api/claude/commands", get(crate::commands::new_chat_route).fallback(pass_registered))
        // Senha do chaveiro: só o dono; o preflight do CORS cai no caminho sem rota.
        .route("/api/keyring/unlock", axum::routing::post(crate::keyring::unlock_route).options(pass_any))
        // Janelas flutuantes dos plugins do canal IPC: só o dono; o preflight do CORS cai no caminho sem rota.
        .route("/api/ext-floats/{op}", axum::routing::post(crate::ext_floats::route).options(pass_any))
        // Cofre de senhas: só o dono; o preflight do CORS cai no caminho sem rota.
        .merge(crate::vault::http::router(state.vault_service(), axum::routing::options(pass_any)))
        // Integrações MCP externas: catálogo, configuração, OAuth e aprovações.
        .merge(crate::integrations::http::router(state.clone()))
        // Relatório de diagnóstico: só o dono; o preflight do CORS cai no caminho sem rota.
        .route("/api/diag/report", axum::routing::post(crate::diag_report::report_route).options(pass_any))
        // Consentimento do relatório automático da atualização: só o dono, nunca repassado.
        .route("/api/auto-report", get(crate::diag_report::auto::setting).put(crate::diag_report::auto::setting))
        // Telemetria anônima: a escolha e o dono comum entre as máquinas; só o dono, nunca repassado.
        .route("/api/telemetry", get(crate::telemetry_routes::setting).put(crate::telemetry_routes::setting).post(crate::telemetry_routes::snapshot))
        .route("/api/telemetry/owner", get(crate::telemetry_routes::owner))
        // Atualização do pacote e do checkout, com a mesma decisão do dono.
        .route("/api/atualizacao", get(crate::update::http::status).fallback(pass_registered))
        .route("/api/atualizacao/iniciar", axum::routing::post(crate::update::http::start).fallback(pass_registered))
        .route("/api/atualizacao/reiniciar", axum::routing::post(crate::update::http::restart).fallback(pass_registered))
        .route("/api/atualizacao/dev-mode", axum::routing::post(crate::update::http::switch_dev_mode).fallback(pass_registered))
        // Aviso importante aceito na tela: só do dono, em todo modo, nunca repassado.
        .route("/api/update/accept", axum::routing::post(crate::update::http::accept))
        // Canal de testes: canal publicado no pacote ou branch do checkout.
        .route("/api/update-channel", axum::routing::any(crate::update::git_engine::http::channel))
        .fallback(without_route)
        .with_state(state.clone())
        .merge(owner_share_router(&state, pair))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::main_machine::routes::notice_writes))
        .layer(axum::middleware::from_fn(request_auth))
        .layer(axum::middleware::from_fn_with_state(state.clone(),crate::engines::cors_layer))
}

/// A ponte do plugin do Claude (`plugin::routes`) é do Rust inteira; a interface dos mods também.
fn plugin_routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        // Outro método nestas seis leva a recusa do caminho sem rota.
        .route("/api/plugin/press-start", axum::routing::post(crate::mods::bridge::press_start).fallback(pass_any))
        .route("/api/plugin/opened", axum::routing::post(crate::mods::bridge::opened).fallback(pass_any))
        .route("/api/plugin/ui", axum::routing::post(crate::mods::bridge::ui).fallback(pass_any))
        .route("/api/plugin/toast", axum::routing::post(crate::mods::bridge::toast).fallback(pass_any))
        .route("/api/plugin/pressed", axum::routing::post(crate::mods::bridge::pressed).fallback(pass_any))
        .route("/api/plugin/copied", axum::routing::post(crate::mods::bridge::copied).fallback(pass_any))
        .route("/api/plugin/focus-target", axum::routing::post(crate::mods::bridge::focus_target).fallback(pass_registered))
        .route("/api/plugin/focused", axum::routing::post(crate::mods::bridge::focused).fallback(pass_registered))
        .route("/api/plugin/scroll", axum::routing::post(crate::mods::bridge::scroll).fallback(pass_registered))
        // O proxy do auxiliar do Jev: senha própria, nunca o token do dono. Mora aqui para valer também na
        // ponte de 127.0.0.1 quando a porta pública escuta só num IP da rede.
        .route("/api/jev/aux/proxy/chat/completions", axum::routing::post(crate::jev_aux_proxy::proxy))
        .merge(crate::plugin::routes::router(state.plugin_route_state()))
}

fn plugin_router(state: Arc<AppState>) -> Router {
    // A ponte local não expõe o restante da API nem dá acesso às rotas privadas.
    plugin_routes(&state).fallback(|| async { StatusCode::NOT_FOUND })
        .layer(axum::middleware::from_fn(request_auth))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::startup::guard))
        .with_state(state)
}

async fn health(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let mut body = serde_json::json!({"ok": true, "version": env!("CARGO_PKG_VERSION"),
        "protocol": crate::INTERNAL_PROTOCOL,
        // A prova de vida do atualizador (`update::HttpHealth`): pid novo = processo novo.
        "pid": std::process::id(),
        "guest_port_bound": st.guest_bound.load(Ordering::Relaxed)});
    // Versão e commit do pacote de onde este processo subiu; ausentes no modo desenvolvedor.
    if let Some(package) = crate::update::running_package() {
        body["package_version"] = package.version.clone().into();
        body["package_commit"] = package.commit.clone().into();
    }
    let mut resp = ([(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response();
    cors(&headers, resp.headers_mut());
    resp
}

/// `GET /api/client-api`: só o dono.
async fn client_api(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let mut resp = if owner { client_api_reply() } else { crate::share_reach::unauthorized(&st, &fwd.client_ip).await };
    cors(req.headers(), resp.headers_mut());
    resp
}

pub(crate) fn client_api_reply() -> Response {
    ([(header::CONTENT_TYPE, "application/json")], serde_json::json!({"api": hangar_api::CLIENT_API}).to_string()).into_response()
}

use hangar_core::edge::RequestAuth;

async fn workflows(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Some(response) = hangar_core::http_cors::preflight(req.method(), req.headers()) {
        return response;
    }
    let method = req.method().clone();
    let headers = req.headers().clone();
    let mut response = workflows_reply(&st, peer, req).await;
    hangar_core::http_cors::apply(&headers, &mut response);
    hangar_core::http_route_response::suppress_head(&method, &mut response);
    st.diag.report_response("rust.workflows_failed", "", &response, "a leitura do workflow falhou");
    response
}

async fn workflows_reply(st: &AppState, peer: SocketAddr, req: Request) -> Response {
    use hangar_core::http::{detail, json_response};
    use serde_json::json;

    let path = percent_encoding::percent_decode_str(req.uri().path()).decode_utf8_lossy();
    let decision = hangar_core::http_contract::resolve(hangar_workflows::ROUTES, req.method().as_str(), &path);
    let (_, https) = st.cfg.trusted.resolve(peer.ip(), req.headers());
    if let Some(response) = hangar_core::http_route_response::response(
        &decision, req.method(), req.uri(), req.headers(), https, &st.cfg.listen.to_string(),
    ) {
        return response;
    }
    match crate::share::caller::caller(&req) {
        Some(Caller::Guest(grant)) => {
            if !crate::share::caller::guest_allowed(req.method(), req.uri().path(), grant) {
                return detail(StatusCode::FORBIDDEN, "erro_fora_do_convite", "fora da sessão compartilhada", json!({}));
            }
        }
        _ => if let Err(response) = owner_gate(st, peer, &req).await { return response; },
    }
    let parts = path.split('/').collect::<Vec<_>>();
    let name = parts[3];
    let missing = || detail(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "session or transcript not found", json!({}));
    let info = match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.info(name)).await {
        Ok(Ok(Some(info))) => info,
        Ok(Ok(None)) => return missing(),
        Ok(Err(error)) => return detail(StatusCode::SERVICE_UNAVAILABLE, error.0, "a descoberta da sessão falhou", json!({})),
        Err(_) => return detail(StatusCode::SERVICE_UNAVAILABLE, "locate_timeout", "a lista de sessões não respondeu a tempo", json!({})),
    };
    let Some(transcript) = info.jsonl.filter(|path| !path.as_os_str().is_empty()) else { return missing() };
    let run_id = parts.get(5).map(|part| (*part).to_owned());
    let agent_id = parts.get(7).map(|part| (*part).to_owned());
    let missing_code = if agent_id.is_some() { "erro_agente_inexistente" } else { "erro_workflow_inexistente" };
    let missing_message = if agent_id.is_some() { "agent not found" } else { "workflow run not found" };
    match tokio::task::spawn_blocking(move || {
        match (run_id, agent_id) {
            (Some(run), Some(agent)) => hangar_workflows::get_agent(&transcript, &run, &agent),
            (Some(run), None) => hangar_workflows::get_workflow(&transcript, &run),
            _ => hangar_workflows::list_workflows(&transcript).map(Some),
        }
    }).await {
        Ok(Ok(Some(value))) => json_response(StatusCode::OK, value),
        Ok(Ok(None)) => detail(StatusCode::NOT_FOUND, missing_code, missing_message, json!({})),
        _ => hangar_core::http_cors::internal_error(),
    }
}

async fn request_auth(mut req: Request, next: axum::middleware::Next) -> Response {
    // O porteiro externo e o roteador interno compartilham a mesma admissão.
    if req.extensions().get::<RequestAuth>().is_none() {
        req.extensions_mut().insert(RequestAuth::default());
        req.extensions_mut().insert(NotOwner::default());
    }
    // Cliente nenhum escolhe uma admissão anterior.
    req.headers_mut().remove("x-hangar-auth-receipt");
    next.run(req).await
}

/// Um handler já decidiu, por `gate` ou `who`, que quem pede não é o dono: o `pass` não leva o pedido ao Python.
#[derive(Clone, Default)]
pub(crate) struct NotOwner(Arc<std::sync::atomic::AtomicBool>);

impl NotOwner {
    /// Algum handler deste pedido viu que quem pede não é o dono.
    pub(crate) fn seen(&self) -> bool { self.0.load(Ordering::Relaxed) }

    #[cfg(test)]
    pub(crate) fn seen_for_test() -> Self { Self(Arc::new(std::sync::atomic::AtomicBool::new(true))) }
}

pub(crate) fn gate(st: &AppState, peer: SocketAddr, req: &Request)
    -> impl std::future::Future<Output = Result<(Forward, bool), auth::AuthError>> + Send + use<> {
    let admission = hangar_core::edge::gate(&st.cfg.trusted, &st.auth, peer, req);
    let marker = req.extensions().get::<NotOwner>().cloned();
    async move {
        let (forward, owner) = admission.await?;
        if !owner && let Some(NotOwner(flag)) = marker { flag.store(true, Ordering::Relaxed); }
        Ok((forward, owner))
    }
}

/// A recusa de quem um handler já viu que não é o dono: o `require_auth` do Python, aqui (401 contado,
/// 429, 503), e 403 ao convidado com login, que não perde o login por isso. `None` = o `require_auth`
/// aceitaria (servidor sem senha), e o pedido segue.
// O pedido é lido antes da espera: `&Request` atravessando um `await` tira o `Send` de todo handler.
fn not_owner_refusal<'a>(st: &'a AppState, req: &Request, fwd: &Forward)
    -> impl std::future::Future<Output = Option<Response>> + Send + use<'a> {
    let marked = req.extensions().get::<NotOwner>().is_some_and(|NotOwner(flag)| flag.load(Ordering::Relaxed));
    // O preflight não leva credencial: segue como antes.
    let skip = !marked || fwd.guest.is_some() || req.method() == Method::OPTIONS;
    let guest = matches!(crate::share::caller::caller(req), Some(Caller::Guest(_)));
    let token = auth::presented_token(req.headers(), req.uri().query(), req.method(), fwd.https);
    let (headers, origin) = (req.headers().clone(), fwd.client_ip.clone());
    async move {
        if skip { return None; }
        let mut response = if guest {
            crate::login_guests::gate::refused()
        } else {
            hangar_core::edge::require_auth(&st.auth, origin, token).await.err()?
        };
        cors(&headers, response.headers_mut());
        Some(response)
    }
}

pub(crate) fn owner_gate(st: &AppState, peer: SocketAddr, req: &Request)
    -> impl std::future::Future<Output = Result<Forward, Response>> + Send + use<> {
    hangar_core::edge::owner_gate(&st.cfg.trusted, &st.auth, peer, req)
}

/// Quem não pode pedir uma rota que o Python não tem mais: a recusa sai daqui, contando a falha de
/// token, porque o 404 do Python responderia antes de autenticar.
pub(crate) async fn refuse_without_python(st: &AppState, peer: SocketAddr, req: Request, who: Option<&Caller>) -> Response {
    let headers = req.headers().clone();
    // Convidado já decidido por um porteiro não errou token: recusar sem contar falha.
    let guest = matches!(who.or(crate::share::caller::caller(&req)), Some(Caller::Guest(_)));
    let mut response = match guest {
        true => hangar_core::http::detail(StatusCode::FORBIDDEN, "erro_fora_do_convite",
            "fora da sessão compartilhada", serde_json::json!({})),
        false => match owner_gate(st, peer, &req).await {
            Err(response) => response,
            Ok(fwd) => return pass(st, req, &fwd).await,
        },
    };
    cors(&headers, response.headers_mut());
    response
}

/// `GET peer-address` saiu: quem alcança a sessão leva o 404 de rota inexistente, o resto a recusa de sempre.
async fn peer_address_gone(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (_, caller) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return auth::unavailable(e) };
    let reaches = crate::session_write::session_name(req.uri().path()).is_some_and(|n| caller.as_ref().is_some_and(|c| c.can(&n, req.method())));
    if !reaches { return crate::session_write::stranger(&st, peer, req, caller.as_ref()).await; }
    not_found(req.headers())
}

pub(crate) fn who(st: &AppState, peer: SocketAddr, req: &Request)
    -> impl std::future::Future<Output = Result<(Forward, Option<Caller>), auth::AuthError>> + Send + use<> {
    let resolved = hangar_core::edge::who(&st.cfg.trusted, &st.auth, peer, req);
    // Na 8766 quem não tem convidado decidido já recebe o 404 do `pass`.
    let marker = req.extensions().get::<NotOwner>().cloned().filter(|_| !on_guest_port(req));
    async move {
        let (forward, caller) = resolved.await?;
        if caller.is_none() && let Some(NotOwner(flag)) = marker { flag.store(true, Ordering::Relaxed); }
        Ok((forward, caller))
    }
}

pub(crate) fn forward_for(st: &AppState, peer: SocketAddr, req: &Request) -> Forward {
    hangar_core::edge::forward_for(&st.cfg.trusted, peer, req)
}

pub(crate) use hangar_core::edge::on_guest_port;

pub(crate) use hangar_core::http::{cors, gzip_with_minimum, maybe_gzip, maybe_gzip_async, not_found};

/// JSON comprimido para quem aceita.
pub(crate) async fn json_compressed(headers: &HeaderMap, body: Vec<u8>) -> Response {
    let mut resp = Response::new(Body::empty());
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let body = maybe_gzip_async(headers, resp.headers_mut(), body).await;
    *resp.body_mut() = Body::from(body);
    cors(headers, resp.headers_mut());
    resp
}

/// Chegou pela entrada do Connect: o `ConnectConn` só existe nesse listener.
pub(crate) fn on_connect_port(req: &Request) -> bool {
    req.extensions().get::<ConnectInfo<crate::connect::gate::ConnectConn>>().is_some()
}


pub(crate) async fn pass(st: &AppState, req: Request, fwd: &Forward) -> Response {
    if !on_guest_port(&req) && let Some(response) = not_owner_refusal(st, &req, fwd).await { return response; }
    without_python(st, req, fwd).await
}

/// Caminho sem handler e sem Python: o dono leva 404, quem não é o dono a recusa de sempre (401
/// contado, 429, 403 do convidado com login), e o convidado de convite o 404 que o Python dava.
async fn without_python(st: &AppState, req: Request, fwd: &Forward) -> Response {
    let headers = req.headers().clone();
    let guest = fwd.guest.is_some() || on_guest_port(&req);
    let login = req.extensions().get::<crate::login_guests::gate::Login>().is_some()
        || matches!(crate::share::caller::caller(&req), Some(Caller::Guest(_)));
    let token = auth::presented_token(req.headers(), req.uri().query(), req.method(), fwd.https);
    let mut response = if guest {
        not_found(&headers)
    } else if login {
        crate::login_guests::gate::refused()
    } else {
        match hangar_core::edge::require_auth(&st.auth, fwd.client_ip.clone(), token).await {
            Ok(()) => not_found(&headers),
            Err(refusal) => refusal,
        }
    };
    crate::http_cors::apply(&headers, &mut response);
    response
}

// O porteiro concede os catálogos globais só a convite, nunca a um par de leitura.
fn invited_engine_catalog(caller: &Option<Caller>, req: &Request) -> bool {
    on_guest_port(req) && req.method() == Method::GET
        && matches!(req.uri().path(), "/api/engines" | "/api/model-options")
        && matches!(caller, Some(Caller::Guest(grant)) if grant.invite)
}

fn login_catalog_read(req: &Request) -> bool {
    req.extensions().get::<crate::login_guests::gate::Login>().is_some()
        && req.method() == Method::GET
        && matches!(req.uri().path(), "/api/engines" | "/api/providers" | "/api/model-options")
}

/// Caminho que não é da API nem das páginas do servidor: o `/` de um navegador, um favorito da tela antiga.
pub(crate) fn outside_api(path: &str) -> bool {
    let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    let path = decoded.as_ref();
    !["/api", "/internal", "/__hangar_server", "/mcp", "/convite", "/par", "/docs", "/redoc", "/openapi.json"].iter()
        .any(|p| path == *p || path.strip_prefix(p).is_some_and(|rest| rest.starts_with('/')))
}

/// O navegador que instalou a página antiga só a larga com um worker novo: 404 em `/sw.js` mantém o registrado.
/// Sem o `#`, a navegação recarrega a página em vez de só trocar a âncora.
const RETIRED_WORKER: &str = "addEventListener('install', () => skipWaiting());
addEventListener('activate', event => event.waitUntil((async () => {
  for (const key of await caches.keys()) await caches.delete(key);
  await registration.unregister();
  for (const page of await clients.matchAll({ type: 'window' })) page.navigate(page.url.split('#')[0]).catch(() => {});
})()));
";

/// Fora da API o 404 sai antes da conferência da senha, que contaria a visita do navegador como tentativa errada.
async fn without_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if !outside_api(req.uri().path()) { return pass_any(State(st), ConnectInfo(peer), req).await; }
    if let Some(response) = crate::share::gate::preflight(&req) { return response; }
    const GONE: &str = "O Hangar não tem mais tela no navegador: use o app do computador ou do celular.";
    let read = matches!(*req.method(), Method::GET | Method::HEAD);
    let mut response = match req.uri().path() {
        // O Atualizar do checkout, inclusive o de versões antigas, só aceita o servidor novo com 2xx em `/`.
        "/" if read => GONE.into_response(),
        "/sw.js" if read => ([(header::CONTENT_TYPE, "text/javascript"), (header::CACHE_CONTROL, "no-cache")], RETIRED_WORKER).into_response(),
        _ => crate::session_write::detail(StatusCode::NOT_FOUND, "web_ui_removed", GONE, serde_json::json!({})),
    };
    cors(req.headers(), response.headers_mut());
    response
}

pub(crate) async fn pass_any(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    dispatch(st, peer, req, false).await
}

/// Outro método numa rota que o Rust registrou: o Python não tem mais esse caminho.
pub(crate) async fn pass_registered(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    dispatch(st, peer, req, true).await
}

async fn dispatch(st: Arc<AppState>, peer: SocketAddr, mut req: Request, registered: bool) -> Response {
    if crate::diag::owns_path(req.uri().path()) {
        return crate::diag::route(st, peer, req).await;
    }
    if crate::speech::http::matches(req.method(), req.uri().path()) {
        return crate::speech::http::public(st, peer, req).await;
    }
    if crate::auxiliary::owns_path(req.uri().path()) {
        return crate::auxiliary::handle(State(st), ConnectInfo(peer), req).await;
    }
    let decoded_path=percent_encoding::percent_decode_str(req.uri().path()).decode_utf8_lossy();
    // `%2F` ou `//` escapam do roteador: os atalhos continuam do Rust, nunca do Python.
    if hangar_shortcut_transfer::owns_path(req.uri().path()) {
        return hangar_shortcut_transfer::handle(st.edge(),st.shortcut_host(),Some(peer),req).await;
    }
    if crate::worktree_fetch::owns(&decoded_path) {
        return crate::worktree_fetch::route(st,peer,req).await;
    }
    if crate::harness_setup::http::matches(&decoded_path) {
        return crate::harness_setup::routing::handle(st, peer, req).await;
    }
    if crate::config_sync::runtime_http::owns_path(req.uri().path()) {
        return crate::config_sync::runtime_http::handle(State(st),ConnectInfo(peer),req).await;
    }
    if crate::update::git_engine::http::owns_channel_path(&decoded_path)||crate::update::git_engine::http::owns_update_path(&decoded_path){
        return crate::update::git_engine::http::channel(State(st),ConnectInfo(peer),req).await;
    }
    if crate::machine_peers::owns_http_path(&decoded_path){
        return crate::machine_peers::handle(State(st),ConnectInfo(peer),req).await;
    }
    if crate::push::http::owns_path(req.uri().path()) {
        return crate::push::http::route(State(st),ConnectInfo(peer),req).await;
    }
    if crate::loops::http::owns_path(req.uri().path()) {
        return crate::loops::http::route(State(st),ConnectInfo(peer),req).await;
    }
    if crate::login_guests::owns_path(req.uri().path()) {
        return crate::login_guests::route(State(st),ConnectInfo(peer),req).await;
    }
    if crate::dictation::http::matches(req.method(), req.uri().path()) {
        return crate::dictation::http::public(st, peer, req).await;
    }
    if crate::provider_models::inbox_http_request(req.method(), req.uri().path(), req.headers()) {
        return crate::session_write::json_response(StatusCode::NOT_FOUND, serde_json::json!({"detail":"Not Found"}));
    }
    if let Some(mut response) = crate::provider_info::wrong_method(req.method(), req.uri().path(), req.uri().query()) {
        cors(req.headers(), response.headers_mut());
        return response;
    }
    if crate::engines::model_http::candidate(req.method(),req.uri().path()) {
        if !on_guest_port(&req) && req.extensions().get::<crate::login_guests::gate::Login>().is_none() {
            if let Err(mut response) = owner_gate(&st, peer, &req).await {
                crate::http_cors::apply(req.headers(), &mut response);
                return response;
            }
        }
        let (forward,caller)=match who(&st,peer,&req).await {Ok(value)=>value, Err(e)=>return crate::auth::unavailable(e)};
        let session_read = req.extensions().get::<SessionPath>().is_some_and(|path|
            caller.as_ref().is_some_and(|who| who.can(&path.session, req.method())));
        let catalog_read = invited_engine_catalog(&caller, &req) || login_catalog_read(&req);
        if !matches!(caller,Some(Caller::Owner)) && !session_read && !catalog_read {
            return if caller.is_some() {StatusCode::FORBIDDEN.into_response()} else {crate::share_reach::unauthorized(&st,&forward.client_ip).await};
        }
        let (method,path,query)=(req.method().clone(),req.uri().path().to_owned(),req.uri().query().map(str::to_owned));
        if let Some(mut response)=crate::engines::model_http::response(&st,&method,&path,query.as_deref()).await {
            crate::http_cors::apply(req.headers(),&mut response);return response;
        }
    }
    let models = crate::provider_models::matches(req.method(), req.uri().path())
        || crate::provider_models::catalog_request(req.method(), req.uri().path(), req.uri().query());
    let orchestration = crate::orchestration::matches(req.method(), req.uri().path());
    let sync = crate::omp_sync::matches(req.method(), req.uri().path());
    let engines = crate::engines::matches(req.method(), req.uri().path());
    if engines && !on_guest_port(&req) && !login_catalog_read(&req) {
        if let Err(mut response) = owner_gate(&st, peer, &req).await {
            crate::http_cors::apply(req.headers(), &mut response);
            return response;
        }
    }
    if models || orchestration || sync || engines {
        let (forward, caller) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
        let allowed = matches!(&caller, Some(Caller::Owner))
            || ((engines || models) && login_catalog_read(&req))
            || (engines && invited_engine_catalog(&caller, &req))
            || (models && req.extensions().get::<SessionPath>()
            .is_some_and(|path| caller.as_ref().is_some_and(|who| who.can(&path.session, req.method()))));
        if !allowed {
            return if caller.is_some() { StatusCode::FORBIDDEN.into_response() }
                else { crate::share_reach::unauthorized(&st, &forward.client_ip).await };
        }
        req.extensions_mut().insert(ConnectInfo(peer));
        let headers = req.headers().clone();
        let mut response = if engines { crate::engines::serve(&st, req).await }
            else if models { crate::provider_models::serve(&st, req).await }
            else if orchestration { crate::orchestration::serve(&st, req).await }
            else if let Some(service) = st.omp_sync.get() { crate::omp_sync::serve(&st, service, req).await }
            else { crate::session_write::json_response(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"code":"omp_sync_unavailable"})) };
        if engines { crate::http_cors::apply(&headers, &mut response); }
        else { cors(&headers, response.headers_mut()); }
        return response;
    }
    // Anexos e contas do dono são do Rust; o anexo também do convidado da sessão (o porteiro já
    // limitou ao nível: par só baixa um arquivo).
    let uploads = crate::uploads::http::matches(req.method(), req.uri().path());
    // Valores próprios: um `&Request` vivo através de `await` tira o `Send` do handler.
    let (session, method) = (req.extensions().get::<SessionPath>().map(|p| p.session.clone()), req.method().clone());
    let session_ok = |who: &Option<Caller>| who.as_ref().is_some_and(|c| session.as_ref().is_some_and(|s| c.can(s, &method)));
    let caller = if uploads || crate::accounts::http::matches(req.method(), req.uri().path()) {
        match who(&st, peer, &req).await { Ok((_, caller)) => caller, Err(e) => return crate::auth::unavailable(e) }
    } else { None };
    if matches!(&caller, Some(Caller::Owner)) || (uploads && session_ok(&caller)) {
        // A borda dá o teto do vídeo antes de saber quem pede; ele é só do dono.
        let req = if uploads && !matches!(&caller, Some(Caller::Owner)) {
            let cap = crate::http_body_limit::MAX_BYTES;
            if crate::http_body_limit::precheck_with_limit(req.headers(), cap).is_some() { return declared_too_large(req, cap); }
            capped(req, cap)
        } else { req };
        let upload_epoch = crate::telemetry_hooks::upload_epoch(&st, &req, caller.as_ref());
        let headers = req.headers().clone();
        let path = req.uri().path().to_owned();
        let mut response = if uploads {
            crate::uploads::http::public(st.clone(), req).await
        } else {
            crate::accounts::http::public(st.clone(), req).await
        };
        // Sem o Python nessas rotas, a falha só chega ao diário exportável por aqui.
        if uploads {
            crate::telemetry_hooks::count_upload(&st, upload_epoch, response.status());
            let session = crate::uploads::http::tail(&path).map_or("", |(name, _)| name);
            st.diag.report_response("rust.uploads_failed", session, &response, "a operação de anexo falhou");
        } else {
            let scope = crate::accounts::http::journal_scope(&path);
            st.diag.report_response("rust.accounts_failed", &scope, &response, "a operação de conta falhou");
        }
        cors(&headers, response.headers_mut());
        return response;
    }
    if crate::share_reach::matches(req.method(), req.uri().path()) && !on_guest_port(&req) {
        let (forward, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
        let headers = req.headers().clone();
        let mut response = if owner {
            crate::share_reach::public(st, req).await
        } else {
            crate::share_reach::unauthorized(&st, &forward.client_ip).await
        };
        cors(&headers, response.headers_mut());
        return response;
    }
    if crate::session_open::baton::matches(req.uri().path()) {
        return crate::session_open::baton::serve(State(st), ConnectInfo(peer), req).await;
    }
    if crate::worktree_routes::matches(req.method(), req.uri().path()) {
        return crate::worktree_routes::route(st, peer, req).await;
    }
    if crate::reviews::matches(req.method(), req.uri().path()) {
        return crate::reviews::route(st, peer, req).await;
    }
    if crate::dream::routes::matches(req.method(), req.uri().path()) {
        return crate::dream::routes::route(st.memory_state(), peer, req).await;
    }
    if crate::computer_control::matches(req.method(), req.uri().path()) {
        return crate::computer_control::route(st, peer, req).await;
    }
    if crate::workspace_routes::matches(req.method(), req.uri().path()) {
        return crate::workspace_routes::public(st, peer, req).await;
    }
    if crate::projects_routes::matches(req.uri().path()) {
        return crate::projects_routes::public(st, peer, req).await;
    }
    if crate::shortcuts::http::matches(req.uri().path()) {
        return crate::shortcuts::http::public(st, peer, req).await;
    }
    if crate::costs_routes::usage_path(req.uri().path()) {
        return crate::costs_routes::usage(State(st), ConnectInfo(peer), req).await;
    }
    if !registered {
        let fwd = forward_for(&st, peer, &req);
        return pass(&st, req, &fwd).await;
    }
    // Na 8766 o porteiro já admitiu o convidado: o método que a rota não tem é recusa, nunca repasse assinado.
    if on_guest_port(&req) { return refuse_without_python(&st, peer, req, None).await; }
    // Sem rota no Python: `who` marca o estranho, que o `pass` recusa (401 contado), e o convidado com login
    // leva o 403 dele, em vez do 404/405 cru de lá.
    let (fwd, _) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if req.extensions().get::<crate::login_guests::gate::Login>().is_some() {
        let mut response = crate::login_guests::gate::refused();
        cors(req.headers(), response.headers_mut());
        return response;
    }
    pass(&st, req, &fwd).await
}

/// Id de correlação do diário: cabeçalho x-hangar-req; o EventSource só manda ?diag_req.
pub(crate) fn diag_req(req: &Request) -> String {
    let h: String = req
        .headers()
        .get("x-hangar-req")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .chars()
        .take(32)
        .collect();
    if !h.is_empty() {
        return h;
    }
    auth::query_param(req.uri().query(), "diag_req")
        .filter(|c| (1..=32).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        .unwrap_or_default()
}

fn native_history_limit(raw: &str) -> Result<Option<usize>, ()> {
    let raw = raw.trim();
    let (negative, unsigned) = if let Some(rest) = raw.strip_prefix('-') { (true, rest) }
        else { (false, raw.strip_prefix('+').unwrap_or(raw)) };
    let integer = match unsigned.split_once('.') {
        Some((integer, fraction)) if !fraction.is_empty() && fraction.bytes().all(|byte| byte == b'0') => integer,
        Some(_) => return Err(()),
        None => unsigned,
    };
    let mut digit = false;
    for byte in integer.bytes() {
        if byte.is_ascii_digit() { digit = true; }
        else if byte == b'_' && digit { digit = false; }
        else { return Err(()); }
    }
    if !digit { return Err(()); }
    if negative { return Ok(None); }
    // Limite maior que o arquivo equivale ao histórico inteiro, inclusive além do usize.
    Ok(integer.replace('_', "").parse::<usize>().ok().filter(|limit| *limit > 0))
}

fn invalid_history_limit(raw: String, headers: &axum::http::HeaderMap) -> Response {
    invalid_query_param("limit", raw, headers)
}

fn invalid_query_param(param: &str, raw: String, headers: &axum::http::HeaderMap) -> Response {
    let mut response = crate::session_write::json_response(StatusCode::UNPROCESSABLE_ENTITY, serde_json::json!({"detail":[{
        "type":"int_parsing","loc":["query",param],"msg":"Input should be a valid integer, unable to parse string as an integer","input":raw
    }]}));
    cors(headers, response.headers_mut());
    response
}

pub(crate) async fn history(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    path: Result<Path<String>, PathRejection>,
    req: Request,
) -> Response {
    let (fwd, who) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let name = match path {
        Ok(Path(n)) if req.method() == Method::GET && who.as_ref().is_some_and(|c| c.can(&n, req.method())) => n,
        _ => return pass(&st, req, &fwd).await,
    };
    let limit = match auth::query_param(req.uri().query(), "limit") {
        None => None,
        Some(v) => match v.parse::<i64>() {
            // Como o Python: `limit <= 0` é o histórico inteiro (api.py:2918), nunca um 400.
            Ok(n) if n > 0 => usize::try_from(n).ok(),
            Ok(_) => None,
            // O resto segue a leitura de inteiro do FastAPI, com o 422 dele antes de procurar a sessão.
            Err(_) => match native_history_limit(&v) { Ok(limit) => limit, Err(()) => return invalid_history_limit(v, req.headers()) },
        },
    };
    // Página anterior a um evento: o celular sobe a conversa aos poucos, sem baixar o transcript inteiro.
    let cut = HistoryCut::from_query(req.uri().query());
    let read_limit = if cut == HistoryCut::Tail { limit } else { None };
    // A página antiga já tem a forma resumida dela.
    let lite = cut == HistoryCut::Tail && auth::query_param(req.uri().query(), "lite").as_deref() == Some("1");
    let Ok(info) = st.info(&name).await else {
        return route_failed(&st, req.headers(), "rust.history_failed", &name, "internal_info", INFO_REASON);
    };
    let missing = |headers: &HeaderMap| {
        let mut response = hangar_core::http::detail(StatusCode::NOT_FOUND, "erro_sessao_inexistente",
            "session or transcript not found", serde_json::json!({}));
        cors(headers, response.headers_mut());
        response
    };
    let Some(info) = info else { return missing(req.headers()) };
    // Antes de qualquer repasse: sessão em erro ainda sem transcript também é reaberta,
    // salvo quando o chamador pede leitura silenciosa (`no_reopen=1`, ex.: MCP `session_read`).
    let no_reopen = auth::query_param(req.uri().query(), "no_reopen")
        .is_some_and(|v| matches!(v.as_str(), "1" | "true"));
    if !no_reopen {
        st.request_reopen(&name);
    }
    if Binding::awaits_transcript(&info) {
        let home = st.state.runtime.get().map(|runtime| runtime.codex_environment().home);
        let log_name = name.clone();
        let conversation = info.session_key.clone();
        let events = match tokio::task::spawn_blocking(move || history_without_jsonl(home.as_deref(), &log_name, &info, read_limit)).await {
            Ok(Ok(events)) => events,
            Ok(Err(e)) => {
                tracing::warn!(session = %name, kind = ?e.kind(), "history sem jsonl no Rust falhou");
                return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_io", "a leitura do histórico falhou");
            }
            Err(e) => {
                tracing::warn!(session = %name, panic = e.is_panic(), cancelled = e.is_cancelled(), "history sem jsonl no Rust caiu");
                return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_panic", "a leitura do histórico caiu no servidor");
            }
        };
        let Some(events) = cut.apply(events, limit, 0) else { return history_cursor_missing(req.headers()) };
        let mut response = crate::session_write::json_response(StatusCode::OK, serde_json::json!(wire_page(events, Some(&conversation), lite)));
        cors(req.headers(), response.headers_mut());
        if let Some(mark) = cut.mark() { mark_history(req.headers(), response.headers_mut(), HISTORY_PAGE_HEADER, HeaderValue::from_static(mark)); }
        return response;
    }
    if info.jsonl.as_ref().is_none_or(|path| path.as_os_str().is_empty()) { return missing(req.headers()) }
    // Provedor que o Rust não conhece: o Python lia com o leitor do Claude.
    let claude = || InternalInfo { provider: "claude".into(), ..info.clone() }.history_request(read_limit);
    let Some(mut hreq) = info.history_request(read_limit).or_else(claude) else { return missing(req.headers()) };
    // Com o chat ao vivo aberto, vale o transcript que o hub já confirmou: uma leitura solta da
    // descoberta não pode mostrar outra conversa que a do canal ao vivo.
    let fresh = Binding::from_info(&info);
    let mut key = fresh.as_ref().map(|b| b.key.clone());
    if let Some(bound) = st.side.hubs.bound(&name).filter(|b| fresh.as_ref().is_some_and(|f| !b.changes_at_once(f))) {
        hreq.jsonl = bound.jsonl;
        key = Some(bound.key);
    }
    tracing::debug!(session = %name, req = %diag_req(&req), "history");
    let inm = req.headers().get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let log_name = name.clone();
    // Conversa que veio de outro agente: o divisor marca onde o destino assumiu.
    let handoff_home = history_handoff_home(
        hreq.provider,
        st.state.runtime.get().map(|runtime| runtime.codex_environment().home),
    );
    let mark = cut.mark();
    let conversation = key.clone();
    // `None` = o evento do cursor não está no histórico.
    let done = tokio::task::spawn_blocking(move || -> std::io::Result<Option<(Option<String>, Option<Vec<u8>>, Option<u64>)>> {
        // A página depende do cursor, que o ETag não cobre.
        let etag = if cut == HistoryCut::Tail { history_etag(&hreq).map(|etag| if lite { lite_etag(&etag) } else { etag }) } else { None };
        if etag.is_some() && etag == inm {
            return Ok(Some((etag, None, None)));
        }
        let skipped = SKIPPED_LINES.load(Ordering::Relaxed);
        // Já vem com o corte `evs[-limit:]` da rota (Task 9).
        let mut composed_info = info.clone(); composed_info.jsonl = Some(hreq.jsonl.clone());
        let composed = handoff_home.as_ref().map(|home|crate::speech::history::transfer_history::published_history(home,&log_name,&composed_info,hreq.limit.unwrap_or(usize::MAX))).transpose()?.flatten();
        if composed.is_none() && cut != HistoryCut::Tail {
            let page = crate::transcript::history::read_page(&hreq, limit, |mut events, trusted| {
                let newest = events.len() - trusted;
                if let Some(home) = &handoff_home {
                    crate::speech::history::transfer_history::insert_handoff_divider(home, &log_name, &hreq.jsonl, &mut events);
                }
                // O divisor entra antes: a posição confiável se conta do fim.
                let trusted = if trusted == 0 { 0 } else { events.len() - newest };
                cut.apply(events, limit, trusted)
            })?;
            tail::log_skipped(&log_name, skipped);
            return page.map(|page| Ok((None, Some(serde_json::to_vec(&crate::transcript::wire::clip_page(page, conversation.as_deref()))?), None))).transpose();
        }
        let was_composed = composed.is_some();
        // Conversa montada de mais de uma fonte não tem posição única no arquivo que o chat ao vivo lê.
        let (mut evs, mut resume_at) = match composed { Some(events)=>(events, None), None=>merged_history_resumable(&hreq)? };
        let mut etag = etag;
        // O ETag não cobre o registro da troca: lido antes de a troca concluir, a resposta não vira cache.
        if let Some(home) = &handoff_home && !was_composed && !crate::speech::history::transfer_history::insert_handoff_divider(home, &log_name, &hreq.jsonl, &mut evs) {
            (etag, resume_at) = (None, None);
        }
        tail::log_skipped(&log_name, skipped);
        let Some(evs) = cut.apply(evs, limit, 0) else { return Ok(None) };
        Ok(Some((etag, Some(serde_json::to_vec(&wire_page(evs, conversation.as_deref(), lite))?), resume_at)))
    })
    .await;
    let (etag, body, resume_at) = match done {
        Ok(Ok(Some(v))) => v,
        Ok(Ok(None)) => return history_cursor_missing(req.headers()),
        Ok(Err(e)) => {
            tracing::warn!(session = %name, kind = ?e.kind(), "history no Rust falhou");
            return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_io", "a leitura do histórico falhou");
        }
        Err(e) => {
            // Sem `{e}`: a mensagem do pânico pode citar texto da conversa.
            tracing::warn!(session = %name, panic = e.is_panic(), cancelled = e.is_cancelled(), "history no Rust caiu");
            return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_panic", "a leitura do histórico caiu no servidor");
        }
    };
    let mut resp = match body {
        None => StatusCode::NOT_MODIFIED.into_response(),
        Some(body) => {
            let mut r = Response::new(Body::empty());
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let body = maybe_gzip_async(req.headers(), r.headers_mut(), body).await;
            *r.body_mut() = Body::from(body);
            r
        }
    };
    if let Some(v) = etag.and_then(|e| HeaderValue::from_str(&e).ok()) {
        resp.headers_mut().insert(header::ETAG, v);
    }
    cors(req.headers(), resp.headers_mut());
    if let Some(mark) = mark { mark_history(req.headers(), resp.headers_mut(), HISTORY_PAGE_HEADER, HeaderValue::from_static(mark)); }
    if let Some((key, at)) = key.filter(|key| !key.is_empty()).zip(resume_at)
        && let Ok(cursor) = HeaderValue::from_str(&format!("{key}:{at}")) {
        mark_history(req.headers(), resp.headers_mut(), HISTORY_CURSOR_HEADER, cursor);
    }
    resp
}

/// `GET /api/sessions/{name}/peek[?tail=N&max_chars=M]`: leitura somente-leitura e silenciosa das
/// últimas `tail` mensagens de texto (`user_msg`/`assistant_msg`) de uma sessão viva. Nunca chama
/// `request_reopen`, lê incrementalmente a partir da cauda (`message_tail`) e aplica `max_chars`
/// antes de serializar a resposta.
pub(crate) async fn peek(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    path: Result<Path<String>, PathRejection>,
    req: Request,
) -> Response {
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return response;
    }
    let name = match path {
        Ok(Path(n)) if req.method() == Method::GET => n,
        _ => return hangar_core::http::detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "sessão inválida", serde_json::json!({})),
    };
    let tail = match auth::query_param(req.uri().query(), "tail") {
        None => 12usize,
        Some(raw) => match raw.trim().parse::<usize>() {
            Ok(n) if n > 0 => n.min(50),
            _ => return invalid_query_param("tail", raw, req.headers()),
        },
    };
    let max_chars = match auth::query_param(req.uri().query(), "max_chars") {
        None => None,
        Some(raw) => match raw.trim().parse::<usize>() {
            Ok(n) if n > 0 => Some(n.min(40_000)),
            _ => return invalid_query_param("max_chars", raw, req.headers()),
        },
    };
    let Ok(info) = st.info(&name).await else {
        return route_failed(&st, req.headers(), "rust.history_failed", &name, "internal_info", INFO_REASON);
    };
    let missing = |headers: &HeaderMap| {
        let mut response = hangar_core::http::detail(StatusCode::NOT_FOUND, "erro_sessao_inexistente",
            "session or transcript not found", serde_json::json!({}));
        cors(headers, response.headers_mut());
        response
    };
    // Sessão inexistente -> 404 (MCP pode fazer fallback para o Arquivo).
    let Some(info) = info else { return missing(req.headers()) };
    let empty_live = |headers: &HeaderMap| {
        let mut response = crate::session_write::json_response(
            StatusCode::OK,
            serde_json::json!({"events": [], "total_messages": 0, "has_more": false, "truncated": false}),
        );
        cors(headers, response.headers_mut());
        response
    };
    let want = tail.saturating_add(1);
    let mut conversation = info.session_key.clone();
    let (raw_events, exact_count) = if Binding::awaits_transcript(&info) {
        let home = st.state.runtime.get().map(|runtime| runtime.codex_environment().home);
        let log_name = name.clone();
        match tokio::task::spawn_blocking(move || history_without_jsonl(home.as_deref(), &log_name, &info, None)).await {
            Ok(Ok(events)) => (events, true),
            Ok(Err(e)) => {
                tracing::warn!(session = %name, kind = ?e.kind(), "peek sem jsonl no Rust falhou");
                return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_io", "a leitura do histórico falhou");
            }
            Err(e) => {
                tracing::warn!(session = %name, panic = e.is_panic(), cancelled = e.is_cancelled(), "peek sem jsonl no Rust caiu");
                return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_panic", "a leitura do histórico caiu no servidor");
            }
        }
    } else {
        // Sessão viva recém-aberta ainda sem transcript: responde 200 vazio (nunca 404, senão o MCP cairia num homônimo arquivado).
        if info.jsonl.as_ref().is_none_or(|p| p.as_os_str().is_empty()) {
            return empty_live(req.headers());
        }
        let claude = || InternalInfo { provider: "claude".into(), ..info.clone() }.history_request(None);
        let Some(mut hreq) = info.history_request(None).or_else(claude) else {
            return empty_live(req.headers());
        };
        hreq.queue = None;
        let fresh = Binding::from_info(&info);
        if let Some(bound) = st.side.hubs.bound(&name).filter(|b| fresh.as_ref().is_some_and(|f| !b.changes_at_once(f))) {
            hreq.jsonl = bound.jsonl;
            conversation = bound.key;
        }
        let log_name = name.clone();
        let handoff_home = history_handoff_home(
            hreq.provider,
            st.state.runtime.get().map(|runtime| runtime.codex_environment().home),
        );
        match tokio::task::spawn_blocking(move || -> std::io::Result<(Vec<hangar_api::chat::ChatEvent>, bool)> {
            let mut composed_info = info.clone();
            composed_info.jsonl = Some(hreq.jsonl.clone());
            let composed = handoff_home
                .as_ref()
                .map(|home| crate::speech::history::transfer_history::published_history(home, &log_name, &composed_info, usize::MAX))
                .transpose()?
                .flatten();
            match composed {
                Some(events) => Ok((events, true)),
                // Leitura incremental a partir da cauda: nunca carrega o transcript inteiro para ler poucas mensagens.
                None => Ok((crate::transcript::history::message_tail(&hreq, want)?, false)),
            }
        })
        .await
        {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => {
                tracing::warn!(session = %name, kind = ?e.kind(), "peek no Rust falhou");
                return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_io", "a leitura do histórico falhou");
            }
            Err(e) => {
                tracing::warn!(session = %name, panic = e.is_panic(), cancelled = e.is_cancelled(), "peek no Rust caiu");
                return route_failed(&st, req.headers(), "rust.history_failed", &name, "history_panic", "a leitura do histórico caiu no servidor");
            }
        }
    };
    let text_events: Vec<hangar_api::chat::ChatEvent> = raw_events
        .into_iter()
        .filter(|e| {
            crate::mcp::tools::transcript_only(e)
                && matches!(e.kind, hangar_api::chat::ChatKind::UserMsg | hangar_api::chat::ChatKind::AssistantMsg)
                && e.text.as_deref().is_some_and(|t| !t.trim().is_empty())
        })
        .collect();
    let count = text_events.len();
    let has_more = count > tail;
    let total_messages = if exact_count || !has_more { Some(count) } else { None };
    let window: Vec<hangar_api::chat::ChatEvent> = text_events
        .into_iter()
        .skip(count.saturating_sub(tail))
        .collect();
    let window = hangar_transcript::wire::clip_page(window, Some(&conversation));
    let (events, char_truncated) = match max_chars {
        Some(budget) => hangar_transcript::peek::clip_peek_events(window, budget),
        None => (window, false),
    };
    let mut payload = serde_json::json!({
        "events": events,
        "has_more": has_more,
        "truncated": has_more || char_truncated,
    });
    if let Some(total) = total_messages {
        payload["total_messages"] = serde_json::json!(total);
    }
    let mut response = crate::session_write::json_response(StatusCode::OK, payload);
    cors(req.headers(), response.headers_mut());
    response
}

fn history_handoff_home(
    provider: crate::transcript::Provider,
    home: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    crate::speech::history::transfer_history::is_agent(provider).then_some(home).flatten()
}

/// Diz ao cliente que a resposta é a parte pedida: servidor antigo ignora o parâmetro e devolveria a cauda ou tudo.
const HISTORY_PAGE_HEADER: HistoryHeader = ("x-hangar-history-page", "ETag, X-Hangar-History-Page");
/// Onde o `/events` continua sem reenviar o que esta resposta já trouxe, no formato do `last_event_id`.
const HISTORY_CURSOR_HEADER: HistoryHeader = ("x-hangar-history-cursor", "ETag, X-Hangar-History-Cursor");
/// O cabeçalho e o que a resposta com ele expõe ao navegador de outra origem.
type HistoryHeader = (&'static str, &'static str);

/// Os eventos da cauda como vão para o aparelho.
fn wire_page(events: Vec<hangar_api::chat::ChatEvent>, conversation: Option<&str>, lite: bool) -> Vec<hangar_api::chat::ChatEvent> {
    if lite { crate::transcript::lite::lite_page(events, conversation) } else { crate::transcript::wire::clip_page(events, conversation) }
}

/// A mesma conversa tem duas respostas: a guardada por um cliente que não pediu o corte não vale para a cortada.
fn lite_etag(etag: &str) -> String {
    format!("{}-lite\"", etag.strip_suffix('"').unwrap_or(etag))
}

/// A parte do histórico pedida na rota.
#[derive(Clone, Debug, PartialEq, Eq)]
enum HistoryCut {
    /// A cauda, já cortada na leitura.
    Tail,
    /// O que vem antes do evento `id`; com `summary`, cada trecho de ferramentas vira um resumo.
    Before { id: String, summary: bool },
    /// As chamadas de um trecho resumido, a partir de `from`.
    Work { from: String, to: String },
}

impl HistoryCut {
    fn from_query(query: Option<&str>) -> Self {
        let param = |name| auth::query_param(query, name).filter(|value| !value.is_empty());
        if let (Some(from), Some(to)) = (param("work_from"), param("work_to")) {
            return Self::Work { from, to };
        }
        param("before").map_or(Self::Tail, |id| Self::Before { id, summary: param("work").as_deref() == Some("summary") })
    }

    /// `trusted` é a posição que o `read_page` dá (0 = `events` é a conversa inteira). `None` = página que não existe ou que
    /// a leitura parcial não prova.
    fn apply(&self, events: Vec<hangar_api::chat::ChatEvent>, limit: Option<usize>, trusted: usize) -> Option<Vec<hangar_api::chat::ChatEvent>> {
        use crate::transcript::work_summary::{page_before, summarized_page, work_detail};
        match self {
            Self::Tail => Some(events),
            Self::Before { id, summary: false } => page_before(&events, id, limit, trusted),
            Self::Before { id, summary: true } => summarized_page(&events, id, limit, trusted),
            Self::Work { from, to } => work_detail(&events, from, to, limit, trusted),
        }
    }

    /// Valor do `HISTORY_PAGE_HEADER`.
    fn mark(&self) -> Option<&'static str> {
        match self {
            Self::Tail => None,
            Self::Before { .. } => Some("before"),
            Self::Work { .. } => Some("work"),
        }
    }
}

/// Depois do `cors`: o navegador de outra origem só lê o cabeçalho exposto.
fn mark_history(req: &HeaderMap, resp: &mut HeaderMap, (name, exposed): HistoryHeader, value: HeaderValue) {
    resp.insert(name, value);
    if req.contains_key(header::ORIGIN) {
        resp.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static(exposed));
    }
}

fn history_cursor_missing(headers: &HeaderMap) -> Response {
    let mut response = hangar_core::http::detail(StatusCode::CONFLICT, "history_cursor_missing",
        "history cursor not found", serde_json::json!({}));
    cors(headers, response.headers_mut());
    response
}

fn history_without_jsonl(
    home: Option<&std::path::Path>,
    name: &str,
    info: &InternalInfo,
    limit: Option<usize>,
) -> std::io::Result<Vec<hangar_api::chat::ChatEvent>> {
    if !matches!(info.provider.as_str(), "antigravity" | "kimi") {
        return Ok(Vec::new());
    }
    let Some(home) = home else {
        return Ok(Vec::new());
    };
    Ok(crate::speech::history::transfer_history::published_history(
        home,
        name,
        info,
        limit.unwrap_or(usize::MAX),
    )?
    .unwrap_or_default())
}

pub(crate) async fn events(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    path: Result<Path<String>, PathRejection>,
    req: Request,
) -> Response {
    let (fwd, who) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let name = match path {
        Ok(Path(n)) if req.method() == Method::GET && who.as_ref().is_some_and(|c| c.can(&n, req.method())) => n,
        Ok(_) if req.method() == Method::GET => return refuse_without_python(&st, peer, req, who.as_ref()).await,
        _ => return pass(&st, req, &fwd).await,
    };
    // Convidado não recebe aviso de mod nem pedido de navegador, e não conta como app do dono.
    let guest = matches!(who, Some(Caller::Guest(_)));
    let started = std::time::Instant::now();
    let info = match st.info(&name).await {
        Ok(info) => info,
        Err(crate::locate::InfoFailed(cause)) => {
            // A etapa da descoberta que não respondeu e o tempo: `internal_info` sozinho não diz qual.
            st.diag.report_with("rust.events_failed", &name, "internal_info", INFO_REASON,
                serde_json::json!({"etapa": cause, "ms": started.elapsed().as_millis() as u64}));
            return route_failed(&st, req.headers(), "rust.events_failed", &name, "internal_info", INFO_REASON);
        }
    };
    // Antes de qualquer repasse: sessão em erro ainda sem transcript também é reaberta.
    if info.is_some() { st.request_reopen(&name); }
    // Todo provedor é do Rust: sem ligação é sessão inexistente ou ainda sem conversa.
    let Some(binding) = info.as_ref().and_then(Binding::from_info) else {
        let mut response = hangar_core::http::detail(StatusCode::NOT_FOUND, "erro_sessao_inexistente",
            "session or transcript not found", serde_json::json!({}));
        cors(req.headers(), response.headers_mut());
        return response;
    };
    let resume = resume_cursor(auth::query_param(req.uri().query(), "last_event_id"),
        req.headers().get("last-event-id").and_then(|v| v.to_str().ok()));
    tracing::debug!(session = %name, req = %diag_req(&req), retomada = resume.is_some(), "events: abriu");
    // O app que sabe juntar a diferença da vista dos mods anuncia; app antigo segue com a vista inteira.
    let deltas = auth::query_param(req.uri().query(), "ui_delta").as_deref() == Some("1");
    // O mesmo para a prévia, o pensamento e a ferramenta ao vivo.
    let live = auth::query_param(req.uri().query(), "live_delta").as_deref() == Some("1");
    // Cliente que já lê `/history` em paralelo pode pedir menos linhas de backfill na abertura fria.
    let backfill_lines = auth::query_param(req.uri().query(), "backfill")
        .and_then(|v| v.parse::<usize>().ok())
        .map_or(tail::BACKFILL_LINES, |n| n.min(tail::BACKFILL_LINES));
    // Cliente que reconhece `caught_up` dispensa a espera de silêncio no fim do lote inicial.
    let emit_caught_up = auth::query_param(req.uri().query(), "settled").as_deref() == Some("1");
    // Quem só observa (o `hangar-server history --follow`) não responde permissão: não conta como app do dono.
    let observer = auth::query_param(req.uri().query(), "observe").as_deref() == Some("1");
    let lease = st.side.hubs.acquire_as(&name, binding, &st.side, guest || observer);
    if let Some(info) = &info { lease.hub.learn_queue(info); }
    let hub = lease.hub.clone();
    let (tx, rx) = mpsc::channel::<Queued>(64);
    // Pedido de navegador ainda vivo: o aparelho do dono que abre a conversa agora também o recebe.
    if !guest && !observer && let Some(frame) = crate::nav_requests::chat_frame(&st, &name) { let _ = tx.try_send(frame.into()); }
    tokio::spawn(client_loop(lease, resume, backfill_lines, emit_caught_up, tx));
    let mut resp = Response::new(Body::from_stream(device_stream(rx, hub, deltas, live.then(LiveSent::default), guest).map(Ok::<Bytes, Infallible>)));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    cors(req.headers(), h);
    resp
}

/// O que a conexão de um aparelho escreve, na ordem da fila. O marcador do `plugin_ui` só vira quadro
/// aqui, quando o corpo da resposta pede o próximo: o aparelho lento recebe a vista mais nova, e a fila
/// guarda marcadores, não cópias de até ~400 KB.
/// `sent`: a prévia, o pensamento e a ferramenta saem como diferença do que esta conexão já escreveu; medida aqui,
/// na saída, ela parte sempre do quadro que o aparelho recebeu por último.
/// `guest`: retrato e ao vivo sem `plugin_toast` e `nav` (texto do dono, url com o token dele).
fn device_stream(rx: mpsc::Receiver<Queued>, hub: Arc<Hub>, deltas: bool, sent: Option<LiveSent>, guest: bool) -> impl futures_util::Stream<Item = Bytes> {
    futures_util::stream::unfold((rx, hub, None, sent), move |(mut rx, hub, mut ui, mut sent)| async move {
        loop {
            let item = rx.recv().await?;
            if let Some(frame) = hub.resolve(item, &mut ui, deltas).filter(|f| !(guest && crate::side::owner_only(f))) {
                let frame = match &mut sent { Some(sent) => sent.encode(frame), None => frame };
                return Some((frame, (rx, hub, ui, sent)));
            }
        }
    })
}

/// O cabeçalho vence: é a reconexão automática do próprio EventSource, com o id mais novo, enquanto a URL
/// guarda o cursor de quando ele nasceu. Objeto novo não manda cabeçalho, e aí vale a query.
fn resume_cursor(query: Option<String>, header: Option<&str>) -> Option<(String, &'static str)> {
    header.filter(|v| !v.is_empty()).map(|v| (v.to_owned(), "header"))
        .or_else(|| query.filter(|v| !v.is_empty()).map(|v| (v, "query")))
}

/// A retomada que fugiu do normal vai ao diário (cursor ignorado, `reset` ou leitura que falhou): de onde veio o
/// cursor, a posição que valeu e quantos quadros da conversa voltaram. A retomada comum, a cada reconexão, não.
fn resume_line(session: &str, from: &str, resumed_at: Option<u64>, resent: &[Bytes], failed: bool) -> Option<serde_json::Value> {
    let reset = resent.first().is_some_and(|frame| frame.starts_with(b"event: reset"));
    (resumed_at.is_none() || reset || failed).then(|| serde_json::json!({"evento": "sse.resume",
        "nivel": if failed { "erro" } else { "aviso" }, "sessao": session, "cursor_source": from, "position": resumed_at,
        "frames": resent.len() - usize::from(reset), "reset": reset}))
}

async fn client_loop(
    lease: Lease,
    resume: Option<(String, &'static str)>,
    backfill_lines: usize,
    emit_caught_up: bool,
    out: mpsc::Sender<Queued>,
) {
    let hub = lease.hub.clone();
    // O front dá 10 s para o primeiro quadro: o ping sai antes de qualquer leitura.
    if !push(&out, tail::ping_frame()).await {
        return;
    }
    let start = tokio::time::Instant::now();
    let mut ping = tokio::time::interval_at(start + PING_EVERY, PING_EVERY);
    let mut comment = tokio::time::interval_at(start + COMMENT_EVERY, COMMENT_EVERY);
    let (mut resume, mut from) = resume.map_or((None, None), |(cursor, from)| (Some(cursor), Some(from)));
    loop {
        let Some(att) = hub.attach_with_backfill(resume.take(), backfill_lines).await else {
            let _ = push(&out, tail::reset_frame()).await;
            return;
        };
        if let Some(line) = from.take().and_then(|from| resume_line(&hub.name, from, att.resumed_at, &att.frames[..att.resent], att.backfill_failed)) {
            hub.diag().record_line(line);
        }
        for f in att.frames {
            if !push(&out, f).await {
                return;
            }
        }
        if !push(&out, Queued::Has(att.has_ui.then_some(att.ui))).await {
            return;
        }
        if emit_caught_up && !push(&out, tail::caught_up_frame()).await {
            return;
        }
        let (generation, mut rx, mut ui) = (att.generation, att.rx, att.ui);
        let rebind = loop {
            tokio::select! {
                _ = out.closed() => return,
                _ = ping.tick() => if !push(&out, tail::ping_frame()).await { return },
                _ = comment.tick() => if !push(&out, tail::comment_frame()).await { return },
                msg = rx.recv() => match msg {
                    Ok(Out::Tail(g, f)) if g == generation => if !push(&out, f).await { return },
                    Ok(Out::Tail(..)) => {}
                    Ok(Out::Side(f)) => if !push(&out, f).await { return },
                    // A versão que já foi no retrato da entrada não sai de novo.
                    Ok(Out::Ui(version)) if version > ui => {
                        ui = version;
                        if !push(&out, Queued::Ui(version)).await { return }
                    }
                    Ok(Out::Ui(_)) => {}
                    Ok(Out::Rebind) => break true,
                    Ok(Out::Close) | Err(broadcast::error::RecvError::Closed) => break false,
                    // Atrasado demais para o canal: fecha, e o aparelho retoma pelo último id.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        tracing::info!(session = %hub.name, "aparelho atrasado; conexão fechada para retomar");
                        return;
                    }
                },
            }
        };
        if !push(&out, tail::reset_frame()).await || !rebind {
            return;
        }
    }
}

/// Envio preso por 30 s fecha a conexão, como o send_timeout do Python.
async fn push(out: &mpsc::Sender<Queued>, item: impl Into<Queued>) -> bool {
    matches!(tokio::time::timeout(SEND_TIMEOUT, out.send(item.into())).await, Ok(Ok(())))
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn page_before_takes_the_events_just_before_the_cursor() {
        use crate::transcript::work_summary::page_before;
        let events: Vec<_> = (0..6).map(|i| hangar_api::chat::ChatEvent { id: format!("e{i}"), ..Default::default() }).collect();
        let ids = |page: Option<Vec<hangar_api::chat::ChatEvent>>| page.map(|p| p.into_iter().map(|e| e.id).collect::<Vec<_>>());
        assert_eq!(ids(page_before(&events, "e4", Some(2), 0)), Some(vec!["e2".to_owned(), "e3".to_owned()]));
        assert_eq!(ids(page_before(&events, "e1", Some(5), 0)), Some(vec!["e0".to_owned()]));
        assert_eq!(ids(page_before(&events, "e0", Some(5), 0)), Some(vec![]));
        assert_eq!(ids(page_before(&events, "e3", None, 0)), Some(vec!["e0".to_owned(), "e1".to_owned(), "e2".to_owned()]));
        assert_eq!(ids(page_before(&events, "sumiu", Some(5), 0)), None);
        assert_eq!(ids(HistoryCut::Tail.apply(events, Some(2), 0)).map(|ids| ids.len()), Some(6), "sem cursor a lista passa inteira");
    }

    #[test]
    fn the_history_query_picks_tail_page_summary_or_one_run() {
        let before = |summary| HistoryCut::Before { id: "a b".into(), summary };
        assert_eq!(HistoryCut::from_query(Some("limit=400")), HistoryCut::Tail);
        assert_eq!(HistoryCut::from_query(Some("before=&work=summary")), HistoryCut::Tail);
        assert_eq!(HistoryCut::from_query(Some("before=a%20b&limit=400")), before(false));
        assert_eq!(HistoryCut::from_query(Some("before=a%20b&work=summary")), before(true));
        assert_eq!(HistoryCut::from_query(Some("work_from=x&work_to=y")), HistoryCut::Work { from: "x".into(), to: "y".into() });
        assert_eq!((before(true).mark(), HistoryCut::Tail.mark()), (Some("before"), None));
    }

    /// B-08: a porta do convidado (e as do Connect) abre com `SO_REUSEADDR` só fora do Windows; lá a
    /// opção deixaria uma segunda escuta pegar a mesma porta. No Windows ela abre exclusiva
    /// (`listen_socket`, provado em `main.rs`).
    #[tokio::test]
    async fn guest_socket_reuses_the_address_only_outside_windows() {
        let listener = guest_socket("127.0.0.1:0".parse().unwrap()).unwrap();
        assert_eq!(socket2::SockRef::from(&listener).reuse_address().unwrap(), cfg!(unix));
    }

    /// A reconexão automática do EventSource manda o id mais novo no cabeçalho e repete a URL de quando nasceu.
    #[test]
    fn the_last_event_id_header_wins_over_the_query_it_was_born_with() {
        assert_eq!(resume_cursor(Some("k:10".into()), Some("k:900")), Some(("k:900".into(), "header")));
        assert_eq!(resume_cursor(Some("k:10".into()), None), Some(("k:10".into(), "query")));
        assert_eq!(resume_cursor(None, Some("k:7")), Some(("k:7".into(), "header")));
        assert_eq!(resume_cursor(Some(String::new()), Some("")), None);
    }

    #[test]
    fn the_resume_line_says_where_the_cursor_came_from_and_how_many_frames_returned() {
        let tail = vec![tail::sse_frame("message", "{}", Some("k:1")); 3];
        assert!(resume_line("s", "header", Some(66714), &tail, false).is_none(), "retomada comum não vai ao diário");
        let line = resume_line("s", "query", None, &tail, false).expect("cursor ignorado: foi a cauda");
        assert_eq!((line["evento"].as_str(), line["cursor_source"].as_str(), line["position"].as_u64(), line["frames"].as_u64(), line["reset"].as_bool()),
            (Some("sse.resume"), Some("query"), None, Some(3), Some(false)));
        let shrunk = [tail::reset_frame(), tail[0].clone()];
        let line = resume_line("s", "header", None, &shrunk, false).expect("o transcript encolheu");
        assert_eq!((line["reset"].as_bool(), line["frames"].as_u64()), (Some(true), Some(1)), "o reset não conta como quadro da conversa");
        assert_eq!(resume_line("s", "header", Some(5), &[], true).unwrap()["nivel"].as_str(), Some("erro"), "a cauda não foi lida");
    }

    /// A tela Status não se mede: o `GET` frio esperando os peers e o 503 dela não entram na lentidão
    /// nem nos 5xx que ela mesma mostra.
    #[test]
    fn status_routes_stay_out_of_the_access_line() {
        assert!(reads_the_diary("/api/status") && reads_the_diary("/api/status/events"));
        assert!(reads_the_diary("/api/diag") && reads_the_diary("/api/diag/arquivo"));
        assert!(!reads_the_diary("/api/statusx") && !reads_the_diary("/api/sessions"), "só as rotas da tela");
    }

    /// Long-poll do plugin e tool MCP demoram de propósito: a linha só sai com 5xx.
    #[test]
    fn long_waits_are_not_slow_requests() {
        assert!(waits_on_purpose(&Method::POST, "/api/plugin/pull") && waits_on_purpose(&Method::POST, "/mcp/"));
        assert!(!waits_on_purpose(&Method::GET, "/api/plugin/pull") && !waits_on_purpose(&Method::POST, "/api/plugin/pullx"));
        assert!(!waits_on_purpose(&Method::POST, "/api/sessions"));
        assert!(waits_on_purpose(&Method::POST, "/api/jev/aux/proxy/chat/completions"), "o provedor do auxiliar leva segundos de propósito");
        assert!(waits_on_purpose(&Method::POST, "/mcp/call/"), "a tool da ligação espera o Assistente como a do /mcp/");
        assert_eq!(masked_route("/mcp/"), "/mcp/", "a rota do diário é a mesma que o filtro casa");
        assert_eq!(masked_route("/mcp/call/"), "/mcp/call/");
    }

    /// A linha `api.servidor` nunca leva nome ou id escolhido por alguém (I-14).
    #[test]
    fn masked_route_hides_every_user_chosen_segment() {
        for (path, expected) in [
            ("/api/sessions/minha-sessao/input", "/api/sessions/*/input"),
            ("/api/sessions/minha-sessao/queue/entrada/steer", "/api/sessions/*/queue/*/steer"),
            ("/api/sessions/minha-sessao/workflows/rodada/agents/agente", "/api/sessions/*/workflows/*/agents/*"),
            ("/api/credenciais/claude/trabalho", "/api/credenciais/claude/*"),
            ("/api/credenciais/kimi/pessoal/login", "/api/credenciais/kimi/*/login"),
            ("/api/engines/meu-motor", "/api/engines/*"),
            ("/api/plugins/marketplaces/meu-mercado/update", "/api/plugins/marketplaces/*/update"),
            ("/api/plugins/marketplaces", "/api/plugins/marketplaces"),
            ("/api/plugins/algum-plugin/enable", "/api/plugins/*/enable"),
            ("/api/archive/projeto/sessao/resume", "/api/archive/*/*/resume"),
            ("/api/codex-contas/pessoal/login", "/api/codex-contas/*/login"),
            ("/api/guests/ana/delete", "/api/guests/*/delete"),
            ("/api/external-pairs/amigo", "/api/external-pairs/*"),
            ("/api/peers/casa/enabled", "/api/peers/*/enabled"),
            ("/api/connect/devices/celular/approve", "/api/connect/devices/*/approve"),
            ("/api/scheduled-tasks/backup/run", "/api/scheduled-tasks/*/run"),
            ("/api/orgs/profile", "/api/orgs/profile"),
            ("/api/orgs/profile/avatar", "/api/orgs/profile/avatar"),
            ("/api/orgs/acme/members/ana/avatar", "/api/orgs/*/members/*/avatar"),
            ("/api/orgs/join", "/api/orgs/join"),
            ("/api/orgs/invites", "/api/orgs/invites"),
            ("/api/orgs/invites/convite-abc/link", "/api/orgs/invites/*/link"),
            ("/api/orgs/promedico/members", "/api/orgs/*/members"),
            ("/api/orgs/promedico/members/waldir", "/api/orgs/*/members/*"),
            ("/api/orgs/promedico/join-invites/inv-abc", "/api/orgs/*/join-invites/*"),
            ("/api/orgs/profile/members/waldir", "/api/orgs/*/members/*"),
            ("/api/orgs/join/join-invites/inv-abc", "/api/orgs/*/join-invites/*"),
            ("/api/orgs/invites/members/waldir", "/api/orgs/*/members/*"),
            ("/api/nada/12345/xyz", "/api/nada/*/xyz"),
        ] {
            assert_eq!(masked_route(path), expected, "{path}");
        }
    }

    /// A foto da empresa é rota do dono: quem não é recebe a recusa antes do handler; o dono chega a ele
    /// (409 da máquina sem Connect, numa pasta temporária, nunca a ligação real).
    #[tokio::test]
    async fn org_photo_routes_are_owner_only() {
        use tower::ServiceExt;
        let home = tempfile::tempdir().unwrap();
        let mut app = AppState::new(Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
            auth_token: "dono".into(), log_path: None, trusted: auth::TrustedHosts::parse("127.0.0.1") });
        let connect_dir = home.path().join("connect");
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        app.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices, 0));
        let state = Arc::new(app);
        let router = owner_share_router(&state, None);
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let routes = [(Method::PUT, "/api/orgs/profile/avatar"), (Method::DELETE, "/api/orgs/profile/avatar"),
            (Method::GET, "/api/orgs/acme/members/ana/avatar")];
        for (method, path) in routes {
            for (token, expected) in [("errado", StatusCode::UNAUTHORIZED), ("dono", StatusCode::CONFLICT)] {
                let mut req = request(path, "198.51.100.77", false, token);
                *req.method_mut() = method.clone();
                req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
                *req.body_mut() = axum::body::Body::from(r#"{"content_type":"image/png","data_base64":"iVBORw0KGgo="}"#);
                req.extensions_mut().insert(ConnectInfo(peer));
                let response = router.clone().oneshot(req).await.unwrap();
                assert_eq!(response.status(), expected, "{method} {path} com {token}");
            }
        }
    }

    #[tokio::test]
    async fn migrated_provider_routes_authenticate_before_validation_and_never_fall_back() {
        let state = test_state().await;
        let peer = "127.0.0.1:5000".parse().unwrap();
        for path in ["/api/sessions/demo/pi/model", "/api/sessions/demo/kimi/model", "/api/sessions/demo/antigravity/model", "/api/sessions/demo/orq/papeis"] {
            for (token, expected) in [("errado", StatusCode::UNAUTHORIZED), ("dono", StatusCode::UNPROCESSABLE_ENTITY)] {
                let mut req = request(path, "198.51.100.50", false, token);
                *req.method_mut() = Method::POST;
                req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
                *req.body_mut() = axum::body::Body::from("[]");
                let response = pass_any(State(state.clone()), ConnectInfo(peer), req).await;
                assert_eq!(response.status(), expected, "{path}, token {token}");
            }
        }
        let response = pass_any(State(state.clone()), ConnectInfo(peer), request("/api/omp/plugin-sync", "198.51.100.51", false, "dono")).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), serde_json::json!({"code":"omp_sync_unavailable"}));
        for method in [Method::GET, Method::POST, Method::OPTIONS, Method::HEAD] {
            let mut req = request("/api/pi/inbox", "198.51.100.53", false, "errado");
            *req.method_mut() = method;
            let response = pass_any(State(state.clone()), ConnectInfo(peer), req).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn orchestration_history_uses_the_orq_parser() {
        const NAME: &str = "routes::tests::orchestration_history_uses_the_orq_parser";
        if std::env::var_os("ORQ_REGISTRY_PROBE").is_none() {
            // O leitor do orq é global ao processo: num filho, só o AppState pode tê-lo registrado.
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--test-threads=1"]).env("ORQ_REGISTRY_PROBE", "1").output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let timeline = dir.path().join("timeline.jsonl");
        let lines = crate::orchestration::orq_cases::CASES.iter().map(|(input, _)| format!("{input}\n")).collect::<String>();
        std::fs::write(&timeline, lines).unwrap();
        let mut state = Arc::try_unwrap(test_state().await).ok().unwrap();
        state.side.locate = Arc::new(crate::locate::Fixed(Some(InternalInfo {
            provider: "orq".into(), jsonl: Some(timeline), session_key: "run".into(),
            history: serde_json::Value::Null, headless: false, lifecycle_id: Some("life".into()), cwd: None,
        })));
        let state = Arc::new(state);
        let peer = "127.0.0.1:5000".parse().unwrap();
        let public = history(State(state.clone()), ConnectInfo(peer), Ok(Path("run-orq".into())),
            request("/api/sessions/run-orq/history", "198.51.100.52", false, "dono")).await;
        assert_eq!(public.status(), StatusCode::OK);
        let expected = axum::body::to_bytes(public.into_body(), 1024 * 1024).await.unwrap();
        assert!(!serde_json::from_slice::<Vec<serde_json::Value>>(&expected).unwrap().is_empty());
    }

    #[tokio::test]
    async fn memory_beta_access_is_limited_to_the_owner() {
        use tower::ServiceExt;
        let dir = tempfile::tempdir().unwrap();
        let mut app = Arc::try_unwrap(test_state().await).ok().unwrap();
        app.hangar_dir = dir.path().to_path_buf();
        let state = Arc::new(app);
        let api = owner_share_router(&state, None);
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        for (token, method, status) in [
            ("estranho", Method::PUT, StatusCode::UNAUTHORIZED),
            ("dono", Method::GET, StatusCode::OK),
            ("dono", Method::PUT, StatusCode::OK),
            ("dono", Method::GET, StatusCode::OK),
        ] {
            let mut req = request("/api/memory/config", "198.51.100.10", false, token);
            req.extensions_mut().insert(ConnectInfo(peer));
            *req.method_mut() = method.clone();
            if method == Method::PUT {
                *req.body_mut() = Body::from(r#"{"enabled":true}"#);
            }
            let before = hangar_memory::settings::enabled(dir.path());
            let resp = api.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), status);
            if status == StatusCode::OK {
                let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
                let data: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(data["enabled"], before || method == Method::PUT);
            } else {
                assert!(!dir.path().join("memory").exists());
            }
        }
        assert!(hangar_memory::settings::enabled(dir.path()));
    }

    #[tokio::test]
    async fn private_memory_refuses_unknown_callers_and_ignores_injected_scope() {
        use tower::ServiceExt;
        let dir = tempfile::tempdir().unwrap();
        let mut app = Arc::try_unwrap(test_state().await).ok().unwrap();
        app.hangar_dir = dir.path().to_path_buf();
        let state = Arc::new(app);
        let api = owner_share_router(&state, None);
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        for (enabled, path, input, expected) in [
            (false, "/api/memory", r#"{"session":"missing","action":"search","query":"abc"}"#, StatusCode::FORBIDDEN),
            (true, "/api/memory", r#"{"session":"missing","action":"read","id":"known","cwd":"/tmp","project":"outro"}"#, StatusCode::BAD_REQUEST),
            (true, "/api/memory", r#"{"session":"","action":"save","note":{"title":"a","body":"privado"}}"#, StatusCode::FORBIDDEN),
            (true, "/api/memory/config", r#"{"enabled":false}"#, StatusCode::FORBIDDEN),
        ] {
            if enabled { hangar_memory::settings::set(dir.path(), true).unwrap(); }
            let mut req = request(path, "198.51.100.10", false, "dono");
            req.extensions_mut().insert(ConnectInfo(peer));
            *req.method_mut() = if path.ends_with("config") {
                req.headers_mut().insert("x-hangar-session", "missing".parse().unwrap());
                Method::PUT
            } else { Method::POST };
            *req.body_mut() = Body::from(input);
            let resp = api.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), expected);
            let raw = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
            assert!(!String::from_utf8_lossy(&raw).contains("privado"));
            assert_eq!(hangar_memory::settings::enabled(dir.path()), enabled);
            assert!(!dir.path().join("memory/private").exists());
        }
    }

    /// A falha de leitura passa sozinha; a leitura boa é uma só até reiniciar.
    #[test]
    fn a_failed_settings_read_is_not_kept() {
        let home = tempfile::tempdir().unwrap();
        let env = home.path().join(".hangar/config/.env");
        std::fs::create_dir_all(&env).unwrap();
        let mut state = AppState::new(Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
            auth_token: "dono".into(), log_path: None, trusted: auth::TrustedHosts::parse("127.0.0.1") });
        let path = home.path().to_string_lossy().into_owned();
        state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), path.clone()), ("USERPROFILE".into(), path)].into()));
        assert!(state.settings_snapshot().is_err());
        std::fs::remove_dir(&env).unwrap();
        std::fs::write(&env, "CP_AUTOMACOES=0\n").unwrap();
        let value = || state.settings_snapshot().unwrap().value("CP_AUTOMACOES").unwrap();
        assert_eq!(value().as_deref(), Some("0"));
        std::fs::write(&env, "CP_AUTOMACOES=1\n").unwrap();
        assert_eq!(value().as_deref(), Some("0"));
    }

    async fn test_state() -> Arc<AppState> {
        let cfg = Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(),
            auth_token: "dono".into(),
            log_path: None,
            trusted: auth::TrustedHosts::parse("127.0.0.1"),
        };
        Arc::new(AppState::new(cfg))
    }

    fn request(path: &str, ip: &str, ws: bool, token: &str) -> Request {
        let mut b = Request::builder()
            .uri(path)
            .header("x-forwarded-for", ip)
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        if ws {
            b = b.header("connection", "Upgrade").header("upgrade", "websocket");
        }
        b.body(axum::body::Body::empty()).unwrap()
    }

    /// Aparelho ligado a um hub sem fontes do estado: só o que o teste entrega chega.
    async fn device(dir: &std::path::Path) -> (SideCtx, std::pin::Pin<Box<dyn futures_util::Stream<Item = Bytes> + Send>>) {
        device_with(dir, false).await
    }

    async fn device_with(dir: &std::path::Path, deltas: bool) -> (SideCtx, std::pin::Pin<Box<dyn futures_util::Stream<Item = Bytes> + Send>>) {
        device_announcing(dir, deltas, false).await
    }

    async fn device_announcing(dir: &std::path::Path, deltas: bool, live: bool) -> (SideCtx, std::pin::Pin<Box<dyn futures_util::Stream<Item = Bytes> + Send>>) {
        let ctx = SideCtx {
            watchers: Watchers::default(),
            hubs: Hubs::default(),
            locate: Arc::new(crate::locate::Unavailable),
            monitors: None,
            mods: Default::default(),
            runtime: Default::default(),
            queue_dir: None,
            problem_hold: std::time::Duration::ZERO,
            shown_problems: Default::default(),
            hub_idle_ttl: std::time::Duration::ZERO,
            diag: crate::diag::DiagClient::new(),
        };
        let jsonl = dir.join("t.jsonl");
        std::fs::write(&jsonl, "").unwrap();
        let lease = ctx.hubs.acquire("s", Binding { provider: crate::transcript::Provider::Claude, jsonl, key: "k".into(), headless: false, life: None }, &ctx);
        let hub = lease.hub.clone();
        let (tx, rx) = mpsc::channel::<Queued>(64);
        tokio::spawn(client_loop(lease, None, tail::BACKFILL_LINES, false, tx));
        // O aparelho já assinou o canal: o que for entregue daqui em diante vai pela fila dele.
        tokio::time::timeout(Duration::from_secs(5), async {
            while hub.tx.receiver_count() == 0 { tokio::time::sleep(Duration::from_millis(5)).await; }
        }).await.unwrap();
        (ctx, Box::pin(device_stream(rx, hub, deltas, live.then(LiveSent::default), false)))
    }

    /// Os próximos quadros sem `ping`, como (evento, dado), até o evento `until` inclusive.
    async fn read_until(stream: &mut (impl futures_util::Stream<Item = Bytes> + Unpin), until: (&str, &str)) -> Vec<(String, String)> {
        let mut out = Vec::new();
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap();
            let text = String::from_utf8_lossy(&frame).into_owned();
            let event = text.lines().find_map(|line| line.strip_prefix("event: ")).unwrap_or("").to_owned();
            let data = text.lines().find_map(|line| line.strip_prefix("data: ")).unwrap_or("").to_owned();
            if event == "ping" || event.is_empty() { continue; }
            let done = (event.as_str(), data.as_str()) == until;
            out.push((event, data));
            if done { return out; }
        }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(event, data)| (event.to_string(), data.to_string())).collect()
    }

    #[tokio::test]
    async fn slow_device_gets_only_the_newest_band_and_every_other_event_in_order() {
        // I2: o aparelho que não lê enquanto a faixa muda não acumula as vistas intermediárias; os outros
        // eventos chegam todos, na ordem, e a faixa sai no lugar do último marcador dela.
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut stream) = device(dir.path()).await;
        for (event, data) in [("state", "1"), ("plugin_ui", "u1"), ("state", "2"), ("plugin_ui", "u2"),
                              ("message", "{\"id\":\"m1\"}"), ("plugin_ui", "u3"), ("state", "3")] {
            ctx.hubs.deliver("s", event, data);
        }
        // A fila do aparelho já tem tudo (marcadores, não quadros) antes de ele ler.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(read_until(&mut stream, ("state", "3")).await,
            pairs(&[("state", "1"), ("state", "2"), ("message", "{\"id\":\"m1\"}"), ("plugin_ui", "u3"), ("state", "3")]));
    }

    #[tokio::test]
    async fn repeated_band_does_not_drop_the_view_a_slow_device_still_has_to_send() {
        // N1: a mesma vista de novo (o Python reenvia a faixa a cada religação; o Rust limpa duas vezes) não
        // pode invalidar o marcador que a fila do aparelho lento ainda tem.
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut stream) = device(dir.path()).await;
        ctx.hubs.deliver("s", "plugin_ui", "u1");
        ctx.hubs.deliver("s", "plugin_ui", "u1");
        ctx.hubs.deliver("s", "state", "1");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(read_until(&mut stream, ("state", "1")).await, pairs(&[("plugin_ui", "u1"), ("state", "1")]));
    }

    #[tokio::test]
    async fn device_that_keeps_up_gets_every_band_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut stream) = device(dir.path()).await;
        for (event, data) in [("plugin_ui", "u1"), ("state", "1"), ("plugin_ui", "u2"), ("plugin_ui", "u3")] {
            ctx.hubs.deliver("s", event, data);
            assert_eq!(read_until(&mut stream, (event, data)).await, pairs(&[(event, data)]));
        }
        // A mesma vista de novo não sai.
        ctx.hubs.deliver("s", "plugin_ui", "u3");
        ctx.hubs.deliver("s", "state", "2");
        assert_eq!(read_until(&mut stream, ("state", "2")).await, pairs(&[("state", "2")]));
    }

    fn mods_view(band: &str, second: &str) -> String {
        serde_json::json!({"above": {"type": "Text", "children": [band]}, "panes": [
            {"id": "a", "tree": {"type": "Text", "children": ["painel grande"]}},
            {"id": "b", "tree": {"type": "Text", "children": [second]}}], "source": "terminal"}).to_string()
    }

    #[tokio::test]
    async fn device_that_announced_gets_only_what_changed_in_the_view() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut stream) = device_with(dir.path(), true).await;
        let first = mods_view("1", "x");
        ctx.hubs.deliver("s", "plugin_ui", &first);
        assert_eq!(read_until(&mut stream, ("plugin_ui", &first)).await.len(), 1, "a primeira vista sai inteira");
        ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "x"));
        ctx.hubs.deliver("s", "state", "1");
        let got = read_until(&mut stream, ("state", "1")).await;
        assert_eq!(got[0].0, "plugin_ui_delta");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&got[0].1).unwrap(), serde_json::json!({
            "above": {"type": "Text", "children": ["2"]}, "panes": [{"id": "a", "same": true}, {"id": "b", "same": true}], "source": "terminal"}));
        // Só o segundo painel muda: a faixa igual não vai.
        ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "y"));
        ctx.hubs.deliver("s", "state", "2");
        let got = read_until(&mut stream, ("state", "2")).await;
        assert_eq!(serde_json::from_str::<serde_json::Value>(&got[0].1).unwrap(), serde_json::json!({
            "panes": [{"id": "a", "same": true}, {"id": "b", "tree": {"type": "Text", "children": ["y"]}}], "source": "terminal"}));
    }

    #[tokio::test]
    async fn device_that_skipped_a_view_or_did_not_announce_gets_it_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut slow) = device_with(dir.path(), true).await;
        let (first, last) = (mods_view("1", "x"), mods_view("3", "x"));
        ctx.hubs.deliver("s", "plugin_ui", &first);
        read_until(&mut slow, ("plugin_ui", &first)).await;
        // Duas vistas enquanto ele não lê: a diferença da última é sobre a do meio, que ele não tem.
        ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "x"));
        ctx.hubs.deliver("s", "plugin_ui", &last);
        ctx.hubs.deliver("s", "state", "1");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(read_until(&mut slow, ("state", "1")).await, pairs(&[("plugin_ui", &last), ("state", "1")]));

        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut old) = device_with(dir.path(), false).await;
        for view in [&first, &last] {
            ctx.hubs.deliver("s", "plugin_ui", view);
            assert_eq!(read_until(&mut old, ("plugin_ui", view)).await, pairs(&[("plugin_ui", view)]));
        }
    }

    #[tokio::test]
    async fn device_that_arrives_gets_the_whole_view_then_differences() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut early) = device_with(dir.path(), true).await;
        let first = mods_view("1", "x");
        ctx.hubs.deliver("s", "plugin_ui", &first);
        read_until(&mut early, ("plugin_ui", &first)).await;
        // Quem entra agora recebe a vista inteira no retrato, e a próxima já como diferença sobre ela.
        let (tx, rx) = mpsc::channel::<Queued>(64);
        let lease = ctx.hubs.acquire("s", Binding { provider: crate::transcript::Provider::Claude, jsonl: dir.path().join("t.jsonl"),
            key: "k".into(), headless: false, life: None }, &ctx);
        let hub = lease.hub.clone();
        let receivers = hub.tx.receiver_count();
        tokio::spawn(client_loop(lease, None, tail::BACKFILL_LINES, false, tx));
        let mut late = Box::pin(device_stream(rx, hub.clone(), true, None, false));
        assert_eq!(read_until(&mut late, ("plugin_ui", &first)).await.last().unwrap().1, first);
        tokio::time::timeout(Duration::from_secs(5), async {
            while hub.tx.receiver_count() == receivers { tokio::time::sleep(Duration::from_millis(5)).await; }
        }).await.unwrap();
        ctx.hubs.deliver("s", "plugin_ui", &mods_view("2", "x"));
        ctx.hubs.deliver("s", "state", "1");
        assert_eq!(read_until(&mut late, ("state", "1")).await[0].0, "plugin_ui_delta");
    }

    fn live_text(tail: &str) -> String { format!("{{\"text\":\"{}{tail}\"}}", "a".repeat(200)) }

    #[tokio::test]
    async fn device_that_announced_live_gets_the_first_frame_whole_then_differences_even_when_slow() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut stream) = device_announcing(dir.path(), false, true).await;
        // Tudo entregue antes da primeira leitura: cada diferença parte do quadro escrito antes dela.
        for (event, data) in [("preview", live_text("")), ("preview", live_text("b")), ("pensamento", live_text("")),
                              ("preview", live_text("bc")), ("preview", "{\"text\":\"\"}".into()), ("preview", live_text("z")), ("state", "1".into())] {
            ctx.hubs.deliver("s", event, &data);
        }
        assert_eq!(read_until(&mut stream, ("state", "1")).await, pairs(&[
            ("preview", &live_text("")),
            ("preview_delta", r#"{"base":211,"ops":[[209,0,"b"]]}"#),
            ("pensamento", &live_text("")),
            ("preview_delta", r#"{"base":212,"ops":[[210,0,"c"]]}"#),
            ("preview", "{\"text\":\"\"}"),
            ("preview", &live_text("z")),
            ("state", "1")]));
    }

    #[tokio::test]
    async fn device_that_reconnects_starts_from_the_whole_live_text() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut early) = device_announcing(dir.path(), false, true).await;
        ctx.hubs.deliver("s", "preview", &live_text(""));
        ctx.hubs.deliver("s", "preview", &live_text("b"));
        read_until(&mut early, ("preview_delta", r#"{"base":211,"ops":[[209,0,"b"]]}"#)).await;
        let (tx, rx) = mpsc::channel::<Queued>(64);
        let lease = ctx.hubs.acquire("s", Binding { provider: crate::transcript::Provider::Claude, jsonl: dir.path().join("t.jsonl"),
            key: "k".into(), headless: false, life: None }, &ctx);
        let hub = lease.hub.clone();
        tokio::spawn(client_loop(lease, None, tail::BACKFILL_LINES, false, tx));
        let mut late = Box::pin(device_stream(rx, hub, false, Some(LiveSent::default()), false));
        assert_eq!(read_until(&mut late, ("preview", &live_text("b"))).await, pairs(&[("preview", &live_text("b"))]));
        ctx.hubs.deliver("s", "preview", &live_text("bc"));
        let next = ("preview_delta", r#"{"base":212,"ops":[[210,0,"c"]]}"#);
        assert_eq!(read_until(&mut early, next).await, pairs(&[next]));
        assert_eq!(read_until(&mut late, next).await, pairs(&[next]));
    }

    #[tokio::test]
    async fn device_that_did_not_announce_live_gets_every_frame_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut stream) = device_with(dir.path(), true).await;
        for tail in ["", "b", "bc"] {
            ctx.hubs.deliver("s", "preview", &live_text(tail));
            assert_eq!(read_until(&mut stream, ("preview", &live_text(tail))).await, pairs(&[("preview", &live_text(tail))]));
        }
    }

    #[test]
    fn cors_only_with_origin() {
        let mut resp = HeaderMap::new();
        cors(&HeaderMap::new(), &mut resp);
        assert!(resp.is_empty());
        let mut req = HeaderMap::new();
        req.insert(header::ORIGIN, HeaderValue::from_static("http://outra"));
        cors(&req, &mut resp);
        assert_eq!(resp[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        assert_eq!(resp[header::ACCESS_CONTROL_EXPOSE_HEADERS], "ETag");
    }

    #[tokio::test]
    async fn json_is_compressed_only_for_who_accepts() {
        let shown = serde_json::json!({"prompt": "faça a tarefa ".repeat(800)}).to_string().into_bytes();
        let plain = json_compressed(&HeaderMap::new(), shown.clone()).await;
        assert_eq!((plain.status(), &plain.headers()[header::CONTENT_TYPE]), (StatusCode::OK, &HeaderValue::from_static("application/json")));
        assert!(!plain.headers().contains_key(header::CONTENT_ENCODING), "cliente antigo recebe como antes");
        let raw = axum::body::to_bytes(plain.into_body(), usize::MAX).await.unwrap();
        assert_eq!(raw, shown);

        let asks = HeaderMap::from_iter([(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip")), (header::ORIGIN, HeaderValue::from_static("http://outra"))]);
        let packed = json_compressed(&asks, shown.clone()).await;
        assert_eq!(packed.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(packed.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(packed.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let body = axum::body::to_bytes(packed.into_body(), usize::MAX).await.unwrap();
        assert!(body.len() < raw.len());
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(body.as_ref()).read_to_end(&mut unpacked).unwrap();
        assert_eq!(unpacked, raw);
    }

    #[test]
    fn gzip_only_when_asked_and_large() {
        let big = vec![b'a'; 2048];
        let mut resp = HeaderMap::new();
        assert_eq!(maybe_gzip(&HeaderMap::new(), &mut resp, big.clone()), big);
        let mut req = HeaderMap::new();
        req.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip, deflate"));
        assert_eq!(maybe_gzip(&req, &mut resp, b"curto".to_vec()), b"curto");
        assert!(resp.get(header::CONTENT_ENCODING).is_none());
        let packed = maybe_gzip(&req, &mut resp, big.clone());
        assert_eq!(resp[header::CONTENT_ENCODING], "gzip");
        assert_eq!(resp[header::VARY], "Accept-Encoding");
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&packed[..]).read_to_end(&mut out).unwrap();
        assert_eq!(out, big);

        let mut sse = HeaderMap::new();
        sse.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
        assert_eq!(maybe_gzip(&req, &mut sse, big.clone()), big);
        assert!(sse.get(header::CONTENT_ENCODING).is_none());
    }

    #[test]
    fn diag_req_prefers_header_then_valid_query() {
        let r = axum::http::Request::builder()
            .uri("/api/sessions/s/events?diag_req=abc_1-Z")
            .body(Body::empty())
            .unwrap();
        assert_eq!(diag_req(&r), "abc_1-Z");
        let r = axum::http::Request::builder()
            .uri("/api/sessions/s/events?diag_req=tem%20espaco")
            .body(Body::empty())
            .unwrap();
        assert_eq!(diag_req(&r), "");
        let long = "x".repeat(40);
        let r = axum::http::Request::builder()
            .uri("/api/sessions/s/events?diag_req=q")
            .header("x-hangar-req", long.as_str())
            .body(Body::empty())
            .unwrap();
        assert_eq!(diag_req(&r), "x".repeat(32));
    }

    #[test]
    fn history_helpers_compose_antigravity_and_kimi_with_and_without_jsonl() {
        use hangar_conversation_transfer::{
            ConversationSource, Store, TransferPhase, TransferRecord, digest,
        };
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();

        assert!(
            history_handoff_home(crate::transcript::Provider::Antigravity, Some(home.to_path_buf())).is_some(),
            "handoff_home deve incluir Antigravity"
        );
        assert!(
            history_handoff_home(crate::transcript::Provider::Kimi, Some(home.to_path_buf())).is_some(),
            "handoff_home deve incluir Kimi"
        );

        let src = home.join("source.jsonl");
        let bytes = format!(
            "{}\n{}\n",
            serde_json::json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Contexto inicial"}]}}),
            serde_json::json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta inicial"}]}}),
        )
        .into_bytes();
        std::fs::write(&src, &bytes).unwrap();

        for (provider, name, id) in [
            ("antigravity", "sess-agy-no-jsonl", "aaaaaaaa-1111-4111-8111-111111111111"),
            ("kimi", "sess-kimi-no-jsonl", "bbbbbbbb-1111-4111-8111-111111111111"),
        ] {
            Store::new(home.join(".hangar/conversation-transfers"))
                .save(&TransferRecord {
                    id: id.into(),
                    name: name.into(),
                    source_life: "k:src1".into(),
                    phase: TransferPhase::Complete,
                    source: Some(ConversationSource {
                        path: src.to_string_lossy().into_owned(),
                        provider: "claude".into(),
                        digest: digest(&bytes),
                        selected_uuids: vec!["u1".into(), "a1".into()],
                    }),
                    origin_meta: serde_json::json!({"provider":"claude","model":"opus","key":"src1"}),
                    destination_meta: Some(serde_json::json!({"provider":provider,"model":"next","key":"dst1","lifecycle_id":"k:dst1"})),
                    boundary: None,
                    error_code: None,
                    inline_pending: None,
                })
                .unwrap();

            let info = InternalInfo {
                provider: provider.into(),
                jsonl: None,
                session_key: String::new(),
                history: serde_json::json!({}),
                headless: provider == "antigravity",
                lifecycle_id: Some("k:dst1".into()),
                cwd: None,
            };
            let events = history_without_jsonl(Some(home), name, &info, Some(50)).unwrap();
            let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
            assert_eq!(
                kinds,
                ["user_msg", "assistant_msg", "handoff"],
                "GET /history sem jsonl deve devolver histórico transferido para {provider}"
            );
        }
    }
}
