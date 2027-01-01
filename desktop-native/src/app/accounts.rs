//! Contas e modelos: a lista única de credenciais do servidor (`GET /api/credenciais`) em três grupos,
//! com a cota de cada uma, e os modelos do Claude Code (`GET /api/engines`). O que a tela mostra é
//! montado na chegada da resposta e a cada meio minuto (o "há X" e os prazos envelhecem); o desenho só lê.
//! Renomear escreve daqui; entrar, sair, remover e adicionar conta Claude moram em `actions`; o formulário do modelo, a
//! chave de outro agente e o cookie do OpenCode, em `keys`; entrar no Codex, importar ou herdar e usar a redefinição, em `codex`;
//! instalar o CLIProxyAPI, conectar a conta e criar o modelo dele, em `cliproxy`; as contas Google do Antigravity, em
//! `antigravity`; os provedores do OpenCode, em `opencode`.
mod actions;
mod agy_terms;
mod antigravity;
mod cliproxy;
mod codex;
mod first_login;
mod keys;
mod opencode;
mod proxy_update;
mod order;
mod usage;

use super::*;
use super::device::Remote;
use actions::{ActionReply, AddAccount, Change, ChangeKind, SignIn};
use agy_terms::{AgyTermsFlow, TermsReply};
pub(crate) use agy_terms::{TermsAction as AgyTermsAction, TermsStage as AgyTermsStage, terms_buttons as agy_terms_buttons, terms_panel as agy_terms_panel};
use antigravity::{AgyFlow, AgyReply};
use cliproxy::{CliproxyReply, CliproxyWizard};
use codex::{CodexFlow, CodexReply, ResetOffer, ResetTry};
pub(super) use first_login::{FirstLogin, signs_in_here};
use keys::{CookieForm, EngineForm, KeysReply};
pub(super) use keys::ModelChoice;
use opencode::{OpenCodeAccounts, OpenCodeReply};
pub(crate) use order::auto_button as usage_order_auto_button;
pub(crate) use actions::{login_heading, target_row};
pub(crate) use cliproxy::{Brand as CliproxyBrand, INSTALL_ITEMS as CLIPROXY_INSTALL_ITEMS, ItemState as CliproxyItem,
    account_row as cliproxy_account_row, default_name as cliproxy_default_name, fast_field as cliproxy_fast_field,
    install_item as cliproxy_install_item, name_preview as cliproxy_name_preview, wizard_steps as cliproxy_steps};
pub(crate) use codex::idempotency_key;
// As linhas de etapa da instalação também servem à página do WhatsApp.
pub(super) use cliproxy::step_item;
// O login do Connect pelo Google também volta por uma porta deste computador.
pub(super) use cliproxy::relay::{Relay as LoginPort, page as login_page, read_head as read_request_head};
pub(super) use proxy_update::step_states;
pub(crate) use proxy_update::{update_available_banner as cliproxy_update_available_banner, update_button as cliproxy_update_button,
    update_done_banner as cliproxy_update_done_banner, update_running_banner as cliproxy_update_running_banner,
    CardView as CliproxyCardView, adopt_button as cliproxy_adopt_button, adopt_done_banner as cliproxy_adopt_done_banner,
    adopt_running_banner as cliproxy_adopt_running_banner, card_note as cliproxy_card_note, connect_button as cliproxy_connect_button,
    proxy_card_view as cliproxy_card_view};
pub(crate) use usage::{UsageBarView, UsageQuotaView, UsageRowView, context_gauge, usage_account_row_view, usage_filter_chip,
    usage_footer_summary, usage_group_header};
use super::settings::{Page, PageHeader, SettingsPage, segments, settings_alert_banner, settings_box, settings_toolbar};
use chrono::{Datelike, Local, TimeZone, Timelike};
use gpui_kit::component::menu::DropdownMenu;
use serde::Deserialize;

/// Leitura de cota mais velha que isto sai esmaecida e diz a idade (o backend relê a cada 5 min).
const STALE_AFTER: f64 = 600.;
/// Prazo de login a partir do qual a linha oferece renovar.
const RENEW_DAYS: i64 = 3;

#[derive(Clone, Deserialize)]
pub(super) struct Credential {
    id: String,
    #[serde(rename = "tipo")] kind: String,
    auth_method: Option<String>,
    codex_account: Option<String>,
    codex_sync: Option<String>,
    #[serde(rename = "nome")] name: String,
    #[serde(rename = "nome_natural", default)] natural: String,
    #[serde(rename = "apelido")] alias: Option<String>,
    #[serde(rename = "ativa", default)] active: bool,
    login: Option<Login>,
    base_url: Option<String>,
    #[serde(rename = "chave_mascarada")] masked_key: Option<String>,
    #[serde(rename = "usos", default)] uses: Vec<String>,
    #[serde(rename = "cota")] quota: Option<Quota>,
    cliproxy_quota: Option<Quota>,
    #[serde(rename = "aceita_cookie", default)] accepts_cookie: bool,
    #[serde(rename = "cookie_definido", default)] cookie_set: bool,
    #[serde(rename = "gerenciada")] managed: Option<bool>,
    /// Lugar na ordem das contas escolhida pelo dono (1 = primeira).
    #[serde(default)] pin: Option<u32>,
    /// Pasta da conta (Claude, Codex, Antigravity).
    #[serde(default)] path: Option<String>,
    /// Login e Termos da conta Antigravity, da lista dele (`/api/antigravity-contas`).
    #[serde(skip)] agy: Option<antigravity::AgyAccount>,
}

#[derive(Clone, Deserialize)]
struct Login {
    /// A linha do Antigravity manda só `loggedIn`.
    #[serde(rename = "estado", default)] state: String,
    #[serde(rename = "loggedIn")] logged_in: Option<bool>,
    email: Option<String>,
    #[serde(rename = "plano")] plan: Option<String>,
    #[serde(rename = "motivo")] reason: Option<String>,
    #[serde(rename = "refreshExpiresAt")] refresh_expires_at: Option<f64>,
}

#[derive(Clone, Deserialize)]
struct Quota {
    #[serde(rename = "estado")] state: String,
    #[serde(rename = "janelas", default)] windows: Vec<QuotaWindow>,
    #[serde(rename = "idade_s")] age: Option<f64>,
    #[serde(rename = "motivo")] reason: Option<String>,
    reset_credits: Option<ResetCredits>,
}

#[derive(Clone, Deserialize)]
struct QuotaWindow {
    #[serde(rename = "rotulo")] label: String,
    pct: f64,
    #[serde(rename = "reset_ts")] reset_at: Option<f64>,
    /// Janela de um modelo só (o rótulo é o nome do modelo).
    #[serde(default)] por_modelo: bool,
}

#[derive(Clone, Deserialize)]
/// `credits` pode vir ausente ou `null` (o web aceita os dois): a oferta sai de `available_count`.
struct ResetCredits { available_count: u64, #[serde(default)] credits: Option<Vec<ResetCredit>> }

#[derive(Clone, Deserialize)]
struct ResetCredit { id: String, expires_at: Option<f64>, status: String }

/// Um modelo do Claude Code (`engines.json`): o que a lista mostra e o que o formulário de edição abre. A chave nunca
/// vem, só se ela existe.
#[derive(Clone, Default, Deserialize)]
struct Engine {
    label: Option<String>,
    #[serde(default)] base_url: String,
    #[serde(default)] model: String,
    subagent_model: Option<String>,
    context_window: Option<u64>,
    vision: Option<bool>,
    bundled_skills: Option<bool>,
    experimental_betas: Option<bool>,
    prompt_caching: Option<bool>,
    adaptive_thinking: Option<bool>,
    tool_search: Option<bool>,
    gateway_model_discovery: Option<bool>,
    fine_grained_tool_streaming: Option<bool>,
    auth_via_api_key: Option<bool>,
    auto_compact_window: Option<u64>,
    max_output_tokens: Option<u64>,
    #[serde(default)] api_key_definida: bool,
    cliproxy_accounts: Option<Vec<crate::api::dto::CliProxyAccount>>,
    cliproxy_error: Option<String>,
    /// Contas do proxy que ficaram de fora e o motivo; o motor segue com as outras.
    cliproxy_warning: Option<String>,
    cliproxy_binding: Option<String>,
    cliproxy_bound_account: Option<crate::api::dto::CliProxyAccount>,
    cliproxy_binding_error: Option<String>,
}

pub(super) struct Engines { map: HashMap<String, Engine>, broken_file: Option<String>, provider_switch: bool }

#[derive(Clone, Eq, PartialEq)]
pub(super) struct ProviderChoice {
    pub engine: String,
    pub label: String,
    pub detail: String,
    pub account: Option<String>,
    pub binding: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Group { Subscriptions, Models, Others }

/// Filtro da lista única: o tipo da credencial, como o `accountFilterOf` do `packages/core`.
#[derive(Clone, Copy, PartialEq, Default)]
enum Filter { #[default] All, Claude, Codex, Other }

impl Filter {
    const ALL: [Filter; 4] = [Filter::All, Filter::Claude, Filter::Codex, Filter::Other];
    fn of(kind: &str) -> Self { match kind { "claude" => Filter::Claude, "codex" => Filter::Codex, _ => Filter::Other } }
    fn key(self) -> &'static str {
        match self {
            Filter::All => "accounts_list_filter_all", Filter::Claude => "accounts_list_filter_claude",
            Filter::Codex => "accounts_list_filter_codex", Filter::Other => "accounts_list_filter_other",
        }
    }
    fn holds(self, row: &Row) -> bool { self == Filter::All || self == row.filter }
}

#[derive(Clone, Copy, PartialEq)]
enum Tone { Muted, Good, Warn, Danger }

struct Bar { label: String, reset: String, reset_days: String, pct: f64, reset_at: Option<f64>, per_model: bool }

/// `stale` é a idade da leitura quando ela já envelheceu; `cause`, por que a leitura seguinte não trocou os números.
enum QuotaView { Bars { bars: Vec<Bar>, stale: Option<String>, cause: Option<String> }, Note(String), Nothing }

/// Uma linha pronta para desenhar.
struct Row {
    id: String,
    name: String,
    /// Nome no disco (`nome_natural`): é ele que as rotas de login e de saída esperam.
    label: String,
    natural: String,
    alias: String,
    active: bool,
    filter: Filter,
    /// Email do login, numa linha própria abaixo do nome.
    email: Option<String>,
    /// Provider do selo (cor da marca) e a letra dele.
    glyph: (&'static str, String),
    /// Tipo, login e o resto, separados por " · "; os trechos de aviso levam a cor deles.
    subtitle: (String, Vec<(std::ops::Range<usize>, Tone)>),
    /// Por que o login não foi conferido: linha própria que quebra, porque no subtítulo de uma linha a causa saía cortada.
    login_note: Option<String>,
    chips: Vec<String>,
    /// Plano da assinatura ("Max", "Pro"), numa ficha ao lado do nome.
    plan: Option<String>,
    /// Dias até o login da conta Claude vencer, para o resumo do topo.
    login_days: Option<i64>,
    /// Redefinições guardadas da conta Codex, para o resumo do topo; `None` sem cota lida.
    resets: Option<u64>,
    quota: QuotaView,
    /// Conta Codex: o id dela e se a ação da linha é herdar da padrão (senão, entrar).
    codex: Option<(String, bool)>,
    /// Conta Antigravity: o id da rota dela e se o agy disse que tem login.
    agy: Option<(String, bool)>,
    /// Termos do Google pendentes: a casa da máquina, onde a sessão do agy abre para a pessoa aceitá-los.
    agy_terms: Option<String>,
    reset: Option<ResetOffer>,
    /// Editar o modelo: `Some(false)` quando os detalhes dele não chegaram (a leitura dos modelos falhou).
    edit: Option<bool>,
    /// Cookie do painel do OpenCode: `Some(já guardado)` na credencial que aceita.
    cookie: Option<bool>,
    /// Entrar ou Renovar login, quando a conta Claude precisa.
    sign_in: Option<String>,
    /// Rota do POST de sair, conforme o tipo.
    sign_out: Option<Vec<String>>,
    /// Rota do DELETE conforme o tipo, o prazo dele e o texto da confirmação.
    remove: Option<(Vec<String>, u64, &'static str)>,
    /// Conta que mora no OpenCode: troca o menu da linha pelas ações dela.
    opencode: Option<opencode::Linked>,
}

/// Linhas de um grupo, na ordem em que a lista única as mostra sem ordem escolhida.
struct Section { rows: Vec<Row> }

struct Rename { id: String, input: Entity<InputState>, saving: bool, error: Option<String>, seq: u64, _subscription: Subscription }

#[derive(Default)]
pub(super) struct Accounts {
    list: Remote<Vec<Credential>>,
    /// Contas da máquina da sessão aberta quando ela é de outro servidor, e de qual servidor vieram.
    session_list: Remote<Vec<Credential>>,
    session_server: Option<String>,
    /// Falha da última releitura dessa lista, com a anterior ainda valendo; some com a próxima leitura boa.
    session_notice: Option<String>,
    session_engines: Remote<Engines>,
    engine_server: Option<String>,
    engines: Remote<Engines>,
    sections: Vec<Section>,
    /// Quando a lista na tela foi lida pela última vez.
    read_at: Option<Instant>,
    /// Falha da última releitura da lista, com a lista anterior ainda na tela; some com a próxima leitura boa.
    notice: Option<String>,
    /// O mesmo para os modelos: cada leitura apaga só o próprio aviso.
    engines_notice: Option<String>,
    rename: Option<Rename>,
    rename_seq: u64,
    clock: bool,
    sign_in: Option<SignIn>,
    login_attempt: u64,
    change: Option<Change>,
    /// Resultado da última saída, remoção ou conta criada; some com a próxima ação ou quando a página reabre.
    outcome: Option<(String, bool)>,
    add: Option<Entity<AddAccount>>,
    /// Formulário do modelo ou da chave aberto no lugar da lista.
    form: Option<EngineForm>,
    /// Cookie do OpenCode sendo digitado (abaixo da linha) e o que está sendo apagado.
    cookie: Option<CookieForm>,
    cookie_clearing: Option<String>,
    /// Número de cada pedido do formulário, do cookie e do painel do Codex: resposta de outro pedido não mexe no atual.
    keys_seq: u64,
    codex: Option<CodexFlow>,
    /// Painel de entrar numa conta Google do Antigravity, no lugar da lista.
    antigravity: Option<AgyFlow>,
    /// Login e Termos das contas Antigravity, lidos só com a página aberta.
    agy: Remote<antigravity::AgyList>,
    /// Contas dos provedores do OpenCode, lidas do serviço dele.
    opencode: OpenCodeAccounts,
    /// Painel dos Termos do Google do agy, no lugar da lista.
    terms: Option<AgyTermsFlow>,
    /// Login da conta padrão concluído: a próxima lista do agy com os Termos pendentes abre o painel deles.
    terms_after_login: bool,
    /// Assistente do CLIProxyAPI aberto no lugar da lista.
    cliproxy: Option<CliproxyWizard>,
    /// Versão nova do proxy instalado pelo Hangar e a atualização dele.
    proxy: proxy_update::ProxyUpdate,
    reset: Option<ResetTry>,
    /// Leitura da lista pedida depois de uma redefinição (número dela, se a redefinição valeu): a falha dela entra no aviso.
    reset_refresh: Option<(u64, bool)>,
    /// Cartão de contas aberto pelo anel de uso do compositor.
    pub(super) card: bool,
    /// O cartão aberto veio da pílula da barra do topo: preso a ela, com a conta padrão do Claude em vez da da sessão.
    pub(super) card_top: bool,
    /// Quando o cartão abriu: as barras dele sobem do zero a partir daí.
    pub(super) card_since: Option<Instant>,
    /// Filtro de harness ativo no cartão de contas (`None` = todos os harnesses).
    pub(super) card_filter: Option<String>,
    /// Ordem das contas a caminho do servidor, e por que a última não foi gravada (com a máquina dela; `None` = a ativa).
    order_saving: bool,
    order_error: Option<(Option<String>, String)>,
    filter: Filter,
    /// Coluna e sentido escolhidos (`name`, `reset` ou o rótulo da janela); `None` = em uso primeiro. Lida do disco uma vez.
    sort: Option<(String, i8)>,
    sort_loaded: bool,
    search: Option<(Entity<InputState>, Subscription)>,
    flip: std::rc::Rc<std::cell::RefCell<motion::FlipBook>>,
    /// Barra cujo valor mudou na releitura (conta, janela): de onde ela anda até o novo e desde quando.
    bar_moves: HashMap<(String, String), (f64, Instant)>,
}

pub(super) enum AccountsReply {
    List(u64, Result<Value, Failure>),
    Engines(u64, Result<Value, Failure>),
    /// Lista da máquina da sessão aberta (outro servidor): número do pedido e o servidor dela.
    SessionList(u64, String, Result<Value, Failure>),
    SessionEngines(u64, String, Result<Value, Failure>),
    /// Ordem gravada: o agente, o servidor quando a sessão aberta é de outra máquina, e a ordem inteira.
    Order(&'static str, Option<String>, Result<Value, Failure>),
    Renamed(u64, Result<Value, Failure>),
    Action(ActionReply),
    Keys(KeysReply),
    Codex(CodexReply),
    Antigravity(AgyReply),
    AgyTerms(TermsReply),
    OpenCode(OpenCodeReply),
    Cliproxy(CliproxyReply),
    ProxyUpdate(proxy_update::UpdateReply),
}

pub(crate) fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.) }

/// "1 min", "12 min", "3 h", "2 d": um minuto é o piso, como no web.
fn age(seconds: f64) -> String {
    match seconds.max(0.) {
        s if s < 3600. => format!("{} min", (s / 60.).floor().max(1.)),
        s if s < 86_400. => format!("{} h", (s / 3600.).floor()),
        s => format!("{} d", (s / 86_400.).floor()),
    }
}

/// Até o reinício: na janela curta, quanto falta ("1h20", "35m"); passando de um dia, o dia ("sáb 27/09 15h").
pub(crate) fn reset_text(at: Option<f64>, now: f64) -> String {
    let Some(at) = at.filter(|at| at.is_finite() && *at > now) else { return String::new() };
    let left = at - now;
    if left > 86_400. {
        let Some(day) = Local.timestamp_opt(at as i64, 0).single() else { return String::new() };
        let names = if crate::i18n::english() { ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] }
            else { ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"] };
        return format!("{} {:02}/{:02} {}h", names[day.weekday().num_days_from_sunday() as usize], day.day(), day.month(), day.hour());
    }
    let minutes = (left / 60.).floor() as u64;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}"),
    }
}

pub(super) fn reset_days_text(at: Option<f64>, now: f64) -> String {
    let Some(at) = at.filter(|at| at.is_finite() && *at > now) else { return "—".into() };
    let days = ((at - now) / 86_400.).floor() as u64;
    match days {
        0 => tr("accounts_reset_less_day"),
        1 => tr("accounts_reset_one_day"),
        n => tr("accounts_summary_days").replace("{n}", &n.to_string()),
    }
}

fn window_label(label: &str) -> String {
    match label { "5h" => tr("accounts_window_5h"), "7d" => tr("accounts_window_7d"), other => other.to_owned() }
}

fn window_order(label: &str) -> u8 { match label { "5h" => 0, "7d" => 1, _ => 2 } }

pub(super) fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or("")
}

