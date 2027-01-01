//! `resolve_open()`: o pedido vira o spec, na ordem do `create_session` do Python: provedor padrão →
//! herança da criadora → conta Codex padrão → regra dos 95% → padrões da sessão
//! completa → validação. Os fatos entram por `OpenFacts`; nada aqui escreve em disco.
use std::sync::LazyLock;

use hangar_core::{
    account_env::{resolve_account_path, valid_omp_profile},
    fs::without_verbatim,
};
use hangar_quota_priority::{Priority, QUOTA_LIMIT, claude_row_priority, first_pinned, row_pin};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};

use crate::{Defaults, SessionOptions, SpentAccounts, SpentMark, ULTRAFAST_REFUSED, sanitize_session_name};

use super::{Account, AccountSource, AgentProvider, BenchEnv, OpenError, PermissionMode, SPEC_VERSION, ServiceTier, SessionOpenRequest,
    SessionSpec, Surface, WorktreeSpec};

/// O que decide o provedor padrão (`_session_provider_catalog` + `choose_provider`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProviderCatalog {
    /// Na ordem de preferência (`AgentProvider::ALL`).
    pub available: Vec<AgentProvider>,
    pub connected: Vec<AgentProvider>,
    pub disconnected: Vec<AgentProvider>,
    /// `last_session_provider` cru do `runtime-config.json`.
    pub remembered: Option<String>,
}

/// `headless_default` e `jev_padrao` do servidor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerDefaults { pub headless: bool, pub jev: bool }

/// A sessão que pediu a criação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatorFacts {
    pub provider: AgentProvider,
    pub headless: bool,
    /// `Ok(None)` = conta padrão; `Err` = não deu para confirmar (pane sem pid, ambiente ilegível).
    pub config_dir: Result<Option<String>, ()>,
    /// Modo fora de `plan`, cru: do sidecar ou do transcript (Claude), do sidecar (Codex).
    pub permission_mode: Option<String>,
    pub codex_account: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexLogin { pub id: String, pub is_default: bool }

/// Como cada falha do catálogo do Codex sobe (`codex_models._call`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodexCatalogError {
    /// A escolha não existe no catálogo.
    Invalid(String),
    /// Catálogo fora do ar ou `codex` ausente: só o Fast depende dele para abrir.
    Unavailable(String),
    /// O Codex recusou ou respondeu fora do formato.
    Refused(String),
}

pub trait OpenFacts {
    /// Contas Codex que não dá para listar são erro, nunca "nenhuma".
    fn providers(&self) -> Result<ProviderCatalog, OpenError>;
    /// `Ok(None)` = não existe; registro da criadora ilegível é erro, nunca "não encontrada".
    fn creator(&self, name: &str) -> Result<Option<CreatorFacts>, OpenError>;
    fn defaults(&self) -> ServerDefaults;
    /// Padrão de modelo, esforço e permissão marcado para provedor, motor e conta do motor.
    fn saved_defaults(&self, provider: AgentProvider, engine: &str, engine_account: &str) -> Result<Option<Defaults>, String>;
    /// Opções da tela Beta salvas no servidor (`session-options.json`); `None` = nunca gravadas.
    fn session_options(&self) -> Result<Option<SessionOptions>, String>;
    /// Contas Codex com login conectado.
    fn codex_logins(&self) -> Result<Vec<CodexLogin>, OpenError>;
    /// Linhas de cota das contas Claude, Codex e Antigravity: do cache, ou depois de uma leitura curta da rede
    /// (`network`, prazo de 5 s; estourado, o que o cache tiver).
    fn quotas(&self, network: bool) -> Vec<Value>;
    /// `limit-spent.json`: pasta de conta Claude → prazo e momento do limite que ela bateu.
    fn spent_accounts(&self) -> SpentAccounts;
    /// Contas desligadas da troca automática (`disabled_accounts` de `limit-switch.json`, `<agente>:<pasta>`):
    /// a abertura também nunca as escolhe no lugar de outra. `None` = configuração ilegível.
    fn limit_switch_off(&self) -> Option<Vec<String>>;
    /// A conta Antigravity da pasta respondeu que está sem login; login que não deu para conferir não conta.
    fn antigravity_signed_out(&self, _dir: &str) -> bool { false }
    /// A abertura seguiu sem saber a cota da conta: vai ao log e ao diário, nunca à tela.
    fn quota_unknown(&self, name: &str, account: &str);
    /// A pasta com `~` expandido, se ela existe.
    fn existing_dir(&self, cwd: &str) -> Option<String>;
    /// Caminhos de conta Claude aceitos (`list_config_dirs`), comparados como texto.
    fn config_dirs(&self) -> Result<Vec<String>, OpenError>;
    /// Nomes válidos do `engines.json`.
    fn engines(&self) -> Vec<String>;
    fn engine_account(&self, engine: &str, requested: Option<&str>) -> Result<(Option<String>, Option<String>), OpenError>;
    fn supports_fast(&self, engine: Option<&str>, model: Option<&str>) -> bool;
    /// Ultra Fast: Fast no modelo, conta fixa Pro ou Pro Max e a regra do Ultra Fast no config do proxy.
    fn supports_ultrafast(&self, engine: Option<&str>, model: Option<&str>, account: Option<&str>) -> bool;
    /// Conta ChatGPT fixa do motor: confere conta e modelos e devolve o modelo sem o prefixo da conta.
    fn fixed_engine_model(&self, engine: &str, account: &str, model: Option<&str>) -> Result<String, OpenError>;
    /// Janela do modelo no catálogo do motor (`None` = o catálogo não traz o modelo ou o número).
    /// Catálogo que não responde é erro; a abertura segue com a janela desconhecida.
    fn engine_window(&self, engine: &str, model: &str, account: Option<&str>) -> Result<Option<u64>, OpenError>;
    /// Pasta da conta Codex pelo id (`resolve_account`).
    fn codex_home(&self, account_id: &str) -> Result<String, OpenError>;
    fn codex_choice(&self, home: Option<&str>, model: Option<&str>, effort: Option<&str>, tier: Option<ServiceTier>)
        -> Result<(), CodexCatalogError>;
    /// `permissions.defaultMode` cru da conta; `Err` = settings ilegível.
    fn account_mode(&self, config_dir: Option<&str>) -> Result<Option<String>, String>;
    /// Terminal, sidecar Codex ou sidecar sem terminal com este nome; `Err` = o multiplexador não respondeu.
    fn name_in_use(&self, name: &str) -> Result<bool, OpenError>;
    /// Inclui aberturas em curso; ignora só reservas pré-aquecidas quando a abertura pode tomá-las.
    fn name_claimed(&self, name: &str, take_reserved: bool) -> bool;
    /// Grupo, `then` ou fila de uma sessão antiga com este nome que ninguém vai limpar (servidor fora).
    fn name_has_leftovers(&self, name: &str) -> Result<bool, OpenError>;
    /// Troca de agente em curso no nome, confirmada pelo registro durável.
    fn transfer_busy(&self, name: &str) -> Result<bool, OpenError>;
    /// `os.path.realpath(os.path.expanduser(path))`.
    fn real_path(&self, path: &str) -> std::path::PathBuf;
    fn new_key(&self) -> String;
    fn now(&self) -> f64;
}

/// Quem pede a abertura.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenCaller {
    Owner,
    /// Só abre dentro da pasta dele, não herda de sessão do dono nem usa as contas e plugins do dono.
    /// Sem `asks_approval` o modo é o da conta, como o do dono; com ele, só os modos que pedem aprovação.
    Guest { root: std::path::PathBuf, asks_approval: bool },
}

/// O spec e o que é só da abertura: avisos para a tela, a primeira mensagem e o lembrar provedor.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Resolved {
    pub spec: SessionSpec,
    pub warnings: Vec<String>,
    /// De onde veio o agente omitido no pedido: `inherited` (a criadora), `remembered` (o último do app) ou
    /// `default`; `None` = pedido explícito ou decidido por opção exclusiva.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_source: Option<&'static str>,
    pub initial_prompt: Option<String>,
    pub remember_provider: bool,
    /// Claude sem terminal que nasce no plano: o modo da conta, para onde "Implementar o plano" volta.
    pub previous_non_plan: Option<PermissionMode>,
    /// A conversa que já existe e esta abertura retoma (Arquivo, `/resume`, restore); `None` = nova.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// Pi vindo de outra máquina noutra pasta: `(arquivo da conversa posto aqui, id novo)`; sem `resume`, a
    /// sessão nasce pelo `--fork` dele.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fork: Option<(String, String)>,
    /// A mesma sessão voltando depois do reboot: o grupo, a fila, o `then` e o par do nome são dela e ficam.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub restore: bool,
}

/// `model_args.ID_OK`, com o `\Z` do Python: quebra de linha no fim é recusada.
static MODEL_OK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9._:~/\[\]-]{1,128}\z").unwrap());
/// O id de modelo que pode ir à linha de comando: a regex e sem `-` na frente.
pub fn valid_model(model: &str) -> bool { MODEL_OK.is_match(model) && !model.starts_with('-') }

/// Modelo e variante do OpenCode têm o nome que o provedor ou a pessoa deu, e vão em JSON à API dele, nunca a um comando.
fn opencode_name(name: &str) -> bool { !name.is_empty() && name.chars().count() <= 200 && !name.chars().any(char::is_control) }