/// Nome da conta Claude no disco, `~/.claude-<nome>`: é ele que o `DELETE /api/claude-configs/<nome>` resolve.
pub(super) fn claude_folder_name(path: &str) -> Option<&str> {
    crate::composer::basename(path).strip_prefix(".claude-").filter(|name| !name.is_empty())
}

/// O que o servidor confirmou sobre as conversas de uma conta apagada, como o `accountDeletedNotice`
/// do core; `None` deixa a frase de conta apagada de quem chama. Sem `merged` com a junção pedida,
/// o servidor (antigo) pode ter apagado as conversas: não dá para dizer que ficaram.
pub(super) fn kept_transcripts_notice(name: &str, keep: bool, body: &serde_json::Value) -> Option<String> {
    use crate::i18n::tr_shared;
    if !keep { return None; }
    let Some(merged) = body.get("merged").and_then(serde_json::Value::as_u64) else {
        return Some(tr_shared("contas_conversas_nao_confirmadas", &[("nome", name)]));
    };
    let n = (merged + body["renamed"].as_u64().unwrap_or(0)).to_string();
    match body["skipped"].as_u64().unwrap_or(0) {
        0 if n == "0" => None,
        0 => Some(tr_shared("contas_conversas_juntadas", &[("nome", name), ("n", &n)])),
        skipped => Some(tr_shared("contas_conversas_juntadas_puladas", &[("nome", name), ("n", &n), ("pulados", &skipped.to_string())])),
    }
}

/// Título e linhas da pergunta de liberar uma conta presa: as sessões que vão para outra conta e os processos encerrados.
pub(super) fn release_prompt(name: &str, holders: &crate::api::AccountHolders) -> (String, Vec<String>) {
    use crate::i18n::tr_shared;
    let processes: Vec<String> = holders.processes.iter().map(|p| {
        let name = match &p.session {
            Some(session) => tr_shared("contas_liberar_processo_terminal", &[("sessao", session)]),
            None => p.name.clone().unwrap_or_else(|| "?".into()),
        };
        tr_shared("contas_liberar_processo", &[("nome", &name), ("pid", &p.pid.to_string())])
    }).collect();
    let lines = [
        (!holders.sessions.is_empty()).then(|| tr_shared("contas_liberar_sessoes", &[("lista", &holders.sessions.join(", "))])),
        (!processes.is_empty()).then(|| tr_shared("contas_liberar_processos", &[("lista", &processes.join(", "))])),
    ];
    (tr_shared("contas_liberar_titulo", &[("nome", name)]), lines.into_iter().flatten().collect())
}

/// Por que o login não foi conferido, como o `motivoLoginIndisponivel` do core: web, celular e app dizem o mesmo. O Codex
/// sem CLI já tem frase própria; sem causa (preparo, conta ocupada) não há o que dizer.
fn login_unchecked(login: Option<&Login>) -> Option<String> {
    let reason = login.filter(|l| l.state == "indisponivel")?.reason.as_deref().filter(|r| !r.is_empty() && *r != "cli-ausente")?;
    Some(crate::i18n::tr_shared(match reason {
        "prazo" => "contas_login_prazo",
        "leitura-falhou" => "contas_login_leitura_falhou",
        "formato-desconhecido" => "contas_login_formato",
        // No Claude, `cli-indisponivel` também sai com a conta ocupada por um login: causa incerta.
        _ => "contas_login_nao_conferido",
    }, &[]))
}

/// Cota lida com `motivo`: os números são da última leitura boa e a nova falhou. A frase é a do `motivoCotaAntiga` do core.
fn quota_not_updated(q: &Quota) -> Option<String> {
    use crate::i18n::tr_shared;
    // Conta ocupada por login, renovação ou redefinição: não houve leitura que falhou.
    let reason = q.reason.as_deref().filter(|r| q.state == "lida" && !r.is_empty() && *r != "sessao-viva")?;
    let status = reason.strip_prefix("http-").filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()));
    let cause = match (reason, status) {
        ("sem-resposta", _) => tr_shared("cota_causa_sem_resposta", &[]),
        ("http-429" | "cliproxy-gerenciamento-http-429", _) => tr_shared("cota_causa_limite", &[]),
        ("http-401" | "http-403", _) => tr_shared("cota_causa_recusou", &[]),
        // 2xx chega quando o corpo não serve (vazio, JSON que não é objeto): é formato, não erro da fonte.
        (_, Some(status)) if !status.starts_with('2') => tr_shared("cota_causa_http", &[("status", status)]),
        (_, Some(_)) | ("formato-desconhecido" | "painel-sem-numeros" | "erro-leitor", _) => tr_shared("cota_causa_formato", &[]),
        ("resposta-grande", _) => tr_shared("cota_causa_grande", &[]),
        ("credencial-invalida" | "credencial-ilegivel", _) => tr_shared("cota_causa_credencial", &[]),
        _ => tr_shared("cota_causa_outra", &[]),
    };
    Some(tr_shared("cota_nao_atualizou", &[("causa", &cause)]))
}

impl Credential {
    fn auth(&self) -> &str { self.auth_method.as_deref().unwrap_or(if self.kind == "claude" { "oauth" } else { "unknown" }) }
    fn engine_name(&self) -> Option<&str> { self.id.strip_prefix("chave:") }
    /// A exclusão recebe o nome da pasta: o `nome_natural` de uma conta Claude já vem com o apelido.
    fn claude_folder(&self) -> Option<&str> { claude_folder_name(self.id.strip_prefix("claude:")?) }
    /// Email do login ou, na conta desconectada, o último conhecido: a tela de conexão diz qual login ela espera.
    fn known_email(&self) -> Option<String> { self.login.as_ref()?.email.clone().filter(|e| !e.is_empty()) }
    fn logged_in(&self) -> Option<bool> { self.login.as_ref().filter(|l| l.state == "ok").and_then(|l| l.logged_in) }
    fn expired(&self) -> bool { self.quota.as_ref().is_some_and(|q| q.state == "expirada") }
    /// Dias até o login vencer (arredonda para cima, como o CLI). Sem prazo no arquivo, nada.
    fn login_days(&self, now: f64) -> Option<i64> {
        let login = self.login.as_ref().filter(|l| l.logged_in == Some(true))?;
        login.refresh_expires_at.map(|at| ((at - now) / 86_400.).ceil() as i64)
    }
    fn read_windows(&self) -> Option<&Vec<QuotaWindow>> {
        self.quota.as_ref().filter(|q| q.state == "lida" && !q.windows.is_empty()).map(|q| &q.windows)
    }
}

/// Nomes dos modelos do Claude Code. A própria credencial diz que roda o Claude Code: sem isso, uma falha ao ler
/// os modelos jogaria cada um deles em "Outros agentes", o grupo que diz que a chave não vale para o Claude Code.
fn model_names<'a>(list: &'a [Credential], engines: &'a HashMap<String, Engine>) -> HashSet<&'a str> {
    list.iter().filter(|c| c.uses.iter().any(|u| u == "claude_code")).filter_map(Credential::engine_name)
        .chain(engines.keys().map(String::as_str)).collect()
}

/// Em que grupo a credencial entra; `None` é a cópia que o app gravou no Kimi de um modelo já listado.
fn group_of(c: &Credential, models: &HashSet<&str>) -> Option<Group> {
    if c.kind == "cliproxy" { return None; }
    if c.id.strip_prefix("kimi:").is_some_and(|name| models.contains(name)) { return None; }
    // Conta Codex do app é assinatura mesmo com o login ilegível (prazo, CLI fora do ar): só a chave de API sai.
    let codex_subscription = c.kind == "codex" && (c.auth() == "none" || (c.codex_account.is_some() && c.auth() != "api_key"));
    if c.auth() == "oauth" || codex_subscription { return Some(Group::Subscriptions); }
    if c.engine_name().is_some_and(|name| models.contains(name)) { return Some(Group::Models); }
    Some(Group::Others)
}

fn build_row(c: &Credential, engines: &HashMap<String, Engine>, has_kimi_copy: bool, now: f64) -> Row {
    build_row_with(c, engines, has_kimi_copy, None, now)
}

/// O login de uma linha do Antigravity: a saída confirmada aqui (estado "ok") vale até a lista do agy ser relida;
/// depois, a resposta do agy.
fn agy_signed(c: &Credential) -> Option<bool> {
    c.login.as_ref().filter(|l| l.state == "ok").and_then(|l| l.logged_in)
        .or_else(|| c.agy.as_ref().and_then(|a| a.signed_in))
        .or_else(|| c.login.as_ref().and_then(|l| l.logged_in))
}

/// `proxy_version`: a do CLIProxyAPI que o Hangar instalou, mostrada na linha do modelo que ele serve.
fn build_row_with(c: &Credential, engines: &HashMap<String, Engine>, has_kimi_copy: bool, proxy_version: Option<&str>, now: f64) -> Row {
    let engine = c.engine_name().and_then(|name| engines.get(name));
    let logged = c.logged_in();
    let muted = |text: String| (text, Tone::Muted);
    let mut subtitle = Vec::new();
    let mut login_note = None;
    let mut chips = Vec::new();
    let mut codex = None;
    let mut agy = None;
    let mut edit = None;
    let mut sign_in = None;
    let mut agy_terms = None;
    let email = c.login.as_ref().filter(|_| logged == Some(true) && matches!(c.kind.as_str(), "claude" | "codex"))
        .and_then(|l| l.email.clone())
        .or_else(|| c.agy.as_ref().filter(|_| agy_signed(c) == Some(true)).and_then(|a| a.email.clone()))
        .filter(|e| !e.is_empty());
    let initial =c.name.chars().find(|ch| ch.is_alphanumeric()).map(|ch| ch.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
    let glyph = match c.kind.as_str() {
        "claude" => ("claude", "C".into()),
        "codex" => ("codex", "X".into()),
        "antigravity" => ("antigravity", "A".into()),
        _ if c.base_url.as_deref().is_some_and(|u| u.contains("kimi")) || c.id.starts_with("kimi:") => ("kimi", initial),
        _ => ("", initial),
    };
    match c.kind.as_str() {
        "claude" => {
            match (logged, c.login_days(now)) {
                (Some(false), _) => subtitle.push(muted(tr("accounts_not_connected"))),
                (Some(true), Some(days)) if days <= 0 => subtitle.push((tr("accounts_login_expired"), Tone::Danger)),
                (Some(true), Some(days)) => subtitle.push((tr("accounts_login_expires").replace("{n}", &days.to_string()),
                    if days <= RENEW_DAYS { Tone::Warn } else { Tone::Muted })),
                _ => login_note = login_unchecked(c.login.as_ref()),
            }
            if logged == Some(false) || c.expired() { sign_in = Some(tr("accounts_sign_in")); }
            else if logged == Some(true) && c.login_days(now).is_some_and(|d| d <= RENEW_DAYS) { sign_in = Some(tr("accounts_renew")); }
        }
        "codex" => {
            let cli_missing = c.login.as_ref().and_then(|l| l.reason.as_deref()) == Some("cli-ausente");
            let auth = match c.auth() {
                "oauth" => tr("accounts_codex_oauth"),
                "api_key" => tr("accounts_api_key"),
                _ if cli_missing => tr("accounts_codex_cli_missing"),
                _ => String::new(),
            };
            if !auth.is_empty() { subtitle.push(muted(auth)); }
            match logged {
                Some(true) => {}
                Some(false) => subtitle.push(muted(tr("accounts_not_connected"))),
                None => login_note = login_unchecked(c.login.as_ref()),
            }
            if !c.active && let Some(sync) = c.codex_sync.as_deref() {
                subtitle.push(muted(tr(match sync { "ready" => "accounts_codex_inherited", "running" => "accounts_codex_preparing",
                    "idle" => "accounts_codex_not_inherited", _ => "accounts_codex_inherit_failed" })));
            }
            // Como no web: sem login, Entrar; logada e sem nunca ter herdado, Herdar ("Depois" do login desembarca aqui).
            codex = c.codex_account.clone().and_then(|id| match (c.auth(), c.codex_sync.as_deref(), logged) {
                ("none", _, _) => Some((id, false)),
                (_, Some("idle"), Some(true)) => Some((id, true)),
                _ => None,
            });
        }
        "antigravity" => {
            let signed = agy_signed(c);
            subtitle.push(muted("Antigravity".to_owned()));
            match signed {
                Some(true) => subtitle.push((tr("accounts_agy_signed_in"), Tone::Good)),
                Some(false) => subtitle.push(muted(tr("accounts_agy_signed_out"))),
                None => {}
            }
            // Os Termos são só da padrão: a adicional não abre com terminal, onde eles são aceitos.
            if c.agy.as_ref().is_some_and(|a| a.default && !a.terms) {
                subtitle.push((agy_terms::terms_tr("pending"), Tone::Warn));
                // A sessão abre na casa (a pasta-mãe do `~/.gemini`).
                agy_terms = c.path.as_deref().and_then(server_parent);
            }
            let id = c.agy.as_ref().map_or_else(|| antigravity::route_id(c.path.as_deref()), |a| a.id.clone());
            agy = Some((id, signed == Some(true)));
        }
        _ => match engine {
            // Como no mock: só o que foge do padrão vira ficha; o endereço e o resto ficam no Editar.
            Some(engine) => {
                subtitle.push(muted(tr("accounts_list_runs_in_claude_code")));
                if let Some(version) = proxy_version.filter(|_| engine.cliproxy_accounts.is_some()) {
                    subtitle.push(muted(tr("accounts_proxy_version").replace("{version}", version)));
                }
                if let Some(account) = &engine.cliproxy_bound_account {
                    subtitle.push(muted(if account.email.is_empty() { account.label.clone() } else { account.email.clone() }));
                    subtitle.extend(account.plan.clone().map(muted));
                } else if engine.cliproxy_binding.is_some() || engine.cliproxy_accounts.is_some() {
                    subtitle.push(muted(engine.cliproxy_binding_error.clone().unwrap_or_else(|| crate::i18n::tr_shared("cliproxy_no_bound_account", &[]))));
                }
                subtitle.extend(engine.cliproxy_warning.clone().map(|text| (text, Tone::Warn)));
                if has_kimi_copy { subtitle.push(muted(tr("accounts_kimi_copy"))); }
                if !engine.model.is_empty() { chips.push(engine.model.clone()); }
                chips.extend(engine.context_window.map(|n| format!("{}k", (n as f64 / 1000.).round())));
                chips.extend(engine.subagent_model.as_deref().filter(|m| !m.is_empty()).map(|m| tr("accounts_chip_subagent").replace("{id}", m)));
                if engine.adaptive_thinking != Some(false) { chips.push(tr("accounts_chip_thinking_on")); }
                edit = Some(true);
            }
            None => {
                subtitle.push(muted(tr("accounts_api_key")));
                if let Some(url) = &c.base_url { subtitle.push(muted(host(url).to_owned())); }
                subtitle.extend(c.masked_key.clone().map(muted));
                if c.cookie_set { subtitle.push(muted(tr("accounts_cookie_set"))); }
                if c.managed == Some(false) { subtitle.push(muted(tr("accounts_agent_key"))); }
                // Modelo do Claude Code cujos detalhes não chegaram: o Editar fica, desligado dizendo por quê. Abrir o
                // formulário em branco e salvar apagaria o que o disco tem.
                if c.engine_name().is_some() && c.uses.iter().any(|u| u == "claude_code") { edit = Some(false); }
            }
        },
    }
    subtitle.retain(|(text, _)| !text.is_empty());
    let mut line = String::new();
    let mut marks = Vec::new();
    for (text, tone) in subtitle {
        if !line.is_empty() { line.push_str(" · "); }
        if tone != Tone::Muted { marks.push((line.len()..line.len() + text.len(), tone)); }
        line.push_str(&text);
    }
    let subtitle = (line, marks);

    // A cota do agy vem da statusline dele; sem leitura ainda, a nota diz quando ela aparece.
    let quota = if c.kind == "antigravity" && c.quota.is_none() { QuotaView::Note(tr("accounts_agy_no_quota")) } else { match (c.read_windows(), c.quota.as_ref()) {
        (Some(windows), Some(q)) => {
            let mut bars: Vec<Bar> = windows.iter().map(|w| Bar {
                label: w.label.clone(), reset: reset_text(w.reset_at, now), reset_days: reset_days_text(w.reset_at, now),
                pct: w.pct, reset_at: w.reset_at, per_model: w.por_modelo,
            }).collect();
            bars.sort_by_key(|b| window_order(&b.label));
            let stale = q.age.filter(|a| *a > STALE_AFTER).map(|a| tr("accounts_last_read").replace("{n}", &age(a)));
            QuotaView::Bars { bars, stale, cause: quota_not_updated(q) }
        }
        _ if c.login.as_ref().and_then(|l| l.reason.as_deref()) == Some("cli-ausente") => QuotaView::Nothing,
        (_, Some(q)) if q.state == "expirada" || q.state == "sem_credencial" => QuotaView::Note(tr(match q.reason.as_deref() {
            Some("sessao-viva") => "accounts_quota_live_session",
            Some("renovacao-falhou") => "accounts_quota_open_session",
            _ => "accounts_quota_sign_in",
        })),
        _ => QuotaView::Note(tr("accounts_quota_none")),
    } };
    let codex_extra = c.kind == "codex" && c.codex_account.is_some() && !c.active;
    // A conta padrão do agy (o `~/.gemini`) não se apaga pelo Hangar.
    let agy_extra = agy.as_ref().is_some_and(|(id, _)| id != "default");
    let can_remove = codex_extra || agy_extra || engine.is_some() || (!matches!(c.kind.as_str(), "codex" | "antigravity") && c.managed != Some(false));
    // Cada tipo tem a rota de sempre, com o nome no disco (como no web).
    let remove = can_remove.then(|| match (c.id.strip_prefix("kimi:"), c.kind.as_str()) {
        (Some(name), _) => (vec!["credenciais".into(), "kimi".into(), name.into()], 30, "accounts_remove_desc_key"),
        (_, "chave") => (vec!["engines".into(), c.engine_name().unwrap_or(&c.natural).into()], 30,
            if engine.is_some() { "accounts_remove_desc_model" } else { "accounts_remove_desc_key" }),
        (_, "codex") => (vec!["codex-contas".into(), c.codex_account.clone().unwrap_or_default()], 120, "accounts_remove_desc_codex"),
        (_, "antigravity") => (vec!["antigravity-contas".into(), agy.as_ref().map(|(id, _)| id.clone()).unwrap_or_default()], 30,
            "accounts_remove_desc_antigravity"),
        _ => (vec!["claude-configs".into(), c.claude_folder().unwrap_or(&c.natural).into()], 60, "accounts_remove_desc_claude"),
    });
    let plan = c.login.as_ref().filter(|_| logged == Some(true)).and_then(|l| l.plan.as_deref()).filter(|p| !p.is_empty())
        .map(|p| { let mut chars = p.chars(); chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default() });
    // Codex sem cota lida não diz quantas guardou: `None`, não zero.
    let resets = match c.kind.as_str() {
        "codex" => c.read_windows().map(|_| c.quota.as_ref().and_then(|q| q.reset_credits.as_ref()).map_or(0, |r| r.available_count)),
        _ => Some(0),
    };
    Row {
        id: c.id.clone(), name: c.name.clone(), label: c.natural.clone(), natural: c.natural.clone(), alias: c.alias.clone().unwrap_or_default(),
        active: c.active, filter: Filter::of(&c.kind), email, glyph, subtitle, login_note, chips, plan, login_days: if c.kind == "claude" { c.login_days(now) } else { None }, resets, quota, codex, agy: agy.clone(), agy_terms, reset: codex::reset_offer(c, now), edit, cookie: c.accepts_cookie.then_some(c.cookie_set), sign_in,
        sign_out: match c.kind.as_str() {
            "claude" if c.managed != Some(false) && logged == Some(true) && !c.expired() =>
                Some(vec!["claude-configs".into(), c.natural.clone(), "logout".into()]),
            "codex" if logged == Some(true) => c.codex_account.clone().map(|id| vec!["codex-contas".into(), id, "logout".into()]),
            "antigravity" => agy.as_ref().filter(|(_, signed)| *signed).map(|(id, _)| vec!["antigravity-contas".into(), id.clone(), "logout".into()]),
            _ => None,
        },
        remove,
        opencode: None,
    }
}

/// Assinaturas, modelos do Claude Code e outros agentes, nessa ordem; a cópia do Kimi que o sync grava fica de fora.
fn build_sections(list: &[Credential], engines: &HashMap<String, Engine>, proxy_version: Option<&str>, now: f64) -> Vec<Section> {
    let models = model_names(list, engines);
    [Group::Subscriptions, Group::Models, Group::Others].into_iter().map(|group| {
        let rows: Vec<Row> = list.iter().filter(|c| group_of(c, &models) == Some(group)).map(|c| {
            let copy = c.engine_name().is_some_and(|name| list.iter().any(|x| x.id == format!("kimi:{name}")));
            build_row_with(c, engines, copy, proxy_version, now)
        }).collect();
        Section { rows }
    }).collect()
}

/// O resumo do topo, tirado das próprias linhas.
#[derive(Default)]
struct Summary {
    /// Provider e nome de cada conta em uso.
    in_use: Vec<(&'static str, String)>,
    /// Contas com a semana em 100%: nome e reinício, a que volta primeiro na frente.
    week_full: Vec<(String, String)>,
    /// Menor prazo de login e as contas que vencem nele.
    login: Option<(i64, Vec<String>)>,
    /// Alguma conta contada no limite vem de leitura antiga.
    week_stale: bool,
    resets: u64,
    /// Alguma conta Codex sem cota lida: o total pode ser maior.
    resets_unread: bool,
}

fn build_summary(sections: &[Section]) -> Summary {
    let mut summary = Summary::default();
    let mut full = Vec::new();
    for row in sections.iter().flat_map(|s| &s.rows) {
        if row.active { summary.in_use.push((row.glyph.0, row.name.clone())); }
        if let QuotaView::Bars { bars, stale, .. } = &row.quota && let Some(week) = bars.iter().find(|b| b.label == "7d" && b.pct >= 100.) {
            full.push((week.reset_at.unwrap_or(f64::MAX), row.name.clone(), week.reset.clone()));
            summary.week_stale |= stale.is_some();
        }
        if let Some(days) = row.login_days {
            match &mut summary.login {
                Some((least, names)) if days == *least => names.push(row.name.clone()),
                Some((least, _)) if days > *least => {}
                _ => summary.login = Some((days, vec![row.name.clone()])),
            }
        }
        match row.resets { Some(n) => summary.resets += n, None => summary.resets_unread = true }
    }
    full.sort_by(|a, b| a.0.total_cmp(&b.0));
    summary.week_full = full.into_iter().map(|(_, name, reset)| (name, reset)).collect();
    summary
}

fn parse_engines(value: &Value) -> Result<Engines, String> {
    let map = value.get("motores").cloned().map(serde_json::from_value::<HashMap<String, Engine>>).transpose()
        .map_err(|_| tr("invalid_response"))?.unwrap_or_default();
    let broken = value.get("arquivo_corrompido").and_then(Value::as_bool) == Some(true);
    Ok(Engines { map, broken_file: broken.then(|| value.get("arquivo_caminho").and_then(Value::as_str).unwrap_or("engines.json").to_owned()),
        provider_switch: value["claude_provider_switch"] == true })
}

fn proxy_account_targets(session: &SessionInfo, list: &[Credential], engine: &Engine) -> Vec<super::sidebar::AccountTarget> {
    if engine.cliproxy_error.is_some() { return Vec::new(); }
    engine.cliproxy_accounts.as_deref().unwrap_or_default().iter().filter_map(|a| {
        if engine.cliproxy_binding.is_some() && !engine.cliproxy_bound_account.as_ref().is_some_and(|bound| bound.account == a.account) { return None; }
        if !["codex:", "cliproxy:"].iter().any(|prefix| a.credential_id.strip_prefix(*prefix).is_some_and(|id| !id.is_empty())) { return None; }
        if session.engine_account.as_deref() == Some(a.account.as_str()) && session.engine_binding == engine.cliproxy_binding { return None; }
        let credential = list.iter().find(|c| c.id == a.credential_id);
        let quota = credential.and_then(|c| if c.kind == "codex" { c.cliproxy_quota.as_ref() } else { c.quota.as_ref() });
        let pct = quota.filter(|q| q.state == "lida").and_then(|q| q.windows.iter().filter(|w| !w.por_modelo
            && w.reset_at.is_none_or(|at| at > now())).map(|w| w.pct).reduce(f64::max));
        let label = credential.and_then(|c| c.alias.clone()).filter(|a| !a.is_empty()).unwrap_or_else(||
            if a.label.is_empty() { a.email.clone() } else { a.label.clone() });
        Some(super::sidebar::AccountTarget { path: String::new(), label, pct, low: pct.is_some_and(|p| p >= 95.),
            full: pct.is_some_and(|p| p >= 99.), engine_account: Some(a.account.clone()), login: None })
    }).collect()
}

pub(super) fn session_proxy_targets(session: &SessionInfo, credentials: Value, engines: Value) -> Result<Option<Vec<super::sidebar::AccountTarget>>, String> {
    let list: Vec<Credential> = serde_json::from_value(credentials).map_err(|_| tr("invalid_response"))?;
    let engines = parse_engines(&engines)?;
    let engine = session.engine.as_deref().and_then(|name| engines.map.get(name)).ok_or_else(|| tr("create_proxy_no_accounts"))?;
    if let Some(error) = &engine.cliproxy_error { return Err(tr("create_proxy_error").replace("{reason}", error)); }
    if engine.cliproxy_accounts.is_none() { return Ok(None); }
    Ok(Some(proxy_account_targets(session, &list, engine)))
}

fn handoff_quota_pct(c: &Credential) -> Option<f64> {
    c.read_windows()?
        .iter()
        .filter(|w| !w.por_modelo && w.pct.is_finite())
        .map(|w| w.pct)
        .reduce(f64::max)
}

/// Seleciona a melhor conta elegível por harness destino (`claude`, `antigravity`, `codex`, `kimi`):
/// cota lida de menor uso primeiro, depois sem leitura, excluindo contas com `>= 99%`.
pub(super) fn select_handoff_accounts(list: &[Credential]) -> Vec<controls::HandoffAccount> {
    let mut picked = Vec::new();
    for provider in ["claude", "antigravity", "codex", "kimi"] {
        let mut candidates: Vec<(Option<f64>, controls::HandoffAccount)> = list.iter().filter_map(|c| {
            let (account, config_dir) = match provider {
                "claude" if c.kind == "claude" && c.id.starts_with("claude:") && c.logged_in() == Some(true) => {
                    let dir = c.path.clone().filter(|p| !p.is_empty())
                        .or_else(|| c.id.strip_prefix("claude:").map(str::to_owned));
                    (String::new(), dir)
                }
                "antigravity" if c.kind == "antigravity" && c.id.starts_with("antigravity:") && c.logged_in() != Some(false) => {
                    (antigravity::route_id(c.path.as_deref()), None)
                }
                "codex" if c.kind == "codex" && c.id.starts_with("codex:") && c.logged_in() == Some(true) => {
                    let account = c.codex_account.clone().filter(|a| !a.is_empty())?;
                    (account, None)
                }
                "kimi" if c.id.starts_with("kimi:") => (String::new(), None),
                _ => return None,
            };
            let pct = handoff_quota_pct(c);
            if pct.is_some_and(|p| p >= 99.) { return None; }
            let label = c.alias.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| c.name.clone());
            Some((pct, controls::HandoffAccount {
                provider: provider.into(),
                credential: c.id.clone(),
                account,
                config_dir,
                label,
            }))
        }).collect();
        candidates.sort_by(|a, b| {
            a.0.is_none().cmp(&b.0.is_none())
                .then_with(|| a.0.unwrap_or(f64::INFINITY).total_cmp(&b.0.unwrap_or(f64::INFINITY)))
        });
        if let Some((_, best)) = candidates.into_iter().next() {
            picked.push(best);
        }
    }
    picked
}

// Ordenar, filtrar e buscar seguem o `packages/core/src/accountsList.ts`; mudou lá, muda aqui.

/// Sem acento e sem caixa, para a busca e a ordem por nome.
pub(super) fn fold(text: &str) -> String {
    text.to_lowercase().chars().map(|ch| match ch {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ç' => 'c', 'ñ' => 'n', other => other,
    }).collect()
}

/// A pasta-mãe pelas regras do servidor, que pode ser Windows: o `std::path` daqui só conhece o separador do cliente.
fn server_parent(path: &str) -> Option<String> {
    let path = path.trim_end_matches(['/', '\\']);
    let cut = path.rfind(['/', '\\'])?;
    let parent = &path[..cut];
    // A raiz (`/`, `C:\`) guarda o separador.
    Some(if parent.is_empty() || parent.ends_with(':') { path[..=cut].to_owned() } else { parent.to_owned() })
}

fn row_matches(row: &Row, term: &str) -> bool {
    let term = fold(term.trim());
    term.is_empty() || [row.name.as_str(), row.natural.as_str(), row.email.as_deref().unwrap_or_default()].iter().any(|s| fold(s).contains(&term))
}

/// Valor da linha na coluna de cota (`reset` = instante do reset da semana); `None` = sem leitura, sempre no fim.
fn row_number(row: &Row, key: &str) -> Option<f64> {
    let QuotaView::Bars { bars, .. } = &row.quota else { return None };
    let bar = bars.iter().find(|b| b.label == if key == "reset" { "7d" } else { key })?;
    if key == "reset" { bar.reset_at } else { Some(bar.pct) }.filter(|v| v.is_finite())
}

/// Sem ordem escolhida, as contas em uso sobem e o resto fica como veio; empate também fica como veio.
fn sort_rows<'a>(rows: Vec<&'a Row>, sort: Option<&(String, i8)>) -> Vec<&'a Row> {
    use std::cmp::Ordering;
    // Ordem guardada por uma coluna que nenhuma linha tem agora (janela de outra conta, filtro): vale a padrão.
    let sort = sort.filter(|(key, _)| key == "name" || rows.iter().any(|row| row_number(row, key).is_some()));
    let mut indexed: Vec<(usize, &Row)> = rows.into_iter().enumerate().collect();
    indexed.sort_by(|(i, a), (j, b)| {
        let Some((key, dir)) = sort else { return b.active.cmp(&a.active).then(i.cmp(j)) };
        let toward = |o: Ordering| if *dir < 0 { o.reverse() } else { o };
        if key == "name" { return toward(fold(&a.name).cmp(&fold(&b.name))).then(i.cmp(j)) }
        match (row_number(a, key), row_number(b, key)) {
            (Some(x), Some(y)) => toward(x.total_cmp(&y)).then(i.cmp(j)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => i.cmp(j),
        }
    });
    indexed.into_iter().map(|(_, row)| row).collect()
}

/// Nome e reset começam crescente; percentual começa por quem gastou mais; o terceiro clique volta à ordem padrão.
fn next_sort(current: Option<&(String, i8)>, key: &str) -> Option<(String, i8)> {
    let first = if key == "name" || key == "reset" { 1 } else { -1 };
    match current {
        Some((k, dir)) if k == key => (*dir == first).then(|| (key.to_owned(), -first)),
        _ => Some((key.to_owned(), first)),
    }
}

/// Cor da barra pelo quanto já foi usado.
fn level(pct: f64) -> Hsla { if pct > 90. { theme::danger() } else if pct > 80. { theme::warning() } else { theme::accent() } }

/// Retrato enxuto de uma conta para o widget de Cotas multi-conta da Central.
#[derive(Clone, Debug)]
pub(super) struct CentralAccountQuota {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub active: bool,
    pub window_label: String,
    pub pct_7d: Option<f64>,
    pub reset_days: Option<String>,
    pub note: Option<String>,
}

impl CentralAccountQuota {
    /// Uso semanal conhecido da conta (usado para destacar quem tem mais folga).
    pub fn week_pct(&self) -> Option<f64> {
        self.pct_7d
    }
}

/// Estado lido das contas para a Central.
pub(super) enum CentralQuotasState {
    Loading,
    Error(String),
    Ready(Vec<CentralAccountQuota>),
}

impl Hangar {
    /// Lê as contas Claude e Codex com janela semanal (7d) e dias até o reset para o widget da Central.
    pub(super) fn central_account_quotas(&self) -> CentralQuotasState {
        let remote = self.session_accounts();
        if remote.loading && remote.value.is_none() {
            return CentralQuotasState::Loading;
        }
        match &remote.value {
            Some(Ok(list)) => {
                let engines = HashMap::new();
                let current_ts = now();
                let active_tags = self.tags.get(&self.active_key());
                let mut rows: Vec<CentralAccountQuota> = list
                    .iter()
                    .filter(|c| matches!(c.kind.as_str(), "claude" | "codex"))
                    .map(|c| {
                        let built = build_row(c, &engines, false, current_ts);
                        let tag = active_tags.and_then(|t| t.accounts.get(&c.id)).map(|b| b.name.clone());
                        let name = tag
                            .or_else(|| c.alias.clone().filter(|a| !a.is_empty()))
                            .or_else(|| c.known_email().filter(|_| c.logged_in() == Some(true)))
                            .unwrap_or_else(|| c.name.clone());
                        let (mut window_label, mut pct_7d, mut reset_days, mut note) = ("7d".to_owned(), None, None, None);
                        match built.quota {
                            QuotaView::Bars { bars, .. } => {
                                let main_bars: Vec<Bar> = bars.into_iter().filter(|b| !b.per_model).collect();
                                let picked = main_bars
                                    .iter()
                                    .find(|b| {
                                        let t = b.label.trim().to_lowercase();
                                        t.contains("7d") || t.contains("semana") || t.contains("week")
                                    })
                                    .or_else(|| main_bars.last());
                                if let Some(bar) = picked {
                                    if !bar.label.trim().is_empty() {
                                        window_label = bar.label.trim().to_owned();
                                    }
                                    pct_7d = Some(bar.pct);
                                    if !bar.reset_days.is_empty() && bar.reset_days != "—" {
                                        reset_days = Some(bar.reset_days.clone());
                                    }
                                }
                            }
                            QuotaView::Note(text) => { note = Some(text); }
                            QuotaView::Nothing => {}
                        }
                        CentralAccountQuota { id: c.id.clone(), kind: c.kind.clone(), name, active: c.active, window_label, pct_7d, reset_days, note }
                    })
                    .collect();
                // Conta ativa primeiro, depois as com mais folga na semana no topo.
                rows.sort_by(|a, b| {
                    b.active.cmp(&a.active)
                        .then_with(|| a.week_pct().unwrap_or(101.).total_cmp(&b.week_pct().unwrap_or(101.)))
                        .then_with(|| a.name.cmp(&b.name))
                });
                CentralQuotasState::Ready(rows)
            }
            Some(Err(error)) => CentralQuotasState::Error(error.clone()),
            None => CentralQuotasState::Loading,
        }
    }