/// O modelo na forma que o agente aceita; o do OpenCode leva o provedor junto.
pub fn valid_model_of(provider: AgentProvider, model: &str) -> bool {
    if provider != AgentProvider::OpenCode { return valid_model(model); }
    opencode_name(model) && model.split_once('/').is_some_and(|(owner, id)| !owner.is_empty() && !id.is_empty())
}
static CODEX_EFFORT_OK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z]{2,32}\z").unwrap());
pub(crate) const EFFORT_CLAUDE: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const EFFORT_PI: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// `tmux` troca `.` por `_`, e o Rust já recusa nome maior que isso ao reabrir.
const NAME_MAX: usize = 64;

fn truthy(value: &Option<String>) -> bool { value.as_deref().is_some_and(|v| !v.is_empty()) }

fn conflict(msg: impl Into<String>) -> OpenError { OpenError::new(409, "erro_criacao_sessao", msg) }

/// Decide a configuração da sessão com os fatos da abertura atual.
///
/// # Errors
///
/// Devolve a recusa da abertura quando a escolha é inválida ou um fato obrigatório
/// não pode ser confirmado.
pub fn resolve_open(request: &SessionOpenRequest, caller: &OpenCaller, facts: &dyn OpenFacts) -> Result<Resolved, OpenError> {
    let mut used_saved_choice = false;
    let reads = QuotaReads::default();
    match resolve_with(request, caller, facts, true, &mut used_saved_choice, &reads) {
        // Modelo ou esforço salvos que deixaram de valer (catálogo mudou) não travam toda abertura.
        Err(error) if used_saved_choice => {
            let mut resolved = resolve_with(request, caller, facts, false, &mut used_saved_choice, &reads)?;
            resolved.warnings.push(format!("o modelo ou esforço do padrão salvo não vale para esta abertura ({}); ficou sem eles", error.msg));
            Ok(resolved)
        }
        other => other,
    }
}

/// O que a regra de cota leu e registrou numa abertura: a segunda passada sem o padrão salvo reaproveita.
#[derive(Default)]
struct QuotaReads { network: std::cell::OnceCell<Vec<Value>>, unknown_reported: std::cell::Cell<bool> }