    /// Página aberta: lê do servidor (a lista anterior fica na tela enquanto chega) e liga o relógio do "há X". O resultado
    /// da última ação fica até a próxima: pode ter chegado com a página fechada.
    pub(super) fn accounts_opened(&mut self, cx: &mut Context<Self>) {
        if !self.accounts.list.loading { self.load_accounts(false, cx); }
        if !self.accounts.agy.loading { self.load_agy_accounts(cx); }
        if !self.accounts.engines.loading { self.load_engines(cx); }
        if !self.accounts.opencode.list.loading { self.load_opencode(cx); }
        self.load_proxy_install(cx);
        if self.accounts.clock { return; }
        self.accounts.clock = true;
        // A troca de servidor zera as contas e liga outro relógio: o desta conexão para ali.
        let connection = self.connection;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(30)).await;
            let open = this.update(cx, |this, cx| {
                if this.connection != connection { return false; }
                let open = this.settings == Some(Page::Accounts);
                if open { this.rebuild_accounts(); cx.notify(); } else { this.accounts.clock = false; }
                open
            });
            if !matches!(open, Ok(true)) { break; }
        }).detach();
    }

    /// Contas, já no login da conta Google padrão do servidor conectado.
    pub(super) fn open_google_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Accounts, window, cx);
        self.start_agy(Some("default".into()), window, cx);
    }

    fn accounts_send_later(&self) -> impl Fn(AccountsReply) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static {
        let (tx, connection) = (self.tx.clone(), self.connection);
        move |reply| {
            let tx = tx.clone();
            Box::pin(async move { let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Accounts(reply) }).await; })
        }
    }

    /// `force`: o botão Atualizar, que pede a cota de agora em vez da guardada há até 5 min.
    fn load_accounts(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.accounts.list.start();
        let done = self.accounts_send_later();
        self.runtime.spawn(async move {
            let query: &[(&str, &str)] = if force { &[("forcar", "true")] } else { &[] };
            done(AccountsReply::List(seq, api.server_read(&["credenciais"], query, 30).await)).await
        });
        if self.settings == Some(Page::Accounts) && !self.accounts.agy.loading { self.load_agy_accounts(cx); }
        cx.notify();
    }

    /// A ordem lida de cada lista (a da máquina ativa e a da sessão), com a máquina dela.
    fn account_pins(&self) -> [Option<(String, Vec<(u32, String)>)>; 2] {
        let accounts = &self.accounts;
        [self.api.as_ref().map(|api| super::servers::norm(api.identity_str())).zip(accounts.list.ok().map(|rows| order::pins(rows))),
            accounts.session_server.clone().zip(accounts.session_list.ok().map(|rows| order::pins(rows)))]
    }

    /// Contas da máquina da sessão aberta: a lista do servidor ativo, ou a lida da outra máquina quando a sessão é de lá.
    pub(super) fn load_session_accounts(&mut self, cx: &mut Context<Self>) {
        if self.selected.as_ref().is_some_and(|s| s.engine.as_deref().is_some_and(|e| !e.is_empty()) || s.uses_engine_account()) {
            self.load_session_engines(cx);
        }
        let Some(api) = self.open_api.clone() else {
            if !self.accounts.list.loading { self.load_accounts(false, cx); }
            return;
        };
        let server = self.open_server();
        // Outra máquina: a lista da anterior não pode aparecer como se fosse desta enquanto a nova não chega.
        if self.accounts.session_server.as_deref() != Some(server.as_str()) {
            // `reset`, não `default`: o número do pedido segue subindo, e a resposta de uma ida anterior a esta máquina
            // não passa pela nova.
            self.accounts.session_list.reset();
            self.accounts.session_notice = None;
            self.accounts.session_server = Some(server.clone());
        } else if self.accounts.session_list.loading { return; }
        let seq = self.accounts.session_list.start();
        let done = self.accounts_send_later();
        self.runtime.spawn(async move { done(AccountsReply::SessionList(seq, server, api.server_read(&["credenciais"], &[("proxy_accounts", "true")], 30).await)).await });
        cx.notify();
    }

    /// A lista que o cartão de contas e a pílula do topo leem: a da máquina da sessão aberta.
    pub(super) fn session_accounts(&self) -> &Remote<Vec<Credential>> {
        if self.open_api.is_some() { &self.accounts.session_list } else { &self.accounts.list }
    }

    /// Por que a última releitura dessa lista falhou, com a anterior ainda na tela.
    pub(super) fn session_accounts_notice(&self) -> Option<&str> {
        if self.open_api.is_some() { self.accounts.session_notice.as_deref() } else { self.accounts.notice.as_deref() }
    }

    /// Relê as contas da máquina da sessão, salvo com uma leitura a caminho: a lista que já chegou fica à vista
    /// até a nova, e a leitura que falhou não fica presa.
    pub(super) fn ensure_session_accounts(&mut self, cx: &mut Context<Self>) {
        if !self.session_accounts().loading { self.load_session_accounts(cx); }
    }

    /// Melhor conta elegível por harness destino (`claude`, `antigravity`, `codex`, `kimi`), mais o OpenCode instalado: quem
    /// recebe a conversa na troca de agente do seletor de modelos. `None` enquanto a lista não chegou; a leitura que falhou é lista vazia.
    pub(super) fn handoff_accounts(&self) -> Option<Vec<controls::HandoffAccount>> {
        let list = match self.session_accounts().value.as_ref()? { Ok(list) => list.as_slice(), Err(_) => &[][..] };
        let mut accounts = select_handoff_accounts(list);
        if self.opencode_receives() { accounts.push(controls::HandoffAccount::opencode()); }
        Some(accounts)
    }

    /// Contas Claude e se há uma Codex, na lista do anel: o que o anel oferece para levar a conversa. `None` enquanto a lista
    /// não chegou; a leitura que falhou conta como lista vazia, para quem espera por ela não ficar preso.
    pub(super) fn account_kinds(&self) -> Option<(usize, bool)> {
        let list = match self.session_accounts().value.as_ref()? { Ok(list) => list.as_slice(), Err(_) => &[][..] };
        Some((list.iter().filter(|c| c.kind == "claude").count(), list.iter().any(|c| c.kind == "codex")))
    }

    pub(super) fn load_session_engines(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.open_api.clone().or_else(|| self.api.clone()) else { return; };
        let server = self.open_server();
        if self.accounts.engine_server.as_deref() != Some(server.as_str()) {
            self.accounts.session_engines.reset();
            self.accounts.engine_server = Some(server.clone());
        } else if self.accounts.session_engines.loading { return; }
        let seq = self.accounts.session_engines.start();
        let done = self.accounts_send_later();
        self.runtime.spawn(async move { done(AccountsReply::SessionEngines(seq, server, api.server_read(&["engines"], &[], 15).await)).await; });
        cx.notify();
    }

    pub(super) fn provider_choices_failed(&self) -> bool {
        self.accounts.engine_server.as_deref() == Some(self.open_server().as_str())
            && !self.accounts.session_engines.loading
            && self.accounts.session_engines.value.as_ref().is_some_and(|result| match result {
                Ok(engines) => engines.provider_switch && engines.broken_file.is_some(),
                Err(_) => true,
            })
    }

    pub(super) fn provider_choices_loading(&self) -> bool {
        self.accounts.engine_server.as_deref() == Some(self.open_server().as_str()) && self.accounts.session_engines.loading
    }

    pub(super) fn provider_choices(&self) -> Option<Vec<ProviderChoice>> {
        if self.accounts.engine_server.as_deref() != Some(self.open_server().as_str()) { return None; }
        let engines = self.accounts.session_engines.ok()?;
        if !engines.provider_switch || engines.broken_file.is_some() { return None; }
        let mut choices = engines.map.iter().filter_map(|(name, engine)| {
            let binding = engine.cliproxy_binding.as_ref()?.clone();
            let bound = engine.cliproxy_bound_account.as_ref().filter(|_| engine.cliproxy_error.is_none() && engine.cliproxy_binding_error.is_none());
            let label = engine.label.as_ref().filter(|name| !name.is_empty()).unwrap_or(name).clone();
            let detail = bound.map(|target| {
                if target.label.is_empty() { target.email.clone() } else { target.label.clone() }
            }).filter(|label| !label.is_empty()).unwrap_or_else(|| tr("claude_provider_unavailable"));
            Some(ProviderChoice { engine: name.clone(), label, detail, account: bound.map(|a| a.account.clone()), binding })
        }).collect::<Vec<_>>();
        choices.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.engine.cmp(&b.engine)));
        Some(choices)
    }

    fn session_engine(&self) -> Option<&Engine> {
        if self.accounts.engine_server.as_deref() != Some(self.open_server().as_str()) { return None; }
        let engine = self.selected.as_ref().filter(|s| s.provider == "claude")?.engine.as_deref()?;
        self.accounts.session_engines.ok()?.map.get(engine)
    }

    fn load_engines(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.accounts.engines.start();
        let done = self.accounts_send_later();
        self.runtime.spawn(async move { done(AccountsReply::Engines(seq, api.server_read(&["engines"], &[], 15).await)).await });
        cx.notify();
    }

    fn refresh_accounts(&mut self, cx: &mut Context<Self>) {
        if self.accounts.list.loading { return; }
        // A falha da vez anterior sai quando se tenta de novo; a desta volta com a resposta.
        self.accounts.notice = None;
        self.load_accounts(true, cx);
        if !self.accounts.engines.loading {
            self.accounts.engines_notice = None;
            self.load_engines(cx);
        }
        if !self.accounts.opencode.list.loading {
            self.accounts.opencode.notice = None;
            self.load_opencode(cx);
        }
        self.load_proxy_install(cx);
    }

    /// Remonta as linhas: na chegada de uma resposta, na troca de idioma e a cada meio minuto.
    pub(super) fn rebuild_accounts(&mut self) {
        let accounts = &mut self.accounts;
        let empty = HashMap::new();
        let engines = accounts.engines.ok().map_or(&empty, |e| &e.map);
        let bars = |sections: &[Section]| -> HashMap<(String, String), f64> { sections.iter().flat_map(|s| &s.rows).flat_map(|r| match &r.quota {
            QuotaView::Bars { bars, .. } => bars.iter().map(|b| ((r.id.clone(), b.label.clone()), b.pct)).collect(),
            _ => Vec::new(),
        }).collect() };
        let before = bars(&accounts.sections);
        let proxy_version = accounts.proxy.install.as_ref().and_then(|i| i.managed_version());
        let agy = accounts.agy.ok().map(|l| l.accounts.as_slice()).unwrap_or_default();
        accounts.sections = accounts.list.ok().map(|list| build_sections(&antigravity::merge(list, agy), engines, proxy_version, now())).unwrap_or_default();
        // Outros é o último grupo.
        if let Some((others, list)) = accounts.sections.last_mut().zip(accounts.opencode.list.ok()) { others.rows.extend(opencode::rows(list)); }
        let at = Instant::now();
        accounts.bar_moves.retain(|_, (_, start)| *start + motion::FADE_IN.total() > at);
        for (key, pct) in bars(&accounts.sections) {
            if let Some(old) = before.get(&key).filter(|old| (**old - pct).abs() >= 0.5) { accounts.bar_moves.insert(key, (*old, at)); }
        }
    }

    fn start_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // Um nome sendo salvo segura o campo: trocá-lo perderia a resposta, inclusive a recusa.
        if self.accounts.rename.as_ref().is_some_and(|r| r.saving) { return; }
        let Some(row) = self.accounts.sections.iter().flat_map(|s| &s.rows).find(|r| r.id == id) else { return };
        // O texto de fundo é o nome original: é ele que volta quando o campo fica vazio.
        let (alias, natural) = (row.alias.clone(), row.natural.clone());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(natural));
        input.update(cx, |state, cx| { state.set_value(alias, window, cx); state.focus(window, cx); });
        let subscription = cx.subscribe_in(&input, window, |this: &mut Hangar, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event { this.save_rename(window, cx); }
        });
        self.accounts.rename = Some(Rename { id, input, saving: false, error: None, seq: 0, _subscription: subscription });
        cx.notify();
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.rename.as_ref().is_some_and(|r| r.saving) { return; }
        self.accounts.rename = None;
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    /// Apelido vazio devolve o nome original: é o que o servidor faz com ele.
    fn save_rename(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.accounts.rename_seq += 1;
        let seq = self.accounts.rename_seq;
        let Some(rename) = self.accounts.rename.as_mut().filter(|r| !r.saving) else { return };
        let alias = rename.input.read(cx).value().trim().to_owned();
        (rename.saving, rename.error, rename.seq) = (true, None, seq);
        let body = json!({"id": rename.id, "apelido": alias});
        let done = self.accounts_send_later();
        self.runtime.spawn(async move {
            done(AccountsReply::Renamed(seq, api.server_send(reqwest::Method::PUT, &["credenciais", "apelido"], Some(body), 20).await)).await
        });
        cx.notify();
    }

    pub(super) fn receive_accounts(&mut self, reply: AccountsReply, window: &mut Window, cx: &mut Context<Self>) {
        // As contas decidem passos do tour (`account_kinds`); os Termos não mexem nelas.
        if !matches!(reply, AccountsReply::AgyTerms(_)) { self.tour_dirty = true; }
        let before = self.account_pins();
        let first_login = self.first_login_here();
        let accounts = &mut self.accounts;
        match reply {
            AccountsReply::List(seq, result) => {
                // A lista relida depois de uma redefinição não veio: o aviso diz que o que está na tela é anterior a ela.
                if let Some((_, applied)) = accounts.reset_refresh.take_if(|(s, _)| *s == seq)
                    && !matches!(&result, Ok(list) if Vec::<Credential>::deserialize(list).is_ok())
                    && let Some((text, error)) = accounts.outcome.as_mut() {
                    *text = format!("{text} {}", tr(if applied { "accounts_reset_refresh_failed" } else { "accounts_reset_refresh_failed_neutral" }));
                    *error = true;
                }
                match result.map(serde_json::from_value::<Vec<Credential>>) {
                // `finish` só aceita o último pedido: resposta atrasada não apaga a falha de uma releitura mais nova.
                Ok(Ok(mut list)) => {
                    if first_login && let Some(old) = accounts.list.ok() { first_login::keep_confirmed(old, &mut list); }
                    if accounts.list.finish(seq, Ok(list)) { (accounts.read_at, accounts.notice) = (Some(Instant::now()), None); }
                }
                // Falhou com a lista anterior na tela: ela fica, e a falha aparece acima dela.
                failed if accounts.list.ok().is_some() => if seq == accounts.list.seq {
                    accounts.list.loading = false;
                    accounts.notice = Some(match failed { Err(e) => Self::failure(&e), Ok(_) => tr("invalid_response") });
                },
                Err(e) => { accounts.list.finish(seq, Err(Self::failure(&e))); }
                Ok(Err(_)) => { accounts.list.finish(seq, Err(tr("invalid_response"))); }
                }
            }
            AccountsReply::SessionList(seq, server, result) => {
                if accounts.session_server.as_deref() == Some(server.as_str()) {
                    match result.map_err(|e| Self::failure(&e))
                        .and_then(|v| serde_json::from_value::<Vec<Credential>>(v).map_err(|_| tr("invalid_response"))) {
                        // Como a da máquina ativa: a lista anterior fica (as contas Codex seguem no seletor) e a falha aparece nele.
                        Err(error) if accounts.session_list.ok().is_some() => if seq == accounts.session_list.seq {
                            accounts.session_list.loading = false;
                            accounts.session_notice = Some(error);
                        },
                        // Primeira leitura que falha, sem lista anterior: o motivo fica no aviso, que o seletor mostra.
                        parsed => {
                            let error = parsed.as_ref().err().cloned();
                            if accounts.session_list.finish(seq, parsed) { accounts.session_notice = error; }
                        }
                    }
                }
            }
            AccountsReply::Order(provider, server, result) => {
                accounts.order_saving = false;
                let saved = result.map_err(|e| Self::failure(&e))
                    .and_then(|v| Vec::<String>::deserialize(&v[provider]).map_err(|_| tr("invalid_response")));
                let list = match &server {
                    None => Some(&mut accounts.list),
                    Some(server) => (accounts.session_server.as_ref() == Some(server)).then_some(&mut accounts.session_list),
                };
                match saved {
                    Ok(order) => if let Some(Ok(rows)) = list.and_then(|list| list.value.as_mut()) { order::apply(rows, provider, &order); },
                    Err(reason) => accounts.order_error = Some((server.clone(), tr("usage_card_order_failed").replace("{reason}", &reason))),
                }
                // A lista pedida antes traria a ordem antiga, e a falha não prova que o servidor não gravou.
                // Com outra leitura a caminho, a nova sai forçada: a descartada podia ser a que buscava a cota de agora.
                if server.is_none() { let force = accounts.list.loading; self.load_accounts(force, cx); }
                else if accounts.session_server == server {
                    accounts.session_list.loading = false;
                    self.load_session_accounts(cx);
                }
            }
            AccountsReply::SessionEngines(seq, server, result) => {
                if accounts.engine_server.as_deref() == Some(server.as_str()) {
                    accounts.session_engines.finish(seq, result.map_err(|e| Self::failure(&e)).and_then(|v| parse_engines(&v)));
                }
            }
            AccountsReply::Engines(seq, result) => {
                match result.map_err(|e| Self::failure(&e)).and_then(|v| parse_engines(&v)) {
                    // Releitura que falhou com os modelos já na tela: eles ficam, e a falha aparece como a da lista.
                    Err(error) if accounts.engines.ok().is_some() => if seq == accounts.engines.seq {
                        accounts.engines.loading = false;
                        accounts.engines_notice = Some(error);
                    },
                    parsed => if accounts.engines.finish(seq, parsed) { accounts.engines_notice = None; },
                }
                // O formulário de criação aberto antes da lista chegar refaz o "nome em uso" com ela.
                self.refresh_engine_form(cx);
            }
            AccountsReply::Renamed(seq, result) => {
                let Some(rename) = accounts.rename.as_mut().filter(|r| r.seq == seq) else { return };
                match result {
                    Ok(_) => { accounts.rename = None; if self.settings == Some(Page::Accounts) { self.root_focus.focus(window, cx); } }
                    Err(error) => (rename.saving, rename.error) = (false, Some(if error.uncertain { tr("accounts_rename_uncertain") } else { Self::failure(&error) })),
                }
                // Deu certo, falhou ou ficou incerto: a lista relida mostra o nome que o servidor guardou.
                self.load_accounts(false, cx);
            }
            AccountsReply::Action(reply) => self.receive_action(reply, window, cx),
            AccountsReply::Keys(reply) => self.receive_keys(reply, window, cx),
            AccountsReply::Codex(reply) => self.receive_codex(reply, window, cx),
            AccountsReply::Antigravity(reply) => self.receive_agy(reply, window, cx),
            // Nem a lista muda: só o painel, e só quando a etapa mudou.
            AccountsReply::AgyTerms(reply) => { if self.receive_agy_terms(reply, window, cx) { cx.notify(); } return; }
            AccountsReply::OpenCode(reply) => self.receive_opencode(reply, cx),
            AccountsReply::Cliproxy(reply) => self.receive_cliproxy(reply, window, cx),
            AccountsReply::ProxyUpdate(reply) => self.receive_proxy_update(reply, window, cx),
        }
        // Vale também para a ordem mudada por um modelo ou por outro aparelho, que chega na releitura da lista.
        for (old, new) in before.into_iter().zip(self.account_pins()) {
            let (Some((server, old)), Some((now_server, new))) = (old, new) else { continue };
            if server != now_server { continue; }
            for provider in order::moved(&old, &new) { self.follow_account_order(&server, provider, cx); }
        }
        // A lista chegou sem ordem para apontar: o destaque pedido antes dela não fica esperando a peça.
        if !self.session_accounts().loading && !self.can_order_accounts() { self.tour.dismiss_news_for(crate::tour::anchors::ACCOUNT_ORDER); }
        self.rebuild_accounts();
        cx.notify();
    }

    /// `wide`: a janela tem largura para uma coluna por janela de cota; sem ela, a linha empilha as barras como antes.
    pub(super) fn render_accounts(&mut self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let server = self.server_label(cx);
        let chip = div().h(px(24.)).px(px(9.)).flex().items_center().gap(px(6.)).rounded_full().border_1()
            .border_color(theme::border_strong()).text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(theme::muted())
            .child(chrome::small_icon(IconName::Server, 13., theme::muted())).child(tr("accounts_this_server").replace("{server}", &server));
        let top = self.page_top("settings_page_accounts", tr("accounts_lead")).badge(chip);
        if !self.accounts.sort_loaded {
            self.accounts.sort_loaded = true;
            self.accounts.sort = appearance::accounts_sort();
        }
        if self.accounts.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("accounts_list_search")));
            let changed = cx.subscribe(&input, |_: &mut Hangar, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); });
            self.accounts.search = Some((input, changed));
        }
        let accounts = &self.accounts;
        if self.api.is_none() {
            return SettingsPage::new(top, div().flex().flex_col().child(self.heading("accounts_subscriptions").mt(px(0.)))
                .child(settings_box().child(div().px_4().py(px(18.)).text_size(px(13.)).text_color(theme::muted()).child(tr("settings_offline")))));
        }
        if let Some(panel) = self.render_sign_in(window, cx) {
            // A transmissão do login fica com a página: o cabeçalho guarda só o título.
            let top = if self.login_view_open() { PageHeader::new(tr("settings_page_accounts")) } else { top };
            return SettingsPage::new(top, panel);
        }
        if let Some(panel) = self.render_engine_form(cx) { return SettingsPage::new(top, panel); }
        if let Some(panel) = self.render_codex(cx) { return SettingsPage::new(top, panel); }
        if let Some(panel) = self.render_agy(cx) { return SettingsPage::new(top, panel); }
        if let Some(panel) = self.render_agy_terms(cx) { return SettingsPage::new(top, panel); }
        if let Some(panel) = self.render_cliproxy_wizard(cx) { return SettingsPage::new(top, panel); }
        match (&accounts.list.value, accounts.list.loading) {
            (None, _) => return SettingsPage::new(top, settings_box()
                .child(div().px_4().py(px(18.)).flex().items_center().gap(px(10.)).text_size(px(13.)).text_color(theme::muted())
                    .child(chrome::Spinner::new("accounts-loading", IconName::LoaderCircle, px(15.), theme::accent())).child(tr("accounts_loading")))),
            (Some(Err(error)), loading) => {
                let retry = Button::new("accounts-retry").outline().small().icon(IconName::RefreshCw)
                    .label(tr(if loading { "accounts_loading_short" } else { "accounts_retry" })).disabled(loading)
                    .on_click(cx.listener(|this, _, _, cx| this.load_accounts(false, cx)));
                return SettingsPage::new(top, settings_alert_banner(theme::Alert::Danger, tr("accounts_failed").replace("{reason}", error))
                    .child(div().flex_shrink_0().child(retry)));
            }
            _ => {}
        }
        let compact = appearance::get().accounts_compact;
        let top = top.action(self.accounts_tools(compact, cx)).toolbar(self.accounts_bar(wide, cx));
        // O vão entre os blocos mora no corpo: o primeiro encosta no respiro do painel.
        let mut page = div().flex().flex_col().gap(px(12.));
        if let Some((text, error)) = &accounts.outcome {
            page = page.child(if *error { settings_alert_banner(theme::Alert::Danger, text.clone()) }
                else { banner(theme::success(), IconName::CircleCheck, text.clone()) });
        }
        if let Some(proxy) = self.proxy_card(cx) { page = page.child(proxy); }
        // Arquivo dos modelos ilegível não é "nenhum modelo": pode estar escondendo modelos de verdade.
        let engines_problem = match &accounts.engines.value {
            Some(Ok(Engines { broken_file: Some(path), .. })) => Some(tr("accounts_engines_broken").replace("{path}", path)),
            Some(Err(error)) => Some(tr("accounts_engines_failed").replace("{reason}", error)),
            // Releitura que falhou com os modelos anteriores na tela.
            _ => accounts.engines_notice.as_ref().map(|error| tr("accounts_refresh_failed").replace("{reason}", error)),
        };
        let problems = [accounts.notice.as_ref().map(|notice| tr("accounts_refresh_failed").replace("{reason}", notice)), engines_problem,
            accounts.opencode.notice.as_ref().filter(|_| accounts.opencode.list.ok().is_none_or(Vec::is_empty))
                .map(|reason| tr_shared("opencode_providers_list_failed", &[("reason", reason)]))];
        let body = page.child(self.accounts_summary(&build_summary(&accounts.sections)))
            .children(problems.into_iter().flatten().map(|text| settings_alert_banner(theme::Alert::Danger, text)))
            .child(self.render_accounts_list(wide, compact, window, cx))
            .when(accounts.sections.iter().flat_map(|s| &s.rows).any(|r| matches!(r.quota, QuotaView::Bars { .. })),
                |el| el.child(div().flex().items_center().child(legend())))
            .child(div().flex().items_center().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::Ellipsis, 14., theme::faint())).child(tr("accounts_menu_note")));
        SettingsPage::new(top, body)
    }

    /// Atualizar com a idade da leitura, Completa × Compacta e Adicionar conta, no topo da página.
    fn accounts_tools(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let density = segments("accounts-density", &[tr("accounts_full"), tr("accounts_compact")], compact as usize, 2, false, String::new(),
            |this: &mut Hangar, index, _: &mut Window, cx| {
                let mut next = appearance::get();
                next.accounts_compact = index == 1;
                this.apply_appearance(next, true, cx);
            }, cx);
        let loading = self.accounts.list.loading;
        let label = if loading { tr("accounts_refreshing") }
            else { self.accounts.read_at.map(|at| tr("accounts_read_ago").replace("{n}", &age(at.elapsed().as_secs_f64()))).unwrap_or_else(|| tr("accounts_refresh")) };
        let refresh = Button::new("accounts-refresh").ghost().small().disabled(loading)
            .map(|el| if loading {
                el.child(div().flex().items_center().gap(px(6.))
                    .child(chrome::Spinner::new("accounts-refresh-spin", IconName::RefreshCw, px(14.), theme::muted())).child(label))
            } else { el.icon(IconName::RefreshCw).label(label) })
            .tooltip(tr("accounts_refresh")).accessibility_label(tr("accounts_refresh"))
            .on_click(cx.listener(|this, _, _, cx| this.refresh_accounts(cx)));
        let add = Button::new("accounts-add-account").primary().small().icon(IconName::Plus).label(tr("accounts_add_account"))
            .disabled(self.accounts_busy()).on_click(cx.listener(|this, _, window, cx| this.open_add_account(window, cx)));
        div().flex().items_center().gap(px(8.))
            .child(self.mark_fixed(div().child(refresh), "accounts_refresh"))
            .child(self.mark_fixed(div().child(density), "accounts_density"))
            .child(add)
    }

    /// Quatro números tirados da própria lista: o que está em uso, o que esgotou a semana, o login que vence primeiro e
    /// as redefinições guardadas do Codex.
    fn accounts_summary(&self, summary: &Summary) -> Div {
        let tile = |key: &str| div().flex_1().min_w_0().p(px(14.)).flex().flex_col().gap(px(6.)).rounded(px(12.)).border_1()
            .border_color(theme::settings_card_border()).bg(theme::settings_card()).child(div().text_size(px(12.)).text_color(theme::muted()).child(tr(key)));
        let big = |text: String, color: Hsla| div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(color).truncate().child(text);
        let small = |text: String| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text);
        let in_use = if summary.in_use.is_empty() { tile("accounts_summary_in_use").child(small(tr("accounts_summary_in_use_none"))) } else {
            tile("accounts_summary_in_use").children(summary.in_use.iter().map(|(provider, name)| {
                let (color, letter) = theme::provider(provider);
                let logo = div().size(px(20.)).flex_shrink_0().rounded(px(6.)).bg(color.opacity(0.16)).flex().items_center().justify_center()
                    .text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color);
                div().flex().items_center().gap(px(8.)).min_w_0().text_size(px(13.5))
                    .child(match chrome::provider_logo(provider, 12., color) { Some(svg) => logo.child(svg), None => logo.child(letter) })
                    .child(div().min_w_0().truncate().child(name.clone()))
            }))
        };
        let accounts = |n: usize| if n == 1 { tr("accounts_summary_one_account") } else { tr("accounts_summary_accounts").replace("{n}", &n.to_string()) };
        let week = match summary.week_full.first() {
            None => tile("accounts_summary_week_full").child(big(tr("accounts_summary_none"), theme::text())).child(small(tr("accounts_summary_week_free"))),
            Some((name, reset)) => tile("accounts_summary_week_full").child(big(accounts(summary.week_full.len()), theme::danger()))
                .child(small(if reset.is_empty() { name.clone() } else { tr("accounts_summary_week_back").replace("{name}", name).replace("{n}", reset) }))
                .when(summary.week_stale, |el| el.child(div().flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(theme::warning_text())
                    .child(chrome::small_icon(IconName::Clock, 12., theme::warning_text())).child(tr("accounts_summary_week_stale")))),
        };
        let login = match &summary.login {
            None => tile("accounts_summary_login").child(big("—".into(), theme::muted())).child(small(tr("accounts_summary_login_none"))),
            Some((days, names)) => {
                let (text, color) = match *days {
                    ..=0 => (tr("accounts_summary_login_expired"), theme::danger()),
                    1 => (tr("accounts_summary_one_day"), theme::warning()),
                    n => (tr("accounts_summary_days").replace("{n}", &n.to_string()), if n <= RENEW_DAYS { theme::warning() } else { theme::text() }),
                };
                tile("accounts_summary_login").child(big(text, color)).child(small(names.join(" · ")))
            }
        };
        let resets = tile("accounts_summary_resets")
            .child(big(match (summary.resets, summary.resets_unread) { (0, true) => "—".into(), (0, false) => tr("accounts_summary_none"),
                (n, _) => n.to_string() }, if summary.resets == 0 && summary.resets_unread { theme::muted() } else { theme::text() }))
            .child(small(tr(match (summary.resets, summary.resets_unread) { (_, true) => "accounts_summary_resets_unread",
                (0, false) => "accounts_summary_resets_none", _ => "accounts_summary_resets_rule" })));
        div().flex().gap(px(12.)).child(in_use).child(week).child(login).child(resets)
    }

    /// Filtro por agente com quantas contas cada um tem, a busca e, na página estreita (sem cabeças de coluna), o Ordenar.
    fn accounts_bar(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let rows: Vec<&Row> = self.accounts.sections.iter().flat_map(|s| &s.rows).collect();
        let current = self.accounts.filter;
        let filters = div().flex().gap(px(4.)).p(px(3.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::inset())
            .children(Filter::ALL.into_iter().map(|filter| {
                let on = current == filter;
                let count = rows.iter().filter(|r| filter.holds(r)).count();
                Button::new(SharedString::from(format!("accounts-filter-{}", filter.key())))
                    .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                        .foreground(if on { theme::accent_text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
                    .small().h(px(28.)).px(px(11.)).rounded(px(7.)).when(on, |el| el.bg(theme::accent_dim()))
                    .child(div().flex().items_center().gap(px(7.)).child(tr(filter.key()))
                        .child(div().px(px(6.)).rounded(px(5.)).bg(theme::hover()).text_size(px(11.5))
                            .text_color(if on { theme::accent_text() } else { theme::faint() }).child(count.to_string())))
                    .on_click(cx.listener(move |this, _, _, cx| { this.accounts.filter = filter; cx.notify(); }))
            }));
        let search = self.accounts.search.as_ref().map(|(input, _)| div().w(px(240.)).child(Input::new(input).small().cleanable(true)
            .aria_label(tr("accounts_list_search")).prefix(chrome::small_icon(IconName::Search, 14., theme::faint()))));
        settings_toolbar(self.mark_fixed(filters, "accounts_subscriptions"),
            div().flex().flex_wrap().items_center().gap(px(8.)).children(search).when(!wide, |el| el.child(self.accounts_sort_menu(&rows, cx))))
    }

    /// Ordenar da página estreita: as mesmas colunas das cabeças, com o sentido; escolher de novo a mesma inverte.
    fn accounts_sort_menu(&self, rows: &[&Row], cx: &mut Context<Self>) -> impl IntoElement {
        let labels = window_labels(rows);
        let sort = self.accounts.sort.clone();
        let text = match &sort {
            None => tr("accounts_list_sort_default"),
            Some((key, dir)) => format!("{} · {}", sort_label(key), tr(if *dir > 0 { "accounts_list_sort_asc" } else { "accounts_list_sort_desc" })),
        };
        let this = cx.entity().downgrade();
        Button::new("accounts-sort").ghost().small().icon(IconName::ChevronsUpDown).label(format!("{}: {text}", tr("accounts_list_sort")))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let item = |label: String, key: Option<String>, checked: bool| {
                    let this = this.clone();
                    PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            let next = match &key { None => None, Some(key) => next_sort(this.accounts.sort.as_ref(), key).or_else(|| next_sort(None, key)) };
                            this.set_accounts_sort(next, cx);
                        });
                    })
                };
                let mut menu = sidebar::menu_style(menu).min_w(px(220.)).item(item(tr("accounts_list_sort_default"), None, sort.is_none()));
                for key in std::iter::once("name".to_owned()).chain(labels.iter().cloned()).chain(labels.iter().any(|l| l == "7d").then(|| "reset".to_owned())) {
                    let on = sort.as_ref().is_some_and(|(k, _)| *k == key);
                    menu = menu.item(item(sort_label(&key), Some(key), on));
                }
                menu
            })
    }

    fn set_accounts_sort(&mut self, sort: Option<(String, i8)>, cx: &mut Context<Self>) {
        appearance::remember_accounts_sort(sort.as_ref());
        self.accounts.sort = sort;
        cx.notify();
    }

    /// A lista única: filtrada, buscada e ordenada; a linha que troca de lugar desliza até o novo.
    fn render_accounts_list(&self, wide: bool, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let accounts = &self.accounts;
        let term = accounts.search.as_ref().map(|(input, _)| input.read(cx).value().to_string()).unwrap_or_default();
        let all: Vec<&Row> = accounts.sections.iter().flat_map(|s| &s.rows).collect();
        let shown = sort_rows(all.iter().copied().filter(|r| accounts.filter.holds(r) && row_matches(r, &term)).collect(), accounts.sort.as_ref());
        let card = self.mark(self.mark(settings_box(), "accounts_models"), "accounts_others");
        if shown.is_empty() {
            let (icon, text) = if !term.trim().is_empty() { (IconName::Search, tr("accounts_list_search_empty").replace("{term}", term.trim())) }
                else if accounts.filter == Filter::Other { (IconName::Key, tr("accounts_others_empty")) }
                else { (IconName::Users, tr("accounts_subscriptions_empty")) };
            return card.child(div().m_4().py(px(24.)).px(px(20.)).rounded(px(12.)).border_1().border_dashed().border_color(theme::border_strong())
                .flex().flex_col().items_center().gap(px(10.))
                .child(div().size(px(36.)).rounded(px(10.)).bg(theme::inset()).flex().items_center().justify_center()
                    .child(chrome::small_icon(icon, 18., theme::faint())))
                .child(div().max_w(px(460.)).text_center().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text)));
        }
        let labels = fit_columns(window_labels(&shown), column_room(f32::from(window.viewport_size().width)));
        let keys: Vec<String> = shown.iter().map(|r| r.id.clone()).collect();
        {
            let mut book = accounts.flip.borrow_mut();
            book.sections(&keys.iter().map(|k| (k.clone(), String::new())).collect::<Vec<_>>(), Instant::now(), cx.reduce_motion());
            book.order(&keys);
        }
        let head = wide.then(|| self.accounts_head(&labels, compact, cx));
        card.children(head).children(shown.into_iter().enumerate().map(|(order, row)| {
            let el = self.render_account_row(row, &labels, wide, compact, order, window, cx).into_any_element();
            motion::Flip::new(row.id.clone(), el, accounts.flip.clone())
        }))
    }

    /// Cabeças da página larga: Conta e cada coluna de cota, clicáveis; a seta fica na coluna que ordena.
    fn accounts_head(&self, labels: &[String], compact: bool, cx: &mut Context<Self>) -> Div {
        let sort = self.accounts.sort.clone();
        let cell = |key: String, text: String| {
            let dir = sort.as_ref().filter(|(k, _)| *k == key).map(|(_, d)| *d);
            let icon = match dir { Some(d) if d > 0 => IconName::ArrowUp, Some(_) => IconName::ArrowDown, None => IconName::ChevronsUpDown };
            let state = match dir { Some(d) if d > 0 => tr("accounts_list_sort_asc"), Some(_) => tr("accounts_list_sort_desc"), None => String::new() };
            let group = SharedString::from(format!("accounts-head-{key}"));
            // Fora de um flex o botão estica e centraliza o texto, longe do número da coluna.
            div().group(group.clone()).flex().child(Button::new(SharedString::from(format!("accounts-sort-{key}")))
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(if dir.is_some() { theme::text() } else { theme::faint() })
                    .hover(transparent_black()).active(transparent_black()))
                .xsmall().h(px(24.)).px(px(0.))
                .accessibility_label(tr("accounts_list_sort_by").replace("{column}", &text) + if state.is_empty() { "" } else { ", " } + &state)
                .child(div().flex().items_center().gap(px(5.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD)
                    .child(text.clone())
                    .child(div().when(dir.is_none(), |el| el.opacity(0.).group_hover(group, |el| el.opacity(0.7)))
                        .child(chrome::small_icon(icon, 11., if dir.is_some() { theme::accent() } else { theme::faint() }))))
                .on_click(cx.listener(move |this, _, _, cx| { let next = next_sort(this.accounts.sort.as_ref(), &key); this.set_accounts_sort(next, cx); })))
        };
        let account = cell("name".into(), tr("accounts_list_col_account"));
        let columns: Vec<_> = labels.iter().flat_map(|label| {
            let mut cells = vec![div().w(px(COLUMN)).flex_shrink_0().child(cell(label.clone(), window_label(label)))];
            if label == "7d" { cells.push(div().w(px(COLUMN)).flex_shrink_0().child(cell("reset".into(), tr("accounts_weekly_reset")))); }
            cells
        }).collect();
        div().border_b_1().border_color(theme::border()).bg(theme::inset()).flex().items_center().gap(px(12.)).px_4().py(px(5.))
            .child(div().flex_1().min_w_0().pl(px(if compact { 28. } else { 36. } + 12.)).child(account))
            .child(div().w(px(columns_width(labels))).flex_shrink_0().flex().gap(px(COLUMN_GAP)).children(columns))
            .child(div().w(px(ACTIONS)).flex_shrink_0())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_account_row(&self, row: &Row, labels: &[String], wide: bool, compact: bool, order: usize, window: &mut Window,
        cx: &mut Context<Self>) -> Div {
        let (color, _) = theme::provider(row.glyph.0);
        let size = if compact { 28. } else { 36. };
        let avatar = div().size(px(size)).flex_shrink_0().rounded(px(if compact { 8. } else { 10. })).bg(color.opacity(0.16)).flex().items_center().justify_center()
            .text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(color);
        let avatar = match chrome::provider_logo(row.glyph.0, size * 0.55, color) {
            Some(logo) => avatar.child(logo),
            None => avatar.child(row.glyph.1.clone()),
        };
        let renaming = self.accounts.rename.as_ref().filter(|r| r.id == row.id);
        let name_line = match renaming {
            Some(rename) => self.render_rename(rename, &row.name, cx),
            None => div().flex().items_center().gap(px(8.)).min_w_0()
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(row.name.clone()))
                .children(row.plan.clone().filter(|_| !compact).map(|plan| div().flex_shrink_0().h(px(18.)).px(px(6.)).flex().items_center()
                    .rounded(px(5.)).border_1().border_color(theme::border_strong()).text_size(px(11.)).text_color(theme::muted()).child(plan)))
                .when(row.active, |el| el.child(div().flex_shrink_0().h(px(20.)).px(px(8.)).flex().items_center().gap(px(5.)).rounded_full()
                    .bg(theme::success().alpha(0.12)).text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::success())
                    .child(div().size(px(6.)).rounded_full().bg(theme::success())).child(tr("accounts_in_use")))),
        };
        // Um texto só, com a cor de aviso por trecho: corta no fim com reticências, sem pedaço solto.
        let (text, marks) = &row.subtitle;
        let subtitle = div().min_w_0().text_size(px(13.)).text_color(theme::muted()).truncate()
            .child(StyledText::new(text.clone()).with_highlights(marks.iter().map(|(range, tone)| (range.clone(),
                HighlightStyle { color: Some(match tone { Tone::Danger => theme::danger(), Tone::Good => theme::success(), _ => theme::warning() }),
                    ..Default::default() }))));
        // Sem espaço, a última ficha encolhe com reticências em vez de sair cortada na borda.
        let chips = div().flex().min_w_0().overflow_hidden().gap(px(5.)).children(row.chips.iter().enumerate().map(|(n, chip)| div()
            .map(|el| if n + 1 == row.chips.len() { el.min_w_0().truncate() } else { el.flex_shrink_0() }).px(px(5.)).rounded(px(4.)).border_1()
            .border_color(theme::border_strong()).font_family(theme::MONO).text_size(px(11.5)).text_color(theme::muted()).child(chip.clone())));
        // A caixa de usar a redefinição só abre quando dá para usar (semana em 100%) ou com uma tentativa em andamento;
        // fora disso a oferta é uma linha.
        let reset_open = self.accounts.reset.as_ref().is_some_and(|r| r.id == row.id) || row.reset.as_ref().is_some_and(|o| o.blocked.is_none());
        let reset_line = row.reset.as_ref().filter(|_| !reset_open).map(|offer| div().flex().items_center().gap(px(6.)).min_w_0()
            .text_size(px(12.)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::RotateCcw, 12., theme::faint()))
            .child(div().min_w_0().whitespace_normal().child(match &offer.expires_at {
                Some(at) => format!("{} · {}", offer.count, tr("accounts_list_reset_next").replace("{n}", at)),
                None => offer.count.clone(),
            })));
        // Janela sem coluna na tabela (não coube): o % dela numa linha só.
        let overflow = match &row.quota {
            QuotaView::Bars { bars, .. } if wide || compact => bars.iter().filter(|b| !labels.contains(&b.label))
                .map(|b| format!("{} {}%", window_label(&b.label), b.pct.round())).collect::<Vec<_>>().join(" · "),
            _ => String::new(),
        };
        let identity = div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(name_line)
            .when(renaming.is_none(), |el| el.children(row.email.clone().map(|email| div().min_w_0().truncate()
                .text_size(px(if compact { 12. } else { 12.5 })).text_color(theme::muted()).child(email))))
            .when(renaming.is_none() && !overflow.is_empty(), |el| el.child(div().min_w_0().whitespace_normal().text_size(px(12.))
                .text_color(theme::muted()).child(overflow)))
            .when(renaming.is_none() && !compact, |el| el.when(!row.subtitle.0.is_empty(),|el| el.child(subtitle))
                .children(reset_line)
                .children(row.login_note.clone().map(|text| div().min_w_0().text_size(px(12.5)).text_color(theme::warning_text())
                    .whitespace_normal().child(text)))
                .when(!row.chips.is_empty(), |el| el.child(chips)));
        let quota = div().w(px(if wide { columns_width(labels) } else { 206. })).flex_shrink_0().flex().flex_col()
            .gap(px(if compact || wide { 4. } else { 8. }))
            .map(|el| match &row.quota {
                QuotaView::Bars { bars, stale, cause } => el.when(stale.is_some(), |el| el.opacity(0.6))
                    .map(|el| if wide {
                        el.child(div().flex().gap(px(COLUMN_GAP)).children(labels.iter().enumerate().flat_map(|(n, label)| {
                            let key = SharedString::from(format!("accounts-bar-{}-{label}", row.id));
                            let grow = motion::enter(key, motion::FADE_IN.after(120 + 35 * (order.min(12) + n) as u64), window, cx);
                            let bar = bars.iter().find(|b| &b.label == label);
                            // Releitura com outro valor: o número e a barra andam do antigo até o novo.
                            let moving = bar.and_then(|b| self.accounts.bar_moves.get(&(row.id.clone(), b.label.clone())).copied())
                                .filter(|(_, start)| !cx.reduce_motion() && motion::FADE_IN.raw(*start) < 1.);
                            let shown = bar.map(|b| match moving {
                                Some((from, start)) => {
                                    motion::request_frame(window, cx);
                                    from + (b.pct - from) * f64::from(motion::FADE_IN.ease(motion::FADE_IN.raw(start)))
                                }
                                None => b.pct,
                            });
                            let mut cells = vec![quota_column(bar, shown, compact, grow)];
                            if label == "7d" { cells.push(weekly_reset_column(bar)); }
                            cells
                        })))
                    } else if compact { el.child(mini_quota(bars, labels)) } else { el.children(bars.iter().map(quota_bar)) })
                    .children(stale.clone().map(|text| div().flex().items_center().gap(px(5.)).text_size(px(11.5)).text_color(theme::muted())
                        .child(chrome::small_icon(IconName::Clock, 12., theme::muted())).child(text)))
                    .children(cause.clone().map(|text| div().flex().items_start().gap(px(5.)).text_size(px(11.5)).text_color(theme::warning_text())
                        .child(chrome::small_icon(IconName::TriangleAlert, 12., theme::warning()).mt(px(2.)))
                        .child(div().min_w_0().whitespace_normal().child(text)))),
                QuotaView::Note(text) => el.child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(text.clone())),
                QuotaView::Nothing => el,
            });
        let this = cx.entity().downgrade();
        let (id, sign_out, remove, cookie_set) = (row.id.clone(), row.sign_out.is_some(), row.remove.is_some(), row.cookie == Some(true));
        // Uma escrita em voo (nome, saída, remoção, login) segura as outras em toda linha.
        let busy = self.accounts_busy();
        let (menu_title, linked_key) = (row.name.clone(), row.opencode.as_ref().map(|linked| linked.change_key));
        // A etiqueta da conta mora na máquina dela, a desta lista.
        let tag_item = {
            let (this, subject, title) = (this.clone(), super::tags::Subject::Account { id: row.id.clone(), provider: row.glyph.0.to_owned() },
                format!("{} · {}", tr_shared("tags_account_title", &[]), row.name));
            move || {
                let (this, subject, title) = (this.clone(), subject.clone(), title.clone());
                PopupMenuItem::new(tr_shared("tags_account_title", &[])).on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let Some(api) = this.api.clone() else { return };
                        this.open_tag_editor(api, subject.clone(), title.clone(), window, cx);
                    });
                })
            }
        };
        let menu = Button::new(SharedString::from(format!("accounts-menu-{}", row.id))).ghost().small().icon(IconName::Ellipsis)
            .accessibility_label(tr("accounts_more").replace("{name}", &row.name))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let item = |label: String, action: fn(&mut Hangar, String, &mut Window, &mut Context<Hangar>)| {
                    let (this, id) = (this.clone(), id.clone());
                    PopupMenuItem::new(label).disabled(busy).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.root_focus.focus(window, cx);
                            action(this, id.clone(), window, cx);
                        });
                    })
                };
                let menu = sidebar::menu_style(menu).min_w(px(220.)).label(menu_title.clone());
                // A conta que mora no OpenCode só tem o que ele deixa mudar.
                if let Some(change_key) = linked_key {
                    return menu.when(change_key, |m| m.item(item(tr_shared("opencode_providers_change_key", &[]), |this, id, window, cx| this.open_opencode_row(id, window, cx))).separator())
                        .item(item(tr_shared("opencode_providers_disconnect", &[]), |this, id, window, cx| this.confirm_opencode_disconnect(id, window, cx)).danger());
                }
                menu.item(item(tr("accounts_rename"), |this, id, window, cx| this.start_rename(id, window, cx)))
                    .item(tag_item())
                    .when(sign_out || cookie_set || remove, |m| m.separator())
                    .when(sign_out, |m| m.item(item(tr("accounts_sign_out"), |this, id, window, cx| this.confirm_change(id, ChangeKind::SignOut, window, cx))))
                    .when(cookie_set, |m| m.item(item(tr("accounts_cookie_clear"), |this, id, window, cx| this.confirm_clear_cookie(id, window, cx))))
                    .when(remove, |m| m.item(item(tr("accounts_remove"), |this, id, window, cx| this.confirm_change(id, ChangeKind::Remove, window, cx))))
            });
        let changing = self.accounts.change.as_ref().filter(|c| c.id == row.id)
            .map(|c| tr(if c.kind == ChangeKind::SignOut { "accounts_signing_out" } else { "accounts_removing" }))
            .or_else(|| (self.accounts.cookie_clearing.as_deref() == Some(row.id.as_str())).then(|| tr("accounts_cookie_clearing")))
            .or_else(|| (self.accounts.opencode.removing.as_deref() == Some(row.id.as_str())).then(|| tr_shared("opencode_providers_disconnecting", &[])));
        let opencode = row.opencode.as_ref().filter(|linked| linked.sign_in && changing.is_none()).map(|_| {
            let id = row.id.clone();
            Button::new(SharedString::from(format!("accounts-opencode-in-{}", row.id))).outline().small().label(tr_shared("opencode_providers_sign_in", &[])).disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| this.sign_in_opencode_row(id.clone(), window, cx)))
        });
        let edit = row.edit.filter(|_| changing.is_none()).map(|ready| {
            let id = row.id.clone();
            Button::new(SharedString::from(format!("accounts-edit-{}", row.id))).outline().small().label(tr("accounts_edit")).disabled(busy || !ready)
                .when(!ready, |el| el.tooltip(tr("accounts_edit_needs_models")))
                .on_click(cx.listener(move |this, _, window, cx| this.open_engine_form(id.clone(), window, cx)))
        });
        let cookie_open = self.accounts.cookie.as_ref().is_some_and(|c| c.id == row.id);
        let cookie = row.cookie.filter(|_| changing.is_none() && !cookie_open).map(|_| {
            let id = row.id.clone();
            Button::new(SharedString::from(format!("accounts-cookie-{}", row.id))).outline().small().label(tr("accounts_cookie")).disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| this.start_cookie(id.clone(), window, cx)))
        });
        let sign_in = row.sign_in.clone().filter(|_| changing.is_none()).map(|label| {
            let id = row.id.clone();
            Button::new(SharedString::from(format!("accounts-sign-in-{}", row.id))).outline().small().label(label).disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| this.start_sign_in(id.clone(), window, cx)))
        });
        // "Herdar" curto na linha para não cobrir a cota; o nome inteiro fica na dica e na leitura de tela.
        let codex = row.codex.clone().filter(|_| changing.is_none()).map(|(account, inherit)| {
            let label = tr(if inherit { "accounts_codex_inherit_short" } else { "accounts_sign_in" });
            Button::new(SharedString::from(format!("accounts-codex-{}", row.id))).outline().small().label(label).disabled(busy)
                .when(inherit, |el| el.tooltip(tr("accounts_inherit")).accessibility_label(tr("accounts_inherit")))
                .on_click(cx.listener(move |this, _, window, cx| this.start_codex(Some(account.clone()), inherit, window, cx)))
        });
        // Antigravity, como no mock: Entrar sem login e Sair com login; Apagar na adicional sem login (logada, pelo menu).
        let agy = row.agy.clone().filter(|_| changing.is_none()).map(|(account, signed)| {
            let (id, remove_id) = (row.id.clone(), row.id.clone());
            div().flex().items_center().gap(px(6.))
                .when(!signed, |el| el.child(Button::new(SharedString::from(format!("accounts-agy-in-{}", row.id))).outline().small()
                    .label(tr("accounts_agy_sign_in")).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.start_agy(Some(account.clone()), window, cx)))))
                .when(row.sign_out.is_some(), |el| el.child(Button::new(SharedString::from(format!("accounts-agy-out-{}", row.id))).outline().small()
                    .label(tr("accounts_agy_sign_out")).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.confirm_change(id.clone(), ChangeKind::SignOut, window, cx)))))
                .when(row.agy_terms.is_some(), |el| el.child(Button::new(SharedString::from(format!("accounts-agy-terms-{}", row.id))).outline().small()
                    .label(tr("accounts_agy_accept_terms")).tooltip(tr("accounts_agy_accept_terms_hint"))
                    .accessibility_label(tr("accounts_agy_accept_terms_hint")).disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.open_agy_terms(cx)))))
                .when(!signed && row.remove.is_some(), |el| el.child(Button::new(SharedString::from(format!("accounts-agy-remove-{}", row.id)))
                    .outline().small().label(tr("accounts_agy_remove")).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.confirm_change(remove_id.clone(), ChangeKind::Remove, window, cx)))))
        });
        let actions = div().w(px(ACTIONS)).flex_shrink_0().flex().items_center().justify_end().gap(px(6.))
            .children(changing.map(|text| div().text_size(px(12.5)).text_color(theme::muted()).child(text)))
            .children(sign_in)
            .children(codex)
            .children(agy)
            .children(edit)
            .children(cookie)
            .children(opencode)
            // A chave lida do ambiente do servidor não se muda daqui.
            .when(row.opencode.as_ref().is_none_or(|linked| linked.credential.is_some()), |el| el.child(menu));
        let line = div().mt(px(-1.)).border_t_1().border_color(theme::border()).flex().items_center().gap(px(12.)).px_4()
            .py(px(if compact { 8. } else { 14. }))
            .when(row.active, |el| el.bg(theme::success().alpha(0.035)))
            .hover(|el| el.bg(theme::hover()))
            .child(avatar).child(identity).child(quota).child(actions);
        let line = match renaming.and_then(|r| r.error.clone()) {
            // A cor mora num filho: a caixa pinta o texto de cinza por cima.
            Some(error) => div().child(line).child(div().px_4().pb(px(12.)).pl(px(16. + size + 12.)).text_size(px(13.))
                .child(div().text_color(theme::danger_text()).child(error))),
            None => line,
        };
        let line = if reset_open { div().child(line).child(self.render_reset(row, row.reset.as_ref(), size, cx)) } else { line };
        let block = match self.accounts.cookie.as_ref().filter(|c| c.id == row.id) {
            Some(form) => div().child(line).child(self.render_cookie(form, size, cx)),
            None => line,
        };
        // As linhas chegam uma depois da outra ao abrir a página; depois disso o relógio de meio minuto não as refaz.
        let shown = motion::enter(SharedString::from(format!("accounts-row-{}", row.id)), motion::FADE_IN.after(35 * order.min(12) as u64), window, cx);
        motion::fade_in(block, shown)
    }

    /// Campo do apelido no lugar do nome: Enter salva, Esc desiste.
    fn render_rename(&self, rename: &Rename, name: &str, cx: &mut Context<Self>) -> Div {
        let saving = rename.saving;
        div().flex().flex_col().gap(px(8.))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| { cx.stop_propagation(); this.cancel_rename(window, cx); }))
            .child(Input::new(&rename.input).small().disabled(saving).aria_label(tr("accounts_rename_of").replace("{name}", name)))
            .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tr("accounts_rename_hint")))
            .child(div().flex().items_center().gap(px(6.))
                .child(Button::new("accounts-rename-save").primary().small().label(tr(if saving { "accounts_saving" } else { "accounts_save" }))
                    .disabled(saving).on_click(cx.listener(|this, _, window, cx| this.save_rename(window, cx))))
                .child(Button::new("accounts-rename-cancel").ghost().small().label(tr("cancel")).disabled(saving)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_rename(window, cx)))))
    }
}

/// Página larga: largura de cada coluna de cota, o vão entre elas e a coluna das ações.
const COLUMN: f32 = 112.;
const COLUMN_GAP: f32 = 16.;
const ACTIONS: f32 = 160.;

/// Seção sem janela nenhuma ainda guarda o espaço de duas: a nota da cota não espreme o nome.
fn columns_width(labels: &[String]) -> f32 {
    let count = (labels.len() + usize::from(labels.iter().any(|label| label == "7d"))).max(2) as f32;
    count * COLUMN + (count - 1.) * COLUMN_GAP
}


/// Aviso numa faixa tingida pela cor do tipo (falha, feito).
fn banner(color: Hsla, icon: IconName, text: String) -> Div {
    banner_with(color, chrome::small_icon(icon, 15., color).into_any_element(), text.into_any_element())
}

/// A mesma faixa com ícone e corpo montados por quem chama (girando, texto com negrito, etapas).
fn banner_with(color: Hsla, icon: AnyElement, body: AnyElement) -> Div {
    div().w_full().px(px(12.)).py(px(10.)).flex().items_center().gap(px(10.)).rounded(px(10.)).border_1()
        .border_color(color.alpha(0.3)).bg(color.alpha(0.08)).text_size(px(13.))
        .child(icon)
        .child(div().flex_1().min_w_0().whitespace_normal().child(body))
}