fn resolve_with(request: &SessionOpenRequest, caller: &OpenCaller, facts: &dyn OpenFacts, saved_choice: bool,
                used_saved_choice: &mut bool, reads: &QuotaReads) -> Result<Resolved, OpenError> {
    let guest = matches!(caller, OpenCaller::Guest { .. });
    let asks_approval = matches!(caller, OpenCaller::Guest { asks_approval: true, .. });
    let mut warnings = Vec::new();
    // O omitido vem da criadora; `inherit: false` deixa tudo no padrão da conta. O convidado
    // nunca herda conta nem modo de uma sessão do dono, e nem fica sabendo dela.
    let creator = request.creator.as_deref().filter(|_| request.inherit != Some(false) && !guest);
    let creator_info = match creator { Some(name) => facts.creator(name)?, None => None };
    // Provedor omitido: opção exclusiva de um provedor decide; senão o da criadora (o par quer o mesmo
    // agente), e só sem criadora o padrão do servidor.
    let (provider, provider_source) = match decided_provider(request)? {
        Some(provider) => (provider, None),
        None => match &creator_info {
            Some(info) => (info.provider, Some("inherited")),
            None => {
                let catalog = facts.providers()?;
                let chosen = choose_provider(&catalog);
                let remembered = catalog.remembered.as_deref().and_then(AgentProvider::parse) == Some(chosen);
                (chosen, Some(if remembered { "remembered" } else { "default" }))
            }
        },
    };
    if request.engine_binding.is_some() && (guest || provider != AgentProvider::Claude || request.engine.as_deref().is_none_or(str::is_empty)) {
        return Err(OpenError::new(400, "erro_cliproxy_conta", "O vínculo ChatGPT só vale para Claude com motor do proxy local."));
    }
    let bound_request;
    let mut engine_binding = None;
    let request = if !guest && provider == AgentProvider::Claude && let Some(engine) = request.engine.as_deref().filter(|e| !e.is_empty()) {
        let (account, binding) = facts.engine_account(engine, request.engine_account.as_deref())?;
        engine_binding = binding;
        if request.engine_binding.as_ref().is_some_and(|expected| engine_binding.as_ref() != Some(expected)) {
            return Err(OpenError::new(409, "erro_cliproxy_conta", "A conta vinculada ao motor mudou. Reabra a tela de nova sessão."));
        }
        if request.resume_engine_binding.as_ref().is_some_and(|expected| engine_binding.as_ref() != Some(expected)) {
            return Err(OpenError::new(409, "erro_cliproxy_conta", "O vínculo do motor mudou desde o fechamento da conversa."));
        }
        if request.resume_existing && request.resume_engine_binding.is_none() && request.engine_account.is_none() && account.is_some() {
            return Err(OpenError::new(409, "erro_cliproxy_conta", "Selecione a conta vinculada ao motor antes de retomar a conversa."));
        }
        bound_request = SessionOpenRequest { engine_account: account, ..request.clone() };
        &bound_request
    } else { request };
    // O padrão salvo pelo dono preenche o que o pedido não disse e vence a criadora; a permissão
    // dela só vale quando o pedido traz `inherit: true`.
    let saved = if guest { None } else {
        match facts.saved_defaults(provider, request.engine.as_deref().unwrap_or_default(), request.engine_account.as_deref().unwrap_or_default()) {
            Ok(saved) => saved,
            Err(reason) => {
                warnings.push(format!("não consegui ler o padrão salvo da abertura ({reason}); ele não foi aplicado"));
                None
            }
        }
    };
    let clean = request.bench_env == Some(BenchEnv::Clean);
    // Code Mode omitido: o da tela Beta, que só vale com a conversa nova ligada. O limpo não leva padrão salvo.
    let code_mode = provider == AgentProvider::Claude && match request.code_mode {
        Some(asked) => asked,
        None if guest || clean => false,
        None => match facts.session_options() {
            Ok(options) => options.is_some_and(|o| o.conversation_beta && o.code_mode),
            Err(reason) => {
                warnings.push(format!("não consegui ler as opções salvas da abertura ({reason}); o Code Mode não foi aplicado"));
                false
            }
        },
    };
    let saved_permission = saved.as_ref().filter(|_| request.permission_mode.is_none())
        .map(|saved| saved.permission.clone()).filter(|mode| !mode.is_empty());
    // Com `inherit: true` o modo da criadora vem primeiro e o salvo só cobre a falta dele.
    let saved_first = request.inherit != Some(true);
    // O Codex com terminal recusa modo pedido; o salvo segue como o herdado.
    let saved_codex_mode = saved_permission.as_deref().filter(|_| provider == AgentProvider::Codex).and_then(PermissionMode::codex);
    // Só o pedido explícito recusa: o `manual` salvo como padrão é descartado com terminal.
    let asked_manual = provider == AgentProvider::Antigravity
        && request.permission_mode.as_deref().and_then(PermissionMode::antigravity) == Some(PermissionMode::Manual);
    let filled;
    let request = match &saved {
        Some(saved) => {
            let mut pick = |asked: &Option<String>, value: &str| match asked.clone().filter(|v| !v.is_empty()) {
                Some(asked) => Some(asked),
                None if saved_choice && !value.is_empty() => { *used_saved_choice = true; Some(value.to_owned()) }
                None => asked.clone(),
            };
            filled = SessionOpenRequest {
                model: pick(&request.model, &saved.model),
                effort: pick(&request.effort, &saved.effort),
                permission_mode: request.permission_mode.clone()
                    .or_else(|| saved_permission.clone().filter(|_| saved_first && provider != AgentProvider::Codex)),
                ..request.clone()
            };
            &filled
        }
        None => request,
    };
    let explicit_default_antigravity = provider == AgentProvider::Antigravity
        && request.config_dir.as_deref().is_some_and(|dir| dir.trim().eq_ignore_ascii_case("default"));
    let explicit_account = request.config_dir.is_some();
    let mut config_dir = if explicit_default_antigravity { None } else { request.config_dir.clone() };
    let mut codex_account = request.codex_account.clone();
    let mut headless = request.headless;
    // `default` é o nome que o Claude Code dá ao manual (`claude --permission-mode default`).
    let mut permission = request.permission_mode.clone()
        .map(|mode| if provider == AgentProvider::Claude && mode == "default" { "manual".to_owned() } else { mode });
    // O convidado marcado para pedir aprovação nunca escolhe um modo em que o agente age sozinho.
    if asks_approval && let Some(mode) = permission.as_deref() && PermissionMode::named_acts_alone(mode) {
        return Err(OpenError::new(403, GUEST_MODE_REFUSED, "o convidado não abre sessão num modo que age sem pedir aprovação")
            .with_params(json!({"mode": mode})));
    }
    // Fora do `permission`: o pedido explícito num Codex com terminal continua recusado, o herdado não.
    let mut inherited_codex_mode = None;
    let mut creator_mode_unknown = false;
    let mut source = if explicit_account { AccountSource::Explicit } else { AccountSource::Default };

    if let Some(creator) = creator {
        match creator_info.as_ref() {
            None => warnings.push(format!("sessão criadora '{creator}' não encontrada; nada foi herdado")),
            Some(info) => {
                // Só herda `config_dir` entre provedores com o mesmo tipo de conta (Claude/Pi/Omp ou Antigravity->Antigravity).
                let claude_account = |p| matches!(p, AgentProvider::Claude | AgentProvider::Pi | AgentProvider::Omp);
                let inherit_config_dir = (claude_account(provider) && claude_account(info.provider) && !truthy(&request.omp_profile))
                    || (provider == AgentProvider::Antigravity && info.provider == AgentProvider::Antigravity);
                if config_dir.is_none() && !explicit_default_antigravity && inherit_config_dir {
                    // Nascer na padrão calado gastaria a cota de quem ninguém escolheu.
                    config_dir = info.config_dir.clone().map_err(|()| OpenError::new(409, "erro_conta_criadora", format!(
                        "não consegui confirmar a conta da sessão '{creator}' — escolha a conta (`conta` no MCP, `--conta` no hangar-send)")))?;
                    source = AccountSource::Inherited;
                }
                // Para o Codex: a conta Codex da criadora Codex.
                if provider == AgentProvider::Codex && codex_account.is_none() && info.provider == AgentProvider::Codex {
                    codex_account = Some(info.codex_account.clone().unwrap_or_else(|| "default".into()));
                    source = AccountSource::Inherited;
                }
                // A conta adicional do Antigravity já decide sem terminal: a superfície da criadora não conta.
                let agy_extra = provider == AgentProvider::Antigravity && config_dir.is_some();
                if headless.is_none() && !agy_extra && matches!(provider, AgentProvider::Claude | AgentProvider::Codex | AgentProvider::Antigravity | AgentProvider::OpenCode) && !request.read_only {
                    headless = Some(info.headless);
                }
                // O 1º recado de uma criadora em bypass para uma irmã em Manual fica retido no receptor.
                if permission.is_none() && provider == AgentProvider::Claude
                    && matches!(info.provider, AgentProvider::Claude | AgentProvider::Codex)
                {
                    match creator_mode(info) {
                        Some(mode) => permission = Some(mode.name().to_owned()),
                        None => warnings.push(format!("não consegui ler o modo de permissão de '{creator}'; vale o padrão da conta")),
                    }
                }
                if permission.is_none() && provider == AgentProvider::OpenCode
                    && matches!(info.provider, AgentProvider::Claude | AgentProvider::Codex | AgentProvider::Antigravity | AgentProvider::OpenCode)
                {
                    match creator_opencode_mode(info) {
                        Some(mode) => permission = Some(mode.name().to_owned()),
                        None => creator_mode_unknown = true,
                    }
                }
                if permission.is_none() && (saved_codex_mode.is_none() || !saved_first) && provider == AgentProvider::Codex
                    && matches!(info.provider, AgentProvider::Claude | AgentProvider::Codex)
                {
                    inherited_codex_mode = creator_codex_mode(info);
                    if inherited_codex_mode.is_none() {
                        warnings.push(format!("não consegui ler o modo de permissão de '{creator}'; vale o padrão da conta"));
                    }
                }
            }
        }
    }

    let inherited_codex_mode = if saved_first { saved_codex_mode.or(inherited_codex_mode) } else { inherited_codex_mode.or(saved_codex_mode) };
    if permission.is_none() && matches!(provider, AgentProvider::Claude | AgentProvider::Kimi | AgentProvider::OpenCode) {
        permission = saved_permission.filter(|_| !saved_first);
    }

    // A padrão herdada é a mesma escolha de ninguém ter pedido conta: desconectada, troca igual.
    let mut default_disconnected = false;
    let unchosen = codex_account.is_none() || (source == AccountSource::Inherited && codex_account.as_deref() == Some("default"));
    // As outras contas Codex são do dono: o convidado fica na padrão.
    if provider == AgentProvider::Codex && unchosen && !guest {
        let connected = facts.codex_logins()?;
        if let Some(first) = connected.first().filter(|_| !connected.iter().any(|login| login.is_default)) {
            codex_account = Some(first.id.clone());
            default_disconnected = true;
        }
    }

    // Conta a 95% ou mais sai da escolha, mesmo a mandada pela tela: a sessão nasce na de mais folga,
    // sem perguntar, e a tela mostra o aviso. `force_account` mantém a pedida.
    let explicit = if provider == AgentProvider::Codex { request.codex_account.is_some() } else { explicit_account };
    if request.force_account && !explicit {
        return Err(OpenError::new(422, "erro_forcar_conta_sem_conta", "force_account precisa da conta pedida (config_dir ou codex_account)"));
    }
    let quota_rule = match provider {
        // A conta que o convidado escolheu não troca por outra do dono.
        AgentProvider::Claude => !truthy(&request.engine) && !(guest && explicit),
        AgentProvider::Codex => !guest && !request.account_bound,
        _ => false,
    };
    if quota_rule {
        let name = request.name.as_deref().unwrap_or_default();
        let current = if provider == AgentProvider::Codex { codex_account.as_deref().or(Some("default")) } else { config_dir.as_deref() };
        // Conta que ninguém escolheu (omitida ou herdada) segue a ordem do dono e, no Claude, a folga por hora até o reset;
        // retomar fica na dona da conversa.
        let rotate = !explicit && !request.resume_existing;
        let switch = match quota_check(provider, current, facts, reads, rotate) {
            QuotaCheck::Room => None,
            // Rotação é o comportamento normal, não falha: vai ao log, não aos avisos da tela.
            QuotaCheck::Sooner { current, best } => {
                tracing::info!(session = name, from = %current.id, to = %best.id, "outra conta tem a vez, pela ordem do dono ou pela folga por hora até o reset semanal");
                Some((None, best))
            }
            QuotaCheck::Exhausted { current, .. } if request.force_account => {
                warnings.push(format!("conta {} com {:.0}% de uso; aberta nela a pedido", current.label, current.usage.unwrap_or(100.0)));
                None
            }
            // Ninguém escolheu a conta: nascer numa de cota lida evita gastar às cegas uma que pode estar no fim.
            QuotaCheck::Unknown { current, best: Some(best) } if !explicit =>
                Some((Some(format!("cota da conta {} não pôde ser lida; a sessão nasceu em {}", current.label, best.label)), best)),
            // A escolhida fica. Nenhuma conta com cota lida: decisão em aberto com o usuário, fica na pedida.
            QuotaCheck::Unknown { current, .. } => {
                if !reads.unknown_reported.replace(true) { facts.quota_unknown(name, &current.id); }
                None
            }
            QuotaCheck::Exhausted { current, best: None } => {
                tracing::warn!(code = "open_quota_no_room", session = name, account = %current.id,
                    "conta com {:.0}% de uso e nenhuma outra com folga; a sessão segue nela", current.usage.unwrap_or(100.0));
                None
            }
            QuotaCheck::Exhausted { current, best: Some(best) } =>
                Some((Some(format!("conta {} com {:.0}% de uso; a sessão nasceu em {}", current.label, current.usage.unwrap_or(100.0), best.label)), best)),
        };
        // A troca nunca faz a abertura falhar: conta Codex que recusa a escolha do pedido é "nenhuma melhor".
        let switch = switch.filter(|(_, best)| provider != AgentProvider::Codex || codex_fits(request, &best.choice, facts)
            || { tracing::warn!(code = "open_quota_switch_refused", session = name, account = %best.id,
                "a conta de mais folga recusa a escolha do pedido; a sessão segue na pedida"); false });
        if let Some((warning, best)) = switch {
            if provider == AgentProvider::Codex { codex_account = Some(best.choice) } else { config_dir = Some(best.choice) }
            if let Some(warning) = warning {
                tracing::warn!("create_session {name}: {warning}");
                warnings.push(warning);
            }
            source = AccountSource::Quota;
        }
    }

    // Depois da ordem do dono e da cota, para citar a conta em que a sessão de fato nasce.
    if default_disconnected && let Some(account) = &codex_account {
        warnings.push(format!("A conta Codex padrão não está conectada; a sessão usa a conta {account}."));
    }

    // No terminal do OpenCode quem está nele responde às permissões e roda comando: o convidado que pede aprovação fica no chat.
    if provider == AgentProvider::OpenCode && asks_approval { headless = Some(true); }
    // A conta adicional do Antigravity só existe sem terminal: escolher a conta já decide a superfície.
    let headless = headless.unwrap_or_else(|| {
        !request.read_only && ((provider == AgentProvider::Antigravity && config_dir.is_some())
            || (matches!(provider, AgentProvider::Claude | AgentProvider::Codex | AgentProvider::Antigravity | AgentProvider::OpenCode) && facts.defaults().headless))
    });
    // Com terminal o `agy` só abre a conta padrão: a ordem do dono vale na sessão que já nasce sem ele.
    if provider == AgentProvider::Antigravity && headless && !guest && !explicit_account && !request.resume_existing
        && let Some(first) = pinned_antigravity(facts) && first != config_dir
    {
        config_dir = first;
        source = AccountSource::Quota;
    }
    // Pedido explícito de `manual` no Antigravity com terminal: ele abriria em `auto`, que roda comando sem perguntar.
    if asked_manual && !headless {
        return Err(OpenError::new(409, "erro_permissao_manual_sem_terminal",
            "o Antigravity com terminal não abre no modo que pergunta antes de agir; use sem terminal ou outro modo"));
    }
    let model = validate(request, caller, provider, headless, config_dir.as_deref(), codex_account.as_deref(), permission.as_deref(), facts)?;
    validate_bench(request, provider, headless)?;
    let raw = match &request.name {
        Some(raw) => raw.clone(),
        None => unique_name(&request.name_base.clone().unwrap_or_else(|| folder_base(&request.cwd)), request.take_reserved_name, facts)?,
    };
    let name = validate_name(&raw, provider, headless, request, facts)?;
    // As telas mandam o nome da pasta que elas mesmas calculam: vale o formato, não quem mandou.
    let name_auto = folder_pattern(&name, &request.cwd);

    let surface = if headless { Surface::Headless } else { Surface::Terminal };
    // O padrão da conta costuma ser o bypass: o convidado marcado fica no que pergunta.
    let guest_mode = if asks_approval { PermissionMode::guest_default(provider, surface) } else { None };
    let permission_mode = match provider {
        AgentProvider::Claude => Some(match (permission.as_deref(), guest_mode) {
            // `validate` já recusou o modo fora da lista.
            (Some(mode), _) => PermissionMode::claude(mode).unwrap_or(PermissionMode::BypassPermissions),
            (None, Some(mode)) => mode,
            // Sem escolha nem criadora vale o modo da conta.
            (None, None) => account_mode(config_dir.as_deref(), facts)?,
        }),
        // O lançador do Codex sem modo abre em Full Access (`sem_terminal.MODO_PADRAO`).
        AgentProvider::Codex => Some(permission.as_deref().and_then(PermissionMode::codex).or(inherited_codex_mode).or(guest_mode)
            .unwrap_or(PermissionMode::FullAccess)),
        // Sem escolha, o `agy` abre no modo padrão dele. Com terminal não há como abrir no modo que pergunta
        // (`--mode` só aceita accept-edits, auto e plan): um `manual` salvo como padrão não vale ali.
        AgentProvider::Kimi => permission.as_deref().and_then(PermissionMode::kimi),
        // Ficam nas regras do próprio OpenCode a retomada sem escolha, que ninguém abriu em bypass agora, e a filha de quem
        // não tem modo conhecido, que não pode nascer mais solta que a criadora.
        AgentProvider::OpenCode => permission.as_deref().and_then(PermissionMode::opencode).or(guest_mode).or_else(|| {
            if request.resume_existing || creator_mode_unknown { return None; }
            // O padrão salvo do dono vale também para o convidado: sem isso ele abriria mais solto que o dono.
            let owner = if guest { facts.saved_defaults(provider, "", "").ok()?.and_then(|saved| PermissionMode::opencode(&saved.permission)) } else { None };
            owner.or_else(|| machine_default("OpenCode", facts, &mut warnings))
        }),
        // O `manual` salvo que não vale com terminal cai no mesmo padrão que a tela mostra (`account_permission`).
        AgentProvider::Antigravity => permission.as_deref().and_then(PermissionMode::antigravity)
            .filter(|mode| headless || *mode != PermissionMode::Manual)
            .or(guest_mode)
            .or_else(|| machine_default("Antigravity", facts, &mut warnings)),
        _ => None,
    };
    let cwd = facts.existing_dir(&request.cwd).unwrap_or_else(|| request.cwd.clone());
    let engine = request.engine.as_deref().filter(|e| !e.is_empty());
    let (context_window, context_window_unknown) = match (engine, model.as_deref().filter(|m| !m.is_empty())) {
        (Some(engine), Some(model)) => match facts.engine_window(engine, model, request.engine_account.as_deref()) {
            Ok(window) => (window, false),
            // Provedor fora do ar não impede abrir (escolha do Python); a janela fica
            // desconhecida no spec e é relida em cada reabertura.
            Err(error) => {
                tracing::warn!(code = error.code, "janela do motor não lida na abertura; a sessão abre sem ela");
                (None, true)
            }
        },
        _ => (None, false),
    };
    let account = match (provider, engine) {
        (AgentProvider::Antigravity, _) => Account::Antigravity { gemini_home: config_dir.clone() },
        // Provedores e chaves são os que o próprio OpenCode tem.
        (AgentProvider::OpenCode, _) => Account::Default,
        (AgentProvider::Codex, _) => Account::Codex { account_id: codex_account.unwrap_or_else(|| "default".into()) },
        (_, Some(engine)) => Account::Engine {
            name: engine.into(), account: request.engine_account.clone(), binding: engine_binding, config_dir: config_dir.clone(), context_window,
            context_window_unknown,
        },
        (AgentProvider::Omp, _) if truthy(&request.omp_profile) => Account::Omp {
            profile: request.omp_profile.clone().unwrap_or_default(), config_dir: config_dir.clone(),
        },
        (_, None) => config_dir.clone().map_or(Account::Default, |config_dir| Account::Claude { config_dir }),
    };
    // Velocidade só onde existe: Normal num motor sem Fast não vira `--service-tier default` no corpo do provedor.
    let service_tier = match provider {
        AgentProvider::Codex => request.service_tier,
        AgentProvider::Claude => request.service_tier
            .filter(|tier| tier.is_fast() || facts.supports_fast(request.engine.as_deref(), request.model.as_deref())),
        _ => None,
    };
    let branch = request.branch.clone().or_else(|| (request.branch_from_name && request.new_branch).then(|| name.clone()));
    let spec = SessionSpec {
        version: SPEC_VERSION, key: facts.new_key(), name, cwd, provider,
        surface,
        account, account_source: source, model, effort: request.effort.clone(), service_tier,
        permission_mode, subagent_model: request.subagent_model.clone(), customizations: request.claude_customizations.clone(),
        jev: request.jev.unwrap_or_else(|| !clean && facts.defaults().jev),
        code_mode, read_only: request.read_only,
        worktree: branch.map(|branch| WorktreeSpec { branch, new_branch: request.new_branch, base: request.base.clone(), path: None,
            fresh: request.placed && !guest, origin: None }),
        creator: request.creator.clone(), created_at: facts.now(), conversation: None,
        name_auto: Some(name_auto), rename_suggestion: None, rename_weak_at: None, rename_dismissed: false, cwd_origin: None,
        description: None, description_suggestion: None, description_auto_done: false,
        hooks_off: request.disable_hooks, auto_continue_off: request.bench_env.is_some(), scheduled_task: request.scheduled_task.clone(),
        bench_env: request.bench_env,
        bench_isolation: request.bench_isolation.clone(),
    };
    // Nascer já no plano sem terminal deixaria a sessão sem modo de base. O ilegível vale bypass, como o
    // `modo_da_conta` do Python: o modo pedido já está escolhido, só a volta do plano depende dele.
    let previous_non_plan = (spec.surface == Surface::Headless && spec.permission_mode == Some(PermissionMode::Plan))
        .then(|| guest_mode.unwrap_or_else(|| account_mode(spec.account.config_dir(), facts).unwrap_or(PermissionMode::BypassPermissions)));
    // Só a abertura do dono muda o provedor lembrado; a da bancada não grava preferência.
    Ok(Resolved { spec, warnings, provider_source, initial_prompt: request.initial_prompt.clone(),
        remember_provider: request.remember_provider && !guest && request.bench_env.is_none(),
        previous_non_plan, resume: None, fork: None, restore: false })
}