/// O que cada cor da barra quer dizer.
fn legend() -> Div {
    let item = |color: Hsla, key: &str| div().flex().items_center().gap(px(6.))
        .child(div().w(px(10.)).h(px(4.)).rounded(px(2.)).bg(color)).child(tr(key));
    div().flex().items_center().gap(px(14.)).text_size(px(12.)).text_color(theme::muted())
        .child(item(theme::accent(), "accounts_legend_ok")).child(item(theme::warning(), "accounts_legend_warn"))
        .child(item(theme::danger(), "accounts_legend_danger"))
}

/// Uma coluna por janela que alguma linha mostrada tem, 5h e semana primeiro: a mesma em toda linha.
fn window_labels(rows: &[&Row]) -> Vec<String> {
    let mut labels: Vec<(String, usize)> = Vec::new();
    for row in rows {
        if let QuotaView::Bars { bars, .. } = &row.quota {
            for bar in bars {
                match labels.iter_mut().find(|(label, _)| *label == bar.label) {
                    Some((_, count)) => *count += 1,
                    None => labels.push((bar.label.clone(), 1)),
                }
            }
        }
    }
    // A janela de mais contas vem antes: é ela que fica com a coluna quando não cabem todas.
    labels.sort_by_key(|(label, count)| (window_order(label), std::cmp::Reverse(*count)));
    labels.into_iter().map(|(label, _)| label).collect()
}

const NAME_MIN: f32 = 300.;