/// A recusa do modo pedido pelo convidado (abertura e rotas de troca de modo).
pub const GUEST_MODE_REFUSED: &str = "erro_convidado_modo_permissao";

/// `_session_provider_catalog` com os logins já lidos: conectado se algum login diz que sim (Claude
/// também com motor configurado); desconectado só se todos dizem que não. Ilegível não conta.
pub fn provider_catalog(available: Vec<AgentProvider>, claude_logins: &[Option<bool>], engines: bool,
                        codex_states: &[String], remembered: Option<String>) -> ProviderCatalog {
    let (mut connected, mut disconnected) = (Vec::new(), Vec::new());
    if available.contains(&AgentProvider::Claude) {
        if claude_logins.contains(&Some(true)) || engines {
            connected.push(AgentProvider::Claude);
        } else if !claude_logins.is_empty() && claude_logins.iter().all(|login| *login == Some(false)) {
            disconnected.push(AgentProvider::Claude);
        }
    }
    if available.contains(&AgentProvider::Codex) {
        if codex_states.iter().any(|s| s == "connected") {
            connected.push(AgentProvider::Codex);
        } else if !codex_states.is_empty() && codex_states.iter().all(|s| s == "disconnected") {
            disconnected.push(AgentProvider::Codex);
        }
    }
    ProviderCatalog { available, connected, disconnected, remembered }
}

/// O provedor que o próprio pedido decide: o nomeado ou, sem nome, o dono da opção exclusiva.
pub fn decided_provider(request: &SessionOpenRequest) -> Result<Option<AgentProvider>, OpenError> {
    Ok(match &request.provider {
        Some(name) => Some(AgentProvider::parse(name)
            .ok_or_else(|| OpenError::new(400, "erro_provider_sessao_invalido", "provider invalido"))?),
        None if request.config_dir.is_some() || truthy(&request.engine) || request.subagent_model.is_some() => Some(AgentProvider::Claude),
        None if request.codex_account.is_some() => Some(AgentProvider::Codex),
        None if truthy(&request.omp_profile) => Some(AgentProvider::Omp),
        None => None,
    })
}

/// `session_defaults.choose_provider`.
pub fn choose_provider(catalog: &ProviderCatalog) -> AgentProvider {
    let remembered = catalog.remembered.as_deref().and_then(AgentProvider::parse)
        .filter(|p| catalog.available.contains(p) && (!catalog.disconnected.contains(p) || catalog.connected.is_empty()));
    remembered
        .or_else(|| catalog.available.iter().copied().find(|p| catalog.connected.contains(p)))
        .or_else(|| catalog.available.first().copied())
        .unwrap_or(AgentProvider::Claude)
}

/// Como a conta entrou, para quem decide gasto sem uma pessoa na tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login { Subscription, ApiKey, SignedOut, Unknown }

/// Sem conta escolhida, a abertura parte da padrão ou, com ela deslogada, da primeira conectada, e só sai dela para uma
/// de cota lida, que a conta por chave não tem: decide a conta de partida. `logins` vem com a padrão na frente.
/// Login que não se leu conta como chave: na dúvida, o dono decide.
pub fn charged_by_key(logins: &[Login]) -> bool { matches!(first_login(logins), Some(Login::ApiKey | Login::Unknown)) }

fn first_login(logins: &[Login]) -> Option<Login> { logins.iter().copied().find(|login| *login != Login::SignedOut) }

/// O agente da tarefa agendada que não diz qual. O último usado fica de fora: qualquer sessão aberta no app o troca. Login
/// ilegível não tira o Claude, para uma falha de leitura não gravar outro; sem assinatura nenhuma, não há escolha.
pub fn task_provider(available: &[AgentProvider], claude: &[Login], codex: &[Login]) -> Option<AgentProvider> {
    let signed_out = !claude.is_empty() && claude.iter().all(|login| *login == Login::SignedOut);
    if available.contains(&AgentProvider::Claude) && !signed_out && first_login(claude) != Some(Login::ApiKey) {
        return Some(AgentProvider::Claude);
    }
    if available.contains(&AgentProvider::Codex) && first_login(codex) == Some(Login::Subscription) {
        return Some(AgentProvider::Codex);
    }
    // Máquina que nunca teve Claude nem Codex continua rodando as tarefas dela.
    if available.contains(&AgentProvider::Claude) || available.contains(&AgentProvider::Codex) {
        return None;
    }
    [AgentProvider::Kimi, AgentProvider::Antigravity].into_iter().find(|provider| available.contains(provider))
}

/// `_creator_permission_mode` / `_codex_as_claude_mode`: o modo da criadora no nome do `--permission-mode`.
pub fn creator_mode(info: &CreatorFacts) -> Option<PermissionMode> {
    let raw = info.permission_mode.as_deref()?;
    if info.provider == AgentProvider::Codex {
        // Chave exata do `PERMISSION_POLICIES`, sem a tolerância de maiúscula da abertura.
        return Some(match PermissionMode::CODEX.into_iter().find(|m| m.name() == raw)? {
            PermissionMode::FullAccess => PermissionMode::BypassPermissions,
            PermissionMode::ApproveForMe => PermissionMode::AcceptEdits,
            _ => PermissionMode::Manual,
        });
    }
    PermissionMode::claude(if raw == "default" { "manual" } else { raw }).filter(|m| *m != PermissionMode::Plan)
}

/// Modo da criadora numa sessão OpenCode, que não tem os modos auto e não perguntar do Claude: eles viram o que pergunta.
fn creator_opencode_mode(info: &CreatorFacts) -> Option<PermissionMode> {
    if !matches!(info.provider, AgentProvider::Claude | AgentProvider::Codex) { return info.permission_mode.as_deref().and_then(PermissionMode::opencode); }
    Some(match creator_mode(info)? {
        mode @ (PermissionMode::BypassPermissions | PermissionMode::AcceptEdits) => mode,
        _ => PermissionMode::Manual,
    })
}

/// Modo da criadora numa sessão Codex: a nova nunca é mais permissiva que ela. Codex para Codex pelo
/// nome; do Claude, o inverso do `_codex_as_claude_mode` (bypass → Full Access, acceptEdits →
/// Approve for me, manual → Ask for approval), e os modos sem imagem no Codex (auto, dontAsk, plan)
/// vão para Ask for approval, o mais restrito.
pub fn creator_codex_mode(info: &CreatorFacts) -> Option<PermissionMode> {
    let raw = info.permission_mode.as_deref()?;
    if info.provider == AgentProvider::Codex {
        return PermissionMode::CODEX.into_iter().find(|m| m.name() == raw);
    }
    Some(match PermissionMode::claude(if raw == "default" { "manual" } else { raw })? {
        PermissionMode::BypassPermissions => PermissionMode::FullAccess,
        PermissionMode::AcceptEdits => PermissionMode::ApproveForMe,
        _ => PermissionMode::AskForApproval,
    })
}

/// O modo de quem não escolheu nem salvou padrão; settings ilegível vira aviso da abertura.
fn machine_default(agent: &str, facts: &dyn OpenFacts, warnings: &mut Vec<String>) -> Option<PermissionMode> {
    let claude = facts.account_mode(None);
    if let Err(reason) = &claude {
        warnings.push(format!("não consegui ler o modo padrão do Claude ({reason}); o {agent} abre no padrão dele"));
    }
    antigravity_default(&claude)
}

/// O "padrão" do Antigravity e do OpenCode é o do Claude principal da máquina (`permissions.defaultMode`; sem ele, o
/// bypass, como na sessão Claude). Bypass, aceitar edições e plano valem nos dois; manual, auto e não perguntar ficam no
/// padrão do próprio agente. Settings ilegível não impede abrir: fica o padrão do agente.
pub fn antigravity_default(claude_mode: &Result<Option<String>, String>) -> Option<PermissionMode> {
    let mode = match claude_mode {
        Ok(Some(raw)) => PermissionMode::claude(if raw == "default" { "manual" } else { raw })?,
        Ok(None) => PermissionMode::BypassPermissions,
        Err(_) => return None,
    };
    matches!(mode, PermissionMode::BypassPermissions | PermissionMode::AcceptEdits | PermissionMode::Plan).then_some(mode)
}

/// `modo_da_conta`: `default` vira `manual`; ausente ou desconhecido, o padrão do app (bypass).
/// Settings ilegível recusa: cair no modo mais permissivo pareceria escolha de quem abriu.
fn account_mode(config_dir: Option<&str>, facts: &dyn OpenFacts) -> Result<PermissionMode, OpenError> {
    match facts.account_mode(config_dir) {
        Ok(Some(mode)) => Ok(PermissionMode::claude(if mode == "default" { "manual" } else { &mode }).unwrap_or(PermissionMode::BypassPermissions)),
        Ok(None) => Ok(PermissionMode::BypassPermissions),
        Err(reason) => Err(OpenError::new(409, "erro_modo_padrao_ilegivel",
            format!("não consegui ler o modo padrão da conta ({reason}); escolha o modo de permissão"))),
    }
}

/// Uma conta Claude ou Codex na regra de cota.
#[derive(Debug)]
struct QuotaAccount {
    /// O id da credencial (`claude:<pasta>`, `codex:<pasta>`), o mesmo de `/api/credenciais`.
    id: String,
    label: String,
    usage: Option<f64>,
    /// Leitura atual (`lida`): só ela serve de destino; a guardada de antes do token vencer, não.
    read: bool,
    active: bool,
    /// O valor do pedido (`config_dir` ou `codex_account`) que abre nesta conta.
    choice: String,
    /// `None` sem uso conhecido.
    priority: Option<Priority>,
}

#[derive(Debug)]
enum QuotaCheck { Room, Unknown { current: QuotaAccount, best: Option<QuotaAccount> }, Exhausted { current: QuotaAccount, best: Option<QuotaAccount> },
    /// Abaixo do limite, mas outra vem antes na ordem do dono ou tem mais folga por hora até o reset: só para a conta
    /// que ninguém escolheu.
    Sooner { current: QuotaAccount, best: QuotaAccount } }

/// Uso conhecido: a janela mais cheia da leitura (a guardada de antes do token vencer também vale) e
/// 100% enquanto a marca do limite não foi superada por uma leitura posterior com folga.
fn quota_usage(row: Option<&Value>, spent: Option<&SpentMark>, now: f64) -> Option<f64> {
    let read = row.filter(|row| row["estado"] == "lida" || row["ts"].is_number())
        // Janela que já virou (reset no passado) recomeçou do zero; a leitura guardada ficaria 100% para sempre.
        .and_then(|row| row["janelas"].as_array()?.iter()
            // A janela de um modelo só trava aquele modelo; a conta vale pelas gerais.
            .filter(|w| w["por_modelo"] != true)
            .filter_map(|w| if w["reset_ts"].as_f64().is_some_and(|r| r <= now) { Some(0.) } else { w["pct"].as_f64() })
            .reduce(f64::max));
    read.into_iter().chain(spent.and_then(|mark|mark.blocking_until(row,now)).map(|_| 100.0)).reduce(f64::max)
}