/// Quantas colunas de cota cabem na página: a coluna larga das Configurações, ao lado da navegação (284 px) e com teto
/// próprio, menos o recuo dela e o da linha, deixando ao nome da conta cerca de `NAME_MIN`; nunca menos que 5 horas,
/// semana, reset e uma de modelo.
fn column_room(viewport: f32) -> usize {
    let column = super::settings::wide_column_width(viewport);
    let free = column - 32. - 24. - ACTIONS - NAME_MIN;
    (((free + COLUMN_GAP) / (COLUMN + COLUMN_GAP)).floor().max(0.) as usize).max(4)
}

/// Colunas que cabem ao lado do nome: 5 horas e semana (com o reset) sempre, janela de um modelo até `room`.
/// A que sobra vai numa linha embaixo do nome, senão o nome fica espremido até sair uma letra por linha.
fn fit_columns(labels: Vec<String>, room: usize) -> Vec<String> {
    let mut used = usize::from(labels.iter().any(|label| label == "7d"));
    labels.into_iter().filter(|_| { used += 1; used <= room }).collect()
}

fn sort_label(key: &str) -> String {
    match key { "name" => tr("accounts_list_sort_name"), "reset" => tr("accounts_weekly_reset"), label => window_label(label) }
}

fn weekly_reset_column(bar: Option<&Bar>) -> Div {
    div().w(px(COLUMN)).flex_shrink_0().text_size(px(13.)).text_color(theme::muted())
        .child(bar.map_or_else(|| "—".into(), |b| b.reset_days.clone()))
}

/// Uma janela na coluna dela: o % (`shown`, que anda na releitura), a barra que cresce ao abrir (`grow` de 0 a 1) e
/// quando reinicia. Na Compacta, só o %.
fn quota_column(bar: Option<&Bar>, shown: Option<f64>, compact: bool, grow: f32) -> Div {
    let cell = div().w(px(COLUMN)).flex_shrink_0().flex().flex_col().gap(px(5.));
    let Some(bar) = bar else { return cell.child(div().text_size(px(13.)).text_color(theme::faint()).child("—")) };
    let pct = shown.unwrap_or(bar.pct);
    cell.child(div().text_size(px(if compact { 13. } else { 15. })).font_weight(FontWeight::SEMIBOLD)
            .text_color(if pct > 80. { level(pct) } else { theme::text() }).child(format!("{}%", pct.round())))
        .when(!compact, |el| el
            .child(div().h(px(5.)).w_full().rounded_full().bg(theme::inset())
                .child(div().h_full().rounded_full().bg(level(pct)).w(relative(grow * (pct.clamp(0., 100.) / 100.) as f32))))
            .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(theme::faint())
                .child(if bar.reset.is_empty() { String::new() } else { tr("accounts_resets").replace("{n}", &bar.reset) })))
}

/// Janela de cota na linha completa: nome, reinício e % acima da barra.
fn quota_bar(bar: &Bar) -> Div {
    div().flex().flex_col().gap(px(4.))
        .child(div().flex().items_center().gap(px(6.)).text_size(px(11.5))
            .child(div().flex_shrink_0().text_color(theme::muted()).child(window_label(&bar.label)))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::faint())
                .child(if bar.reset.is_empty() { String::new() } else { tr("accounts_resets").replace("{n}", &bar.reset) }))
            .child(div().flex_shrink_0().text_color(if bar.pct > 80. { level(bar.pct) } else { theme::muted() }).child(format!("{}%", bar.pct.round()))))
        .child(div().h(px(4.)).w_full().rounded_full().bg(theme::inset())
            .child(div().h_full().rounded_full().bg(level(bar.pct)).w(relative((bar.pct.clamp(0., 100.) / 100.) as f32))))
}

/// Janelas na linha compacta: rótulo e %, uma coluna por janela do grupo.
fn mini_quota(bars: &[Bar], labels: &[String]) -> Div {
    div().flex().gap(px(10.)).children(labels.iter().map(|label| {
        let bar = bars.iter().find(|b| &b.label == label);
        div().flex_1().flex().items_center().gap(px(5.)).text_size(px(12.))
            .child(div().text_color(theme::muted()).child(window_label(label)))
            .children(bar.map(|b| div().font_weight(FontWeight::SEMIBOLD).text_color(if b.pct > 80. { level(b.pct) } else { theme::text() })
                .child(format!("{}%", b.pct.round()))))
    }))
}

#[cfg(test)]
mod tests {
    use super::{Credential, Engine, Filter, Group, QuotaView, Tone, age, build_row, build_sections, build_summary, group_of, model_names,
        next_sort, reset_text, row_matches, server_parent, sort_rows};
    use crate::i18n::tr;
    use serde_json::{Value, json};
    use std::collections::HashMap;

    fn credential(value: Value) -> Credential { serde_json::from_value(value).expect("synthetic credential") }

    #[test]
    fn model_windows_beyond_the_ceiling_leave_the_table() {
        let labels = ["5h", "7d", "Fable", "Claude/GPT 7d", "Claude/GPT 5h"].map(String::from).to_vec();
        assert_eq!(super::fit_columns(labels.clone(), 4), ["5h", "7d", "Fable"].map(String::from).to_vec());
        // A coluna larga tem teto: na tela cheia cabem 5 horas, semana, o reset e duas de modelo.
        assert_eq!(super::fit_columns(labels.clone(), super::column_room(1920.)), labels[..4].to_vec(), "tela cheia vai até o teto da coluna");
        assert_eq!(super::column_room(1000.), 4);
    }

    #[test]
    fn only_the_model_served_by_the_proxy_shows_its_version() {
        let served: Engine = serde_json::from_value(json!({"base_url": "http://127.0.0.1:8317", "model": "gpt-6.1-sol", "cliproxy_accounts": []})).unwrap();
        let other: Engine = serde_json::from_value(json!({"base_url": "https://api.example", "model": "m"})).unwrap();
        let engines = HashMap::from([("gpt".to_owned(), served), ("outro".to_owned(), other)]);
        let row = |id: &str, version| super::build_row_with(&credential(json!({"id": format!("chave:{id}"), "tipo": "chave", "nome": id})),
            &engines, false, version, 0.);
        let shown = tr("accounts_proxy_version").replace("{version}", "v8.0.79");
        assert!(row("gpt", Some("v8.0.79")).subtitle.0.contains(&shown));
        assert!(!row("outro", Some("v8.0.79")).subtitle.0.contains(&shown));
        assert!(!row("gpt", None).subtitle.0.contains(&shown), "proxy de fora não mostra versão");
    }

    #[test]
    fn a_proxy_account_left_out_shows_on_the_model_that_still_works() {
        let engine: Engine = serde_json::from_value(json!({"base_url": "http://127.0.0.1:8317", "model": "gpt-6.1-sol",
            "cliproxy_accounts": [], "cliproxy_warning": "conta-x: JSON inválido"})).unwrap();
        let row = build_row(&credential(json!({"id": "chave:gpt", "tipo": "chave", "nome": "gpt"})), &HashMap::from([("gpt".to_owned(), engine)]), false, 0.);
        let (line, marks) = row.subtitle;
        assert!(marks.iter().any(|(range, tone)| &line[range.clone()] == "conta-x: JSON inválido" && *tone == Tone::Warn));
        assert!(row.edit.is_some());
    }