/// A conta atual e as outras do mesmo provedor; `None` = conta que a regra não alcança (Codex sem pasta).
fn quota_accounts(provider: AgentProvider, current: Option<&str>, rows: &[Value], spent: &SpentAccounts,
                  facts: &dyn OpenFacts) -> Option<(QuotaAccount, Vec<QuotaAccount>)> {
    let now = facts.now();
    let read = |row: Option<&Value>| row.is_some_and(|row| row["estado"] == "lida");
    let label = |row: Option<&Value>, fallback: &str| row.and_then(|row| row["label"].as_str()).map_or_else(|| fallback.to_owned(), str::to_owned);
    if provider == AgentProvider::Codex {
        let current = current.unwrap_or("default");
        let account = |id: &str| -> Option<QuotaAccount> {
            let home = facts.codex_home(id).ok()?;
            let row = rows.iter().find(|row| row["provedor"] == "codex"
                && row["id"].as_str().and_then(|i| i.strip_prefix("codex:")).is_some_and(|path| same_dir(path, &home)));
            let usage = quota_usage(row, None, now);
            Some(QuotaAccount { id: row.and_then(|r| r["id"].as_str()).map_or_else(|| format!("codex:{home}"), str::to_owned),
                label: label(row, id), usage, read: read(row), active: false,
                choice: id.to_owned(), priority: usage.map(|usage| Priority::from_usage(usage).pinned_at(row.and_then(row_pin))) })
        };
        let others = facts.codex_logins().unwrap_or_default().iter().filter(|login| login.id != current)
            .filter_map(|login| account(&login.id)).collect();
        return Some((account(current)?, others));
    }
    let spent_mark = |path: &str| spent.iter().find(|(dir, _)| same_dir(dir, path)).map(|(_, mark)| mark);
    let account = |row: &Value| -> Option<QuotaAccount> {
        let path = row["id"].as_str()?.strip_prefix("claude:")?;
        let usage = quota_usage(Some(row), spent_mark(path), now);
        // A marca de limite gasto já pôs o uso em 100%; a leitura, que ainda não a viu, não decide.
        let priority = usage.map(|usage| (usage < QUOTA_LIMIT).then(|| claude_row_priority(row, now)).flatten()
            .unwrap_or_else(|| Priority::from_usage(usage)));
        Some(QuotaAccount { id: row["id"].as_str()?.to_owned(), label: label(Some(row), path), usage,
            read: read(Some(row)), active: row["ativa"] == true, choice: path.to_owned(), priority })
    };
    let claude: Vec<QuotaAccount> = rows.iter().filter(|row| row["provedor"] == "claude").filter_map(account).collect();
    let (mine, others): (Vec<_>, Vec<_>) = claude.into_iter().partition(|a| match current {
        None => a.active,
        Some(dir) => same_dir(&a.choice, dir),
    });
    let current = mine.into_iter().next().unwrap_or_else(|| {
        // Sem linha de cota: ainda vale o limite gravado da pasta pedida.
        let dir = current.unwrap_or_default();
        let named = if dir.is_empty() { "padrão" } else { dir };
        let usage = quota_usage(None, current.and_then(spent_mark), now);
        QuotaAccount { id: format!("claude:{named}"), label: named.to_owned(), usage, read: false, active: current.is_none(),
            choice: dir.to_owned(), priority: usage.map(Priority::from_usage) }
    });
    Some((current, others))
}

/// `cotas.conta_com_cota`: a conta a 95% ou mais (ou de cota desconhecida) e a de maior `Priority` que a
/// substitui (a ativa no empate), desde que tenha mais folga que ela, mesmo acima dos 95%; no lugar
/// da desconhecida, só uma abaixo dos 95%. Com `rotate`, a conta abaixo dos 95% também cede a vez à
/// de prioridade maior, também abaixo deles; a do Codex, só a uma da ordem do dono.
fn quota_verdict(provider: AgentProvider, current: Option<&str>, rows: &[Value],
                 spent: &SpentAccounts, off: &[String], facts: &dyn OpenFacts, rotate: bool) -> QuotaCheck {
    let Some((mut current, others)) = quota_accounts(provider, current, rows, spent, facts) else { return QuotaCheck::Room };
    // Desligada da troca automática, a atual perde o lugar na ordem: ele não segura a sessão nela.
    if switched_off(off, &current.id) { current.priority = current.priority.map(|priority| priority.pinned_at(None)); }
    let below = current.usage.is_some_and(|usage| usage < QUOTA_LIMIT);
    if below && !rotate {
        return QuotaCheck::Room;
    }
    // Conta no limite (100% ou `limit-spent`) nunca é destino; com a atual desconhecida, só abaixo dos 95%.
    let ceiling = if below { QUOTA_LIMIT } else { current.usage.map_or(QUOTA_LIMIT, |usage| usage.min(100.0)) };
    let best = others.into_iter().filter(|a| a.read && a.id != current.id && !switched_off(off, &a.id))
        .filter_map(|a| Some((a.usage?, a.priority?, a)))
        .filter(|(other, _, _)| *other < ceiling)
        .reduce(|best, next| if (next.1, next.2.active) > (best.1, best.2.active) { next } else { best });
    if below {
        return match best.filter(|(_, priority, _)| Some(*priority) > current.priority
            && (provider == AgentProvider::Claude || priority.is_pinned())) {
            Some((_, _, best)) => QuotaCheck::Sooner { current, best },
            None => QuotaCheck::Room,
        };
    }
    let best = best.map(|(_, _, a)| a);
    if current.usage.is_none() { QuotaCheck::Unknown { current, best } } else { QuotaCheck::Exhausted { current, best } }
}

/// A conta `id` (`<agente>:<pasta>`) está entre as desligadas da troca automática.
fn switched_off(off: &[String], id: &str) -> bool {
    id.split_once(':').is_some_and(|(kind, dir)| off.iter().filter_map(|id| id.split_once(':'))
        .any(|(off_kind, off_dir)| off_kind == kind && same_dir(off_dir, dir)))
}

/// A primeira conta Antigravity da ordem do dono com cota lida e abaixo do limite, no valor do `config_dir`
/// (`Some(None)` = a padrão); `None` = nenhuma posicionada pode receber a sessão.
fn pinned_antigravity(facts: &dyn OpenFacts) -> Option<Option<String>> {
    let (rows, off) = (facts.quotas(false), facts.limit_switch_off()?);
    let dir = first_pinned(&rows, "antigravity", facts.now(), |id| switched_off(&off, id)
        || id.strip_prefix("antigravity:").is_some_and(|dir| facts.antigravity_signed_out(dir)))?.strip_prefix("antigravity:")?;
    Some(hangar_antigravity::paths::is_account_dir(std::path::Path::new(dir)).then(|| dir.to_owned()))
}

/// A regra pelo cache; sem cota conhecida da conta, uma leitura curta da rede antes de desistir.
fn quota_check(provider: AgentProvider, current: Option<&str>, facts: &dyn OpenFacts, reads: &QuotaReads, rotate: bool) -> QuotaCheck {
    let spent = if provider == AgentProvider::Claude { facts.spent_accounts() } else { Default::default() };
    let off = facts.limit_switch_off();
    // Sem saber quais contas o dono desligou, a conta que ninguém escolheu não gira.
    let rotate = rotate && off.is_some();
    let off = off.unwrap_or_default();
    match quota_verdict(provider, current, &facts.quotas(false), &spent, &off, facts, rotate) {
        QuotaCheck::Unknown { .. } => quota_verdict(provider, current, reads.network.get_or_init(|| facts.quotas(true)), &spent, &off, facts, rotate),
        known => known,
    }
}

/// `Path(a).resolve() == Path(b).resolve()`, sem exigir que existam.
fn same_dir(a: &str, b: &str) -> bool { same_dir_on(a, b, cfg!(windows)) }

/// Texto igual vence; os dois no disco decide o disco (pasta NTFS pode diferenciar maiúsculas); só
/// sem resposta dele vale a regra do texto.
fn same_dir_on(a: &str, b: &str, windows: bool) -> bool {
    let trim = |p: &str| p.trim_end_matches(['/', '\\']).to_owned();
    if trim(a) == trim(b) {
        return true;
    }
    // Sem o `\\?\` antes de resolver: nele o Windows não lê `/` como separador e o canonicalize falha.
    let input = |p: &str| without_verbatim(std::path::PathBuf::from(trim(p)));
    let (a, b) = (input(a), input(b));
    if a.canonicalize().is_ok() && b.canonicalize().is_ok() {
        return resolve_account_path(&a) == resolve_account_path(&b);
    }
    lexical_same(&a.to_string_lossy(), &b.to_string_lossy(), windows)
}

/// Grafias da mesma pasta sem o disco (o `canonicalize` falhou): barra final; no Windows também
/// `/` e `\` e a caixa, que lá não distinguem pastas.
fn lexical_same(a: &str, b: &str, windows: bool) -> bool {
    let norm = |p: &str| {
        let p = p.trim_end_matches(['/', '\\']);
        if windows { p.replace('/', "\\").to_lowercase() } else { p.to_owned() }
    };
    norm(a) == norm(b)
}

/// A grafia do catálogo da conta que `dir` nomeia: barra final, `\\?\` ou `/` no Windows não fazem
/// outra conta, e quem segue usa o caminho como o catálogo o escreve.
pub fn known_config_dir<'a>(known: impl IntoIterator<Item = &'a str>, dir: &str) -> Option<&'a str> {
    known.into_iter().find(|k| same_dir(k, dir))
}

/// Validação na ordem do `_create_session_owned` (o primeiro erro vence), tudo antes de qualquer
/// efeito. Devolve o modelo efetivo (a conta ChatGPT fixa tira o prefixo dela).
#[allow(clippy::too_many_arguments)]
fn validate(request: &SessionOpenRequest, caller: &OpenCaller, provider: AgentProvider, headless: bool, config_dir: Option<&str>,
            codex_account: Option<&str>, permission: Option<&str>, facts: &dyn OpenFacts) -> Result<Option<String>, OpenError> {
    let claude = provider == AgentProvider::Claude;
    if request.claude_customizations.is_some() {
        if !claude {
            return Err(OpenError::new(400, "claude_customizations_invalid", "plugins e skills por sessão só valem para Claude"));
        }
        if matches!(caller, OpenCaller::Guest { .. }) {
            return Err(OpenError::new(403, "claude_customizations_owner_only", "a seleção de plugins pertence ao dono"));
        }
    }
    if request.service_tier.is_some_and(ServiceTier::is_fast) && provider != AgentProvider::Codex
        && !(claude && facts.supports_fast(request.engine.as_deref(), request.model.as_deref()))
    {
        return Err(OpenError::new(400, "erro_criacao_sessao", "Fast exige Codex ou Claude com GPT no CLIProxyAPI local").because("fast_unsupported"));
    }
    if request.service_tier == Some(ServiceTier::Ultrafast) && claude
        && !facts.supports_ultrafast(request.engine.as_deref(), request.model.as_deref(), request.engine_account.as_deref())
    {
        return Err(OpenError::new(400, "erro_criacao_sessao", ULTRAFAST_REFUSED).because("ultrafast_refused"));
    }
    // Antes de qualquer outra coisa da pasta: o convidado nem fica sabendo se ela existe fora da dele.
    if let OpenCaller::Guest { root, .. } = caller && !facts.real_path(&request.cwd).starts_with(root) {
        return Err(OpenError::new(403, "erro_fora_da_pasta", "o convidado só abre sessão dentro da pasta dele"));
    }
    if facts.existing_dir(&request.cwd).is_none() {
        return Err(OpenError::new(400, "erro_cwd_inexistente", format!("a pasta {} não existe", request.cwd))
            .with_params(json!({"cwd": request.cwd})));
    }
    let mut model = request.model.clone();
    if let Some(account) = &request.engine_account {
        let Some(engine) = request.engine.as_deref().filter(|e| claude && !e.is_empty()) else {
            return Err(OpenError::new(400, "erro_cliproxy_conta", "conta ChatGPT exige Claude com motor CLIProxyAPI local"));
        };
        model = Some(facts.fixed_engine_model(engine, account, model.as_deref())?);
    }
    if codex_account.is_some() && provider != AgentProvider::Codex {
        return Err(OpenError::new(400, "codex_account_so_codex", "codex_account só vale para provider codex"));
    }
    let codex_home = match provider {
        AgentProvider::Codex => Some(facts.codex_home(codex_account.unwrap_or("default"))?),
        _ => None,
    };
    // No Antigravity a pasta é a conta Google (`GEMINI_HOME`), não uma conta Claude.
    if provider == AgentProvider::Antigravity {
        // O `agy` com terminal só lê `~/.gemini`; a pasta de outra conta só chega ao `agy acp` (`--gemini-dir`).
        if config_dir.is_some() && !headless {
            return Err(OpenError::new(409, "erro_conta_antigravity_adicional",
                "a conta adicional do Antigravity só abre sem terminal; com terminal, abra sem escolher conta"));
        }
        if let Some(dir) = config_dir && !hangar_antigravity::paths::is_account_dir(std::path::Path::new(dir)) {
            return Err(OpenError::new(400, "erro_config_dir_invalido", "config_dir invalido"));
        }
    } else if let Some(dir) = config_dir && !facts.config_dirs()?.iter().any(|known| same_dir(known, dir)) {
        return Err(OpenError::new(400, "erro_config_dir_invalido", "config_dir invalido"));
    }
    if let Some(engine) = &request.engine {
        if !claude {
            return Err(OpenError::new(400, "erro_motor_sem_claude", "motor so vale para provider claude"));
        }
        if !facts.engines().contains(engine) {
            return Err(OpenError::new(400, "erro_motor_invalido", "motor invalido"));
        }
    }
    // O Codex sem terminal aceita o modo dele (vira sandbox e aprovação).
    if permission.is_some() && !claude && !(provider == AgentProvider::Codex && headless) && !matches!(provider, AgentProvider::Antigravity | AgentProvider::Kimi | AgentProvider::OpenCode) {
        return Err(OpenError::new(409, "erro_permissao_so_claude", "modo de permissao so vale para claude"));
    }
    if request.code_mode == Some(true) && !claude {
        return Err(OpenError::new(400, "erro_code_mode_so_claude", "Code Mode so vale para provider claude"));
    }
    if truthy(&request.omp_profile) && provider != AgentProvider::Omp {
        return Err(OpenError::new(400, "erro_perfil_so_omp", "perfil so vale para provider omp"));
    }
    if let Some(subagent) = &request.subagent_model {
        if !claude || truthy(&request.engine) {
            return Err(OpenError::new(400, "erro_subagente_so_claude", "modelo dos subagentes so vale para claude sem motor"));
        }
        validate_choice(AgentProvider::Claude, Some(subagent), None, None)
            .map_err(|e| OpenError::plain(400, e.msg.replacen("model:", "subagent_model:", 1)))?;
    }
    validate_choice(provider, model.as_deref(), request.effort.as_deref(), permission.filter(|_| provider != AgentProvider::Codex))?;
    if provider == AgentProvider::Codex && (truthy(&request.model) || truthy(&request.effort) || request.service_tier.is_some()) {
        // O nível do Codex varia por modelo: só o catálogo cruza modelo × nível × Fast.
        // Conta nomeada (pedida, herdada ou a conectada no lugar da padrão) lê o catálogo dela.
        let home = codex_home.as_deref().filter(|_| codex_account.is_some());
        if let Some(error) = codex_refusal(facts.codex_choice(home, request.model.as_deref(), request.effort.as_deref(), request.service_tier),
                                           request.service_tier) {
            return Err(error);
        }
    }
    if request.new_branch && request.branch.is_none() && !request.branch_from_name {
        return Err(OpenError::new(400, "erro_criacao_sessao", "branch nova sem nome").because("branch_name_missing"));
    }
    Ok(model)
}

/// A sessão da bancada só existe sem terminal (o ambiente limpo é montado no lançador sem terminal). O limpo e o sem
/// memória só no Claude e no Codex: o `agy acp` não desliga skills, instruções globais, MCP nem memória do usuário, e
/// o limpo não aceita o que traz de volta o ambiente de alguém (plugins escolhidos, Code Mode, Jev) nem o `link: true`.
fn validate_bench(request: &SessionOpenRequest, provider: AgentProvider, headless: bool) -> Result<(), OpenError> {
    let Some(env) = request.bench_env else {
        return match request.bench_isolation {
            Some(_) => Err(OpenError::new(400, "bench_isolation_without_bench_env", "bench_isolation só vale na sessão da bancada (bench_env)")),
            None => Ok(()),
        };
    };
    if let Some(refused) = request.bench_refusal() {
        return Err(refused);
    }
    if let Some((code, text)) = env.unsupported_by(provider) {
        return Err(OpenError::new(400, code, text).with_params(json!({"provider": provider.name()})));
    }
    let conflict = if !headless {
        Some("terminal")
    } else if env != BenchEnv::Clean {
        None
    } else if request.read_only {
        Some("read_only")
    } else if request.claude_customizations.is_some() {
        Some("claude_customizations")
    } else if request.code_mode == Some(true) {
        Some("code_mode")
    } else if request.jev == Some(true) {
        Some("jev")
    } else if request.link == Some(true) || request.subagent {
        Some("link")
    } else {
        None
    };
    match conflict {
        Some(field) => Err(OpenError::new(400, "bench_env_conflict",
            format!("bench_env {} não combina com {field}", env.name())).with_params(json!({"bench_env": env.name(), "field": field}))),
        None => Ok(()),
    }
}

/// Como cada resposta do catálogo do Codex recusa a abertura; `None` = segue.
fn codex_refusal(result: Result<(), CodexCatalogError>, tier: Option<ServiceTier>) -> Option<OpenError> {
    match result {
        Ok(()) => None,
        Err(CodexCatalogError::Invalid(e)) => Some(OpenError::new(422, "erro_codex_escolha_invalida", e.clone()).with_params(json!({"erro": e}))),
        Err(CodexCatalogError::Unavailable(e)) if tier.is_some_and(ServiceTier::is_fast) =>
            Some(OpenError::new(502, "erro_codex_catalogo_invalido", format!("Fast não pôde ser conferido: {e}")).with_params(json!({"erro": e}))),
        // Catálogo fora do ar não impede abrir: a escolha segue e o CLI decide.
        Err(CodexCatalogError::Unavailable(e)) => { tracing::warn!("codex: catalogo indisponivel, escolha nao conferida: {e}"); None }
        Err(CodexCatalogError::Refused(e)) => Some(OpenError::new(502, "erro_codex_catalogo_invalido", e.clone()).with_params(json!({"erro": e}))),
    }
}

/// A conta Codex de destino da troca por cota aceita o modelo, o esforço e o Fast do pedido.
fn codex_fits(request: &SessionOpenRequest, account: &str, facts: &dyn OpenFacts) -> bool {
    if !(truthy(&request.model) || truthy(&request.effort) || request.service_tier.is_some()) { return true; }
    let Ok(home) = facts.codex_home(account) else { return false };
    codex_refusal(facts.codex_choice(Some(&home), request.model.as_deref(), request.effort.as_deref(), request.service_tier),
        request.service_tier).is_none()
}

/// O esforço que a criação de sessão aceita para o agente; também confere o do cartão de tarefa do Assistente.
///
/// # Errors
///
/// 400 com os níveis do agente, ou que ele não escolhe esforço (Kimi).
pub fn check_effort(provider: AgentProvider, effort: &str) -> Result<(), OpenError> {
    let levels: &[&str] = match provider {
        AgentProvider::Codex if CODEX_EFFORT_OK.is_match(effort) => return Ok(()),
        AgentProvider::OpenCode if opencode_name(effort) => return Ok(()),
        AgentProvider::Codex => return Err(OpenError::plain(400,
            "effort: use letras minúsculas (2 a 32) — os níveis do Codex variam por modelo e vêm do provedor")),
        AgentProvider::OpenCode => return Err(OpenError::plain(400,
            "effort: até 200 caracteres; as variantes do OpenCode variam por modelo e vêm do provedor")),
        AgentProvider::Claude => &EFFORT_CLAUDE,
        AgentProvider::Pi | AgentProvider::Omp => &EFFORT_PI,
        // `agy --effort` aceita os mesmos níveis do Claude.
        AgentProvider::Antigravity => &EFFORT_CLAUDE,
        AgentProvider::Kimi => {
            return Err(OpenError::plain(400, format!("provider '{}' não aceita escolha de esforço aqui", provider.name())));
        }
    };
    if levels.contains(&effort) {
        Ok(())
    } else {
        Err(OpenError::plain(400, format!("effort: use um de {}", levels.join(", "))))
    }
}