    #[test]
    fn proxy_targets_use_exact_credential_ids_and_never_unlisted_accounts() {
        let session = crate::api::dto::SessionInfo { provider: "claude".into(), engine: Some("proxy".into()),
            engine_account: Some("default".into()), conta: Some("codex:/first".into()), ..Default::default() };
        let engine: Engine = serde_json::from_value(json!({"cliproxy_accounts":[
            {"account":"default", "credential_id":"codex:/first", "email":"first@example.com", "label":"First"},
            {"account":"other", "credential_id":"codex:/second", "email":"second@example.com", "label":"Second"}
        ]})).unwrap();
        let list = [
            credential(json!({"id":"codex:/first", "tipo":"codex", "nome":"First", "codex_account":"default", "login":{"estado":"ok", "loggedIn":true}})),
            credential(json!({"id":"codex:/second", "tipo":"codex", "nome":"Second", "codex_account":"other", "login":{"estado":"ok", "loggedIn":true}})),
            credential(json!({"id":"codex:/unlisted", "tipo":"codex", "nome":"Unlisted", "codex_account":"unlisted", "login":{"estado":"ok", "loggedIn":true}})),
            credential(json!({"id":"claude:/storage", "tipo":"claude", "nome":"Storage"}))
        ];
        let targets = super::proxy_account_targets(&session, &list, &engine);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].engine_account.as_deref(), Some("other"));
        assert_eq!(targets[0].label, "Second");
        let invalid = Engine { cliproxy_error: Some("invalid discovery".into()), ..engine };
        assert!(super::proxy_account_targets(&session, &list, &invalid).is_empty());
    }

    #[test]
    fn proxy_only_accounts_are_targets_without_quota() {
        let session = crate::api::dto::SessionInfo { provider: "claude".into(), engine: Some("proxy".into()),
            engine_account: Some("cpa-000000000001".into()), conta: Some("cliproxy:cpa-000000000001".into()), ..Default::default() };
        let engine: Engine = serde_json::from_value(json!({"cliproxy_accounts":[
            {"account":"cpa-000000000001", "credential_id":"cliproxy:cpa-000000000001", "email":"a@example.com", "label":"a@example.com"},
            {"account":"cpa-000000000002", "credential_id":"cliproxy:cpa-000000000002", "email":"b@example.com", "label":""}
        ]})).unwrap();
        let targets = super::proxy_account_targets(&session, &[], &engine);
        assert_eq!(targets.len(), 1, "a conta em uso não é destino");
        assert_eq!((targets[0].engine_account.as_deref(), targets[0].label.as_str(), targets[0].pct), (Some("cpa-000000000002"), "b@example.com", None));
    }

    #[test]
    fn claude_removal_names_the_folder_even_with_an_alias() {
        // O servidor apaga `~/.claude-<nome>`: o apelido no lugar do nome dava 404 e a conta ficava.
        for (id, folder) in [("claude:/home/u/.claude-claude-200-5", "claude-200-5"), (r"claude:C:\Users\u\.claude-work", "work")] {
            let row = build_row(&credential(json!({"id": id, "tipo": "claude", "nome": "apelido", "nome_natural": "apelido"})), &HashMap::new(), false, 0.);
            assert_eq!(row.remove.map(|(path, ..)| path), Some(vec!["claude-configs".to_owned(), folder.to_owned()]));
        }
    }

    #[test]
    fn deleted_notice_only_claims_what_the_server_confirmed() {
        use crate::i18n::tr_shared;
        let notice = |keep, body| super::kept_transcripts_notice("w", keep, &body);
        // Servidor antigo ignora `keep_transcripts` e responde só `ok`: não dá para dizer que as conversas ficaram.
        assert_eq!(notice(true, json!({"ok": true})), Some(tr_shared("contas_conversas_nao_confirmadas", &[("nome", "w")])));
        assert_eq!(notice(false, json!({"ok": true})), None);
        assert_eq!(notice(true, json!({"ok": true, "merged": 0, "skipped": 0, "renamed": 0})), None);
        assert_eq!(notice(true, json!({"ok": true, "merged": 2, "skipped": 0, "renamed": 1})),
            Some(tr_shared("contas_conversas_juntadas", &[("nome", "w"), ("n", "3")])));
        assert_eq!(notice(true, json!({"ok": true, "merged": 2, "skipped": 4, "renamed": 0})),
            Some(tr_shared("contas_conversas_juntadas_puladas", &[("nome", "w"), ("n", "2"), ("pulados", "4")])));
    }

    #[test]
    fn summary_counts_full_weeks_nearest_login_and_saved_resets() {
        let now = 1_000_000.;
        let claude = |name: &str, week: f64, reset: f64, days: f64, active: bool| credential(json!({"id": format!("claude:/{name}"), "tipo": "claude",
            "nome": name, "ativa": active, "login": {"estado": "ok", "loggedIn": true, "plano": "max", "refreshExpiresAt": now + days * 86_400.},
            "cota": {"estado": "lida", "janelas": [{"rotulo": "7d", "pct": week, "reset_ts": now + reset}]}}));
        let codex = credential(json!({"id": "codex:/c", "tipo": "codex", "nome": "c", "codex_account": "c", "auth_method": "oauth",
            "cota": {"estado": "lida", "janelas": [{"rotulo": "7d", "pct": 60}], "reset_credits": {"available_count": 2}}}));
        let list = [claude("a", 100., 7200., 14., false), claude("b", 100., 600., 20., true), claude("c", 40., 600., 14., false), codex];
        let summary = build_summary(&build_sections(&list, &HashMap::new(), None, now));
        assert_eq!(summary.week_full.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(summary.login, Some((14, vec!["a".to_owned(), "c".to_owned()])));
        assert_eq!(summary.in_use, [("claude", "b".to_owned())]);
        assert!(summary.resets == 2 && !summary.resets_unread && !summary.week_stale);
        let unread = credential(json!({"id": "codex:/d", "tipo": "codex", "nome": "d", "codex_account": "d", "auth_method": "oauth"}));
        assert_eq!(build_row(&unread, &HashMap::new(), false, now).resets, None);
        assert_eq!(build_row(&list[0], &HashMap::new(), false, now).plan.as_deref(), Some("Max"));
    }

    #[test]
    fn single_list_sorts_filters_and_searches_like_the_core() {
        let now = 1_000_000.;
        let claude = |name: &str, h5: Option<f64>, week: f64, reset: f64, active: bool| {
            let mut windows = vec![json!({"rotulo": "7d", "pct": week, "reset_ts": now + reset})];
            if let Some(pct) = h5 { windows.push(json!({"rotulo": "5h", "pct": pct})); }
            credential(json!({"id": format!("claude:/{name}"), "tipo": "claude", "nome": name, "ativa": active,
                "login": {"estado": "ok", "loggedIn": true, "email": format!("{name}@exemplo.com")},
                "cota": {"estado": "lida", "janelas": windows}}))
        };
        let key = credential(json!({"id": "kimi:k", "tipo": "chave", "nome": "Kimi", "auth_method": "api_key"}));
        let list = [claude("Rafael", Some(13.), 6., 900., false), claude("Felizardo", Some(0.), 100., 300., true),
            claude("João", None, 39., 200., false), key];
        let rows: Vec<_> = list.iter().map(|c| build_row(c, &HashMap::new(), false, now)).collect();
        let names = |sort: Option<(String, i8)>| sort_rows(rows.iter().collect(), sort.as_ref()).iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(None), ["Felizardo", "Rafael", "João", "Kimi"]);
        assert_eq!(names(next_sort(None, "7d")), ["Felizardo", "João", "Rafael", "Kimi"]);
        assert_eq!(names(Some(("7d".into(), 1))), ["Rafael", "João", "Felizardo", "Kimi"]);
        assert_eq!(names(Some(("5h".into(), 1))), ["Felizardo", "Rafael", "João", "Kimi"]);
        assert_eq!(names(next_sort(None, "reset")), ["João", "Felizardo", "Rafael", "Kimi"]);
        let name = next_sort(None, "name");
        assert_eq!(next_sort(next_sort(name.as_ref(), "name").as_ref(), "name"), None);
        assert!(row_matches(&rows[2], "JOAO") && row_matches(&rows[0], "rafael@") && !row_matches(&rows[0], "kimi"));
        assert!(Filter::Other.holds(&rows[3]) && !Filter::Claude.holds(&rows[3]) && Filter::All.holds(&rows[3]));
        assert_eq!(rows[0].email.as_deref(), Some("Rafael@exemplo.com"));
        assert!(!rows[0].subtitle.0.contains("Rafael@exemplo.com") && !rows[0].subtitle.0.starts_with("Claude"));
    }

    #[test]
    fn signed_out_account_shows_its_last_email_only_when_connecting() {
        let account = |email: Option<&str>| credential(json!({"id": "claude:/h/.claude-b", "tipo": "claude", "nome": "b",
            "login": {"estado": "ok", "loggedIn": false, "email": email}}));
        let known = account(Some("b@exemplo.com"));
        assert_eq!(build_row(&known, &HashMap::new(), false, 0.).email, None);
        assert_eq!(known.known_email().as_deref(), Some("b@exemplo.com"));
        assert_eq!(account(None).known_email(), None);
    }

    #[test]
    fn groups_follow_the_web() {
        let engines: HashMap<String, Engine> = serde_json::from_value(json!({"kimi-coding": {"base_url": "https://api.kimi.com/coding", "model": "k3"}})).unwrap();
        let claude = credential(json!({"id": "claude:/h/.claude", "tipo": "claude", "nome": "jefferson"}));
        let codex_none = credential(json!({"id": "codex:/h/.codex-b", "tipo": "codex", "nome": "b", "auth_method": "none"}));
        let model = credential(json!({"id": "chave:kimi-coding", "tipo": "chave", "nome": "kimi", "auth_method": "api_key"}));
        let copy = credential(json!({"id": "kimi:kimi-coding", "tipo": "chave", "nome": "kimi", "auth_method": "api_key"}));
        let other = credential(json!({"id": "chave:solta", "tipo": "chave", "nome": "solta", "auth_method": "api_key"}));
        let list = [claude, codex_none, model, copy, other];
        let models = model_names(&list, &engines);
        let groups: Vec<_> = list.iter().map(|c| group_of(c, &models)).collect();
        assert!(groups == [Some(Group::Subscriptions), Some(Group::Subscriptions), Some(Group::Models), None, Some(Group::Others)]);
    }

    #[test]
    fn a_model_stays_a_model_when_the_engines_read_fails() {
        let model = credential(json!({"id": "chave:deepseek", "tipo": "chave", "nome": "deepseek", "auth_method": "api_key", "usos": ["claude_code"]}));
        let (list, none) = ([model], HashMap::new());
        let models = model_names(&list, &none);
        assert!(group_of(&list[0], &models) == Some(Group::Models));
        // Editar continua na linha, desligado: sem os detalhes do disco o formulário sairia em branco.
        assert_eq!(build_row(&list[0], &HashMap::new(), false, 0.).edit, Some(false));
    }

    #[test]
    fn short_windows_count_down_and_long_ones_name_the_day() {
        assert_eq!(reset_text(Some(1000. + 80. * 60.), 1000.), "1h20");
        assert_eq!(reset_text(Some(1000. + 35. * 60.), 1000.), "35m");
        assert_eq!(reset_text(Some(1000. + 7200.), 1000.), "2h");
        assert_eq!(reset_text(Some(900.), 1000.), "");
        assert!(reset_text(Some(1000. + 3. * 86_400.), 1000.).ends_with('h'));
        assert_eq!(age(10.), "1 min");
        assert_eq!(age(7300.), "2 h");
    }

    #[test]
    fn login_close_to_expiry_offers_renewal_and_expired_quota_offers_sign_in() {
        let now = 1_000_000.;
        let renew = credential(json!({"id": "claude:/a", "tipo": "claude", "nome": "a",
            "login": {"estado": "ok", "loggedIn": true, "refreshExpiresAt": now + 2. * 86_400.}}));
        let row = build_row(&renew, &HashMap::new(), false, now);
        assert_eq!(row.sign_in, Some(tr("accounts_renew")));
        assert!(row.codex.is_none() && row.reset.is_none());
        let (line, marks) = &row.subtitle;
        assert!(marks.iter().any(|(range, tone)| *tone == Tone::Warn && line[range.clone()] == tr("accounts_login_expires").replace("{n}", "2")));
        let expired = credential(json!({"id": "claude:/b", "tipo": "claude", "nome": "b",
            "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "expirada", "motivo": "sessao-viva"}}));
        let row = build_row(&expired, &HashMap::new(), false, now);
        assert_eq!(row.sign_in, Some(tr("accounts_sign_in")));
        assert!(matches!(row.quota, QuotaView::Note(ref t) if *t == tr("accounts_quota_live_session")));
        assert!(row.sign_out.is_none());
    }

    #[test]
    fn antigravity_rows_take_sign_in_and_terms_from_the_agy_list_and_the_quota_of_the_usage_command() {
        let line = |path: &str, logged: Value| json!({"id": format!("antigravity:{path}"), "tipo": "antigravity", "nome": "n",
            "auth_method": "oauth", "path": path, "login": {"loggedIn": logged}, "gerenciada": true});
        let list = vec![credential(line("/h/.gemini", Value::Null)), credential(line("/h/.antigravity-trabalho", json!(true)))];
        let agy: Vec<super::antigravity::AgyAccount> = serde_json::from_value(json!([
            {"id": "default", "padrao": true, "credencial": "antigravity:/h/.gemini", "logado": true, "email": "padrao@example.com", "termos_aceitos": true},
            {"id": "trabalho", "padrao": false, "credencial": "antigravity:/h/.antigravity-trabalho", "logado": false, "termos_aceitos": false}]))
            .unwrap();
        let merged = super::antigravity::merge(&list, &agy);
        assert!(group_of(&merged[0], &Default::default()) == Some(Group::Subscriptions), "a assinatura Google entra no grupo Assinaturas");
        let default = build_row(&merged[0], &HashMap::new(), false, 0.);
        assert_eq!(default.agy, Some(("default".to_owned(), true)));
        assert_eq!(default.sign_out, Some(vec!["antigravity-contas".to_owned(), "default".to_owned(), "logout".to_owned()]));
        assert!(default.remove.is_none(), "a conta padrão do agy não se apaga pelo Hangar");
        assert!(matches!(&default.quota, QuotaView::Note(text) if *text == tr("accounts_agy_no_quota")));
        assert!(default.subtitle.1.iter().any(|(_, tone)| *tone == Tone::Good));
        assert_eq!(default.email.as_deref(), Some("padrao@example.com"), "o e-mail com que o agy entrou aparece na linha");
        // A saída confirmada aqui tira o e-mail antes de a lista do agy ser relida.
        let mut signed_out = merged[0].clone();
        signed_out.login = Some(super::Login { state: "ok".into(), logged_in: Some(false), email: None, plan: None, reason: None, refresh_expires_at: None });
        assert_eq!(build_row(&signed_out, &HashMap::new(), false, 0.).email, None);
        // A lista do agy vence o login guardado na lista de contas.
        let extra = build_row(&merged[1], &HashMap::new(), false, 0.);
        assert_eq!(extra.agy, Some(("trabalho".to_owned(), false)));
        assert!(extra.sign_out.is_none());
        assert_eq!(extra.remove.as_ref().map(|r| r.0.clone()), Some(vec!["antigravity-contas".to_owned(), "trabalho".to_owned()]));
        assert!(!extra.subtitle.0.contains(&super::agy_terms::terms_tr("pending")), "os Termos não são da adicional");
        assert_eq!(default.agy_terms, None, "Termos aceitos não oferecem a sessão");
        assert_eq!(extra.agy_terms, None, "a adicional não abre com terminal");
        let pending: Vec<super::antigravity::AgyAccount> = serde_json::from_value(json!([
            {"id": "default", "padrao": true, "credencial": "antigravity:/h/.gemini", "logado": true, "termos_aceitos": false}])).unwrap();
        let pending = build_row(&super::antigravity::merge(&list[..1], &pending)[0], &HashMap::new(), false, 0.);
        assert_eq!(pending.agy_terms.as_deref(), Some("/h"), "a sessão dos Termos abre na casa");
        // Servidor Windows visto de um cliente Linux: a casa sai pelo separador do servidor, nunca vazia.
        let windows = vec![credential(line(r"C:\Users\u\.gemini", Value::Null))];
        let agy_windows: Vec<super::antigravity::AgyAccount> = serde_json::from_value(json!([
            {"id": "default", "padrao": true, "credencial": r"antigravity:C:\Users\u\.gemini", "logado": true, "termos_aceitos": false}])).unwrap();
        let on_windows = build_row(&super::antigravity::merge(&windows, &agy_windows)[0], &HashMap::new(), false, 0.);
        assert_eq!(on_windows.agy_terms.as_deref(), Some(r"C:\Users\u"));
        assert_eq!(server_parent(r"C:\.gemini").as_deref(), Some(r"C:\"));
        assert_eq!(server_parent("/.gemini").as_deref(), Some("/"));
        // Com a leitura do `/usage`, as barras são as mesmas do Claude.
        let mut read = line("/h/.gemini", json!(true));
        read["cota"] = json!({"estado": "lida", "ts": 1.0, "janelas": [{"rotulo": "5h", "pct": 4.4, "reset_ts": 9.0e9},
            {"rotulo": "7d", "pct": 2.7, "reset_ts": 9.0e9}, {"rotulo": "Claude/GPT 5h", "pct": 0.0, "por_modelo": true}]});
        let with_quota = build_row(&credential(read), &HashMap::new(), false, 0.);
        assert!(matches!(&with_quota.quota, QuotaView::Bars { bars, .. } if bars.len() == 3 && bars.iter().any(|b| b.label == "5h" && !b.per_model)));
        // Sem a lista do agy, o id da rota sai da pasta.
        let alone = build_row(&list[1], &HashMap::new(), false, 0.);
        assert_eq!(alone.agy, Some(("trabalho".to_owned(), true)));
        // A adicional logada sai pela rota dela.
        assert_eq!(alone.sign_out, Some(vec!["antigravity-contas".to_owned(), "trabalho".to_owned(), "logout".to_owned()]));
    }

    #[test]
    fn codex_signs_out_through_its_own_route_only_when_logged_in() {
        let now = 1_000_000.;
        let logged = credential(json!({"id": "codex:/c", "tipo": "codex", "nome": "c", "codex_account": "c", "auth_method": "oauth",
            "login": {"estado": "ok", "loggedIn": true}}));
        let row = build_row(&logged, &HashMap::new(), false, now);
        assert_eq!(row.sign_out, Some(vec!["codex-contas".to_owned(), "c".to_owned(), "logout".to_owned()]));
        let revoked = credential(json!({"id": "codex:/c", "tipo": "codex", "nome": "c", "codex_account": "c", "auth_method": "none",
            "login": {"estado": "ok", "loggedIn": false}}));
        let row = build_row(&revoked, &HashMap::new(), false, now);
        assert!(row.sign_out.is_none());
        assert!(row.codex.is_some());
    }

    #[test]
    fn reset_shows_with_credit_and_unlocks_only_at_a_full_week() {
        let codex = |pct: f64, credits: u64| serde_json::from_str::<Credential>(&format!(r#"{{"id": "codex:/c", "tipo": "codex", "nome": "c", "codex_account": "c",
            "auth_method": "oauth", "cota": {{"estado": "lida", "janelas": [{{"rotulo": "7d", "pct": {pct}}}],
            "reset_credits": {{"available_count": {credits}, "credits": [{{"id": "k1", "expires_at": null, "status": "available"}}]}}}}}}"#))
            .expect("synthetic credential");
        let row = |pct, credits| build_row(&codex(pct, credits), &HashMap::new(), false, 0.);
        assert!(row(100., 0).reset.is_none());
        let blocked = row(99.4, 1).reset.expect("offer with credit");
        assert_eq!(blocked.blocked, Some(tr("accounts_reset_weekly_remaining").replace("{pct}", "99")));
        let free = row(100., 1).reset.expect("offer with credit");
        assert!(free.blocked.is_none() && free.credit.as_deref() == Some("k1"));
    }

    #[test]
    fn reset_credits_accept_null_missing_and_filled_like_the_web() {
        let codex = |credits: &str| serde_json::from_str::<Credential>(&format!(r#"{{"id": "codex:/c", "tipo": "codex", "nome": "c", "codex_account": "c",
            "auth_method": "oauth", "cota": {{"estado": "lida", "janelas": [{{"rotulo": "7d", "pct": 100}}],
            "reset_credits": {{"available_count": 1{credits}}}}}}}"#)).expect("credits null, missing or filled parse");
        for credits in [r#", "credits": null"#, ""] {
            let offer = build_row(&codex(credits), &HashMap::new(), false, 0.).reset.expect("offer from available_count");
            assert!(offer.blocked.is_none() && offer.credit.is_none() && offer.expires.is_none());
        }
        let filled = build_row(&codex(r#", "credits": [{"id": "k1", "expires_at": null, "status": "available"}]"#), &HashMap::new(), false, 0.);
        assert_eq!(filled.reset.and_then(|o| o.credit).as_deref(), Some("k1"));
    }

    #[test]
    fn codex_row_offers_sign_in_or_inherit_like_the_web() {
        let codex = |auth: &str, sync: &str, logged: bool| credential(json!({"id": "codex:/h/.codex-b", "tipo": "codex", "nome": "b", "codex_account": "b",
            "auth_method": auth, "codex_sync": sync, "login": {"estado": "ok", "loggedIn": logged}}));
        assert_eq!(build_row(&codex("none", "idle", false), &HashMap::new(), false, 0.).codex, Some(("b".into(), false)));
        assert_eq!(build_row(&codex("oauth", "idle", true), &HashMap::new(), false, 0.).codex, Some(("b".into(), true)));
        assert_eq!(build_row(&codex("oauth", "ready", true), &HashMap::new(), false, 0.).codex, None);
    }

    #[test]
    fn unchecked_login_says_why_on_its_own_line_like_the_web() {
        use crate::i18n::tr_shared;
        let row = |kind: &str, state: &str, reason: Value| build_row(&credential(json!({"id": format!("{kind}:/h/x"), "tipo": kind, "nome": "x",
            "codex_account": "x", "login": {"estado": state, "loggedIn": null, "motivo": reason}})), &HashMap::new(), false, 0.);
        for (reason, key) in [("prazo", "contas_login_prazo"), ("leitura-falhou", "contas_login_leitura_falhou"),
            ("formato-desconhecido", "contas_login_formato"), ("cli-indisponivel", "contas_login_nao_conferido"), ("causa-nova", "contas_login_nao_conferido")] {
            assert_ne!(tr_shared(key, &[]), key, "chave sem tradução");
            for kind in ["claude", "codex"] {
                let built = row(kind, "indisponivel", json!(reason));
                assert_eq!(built.login_note, Some(tr_shared(key, &[])), "{kind} {reason}");
                assert!(built.subtitle.1.is_empty(), "{kind} {reason}: a causa não divide o subtítulo cortado");
            }
        }
        // Sem causa (preparo, conta ocupada), login conferido e o Codex sem CLI (frase própria): nada novo.
        for kind in ["claude", "codex"] {
            assert_eq!(row(kind, "indisponivel", Value::Null).login_note, None);
            assert_eq!(row(kind, "ok", json!("prazo")).login_note, None);
        }
        let built = row("codex", "indisponivel", json!("cli-ausente"));
        assert!(built.login_note.is_none() && built.subtitle.0.contains(&tr("accounts_codex_cli_missing")), "{}", built.subtitle.0);
    }

    #[test]
    fn old_quota_numbers_say_why_they_did_not_update_like_the_web() {
        use crate::i18n::tr_shared;
        let quota = |reason: Value, age: f64| build_row(&credential(json!({"id": "claude:/h/a", "tipo": "claude", "nome": "a",
            "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 40}], "idade_s": age, "motivo": reason}})), &HashMap::new(), false, 0.).quota;
        // `tr_shared` devolve a própria chave quando ela falta: a comparação abaixo passaria com o texto cru na tela.
        let cause = |key: &str| { let text = tr_shared(key, &[]); assert_ne!(text, key, "chave sem tradução"); text };
        assert_ne!(tr_shared("cota_nao_atualizou", &[]), "cota_nao_atualizou");
        let other = cause("cota_causa_outra");
        for (reason, said) in [("sem-resposta", cause("cota_causa_sem_resposta")), ("http-429", cause("cota_causa_limite")),
            ("http-401", cause("cota_causa_recusou")), ("http-403", cause("cota_causa_recusou")),
            ("http-502", tr_shared("cota_causa_http", &[("status", "502")])), ("http-5021", other.clone()), ("http-abc", other.clone()),
            ("http-200", cause("cota_causa_formato")), ("http-204", cause("cota_causa_formato")),
            ("formato-desconhecido", cause("cota_causa_formato")), ("painel-sem-numeros", cause("cota_causa_formato")),
            ("erro-leitor", cause("cota_causa_formato")), ("resposta-grande", cause("cota_causa_grande")),
            ("credencial-invalida", cause("cota_causa_credencial")), ("credencial-ilegivel", cause("cota_causa_credencial")), ("causa-nova", other)] {
            let QuotaView::Bars { cause, .. } = quota(json!(reason), 30.) else { panic!("{reason}: bars") };
            assert_eq!(cause, Some(tr_shared("cota_nao_atualizou", &[("causa", &said)])), "{reason}");
        }
        // A idade continua do jeito de antes, ao lado da causa; sem motivo, nenhuma causa.
        let QuotaView::Bars { stale, cause, .. } = quota(json!("sem-resposta"), 7300.) else { panic!("bars") };
        assert_eq!(stale, Some(tr("accounts_last_read").replace("{n}", "2 h")));
        assert!(cause.is_some());
        let QuotaView::Bars { stale, cause, .. } = quota(Value::Null, 7300.) else { panic!("bars") };
        assert!(stale.is_some() && cause.is_none());
        // Conta ocupada (login, renovação, redefinição): nenhuma leitura falhou, então nada de aviso.
        let QuotaView::Bars { cause, .. } = quota(json!("sessao-viva"), 30.) else { panic!("bars") };
        assert_eq!(cause, None);
    }

    #[test]
    fn codex_account_whose_login_could_not_be_read_stays_a_subscription() {
        // Leitura que falhou (prazo, CLI fora do ar) não faz da conta do app uma chave de outro agente.
        let codex = credential(json!({"id": "codex:/h/.codex-old", "tipo": "codex", "nome": "old", "codex_account": "old",
            "auth_method": "unknown", "codex_sync": "partial", "login": {"estado": "indisponivel", "loggedIn": null}}));
        let (list, engines) = ([codex], HashMap::new());
        assert!(group_of(&list[0], &model_names(&list, &engines)) == Some(Group::Subscriptions));
    }

    /// O processo sem nome mostra "?", e o que mora num terminal é chamado pelo terminal; lista vazia não vira linha.
    #[test]
    fn release_prompt_names_sessions_and_processes() {
        use crate::api::{AccountHolders, HeldProcess};
        use crate::i18n::tr_shared;
        let holders = AccountHolders { sessions: vec![], processes: vec![
            HeldProcess { pid: 1, name: None, session: None }, HeldProcess { pid: 2, name: Some("claude".into()), session: Some("term-x".into()) }] };
        let (_, lines) = super::release_prompt("c5", &holders);
        let terminal = tr_shared("contas_liberar_processo_terminal", &[("sessao", "term-x")]);
        let items = [tr_shared("contas_liberar_processo", &[("nome", "?"), ("pid", "1")]),
            tr_shared("contas_liberar_processo", &[("nome", &terminal), ("pid", "2")])];
        assert_eq!(lines, [tr_shared("contas_liberar_processos", &[("lista", &items.join(", "))])]);
    }

    #[test]
    fn handoff_accounts_selects_best_account_per_harness_including_antigravity_and_kimi() {
        let list = vec![
            // Claude: uma cheia (99%), uma sem leitura, uma lida com 25% e uma deslogada.
            credential(json!({"id": "claude:/h/.claude-full", "tipo": "claude", "nome": "full", "path": "/h/.claude-full",
                "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 99.0}]}})),
            credential(json!({"id": "claude:/h/.claude-unread", "tipo": "claude", "nome": "unread", "path": "/h/.claude-unread",
                "login": {"estado": "ok", "loggedIn": true}})),
            credential(json!({"id": "claude:/h/.claude-work", "tipo": "claude", "nome": "work", "apelido": "Trabalho", "path": "/h/.claude-work",
                "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 25.0}, {"rotulo": "7d", "pct": 10.0}]}})),
            credential(json!({"id": "claude:/h/.claude-out", "tipo": "claude", "nome": "out", "path": "/h/.claude-out",
                "login": {"estado": "ok", "loggedIn": false}})),
            // Antigravity: uma deslogada e uma com cache de login frio (`loggedIn: null`, elegível sob demanda).
            credential(json!({"id": "antigravity:/h/.gemini-out", "tipo": "antigravity", "nome": "out",
                "login": {"estado": "ok", "loggedIn": false}})),
            credential(json!({"id": "antigravity:/h/.gemini", "tipo": "antigravity", "nome": "Padrão",
                "login": {"estado": "ok", "loggedIn": null}})),
            // Codex: uma com 70% e outra com 15%.
            credential(json!({"id": "codex:/h/.codex-a", "tipo": "codex", "nome": "a", "codex_account": "a",
                "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 70.0}]}})),
            credential(json!({"id": "codex:/h/.codex-b", "tipo": "codex", "nome": "b", "codex_account": "b",
                "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 15.0}]}})),
            // Kimi: sem login, elegível mesmo sem cota lida; outra cheia (100%) ignorada.
            credential(json!({"id": "kimi:full", "tipo": "chave", "nome": "Kimi Full", "usos": ["kimi_cli"],
                "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 100.0}]}})),
            credential(json!({"id": "kimi:managed:kimi-code", "tipo": "chave", "nome": "Kimi Code", "usos": ["kimi_cli"]})),
        ];
        let picked = super::select_handoff_accounts(&list);
        let summary: Vec<(&str, &str)> = picked.iter().map(|a| (a.provider.as_str(), a.credential.as_str())).collect();
        assert_eq!(summary, vec![
            ("claude", "claude:/h/.claude-work"),
            ("antigravity", "antigravity:/h/.gemini"),
            ("codex", "codex:/h/.codex-b"),
            ("kimi", "kimi:managed:kimi-code"),
        ]);
        assert_eq!(picked[0].config_dir.as_deref(), Some("/h/.claude-work"));
        assert_eq!(picked[0].label, "Trabalho");
        assert_eq!(picked[2].account, "b");
    }
}