/// `model_args.validar`: a regex é a barreira do shell, e cada binário tem a própria flag de esforço.
fn validate_choice(provider: AgentProvider, model: Option<&str>, effort: Option<&str>, permission: Option<&str>) -> Result<(), OpenError> {
    if provider != AgentProvider::OpenCode && model.is_some_and(|model| !valid_model(model)) {
        return Err(OpenError::plain(400, "model: use letras, números e . _ : / - ~ [ ] (até 128 caracteres, sem começar com -)"));
    }
    if let Some(effort) = effort {
        check_effort(provider, effort)?;
    }
    // Fora desta forma a conversa abriria no modelo padrão, sem avisar.
    if provider == AgentProvider::OpenCode && (model.is_some() || effort.is_some()) && !model.is_some_and(|model| valid_model_of(provider, model)) {
        return Err(OpenError::new(400, "opencode_model_invalid", "model: no OpenCode use provedor/modelo; o esforço exige o modelo junto"));
    }
    let (known, modes): (fn(&str) -> Option<PermissionMode>, &[PermissionMode]) = if provider == AgentProvider::Antigravity {
        (PermissionMode::antigravity, &PermissionMode::ANTIGRAVITY)
    } else if provider == AgentProvider::Kimi {
        (PermissionMode::kimi, &[PermissionMode::Yolo, PermissionMode::Auto])
    } else if provider == AgentProvider::OpenCode {
        (PermissionMode::opencode, &PermissionMode::OPENCODE)
    } else {
        (PermissionMode::claude, &PermissionMode::CLAUDE)
    };
    if let Some(mode) = permission && known(mode).is_none() {
        let names: Vec<_> = modes.iter().map(|m| m.name()).collect();
        return Err(OpenError::new(409, "erro_permissao_invalida", format!("permission_mode: use um de {}", names.join(", "))));
    }
    Ok(())
}

/// O que o `registry.create` confere antes de qualquer efeito: nome, sem terminal, perfil do omp e
/// nome em uso. Devolve o nome sanitizado.
fn validate_name(raw: &str, provider: AgentProvider, headless: bool, request: &SessionOpenRequest, facts: &dyn OpenFacts)
    -> Result<String, OpenError> {
    let name = sanitize_session_name(raw);
    // Um status só para o nome inválido, com ou sem `branch`.
    if name.is_empty() {
        return Err(conflict("nome invalido").because("name_invalid"));
    }
    if name.len() > NAME_MAX {
        return Err(conflict(format!("nome invalido: use até {NAME_MAX} caracteres")).because("name_invalid"));
    }
    if facts.transfer_busy(&name)? {
        return Err(OpenError::new(409, "session_transfer_busy", "A sessão está trocando de agente; tente novamente quando terminar."));
    }
    if headless {
        if !matches!(provider, AgentProvider::Claude | AgentProvider::Codex | AgentProvider::Antigravity | AgentProvider::OpenCode) {
            return Err(conflict("sessao sem terminal so vale para provider claude, codex, antigravity ou opencode").because("headless_provider_unsupported"));
        }
        // O prompt inicial é entregue em todo provedor; só leitura continua exigindo terminal.
        if request.read_only {
            return Err(conflict("sessao sem terminal nao aceita read_only").because("headless_read_only"));
        }
    }
    // As ferramentas rodam no serviço do OpenCode, fora do envelope que protege a pasta.
    if provider == AgentProvider::OpenCode && request.read_only {
        return Err(conflict("sessao do opencode nao aceita read_only").because("headless_read_only"));
    }
    if provider == AgentProvider::Omp && let Some(profile) = request.omp_profile.as_deref().filter(|p| !p.is_empty()) {
        // A mesma regra do omp: o valor vai para o ambiente do pane como `OMP_PROFILE`.
        let profile = profile.trim();
        if !(profile.is_empty() || profile == "default" || valid_omp_profile(profile)) {
            return Err(conflict("Nome de perfil OMP inválido").because("omp_profile_invalid"));
        }
    }
    if facts.name_in_use(&name)? {
        return Err(OpenError::new(409, "erro_nome_em_uso", "ja existe uma sessao com esse nome"));
    }
    if provider == AgentProvider::Codex && headless && let Some(mode) = request_permission(request)
        && PermissionMode::codex(mode).is_none()
    {
        let names: Vec<_> = PermissionMode::CODEX.iter().map(|m| m.name()).collect();
        return Err(conflict(format!("permission_mode: use um de {}", names.join(", "))).because("permission_mode_invalid"));
    }
    Ok(name)
}

/// A base do nome que ninguém escolheu: a pasta saneada, ou `sessao`.
pub fn folder_base(cwd: &str) -> String {
    let folder = cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    Some(sanitize_session_name(folder)).filter(|n| !n.is_empty()).unwrap_or_else(|| "sessao".into())
}

/// A base (ASCII, já saneada) cede espaço ao sufixo para o nome caber no teto.
pub fn fit_name(base: &str, suffix: &str) -> String {
    format!("{}{suffix}", base[..base.len().min(NAME_MAX - suffix.len())].trim_end_matches('-'))
}

/// O nome tem a forma do que a pasta dá: a base dela ou `sessao`, com ou sem `-N`.
pub fn folder_pattern(name: &str, cwd: &str) -> bool {
    let from = |base: &str| name == fit_name(base, "") || name.rsplit_once('-').is_some_and(|(_, n)|
        (1..8).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && name == fit_name(base, &format!("-{n}")));
    from(folder_base(cwd).as_str()) || from("sessao")
}

/// O nome que ninguém escolheu (a base da pasta ou a da tarefa agendada), pela regra do `uniqueSessionName`
/// das telas. Com `take_reserved`, o nome que só uma reserva pré-aquecida segura conta como livre: a pessoa
/// não a vê, e a abertura a descarta.
fn unique_name(base: &str, take_reserved: bool, facts: &dyn OpenFacts) -> Result<String, OpenError> {
    // Quem está abrindo agora também ocupa.
    let fit = |suffix: &str| fit_name(base, suffix);
    let mut name = fit("");
    for n in 2.. {
        if !facts.name_in_use(&name)? && !facts.name_claimed(&name, take_reserved) && !facts.name_has_leftovers(&name)? { break; }
        name = fit(&format!("-{n}"));
    }
    Ok(name)
}

/// O Codex nunca herda o modo da criadora: só o pedido conta.
fn request_permission(request: &SessionOpenRequest) -> Option<&str> { request.permission_mode.as_deref() }

#[cfg(test)]
mod quota_usage_tests {
    use super::*;

    #[test]
    fn a_window_past_its_reset_no_longer_counts() {
        let row = json!({"estado": "expirada", "ts": 1.0, "janelas": [{"pct": 100.0, "reset_ts": 500.0}, {"pct": 30.0, "reset_ts": 9000.0}]});
        assert_eq!(quota_usage(Some(&row), None, 1000.), Some(30.));
        assert_eq!(quota_usage(Some(&row), None, 100.), Some(100.));
        let renewed = json!({"estado": "lida", "janelas": [{"pct": 100.0, "reset_ts": 500.0}]});
        assert_eq!(quota_usage(Some(&renewed), None, 1000.), Some(0.));
    }
}

#[cfg(test)]
mod same_dir_tests {
    use super::*;

    #[test]
    fn spellings_of_a_folder_that_does_not_resolve() {
        assert!(lexical_same("C:/x/", r"C:\x", true));
        assert!(lexical_same(r"C:\X", r"C:\x", true));
        assert!(lexical_same("/a/x/", "/a/x", false));
        // Fora do Windows `\` é parte do nome e a caixa distingue pastas.
        assert!(!lexical_same(r"/a/X", "/a/x", false));
        assert!(!lexical_same(r"/a\x", "/a/x", false));
    }

    // `Account` e `account` só coexistem num sistema de arquivos que diferencia maiúsculas.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn folders_on_disk_are_compared_by_the_disk_before_the_lexical_rule() {
        // Pasta que diferencia maiúsculas (NTFS por pasta, Linux): `Account` e `account` são contas distintas.
        let dir = tempfile::tempdir().unwrap();
        let (upper, lower) = (dir.path().join("Account"), dir.path().join("account"));
        std::fs::create_dir(&upper).unwrap();
        std::fs::create_dir(&lower).unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert!(!same_dir_on(&s(&upper), &s(&lower), true));
        assert!(same_dir_on(&format!("{}/", s(&upper)), &s(&upper), true));
        // Só sem resposta do disco vale a regra do texto.
        assert!(same_dir_on(&s(&dir.path().join("Sumida")), &format!("{}/", s(&dir.path().join("sumida"))), true));
    }

    #[cfg(windows)]
    #[test]
    fn missing_folder_spellings_are_the_same_on_windows() {
        assert!(same_dir(r"C:\nao\existe\X", "c:/nao/existe/x/"));
    }
}
