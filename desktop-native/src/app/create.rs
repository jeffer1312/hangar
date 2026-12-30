//! Criar sessão (`CreateSessionSheet.svelte` + `FolderScanner.svelte` do web, no desenho de duas colunas do desktop): a pasta à
//! esquerda, o formulário à direita. As escolhas finas moram em `choices`; continuar uma conversa antiga, em `resume`.
pub(super) mod choices;
mod customizations;
mod folder_git;
mod prewarm;
pub(super) mod recents;
mod resume;
mod scheduled_launch;
mod shortcuts;
#[cfg(test)]
mod default_tests;

use super::*;
use choices::{AccountDone, Catalog, Jev, Motor, QuotaLine};
use resume::{ArchiveEntry, PreviewLine};
use super::accounts::ModelChoice;
use super::device::Remote;
use std::cell::Cell;
use super::machines::{FocusOnClick, enter_to_focused};
use super::settings::Disclosure;
use super::sidebar::Target;
use gpui_kit::component::{IndexPath, WindowExt, popover::Popover, select::{Select, SelectEvent, SelectState}, searchable_list::{SearchableListItem, SearchableVec}};
use super::folder_picker::{EnterAction, FolderPicker, FolderPickerEvent, PickerReply, PickerSend, enter_action};
use serde::Deserialize;
use std::{future::Future, pin::Pin, rc::Rc};

/// Anexo da primeira mensagem: nome, bytes, se vai como imagem e, sendo a fala que não virou texto, o pedido que a acompanha. Sobe depois que a sessão nasce, que é quem tem pasta.
pub(super) type FirstFile = (String, Arc<Vec<u8>>, bool, Option<String>);

/// O Enviar da tela sem sessão. `text` fica como digitado, que é o que volta ao campo na falha; `ids` diz de que máquina
/// as menções são vistas depois que a conversa nasce.
pub(super) struct FirstMessage {
    pub(super) selection: u64,
    pub(super) text: String,
    pub(super) refs: Vec<crate::context_refs::ContextRef>,
    pub(super) ids: HashMap<String, String>,
    pub(super) files: Vec<FirstFile>,
}

/// Chave dos anexos da tela sem sessão (`composer_key`); nenhuma sessão real tem nome vazio.
pub(super) fn new_chat_key() -> SessionKey { SessionKey { server: String::new(), name: String::new(), jsonl: String::new() } }

/// De onde vem a lista do `/` da tela sem sessão: a máquina, a conta e a pasta que a conversa vai usar.
pub(super) struct NewChatCommands {
    pub(super) api: Api,
    pub(super) key: String,
    pub(super) cwd: Option<String>,
    pub(super) config: Option<String>,
    pub(super) headless: bool,
}

/// Chave da lista em `Hangar::commands`. O separador de controle a mantém fora do formato `servidor|provider|nome`
/// das sessões, que `forget_closed` apaga quando a sessão some da lista.
pub(super) fn new_chat_commands_key(machine: &str, config: Option<&str>, cwd: Option<&str>, headless: bool) -> String {
    format!("\u{1f}new\u{1f}{machine}\u{1f}{}\u{1f}{}\u{1f}{headless}", config.unwrap_or(""), cwd.unwrap_or(""))
}

impl NewSession {
    /// Só o Claude tem a lista sem sessão; sem pasta escolhida, ela traz o que é da conta.
    pub(super) fn command_source(&self) -> Option<NewChatCommands> {
        (self.provider == "claude" && !self.is_transfer()).then(|| NewChatCommands {
            key: new_chat_commands_key(&self.link.api.identity(), self.config.as_deref(), self.picked.as_deref(), self.headless),
            api: self.link.api.clone(),
            cwd: self.picked.clone(),
            config: self.config.clone(),
            headless: self.headless,
        })
    }
}

/// Os providers do web, na ordem dele, e o Antigravity e o OpenCode no fim.
pub(in crate::app) const PROVIDERS: [&str; 7] = ["claude", "codex", "pi", "kimi", "omp", "antigravity", "opencode"];
/// Os modos do `agy` com terminal: o `--mode` dele não abre no que pergunta antes de agir (`manual`).
pub(super) const AGY_TERMINAL_PERMISSIONS: [&str; 4] = ["acceptEdits", "auto", "plan", "bypassPermissions"];
/// Sem terminal o `agy` também abre no `manual`.
pub(super) const AGY_HEADLESS_PERMISSIONS: [&str; 5] = ["acceptEdits", "auto", "plan", "manual", "bypassPermissions"];
/// O web pergunta o passo da criação a cada 800 ms.
const STEP_POLL: Duration = Duration::from_millis(800);
/// Topo do diálogo: mais alto que o padrão do kit (um décimo da janela), para as duas colunas caberem.
const DIALOG_TOP: f32 = 40.;

pub(super) fn provider_name(p: &str) -> &'static str {
    match p { "codex" => "Codex", "pi" => "Pi", "kimi" => "Kimi", "omp" => "OMP", "antigravity" => "Antigravity", "opencode" => "OpenCode",
        _ => "Claude" }
}

/// O agente que escolhe entre com e sem terminal.
pub(crate) fn has_surfaces(provider: &str) -> bool { matches!(provider, "claude" | "codex" | "antigravity" | "opencode") }


#[derive(Clone, Debug, Deserialize)]
pub(super) struct Probe { pub(super) disponivel: bool, #[serde(default)] default: bool,
    /// O agente da tarefa agendada sem escolha; servidor antigo não manda.
    #[serde(default)] task_default: Option<bool> }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Checkout { current: Option<String>, branches: Vec<String>, remotes: Vec<String>, dirty: bool,
    /// Branch aberta em outra worktree: o git recusa trocar a pasta para ela.
    #[serde(default)] elsewhere: HashMap<String, Elsewhere>,
    /// Onde a worktree nova desta pasta nasce (sem o nome dela); servidor antigo não manda.
    #[serde(default)] worktree_parent: Option<String>,
    /// Só as branches atrás da própria remota; servidor antigo não manda.
    #[serde(default)] upstreams: HashMap<String, Upstream> }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Elsewhere { path: String, #[serde(default)] main: bool }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Upstream { upstream: String, ahead: u64, behind: u64 }

/// "em <pasta>" ao lado da branch aberta em outra worktree.
fn elsewhere_hint(checkout: &Checkout, branch: &str) -> Option<String> {
    checkout.elsewhere.get(branch).map(|at| tr("git_elsewhere_tag").replace("{pasta}", basename(&at.path)))
}

fn checkout_of(result: Result<Value, Failure>) -> Result<Option<Checkout>, String> {
    match result {
        Err(error) if error.status == Some(404)
            || (error.status == Some(409) && error.detail.contains("not a git repository")) => Ok(None),
        Err(error) => Err(Hangar::fetch_failure(&error)),
        Ok(value) => serde_json::from_value(value).map(Some).map_err(|_| tr("invalid_response")),
    }
}

/// A base padrão da branch nova: a atual ou, com HEAD solto, a primeira local; atrás da remota de mesmo nome, parte dela.
/// `feat` criada de `origin/main` tem nela o ponto de partida, não a própria versão publicada.
fn default_base(c: &Checkout) -> Option<String> {
    let base = c.current.clone().or_else(|| c.branches.first().cloned())?;
    let same_name = c.upstreams.get(&base).filter(|up| up.upstream.ends_with(&format!("/{base}")));
    Some(same_name.map(|up| up.upstream.clone()).unwrap_or(base))
}

fn local_branches(c: &Checkout) -> impl Iterator<Item = &String> {
    c.current.iter().chain(c.branches.iter().filter(|b| c.current.as_ref() != Some(*b)))
}

/// As bases da lista e quanto cada uma está atrás: a remota vem antes da local atrasada; duas locais podem seguir a mesma.
fn base_choices(c: &Checkout) -> Vec<(String, u64)> {
    let mut seen = HashSet::new();
    local_branches(c).flat_map(|b| {
        let up = c.upstreams.get(b);
        up.map(|u| (u.upstream.clone(), 0)).into_iter().chain([(b.clone(), up.map_or(0, |u| u.behind))])
    }).filter(|(name, _)| seen.insert(name.clone())).collect()
}

/// O botão "Parte de": a tela e a novidade desenham o mesmo.
pub(crate) fn base_button(id: &'static str, base: String) -> Button {
    Button::new(id).outline().small().w_full().label(base).dropdown_caret(true)
}

/// O seletor de agente da criação, na tela e na novidade: controle segmentado na trilha das raízes do lado esquerdo, raio 11
/// por fora e 8 nos segmentos a 3 de distância.
pub(crate) fn provider_track() -> Stateful<Div> {
    div().id("create-providers").role(Role::Group).aria_label(tr("create_provider_aria")).flex().gap(px(2.))
        .p(px(3.)).rounded(px(11.)).bg(theme::inset())
}

/// Um segmento do seletor de agente: o logo e o nome, aceso no escolhido.
pub(crate) fn provider_segment(provider: &str, on: bool, cx: &App) -> Button {
    soft_choice(SharedString::from(format!("create-provider-{provider}")), on, theme::muted(), cx).flex_1().min_w_0().h(px(32.)).rounded(px(8.))
        .accessibility_label(provider_name(provider))
        .child(div().flex().items_center().gap(px(6.)).text_sm().when(on, |el| el.font_weight(FontWeight::MEDIUM))
            .child(chrome::provider_glyph(provider, 16.)).child(provider_name(provider)))
}

/// O menu do modo, na tela e na novidade; `extra`: a conta adicional do Antigravity, que só abre sem terminal.
pub(crate) fn mode_menu(tmux: Button, headless: Button, extra: bool) -> Div {
    div().p(px(popup::INSET)).flex().flex_col().gap(px(2.)).child(popup::title(tr("create_mode"), None)).child(tmux).child(headless)
        .when(extra, |el| el.child(div().px(px(8.)).py(px(4.)).child(muted(tr("agy_extra_headless_only")))))
}

/// Uma linha do menu do modo, na tela e na novidade: o nome e, embaixo, o que muda para quem usa.
pub(crate) fn mode_row(id: &'static str, on: bool, headless: bool, codex: bool) -> Button {
    menu_row_with(id, on, tr(if headless { "create_mode_headless" } else { "create_mode_tmux" }), String::new(),
        Some(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr(mode_summary(headless, codex))).into_any_element()))
}

fn mode_summary(headless: bool, codex: bool) -> &'static str {
    match (headless, codex) {
        (false, false) => "create_mode_tmux_summary", (true, false) => "create_mode_headless_summary",
        (false, true) => "create_mode_tmux_summary_codex", (true, true) => "create_mode_headless_summary_codex",
    }
}

/// Uma base da lista, com quanto ela está atrás da remota.
pub(crate) fn base_row(id: impl Into<ElementId>, on: bool, name: String, behind: u64) -> Button {
    let hint = if behind > 0 { tr("folder_git_behind").replace("{n}", &behind.to_string()) } else { String::new() };
    menu_row(id, on, name, hint)
}

pub(crate) fn worktree_field_label(key: &str) -> Div {
    div().w(px(52.)).flex_shrink_0().text_xs().text_color(theme::muted()).child(tr_shared(key, &[]))
}

pub(crate) fn worktree_warning(text: String) -> Div {
    div().text_xs().text_color(theme::warning_text()).whitespace_normal().child(text)
}

/// A branch local e os commits só dela que a worktree não leva ao partir da remota.
fn commits_left_out<'a>(c: &'a Checkout, base: &str) -> Option<(&'a str, u64)> {
    // A primeira que segue essa remota responde: outra local com a mesma remota nunca entraria nessa base.
    local_branches(c).find_map(|b| c.upstreams.get(b).filter(|u| u.upstream == base).map(|u| (b.as_str(), u.ahead)))
        .filter(|(_, ahead)| *ahead > 0)
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct ConfigDir { pub(super) path: String, pub(super) label: String, #[serde(default)] active: bool }

#[derive(Clone, Debug, Default, Deserialize)]
struct Issue { code: String, #[serde(default)] params: HashMap<String, String> }

#[derive(Clone, Debug, Default, Deserialize)]
struct Auth { #[serde(default)] status: String, email: Option<String>, #[serde(default)] method: String }

#[derive(Clone, Debug, Default, Deserialize)]
struct Inherit { #[serde(default)] status: String, #[serde(default)] issues: Vec<Issue> }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct CodexAccount { pub(super) id: String, pub(super) name: String, pub(super) credential_id: Option<String>, #[serde(default)] is_default: bool, #[serde(default)] suggested: bool, #[serde(default)] auth: Auth, #[serde(default)] sync: Inherit }

impl CodexAccount {
    fn auth_text(&self) -> String {
        match self.auth.status.as_str() {
            "connected" => self.auth.email.clone().unwrap_or_else(|| tr(if self.auth.method == "oauth" { "create_codex_oauth" } else { "create_codex_key" })),
            "disconnected" => tr("create_codex_disconnected"),
            _ => tr("create_codex_unknown"),
        }
    }
    /// A dica da linha e a do campo: "Padrão · e-mail".
    fn hint(&self) -> String {
        let mut parts = Vec::new();
        if self.is_default { parts.push(tr("create_default")); }
        parts.push(self.auth_text());
        parts.join(" · ")
    }
}

/// Uma conta Google do Antigravity como `GET /api/antigravity-contas` manda. A adicional só abre sem terminal: o `agy`
/// com terminal ignora o `GEMINI_HOME`.
#[derive(Clone, Debug, Deserialize)]
struct AgyAccount {
    /// `default` ou o nome da pasta adicional: é ele que vai ao catálogo de modelos.
    #[serde(default)] id: String,
    #[serde(rename = "padrao", default)] default: bool,
    /// A pasta da conta: o `config_dir` da adicional na abertura.
    #[serde(rename = "pasta", default)] folder: String,
    #[serde(rename = "credencial", default)] credential: String,
    #[serde(rename = "logado")] signed_in: Option<bool>,
    #[serde(rename = "termos_aceitos", default)] terms: bool,
    /// A primeira da ordem do dono com folga.
    #[serde(default)] suggested: bool,
}

impl AgyAccount {
    fn label(&self) -> String { if self.default { tr("create_agy_default") } else { self.id.clone() } }

    /// O login como o agy disse e, na padrão, os Termos pendentes.
    fn hint(&self) -> String {
        let signed = tr(match self.signed_in { Some(true) => "create_agy_signed_in", Some(false) => "create_agy_signed_out", None => "create_agy_unknown" });
        if self.default && !self.terms { format!("{signed} · {}", tr("create_agy_terms")) } else { signed }
    }
}

#[derive(Deserialize)]
struct AgyList { #[serde(rename = "contas", default)] accounts: Vec<AgyAccount> }

/// A conta padrão do agy, a da abertura sem escolha.
fn default_agy_account(accounts: &[AgyAccount]) -> Option<&AgyAccount> { accounts.iter().find(|a| a.default) }

fn choose_codex_account(accounts: &[CodexAccount], requested: Option<&str>) -> Option<usize> {
    match requested {
        Some(id) => accounts.iter().position(|a| a.id == id),
        // `suggested`: a primeira da ordem do dono com folga.
        None => accounts.iter().position(|a| a.suggested && a.auth.status == "connected")
            .or_else(|| accounts.iter().position(|a| a.is_default && a.auth.status == "connected"))
            .or_else(|| accounts.iter().position(|a| a.auth.status == "connected"))
            .or_else(|| accounts.iter().position(|a| a.is_default)).or((!accounts.is_empty()).then_some(0)),
    }
}

enum SessionDialogPurpose {
    Create,
    Tickets,
    TransferConversation { target: Target, source_life: String, source_jsonl: String },
}

#[derive(Clone, Debug)]
pub(super) struct TransferRequest {
    target: Target, source_life: String, source_jsonl: String, credential_id: String,
    model: Option<String>, effort: Option<String>, seq: u64,
}

impl TransferRequest {
    fn body(&self) -> Value {
        json!({"credential_id": self.credential_id, "source_life": self.source_life,
            "source_jsonl": self.source_jsonl, "model": self.model, "effort": self.effort})
    }

    fn source_matches(&self, session: &SessionInfo) -> bool {
        session.name == self.target.name && super::sidebar::transfer_source(session) == Some((self.source_life.as_str(), self.source_jsonl.as_str()))
    }

    fn confirmed_choices<'a>(&self, value: &'a Value) -> Option<(&'a str, Option<&'a str>)> {
        let (model, effort) = effective_transfer_choices(value)?;
        if self.model.as_deref().is_some_and(|chosen| chosen != model) || self.effort.as_deref().is_some_and(|chosen| Some(chosen) != effort) {
            return None;
        }
        Some((model, effort))
    }
}

pub(super) enum TransferReply {
    Canceled,
    Requested(TransferRequest),
    Finished(TransferRequest, Result<SessionInfo, Failure>),
}

fn transfer_dialog_matches(current: Option<EntityId>, reply: EntityId) -> bool { current == Some(reply) }

fn transfer_failure(error: &Failure) -> String {
    let key = ["session_transfer_restore_failed", "session_transfer_source_changed"].into_iter().find(|key| error.detail.starts_with(*key));
    match key {
        Some(key) => match error.detail.strip_prefix(&format!("{key}: ")) {
            Some(reason) => format!("{} {reason}", tr(key)),
            None => tr(key),
        },
        None => Hangar::fetch_failure(error),
    }
}

fn effective_transfer_choices(value: &Value) -> Option<(&str, Option<&str>)> {
    let model = value.get("model")?.as_str()?;
    if model.is_empty() || model.len() > 128 || model.starts_with('-') || model == "default"
        || !model.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:~/[]-".contains(&b)) { return None; }
    // Os níveis variam por modelo; a forma segue a validação do backend, sem lista fechada.
    let effort = match value.get("effort")? {
        Value::Null => None,
        Value::String(effort) if (2..=32).contains(&effort.len()) && effort != "default"
            && effort.bytes().all(|b| b.is_ascii_lowercase()) => Some(effort.as_str()),
        _ => return None,
    };
    Some((model, effort))
}

async fn transferred(api: &Api, request: &TransferRequest) -> Result<SessionInfo, Failure> {
    let provider = request.credential_id.split_once(':').map(|(provider,_)|provider).filter(|p| matches!(*p, "claude" | "codex")).ok_or_else(|| Failure::local(tr("invalid_response")))?;
    let value = api.act(&request.target.name, &["conta"], Some(request.body()), false, crate::api::REOPEN_SECONDS).await?;
    let id = value.get("transfer_id").and_then(Value::as_str).filter(|id| !id.is_empty());
    let choices = request.confirmed_choices(&value);
    if value.get("ok").and_then(Value::as_bool) != Some(true) || value.get("provider").and_then(Value::as_str) != Some(provider)
        || value.get("conta").and_then(Value::as_str) != Some(request.credential_id.as_str()) || id.is_none() || choices.is_none() {
        return Err(Failure::local(tr("invalid_response")));
    }
    let id = id.unwrap();
    let (model, effort) = choices.unwrap();
    let snapshot = api.server_read(&["sessions"], &[], 15).await
        .map_err(|error| Failure::local(format!("{} {}", tr("session_transfer_refresh_failed"), Hangar::fetch_failure(&error))))?;
    let Some(rows) = snapshot.as_array() else { return Err(Failure::local(tr("invalid_response"))) };
    // Só a sessão trocada precisa estar inteira; outra ilegível não segura a confirmação dela.
    rows.iter().filter_map(|row| Some((<SessionInfo as serde::Deserialize>::deserialize(row).ok()?, row))).find(|(s, row)| s.name == request.target.name && s.provider == provider && s.readable()
        && s.conta.as_deref() == Some(request.credential_id.as_str()) && s.transfer_id.as_deref() == Some(id)
        && s.transfer_phase.as_deref() == Some("complete")
        && (provider == "claude" || row.get("model").is_none_or(|value| value.as_str() == Some(model)))
        && (provider == "claude" || row.get("effort").is_none_or(|value| match value { Value::Null => effort.is_none(), Value::String(value) => Some(value.as_str()) == effort, _ => false })))
        .map(|(session, _)| session)
        .ok_or_else(|| Failure::local(tr("session_transfer_refresh_failed")))
}

/// A sessão aberta pela resposta do backend e os avisos já em texto (reconciliação da conta, sessão achada pela lista).
/// `warning`: a continuação nasceu com outra coisa que a pedida (o resumo do Hangar no lugar do escrito pelo modelo).
pub(super) struct Opened { pub(super) session: SessionInfo, notes: Vec<String>, warning: Option<String> }

/// A sessão que o diálogo continua (modo bastão): o servidor monta o resumo dela e o manda à sessão nova.
/// `server`: chave da máquina da sessão continuada; o diálogo fica travado nela (o resumo é arquivo de lá).
pub(in crate::app) struct Baton { pub(in crate::app) name: String, pub(in crate::app) cwd: Option<String>, pub(in crate::app) server: String }

/// O Iniciar de um cartão do Assistente: a máquina dona e o cartão (marcado como iniciado só depois que a sessão nasce) e o
/// pedido, que vai inteiro como primeira mensagem. `agy_effort`: o esforço do Antigravity que o cartão validou e que o
/// diálogo não oferece (o seletor dele não tem nível), levado até a criação.
/// `sent`: o corpo do último POST, para o cartão registrar o que a pessoa escolheu aqui, não a frase do cartão.
#[derive(Clone)]
pub(in crate::app) struct AssistantTask { pub(in crate::app) server: String, pub(in crate::app) card: String, pub(in crate::app) prompt: String,
    pub(in crate::app) agy_effort: Option<String>, pub(in crate::app) sent: Option<Value> }

/// A frase do cartão que o diálogo do Iniciar já abre posta: agente, conta, modelo, esforço e a pasta, quando há.
pub(in crate::app) struct TaskChoices {
    pub(in crate::app) provider: Option<&'static str>,
    pub(in crate::app) account: Option<String>,
    pub(in crate::app) model: Option<String>,
    pub(in crate::app) effort: Option<String>,
    pub(in crate::app) cwd: Option<String>,
}

/// Nome de quem continua: `pm18368-t24` → `pm18368-t24b`, e a próxima letra livre. Letra, não `-2`: o `-2` é o desempate de
/// duas sessões na mesma pasta.
fn successor(origin: &str, taken: &HashSet<String>) -> String {
    let base = sanitize(origin);
    if base.is_empty() { return unique_name("sessao", taken); }
    ('b'..='z').map(|c| format!("{base}{c}")).find(|name| !taken.contains(name)).unwrap_or_else(|| unique_name(&format!("{base}b"), taken))
}

pub(super) enum CreateReply {
    /// Uma leitura do seletor de pasta.
    Picker(PickerReply),
    Branches(u64, Result<Option<Checkout>, String>),
    Sessions(u64, Result<Vec<SessionInfo>, Failure>),
    Providers(u64, Result<Value, Failure>),
    Configs(u64, Result<Value, Failure>),
    ConfigSuggestion(u64, u64, u64, Result<Value, Failure>),
    Customizations(u64, customizations::CustomizationContext, Result<Value, Failure>),
    Codex(u64, Result<Value, Failure>),
    Antigravity(u64, Result<Value, Failure>),
    /// O modo que a abertura sem escolha vai usar, lido com o padrão marcado (só do Antigravity e do OpenCode).
    AccountMode(u64, crate::api::AccountMode),
    /// Passo da criação em voo; `None` é consulta que falhou, e o passo anterior fica.
    Step(u64, Option<String>),
    Created(u64, Result<Opened, String>),
    /// Seleção, o texto do campo, a mensagem que saiu, os anexos que subiram, na ordem dela, e a entrega.
    CreatedWithInput(u64, u64, String, String, Vec<Uploaded>, Result<Delivery, Failure>, Result<Opened, String>),
    /// O catálogo de modelos e o último modelo e esforço lembrados para a chave dele.
    /// O catálogo, o modelo e esforço a pré-escolher e o padrão marcado do harness (modelo, esforço, permissão).
    Models(u64, Result<Value, Failure>, (String, String), Result<Option<(String, String, String)>, Failure>),
    Engines(u64, Result<Value, Failure>),
    /// A configuração do servidor: modo de sessão e Jev.
    Config(u64, (bool, Result<Option<Value>, Failure>)),
    HeadlessSaved(u64, Result<Value, Failure>),
    ClaudeDefaultSaved(Result<Value, Failure>),
    HarnessDefaultSaved(u64, u64, Result<Option<(String, String, String)>, Failure>),
    Quotas(u64, Result<Value, Failure>),
    Context(u64, Result<Value, Failure>),
    Account(u64, AccountDone),
    Archive(u64, Result<Value, Failure>),
    Preview(u64, Result<Value, Failure>),
    /// A amostra do resumo do bastão, em markdown.
    Baton(u64, Result<String, Failure>),
    /// O estado git da pasta escolhida.
    Git(u64, Result<Value, Failure>),
    /// Fetch, pull, troca ou criação de branch: a ação, a branch dela e o estado que voltou.
    GitDone(folder_git::GitAction, String, Result<Value, Failure>),
    /// A outra worktree não foi fechada: o motivo, já em frase.
    GitElsewhere(String),
    /// As worktrees do servidor, para a pílula de branch mostrar as do repositório da pasta.
    Worktrees(u64, Result<Value, Failure>),
    /// "Em todas as minhas máquinas": o resultado de uma máquina (chave) na rodada `u64`.
    Spread(choices::SpreadOf, u64, String, choices::Applied),
    /// A máquina sugerida pelo balanceamento e o motivo, no pedido `u64`.
    Placement(u64, Result<Option<(String, String)>, Failure>),
    /// A oferta da regra de projeto para a pasta escolhida.
    RuleOffer(u64, Result<Option<super::placement::RuleOffer>, Failure>),
}

/// A regra do backend (`names.sanitize_session_name`): acento vira a letra sem ele, o que não for letra, número, `_` ou `-` vira `-`,
/// e as pontas perdem os `-`.
// ponytail: o NFKD do Latin-1 e do Latin Extended-A em tabela; letra fora dela some, como no `encode("ascii", "ignore")` do backend.
/// A branch automática de um nome de sessão: o nome normalizado como o servidor faz, que o Git aceita.
fn branch_from_name(name: &str) -> String {
    let branch = sanitize(name);
    if branch.is_empty() { "sessao".to_owned() } else { branch }
}

pub(super) fn sanitize(name: &str) -> String {
    let folded: String = name.trim().chars().map(|c| if c.is_ascii() { c.to_string() } else { base_letters(c).to_owned() }).collect();
    folded.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' }).collect::<String>().trim_matches('-').to_owned()
}

fn base_letters(c: char) -> &'static str {
    const FROM: &str = "ÀÁÂÃÄÅàáâãäåÇçÈÉÊËèéêëÌÍÎÏìíîïÑñÒÓÔÕÖòóôõöÙÚÛÜùúûüÝýÿĀāĂăĄąĆćĈĉĊċČčĎďĒēĔĕĖėĘęĚěĜĝĞğĠġĢģĤĥĨĩĪīĬĭĮįİĴĵĶķĹĺĻļĽľŃńŅņŇňŌōŎŏŐőŔŕŖŗŘřŚśŜŝŞşŠšŢţŤťŨũŪūŬŭŮůŰűŲųŴŵŶŷŸŹźŻżŽžªº¹²³ſ";
    const TO: &str = "AAAAAAaaaaaaCcEEEEeeeeIIIIiiiiNnOOOOOoooooUUUUuuuuYyyAaAaAaCcCcCcCcDdEeEeEeEeEeGgGgGgGgHhIiIiIiIiIJjKkLlLlLlNnNnNnOoOoOoRrRrRrSsSsSsSsTtTtUuUuUuUuUuUuWwYyYZzZzZzao123s";
    match c {
        'Ĳ' => "IJ", 'ĳ' => "ij", 'Ŀ' => "L", 'ŀ' => "l", 'ŉ' => "n", '¼' => "14", '½' => "12", '¾' => "34",
        '\u{a0}' | '¨' | '¯' | '´' | '¸' => " ",
        _ => FROM.chars().position(|f| f == c).map(|n| &TO[n..n + 1]).unwrap_or(""),
    }
}

const NAME_RETRIES: usize = 5;

/// Nome único: limpo como no backend e, se já existir, com `-2`, `-3`…
pub(super) fn unique_name(base: &str, taken: &HashSet<String>) -> String {
    let clean = Some(sanitize(base)).filter(|s| !s.is_empty()).unwrap_or_else(|| "sessao".into());
    if !taken.contains(&clean) { return clean; }
    (2..).map(|n| format!("{clean}-{n}")).find(|name| !taken.contains(name)).unwrap_or(clean)
}

/// O servidor expande na abertura: a pasta do usuário costuma estar fora das raízes, e ali não há repositório para ler.
const NO_PROJECT_CWD: &str = "~";

// A pasta pode ser de um servidor Windows: `\` também separa.
fn basename(path: &str) -> &str { crate::composer::basename(path) }

fn step_text(value: &Value) -> Option<String> {
    let key = match value.get("step").and_then(Value::as_str)? {
        "preparando" => "create_step_checking", "resumo" => "create_step_summary", "resumo_modelo" => "create_step_summary_model",
        "conta" => "create_step_account", "criando" => "create_step_opening", "recado" => "create_step_message", _ => return None,
    };
    let account = value.pointer("/params/conta").and_then(Value::as_str).unwrap_or_default();
    Some(tr(key).replace("{conta}", account))
}

/// O seletor e a assinatura dele: a lista relida troca os dois juntos, e a assinatura velha sai com o seletor.
type Picker<T = ModelChoice> = (Entity<SelectState<SearchableVec<T>>>, Subscription);

type Chosen = fn(&mut NewSession, String, &mut Window, &mut Context<NewSession>);

/// `searchable`: lista longa (catálogo de modelos) ganha busca por digitação no topo do menu.
fn picker<T: SearchableListItem<Value = String> + 'static>(choices: Vec<T>, at: Option<usize>, searchable: bool, chosen: Chosen,
    window: &mut Window, cx: &mut Context<NewSession>) -> Picker<T> {
    let state = cx.new(|cx| SelectState::new(SearchableVec::new(choices), at.map(IndexPath::new), window, cx).searchable(searchable));
    let subscription = cx.subscribe_in(&state, window, move |this, _, event: &SelectEvent<SearchableVec<T>>, window, cx| {
        if let SelectEvent::Confirm(Some(id)) = event { chosen(this, id.clone(), window, cx); cx.notify(); }
    });
    (state, subscription)
}

/// A conexão da abertura. Guardada no diálogo porque as respostas chegam com o `Hangar` em atualização, e o pedido seguinte
/// (a pasta da raiz que chegou) não pode passar por ele. `api` é a máquina onde a sessão vai nascer: começa na ativa e troca
/// no seletor de máquina sem mexer na conexão do app.
pub(in crate::app) struct Link { api: Api, runtime: Arc<Runtime>, tx: async_channel::Sender<Envelope>, connection: u64,
    servers: Vec<ServerChoice>, servers_rev: u64 }

/// Uma máquina da lista do app; `key` é o endereço normalizado. `offline`: a lista dela falhou na abertura do diálogo.
#[derive(Clone)]
pub(super) struct ServerChoice { pub(super) key: String, pub(super) label: String, pub(super) address: String, pub(super) token: String,
    pub(super) offline: bool,
    /// Id do servidor na lista: dá a cor da máquina sem etiqueta, a mesma da barra de baixo.
    pub(super) id: String }

/// Os menus da tela sem sessão, cada um preso à própria pílula.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Menu { Machine, Folder, Model, Account, Branch, Mode }

impl Menu {
    pub(in crate::app) fn anchor(self) -> &'static str {
        match self {
            Menu::Machine => "new-chat-machine", Menu::Folder => "new-chat-folder", Menu::Model => "new-chat-model",
            Menu::Account => "new-chat-account", Menu::Branch => "new-chat-branch", Menu::Mode => "new-chat-mode",
        }
    }
    /// A pasta fica no título, acima do compositor: o menu dela abre para cima, sem cobrir o campo.
    pub(in crate::app) fn above(self) -> bool { matches!(self, Menu::Folder) }
}

/// O diálogo "Nova sessão". Entidade própria: o diálogo é desenhado durante o desenho da janela, quando o `Hangar` não pode ser
/// escrito. Cada resposta volta com o número do pedido; a de um pedido velho (outra pasta, outro provider) cai.
pub(in crate::app) struct NewSession {
    link: Link,
    purpose: SessionDialogPurpose,
    transfer_blocked: bool,
    compact: bool,
    /// A nova sessão do aceite de par: a máquina é a da caixa da Empresa e a pasta é opcional.
    pair: bool,
    /// O nome digitado no aceite de par.
    pair_name: String,
    scheduled: bool,
    scheduled_template: Option<Value>,
    scheduled_original: Option<Value>,
    scheduled_changed: HashSet<&'static str>,
    menu: Rc<std::cell::Cell<Option<Menu>>>,
    /// A lista de permissões aberta no lugar da de modelos, no menu do modelo.
    access_open: bool,
    /// A busca dos menus de lista (máquina, modelo, conta, branch); a pasta usa a `query` da lista de pastas.
    menu_query: Entity<InputState>,
    /// Os favoritos do seletor de modelos, relidos quando o menu do OpenCode abre.
    favorites: Option<Vec<String>>,
    offers: super::controls::offers::State,
    servers: Remote<Vec<ServerChoice>>,
    /// Raízes, busca e lista de pastas da máquina de destino.
    pub(in crate::app) picker: Entity<FolderPicker>,
    /// A pasta escolhida: é ela que o formulário configura.
    picked: Option<String>,
    /// O Enter atual é repetição de tecla segurada: só a primeira pressão escolhe ou começa a sessão.
    enter_repeat: bool,
    /// Enter dado enquanto o nome sugerido ainda chegava: a sessão começa quando ele chegar.
    create_when_ready: bool,
    /// O modo que o "padrão" de permissão vai usar, dito pelo servidor (Antigravity e OpenCode).
    pub(super) account_mode: crate::api::AccountMode,
    /// Enviar recusado por "sem login": a conta foi relida e a resposta decide se a criação segue.
    send_after_agy: bool,
    /// Enviar dado com as opções ainda carregando: sai sozinho quando elas chegarem.
    send_waiting: bool,
    /// A releitura achou a conta logada: o app tenta o Enviar de novo.
    pub(super) agy_send_ready: bool,
    checkout: Remote<Option<Checkout>>,
    branch: String,
    /// Worktrees do repositório da pasta, para abrir a sessão numa que já existe.
    worktrees: Remote<Vec<super::worktrees::WorktreeStatus>>,
    /// A worktree existente escolhida na pílula de branch: a sessão nasce nela.
    existing: Option<String>,
    /// O menu de branch mostrando as worktrees que já existem, e nele as de subagente abertas.
    picking: bool,
    agents_open: bool,
    /// A lista de bases da worktree nova aberta no menu.
    base_open: bool,
    /// Pasta e worktree pedidas de fora (página de worktrees) antes de as raízes chegarem.
    preset: Option<(String, Option<String>)>,
    /// A worktree nasce numa branch nova, criada a partir de `base`; o nome vazio vira o nome da sessão.
    new_branch: bool,
    base: String,
    new_branch_name: Entity<InputState>,
    /// O gerenciador de git da pasta (tela sem sessão) e o nome da branch nova dele.
    git: folder_git::GitPanel,
    git_name: Entity<InputState>,
    sessions: Remote<Vec<SessionInfo>>,
    same_folder: bool,
    name: Entity<InputState>,
    provider: &'static str,
    provider_touched: bool,
    providers: Remote<HashMap<String, Probe>>,
    configs: Remote<Vec<ConfigDir>>,
    config: Option<String>,
    config_pick: Option<Picker<choices::AccountChoice>>,
    customizations: customizations::CustomizationSelection,
    customizations_search: Entity<InputState>,
    customizations_focus: FocusHandle,
    codex: Remote<Vec<CodexAccount>>,
    codex_account: String,
    codex_pick: Option<Picker>,
    /// Escolhida à mão: sem isso, a conta segue a ordem do dono.
    codex_touched: bool,
    agy: Remote<Vec<AgyAccount>>,
    /// A conta Google escolhida (`id` da lista); vazio = a padrão.
    agy_account: String,
    /// Escolhida à mão: sem isso, a conta segue a ordem do dono e o modo (`settle_agy_account`).
    agy_touched: bool,
    agy_pick: Option<Picker>,
    headless: bool,
    headless_owner: Option<bool>,
    headless_touched: bool,
    headless_saving: bool,
    difference: bool,
    create_seq: u64,
    pub(super) creating: bool,
    /// Quanto o diálogo foi arrastado pelo título a partir do centro, e onde o arrasto começou (ponteiro e deslocamento).
    pub(super) offset: Point<Pixels>,
    drag_start: Option<(Point<Pixels>, Point<Pixels>)>,
    started: Option<Instant>,
    step: String,
    pub(super) error: Option<String>,
    /// O relógio do "passo · N s": anda sozinho a cada segundo, mesmo sem resposta do backend.
    clock: Option<Task<()>>,
    models: Remote<Catalog>,
    model: String,
    model_choice_touched: bool,
    /// A conta escolhida à mão no menu da tela sem sessão: a troca por cota esgotada não passa por cima dela.
    account_touched: bool,
    /// A sugestão de cota mostrou outra conta que não a ativa: ela vai no pedido, senão a sessão nasceria noutra.
    account_suggested: bool,
    /// A conta a 95% ou mais que a troca por cota deixou para trás; a linha abaixo das pílulas oferece abrir nela.
    switched_from: Option<String>,
    /// A pessoa mandou abrir na conta a 95% ou mais: vai `force_account` e o servidor não troca.
    force_account: bool,
    effort: String,
    service_tier: Option<String>,
    permission: String,
    /// O padrão marcado do harness, como foi lido na última leitura do catálogo.
    saved_default: Option<(String, String, String)>,
    defaults_ready: bool,
    default_saving: bool,
    default_save_seq: u64,
    /// Permissão escolhida à mão: o padrão do harness não a troca quando o catálogo é relido.
    permission_touched: bool,
    subagent: String,
    engine: String,
    engine_account: String,
    engine_account_pick: Option<Picker>,
    model_pick: Option<Picker>,
    effort_pick: Option<Picker>,
    permission_pick: Option<Picker>,
    subagent_pick: Option<Picker>,
    engine_pick: Option<Picker>,
    engines: Remote<Vec<(String, Motor)>>,
    jev: Remote<Jev>,
    jev_on: bool,
    more: bool,
    omp: Entity<InputState>,
    quotas: Remote<Vec<QuotaLine>>,
    /// Com a conversa fechada aberta (`Hangar::reopen`), a conta Claude escolhida para retomá-la; o menu de conta passa a
    /// escolher esta, sem mexer na da tela sem sessão.
    pub(super) reopen_config: Option<Option<String>>,
    /// A dona é a conta do próprio servidor fora da lista (`config_dir` nulo): o menu ganha a linha "Padrão" para ela.
    pub(super) reopen_default: bool,
    /// "+ conta": a linha do nome aberta; "Apagar": a confirmação na tela.
    asking: bool,
    confirming: bool,
    /// O servidor recusou apagar porque a conta está presa: a confirmação vira a pergunta de liberar.
    holders: Option<crate::api::AccountHolders>,
    /// Na confirmação de apagar: as conversas vão para a conta padrão (marcado ao abrir).
    keep_transcripts: bool,
    account_busy: bool,
    account_seq: u64,
    account_name: Entity<InputState>,
    /// O resultado da última operação de conta e se é erro.
    notice: Option<(String, bool)>,
    /// A conta criada nesta abertura: o aviso do /login só vale enquanto ela está escolhida.
    created_path: Option<String>,
    context_seq: u64,
    context_busy: bool,
    context_on: Option<bool>,
    context_want: Option<bool>,
    context_error: Option<String>,
    /// "Em todas as minhas máquinas" do padrão do harness e do 1M do Codex, por `SpreadOf as usize`.
    spreads: [choices::Spread; 2],
    archive: Remote<Vec<ArchiveEntry>>,
    want_resume: bool,
    conversation: String,
    /// A conta de antes de a conversa escolhida puxar o seletor para a dela.
    before: Option<Option<String>>,
    preview: Remote<Vec<PreviewLine>>,
    preview_scroll: ScrollHandle,
    resuming: bool,
    /// Modo bastão: a sessão continuada, quem escreve o resumo, e a amostra recolhida (`None` dentro dela é resumo vazio).
    baton: Option<Baton>,
    baton_by_model: bool,
    baton_open: bool,
    baton_preview: Remote<Option<Entity<TextViewState>>>,
    /// Aberto pelo Iniciar de um cartão do Assistente.
    assistant: Option<AssistantTask>,
    /// O nome que a tela pôs no campo: mantido, a criação leva o nome da reserva.
    suggested_name: String,
    prewarm: prewarm::Reserve,
    /// Etiquetas por máquina, cópia do evento `tags` que o app guarda: a pílula e os menus mostram a mesma marca das abas.
    pub(in crate::app) tags: HashMap<String, super::tags::Event>,
    /// Medidas do último desenho da tela sem sessão: altura da área, do conteúdo e da linha das recentes, largura da área
    /// e a largura da área em que a linha foi medida.
    pub(in crate::app) room: Rc<Cell<[f32; 5]>>,
    /// As recentes só entram se couberem sem empurrar o compositor para fora da área.
    pub(in crate::app) recents_fit: bool,
    /// A máquina que o balanceamento sugeriu (`ServerChoice::key`) e o motivo, para a dica da pílula.
    placement: Option<(String, String)>,
    placement_seq: u64,
    /// A pessoa trocou a máquina à mão: a sugestão que chega depois não a desfaz.
    machine_touched: bool,
    /// A pasta escolhida tem regra de projeto para outra máquina; com o clique, a sessão é pedida para lá.
    rule_offer: Option<super::placement::RuleOffer>,
    rule_seq: u64,
    /// Pedidos em voo que ainda podem trocar a máquina (`rule_seq`) e a conta (`configs.seq`): o Enviar guardado espera por eles.
    rule_pending: Option<u64>,
    suggestion_pending: Option<u64>,
    suggestion_turn: u64,
    /// A máquina onde a última criação nasceu, quando foi encaminhada pela regra: a conversa abre lá.
    born_on: Option<String>,
    /// O atalho da Central aplicado e ainda à espera das listas da máquina (conta, catálogo).
    wish: Option<shortcuts::Wish>,
    _subscriptions: Vec<Subscription>,
}

impl NewSession {
    fn new(link: Link, baton: Option<Baton>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("create_name_placeholder")));
        let omp = cx.new(|cx| InputState::new(window, cx).placeholder(tr("create_omp_profile_hint")));
        let account_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("create_account_placeholder")));
        let menu_query = cx.new(|cx| InputState::new(window, cx).placeholder(tr("ctl_search")));
        let git_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("folder_git_name")));
        let new_branch_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("worktree_nome_branch", &[])));
        let customizations_search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("create_customizations_search")));
        // Com a pasta escolhida e o formulário à vista, o Enter na busca e no Nome começa a sessão, como o botão de baixo.
        let send: PickerSend = {
            let (me, tx, connection, runtime) = (cx.entity_id(), link.tx.clone(), link.connection, link.runtime.clone());
            Rc::new(move |read| {
                let tx = tx.clone();
                runtime.spawn(async move {
                    let reply = read.await;
                    let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Create(me, CreateReply::Picker(reply)) }).await;
                });
            })
        };
        let picker = cx.new(|cx| FolderPicker::new(link.api.clone(), link.runtime.clone(), send, window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&picker, window, |this: &mut Self, _, event: &FolderPickerEvent, window, cx| this.folder_event(event, window, cx)),
            cx.observe(&picker, |_, _, cx| cx.notify()),
            // O seletor trava junto com a criação: cada mudança da tela passa a trava a ele.
            cx.observe_self(|this, cx| {
                let locked = this.creating;
                this.picker.update(cx, |picker, cx| picker.set_locked(locked, cx));
            }),
            cx.subscribe(&name, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.enter_in_name(cx),
                _ => {}
            }),
            // Na worktree nova, o nome de uma branch que já existe (e não está aberta em outra pasta) abre a worktree nela;
            // qualquer outro nome é branch nova.
            cx.subscribe(&new_branch_name, |this: &mut Self, input, event: &InputEvent, cx| if matches!(event, InputEvent::Change) {
                if this.new_branch || !this.branch.is_empty() {
                    let typed = input.read(cx).value().trim().to_owned();
                    this.apply_typed_branch(typed);
                }
                cx.notify()
            }),
            cx.subscribe(&menu_query, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() }),
            cx.subscribe(&customizations_search, |this: &mut Self, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) {
                this.refilter_customizations(cx); cx.notify();
            }),
            cx.subscribe(&git_name, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.git_create(cx),
                _ => {}
            }),
            cx.subscribe(&account_name, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.add_account(cx),
                _ => {}
            }),
        ];
        let prewarm = prewarm::Reserve::new(link.runtime.clone());
        let mut dialog = Self {
            link, purpose: SessionDialogPurpose::Create, transfer_blocked: false, compact: false, pair: false, pair_name: String::new(), scheduled: false, scheduled_template: None, scheduled_original: None, scheduled_changed: HashSet::new(), menu: Default::default(), access_open: false, menu_query, favorites: None, offers: Default::default(), servers: Remote::default(),
            picker, picked: None, enter_repeat: false, create_when_ready: false, account_mode: Default::default(), send_after_agy: false, send_waiting: false, agy_send_ready: false,
            checkout: Remote::default(), branch: String::new(), worktrees: Remote::default(), existing: None, picking: false, agents_open: false, base_open: false,
            preset: None, new_branch: false, base: String::new(), new_branch_name,
            git: Default::default(), git_name,
            sessions: Remote::default(), same_folder: false, name, provider: "claude", provider_touched: false, providers: Remote::default(), configs: Remote::default(),
            config: None, config_pick: None, customizations: Default::default(), customizations_search,
            customizations_focus: cx.focus_handle().tab_stop(true), codex: Remote::default(), codex_account: String::new(), codex_pick: None,
            agy: Remote::default(), agy_account: String::new(), agy_touched: false, agy_pick: None, headless: true, headless_owner: None, headless_touched: false, headless_saving: false,
            difference: false, create_seq: 0, creating: false, offset: Point::default(), drag_start: None, started: None,
            step: String::new(), error: None, clock: None, models: Remote::default(), model: String::new(), model_choice_touched: false, account_touched: false, account_suggested: false, switched_from: None, force_account: false, effort: String::new(), service_tier: None,
            permission: String::new(), saved_default: None, defaults_ready: false, default_saving: false, default_save_seq: 0, permission_touched: false, subagent: String::new(), engine: String::new(), engine_account: String::new(), engine_account_pick: None, model_pick: None, effort_pick: None,
            permission_pick: None, subagent_pick: None, engine_pick: None, engines: Remote::default(), jev: Remote::default(), jev_on: false,
            more: false, omp, quotas: Remote::default(), reopen_config: None, reopen_default: false, asking: false, confirming: false, holders: None, keep_transcripts: true, account_busy: false, account_seq: 0, account_name,
            notice: None, created_path: None, context_seq: 0, context_busy: false, context_on: None, context_want: None, context_error: None,
            spreads: Default::default(),
            archive: Remote::default(), want_resume: false, conversation: String::new(), before: None, preview: Remote::default(),
            preview_scroll: ScrollHandle::new(), resuming: false, baton, baton_by_model: false, baton_open: false,
            baton_preview: Remote::default(), assistant: None, suggested_name: String::new(), prewarm, tags: HashMap::new(),
            room: Rc::new(Cell::new([0.; 5])), recents_fit: true, placement: None, placement_seq: 0, machine_touched: false,
            rule_offer: None, rule_seq: 0, rule_pending: None, suggestion_pending: None, suggestion_turn: 0, codex_touched: false, born_on: None, wish: None,
            _subscriptions: subscriptions,
        };
        dialog.start_prewarm(cx);
        dialog
    }

    pub(in crate::app) fn for_transfer(link: Link, target: Target, source_life: String, source_jsonl: String,
        account: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut dialog = Self::new(link, None, window, cx);
        dialog.purpose = SessionDialogPurpose::TransferConversation { target, source_life, source_jsonl };
        // A transferência tem o próprio botão de seguir: o Enter na busca só escolhe a pasta.
        dialog.picker.update(cx, |picker, _| picker.submit_on_enter = false);
        dialog.provider_touched = true;
        dialog.permission_touched = true;
        if let Some(path) = account.strip_prefix("claude:") {
            dialog.provider = "claude";
            dialog.load_configs(cx);
            dialog.config = Some(path.to_owned());
            dialog.account_touched = true;
        } else {
            dialog.provider = "codex";
            dialog.codex_account = account;
            dialog.load_codex(cx);
        }
        let seq = dialog.quotas.start();
        dialog.request(cx, move |api, send| Box::pin(async move {
            send(CreateReply::Quotas(seq, api.server_read(&["cotas"], &[], 30).await)).await
        }));
        dialog
    }

    /// As escolhas da sessão que o aceite de par abre: pílulas da tela sem sessão, máquina fixa e pasta opcional, sem
    /// reserva pré-aquecida (a abertura vai pelo aceite, que não a adota).
    pub(in crate::app) fn for_pair_accept(link: Link, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let computer = link.api.is_loopback();
        let mut dialog = Self::new(link, None, window, cx);
        (dialog.compact, dialog.pair) = (true, true);
        dialog.prewarm.closed = true;
        dialog.picker.update(cx, |picker, _| {
            picker.set_compact(true);
            (picker.pick_root, picker.computer, picker.remember_roots) = (false, computer, false);
        });
        dialog
    }

    fn is_transfer(&self) -> bool { matches!(self.purpose, SessionDialogPurpose::TransferConversation { .. }) }

    pub(super) fn transfer_busy_for(&self, target: Option<&Target>) -> bool {
        self.creating && matches!(&self.purpose, SessionDialogPurpose::TransferConversation { target: captured, .. } if Some(captured) == target)
    }

    fn accepts_transfer(&self, request: &TransferRequest) -> bool {
        self.creating && self.create_seq == request.seq && matches!(&self.purpose,
            SessionDialogPurpose::TransferConversation { target, source_life, source_jsonl }
                if *target == request.target && *source_life == request.source_life && *source_jsonl == request.source_jsonl)
    }

    fn can_transfer(&self) -> bool {
        let account_ready = if self.provider == "claude" {
            !self.configs.loading && self.config.as_ref().is_some_and(|path| self.configs.ok().is_some_and(|list| list.iter().any(|c| &c.path == path)))
                && !self.model.is_empty()
        } else {
            self.codex_ready() && self.codex.ok().and_then(|l| l.iter().find(|a| a.id == self.codex_account))
                .and_then(|a| a.credential_id.as_deref()).is_some_and(|id| id.starts_with("codex:"))
        };
        self.is_transfer() && !self.creating && !self.transfer_blocked && !self.quotas.loading && account_ready
            && !self.models.loading && self.has_transfer_models() && self.transfer_quota_pct().is_none_or(|pct| pct < 99.)
    }

    fn transfer(&mut self, cx: &mut Context<Self>) {
        if !self.can_transfer() { return; }
        let SessionDialogPurpose::TransferConversation { target, source_life, source_jsonl } = &self.purpose else { return };
        let credential_id = if self.provider == "claude" { self.config.as_ref().map(|path| format!("claude:{path}")) }
            else { self.codex.ok().and_then(|l| l.iter().find(|a| a.id == self.codex_account)).and_then(|a| a.credential_id.clone()) };
        let Some(credential_id) = credential_id else { return };
        self.create_seq += 1;
        let choice = |s: &String| (!s.is_empty()).then(|| s.clone());
        let request = TransferRequest { target: target.clone(), source_life: source_life.clone(), source_jsonl: source_jsonl.clone(),
            credential_id, model: choice(&self.model), effort: choice(&self.effort), seq: self.create_seq };
        self.creating = true;
        self.menu.set(None);
        self.error = None;
        if self.link.tx.try_send(Envelope { connection: self.link.connection, selection: None,
            payload: Payload::Transfer(cx.entity_id(), TransferReply::Requested(request)) }).is_err() {
            self.creating = false;
            self.error = Some(tr("connection_failed"));
        }
        cx.notify();
    }

    fn render_transfer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let SessionDialogPurpose::TransferConversation { target, .. } = &self.purpose else { return div() };
        let account = self.codex.ok().and_then(|l| l.iter().find(|a| a.id == self.codex_account));
        let quota = self.transfer_quota_pct();
        let height = (window.viewport_size().height - px(DIALOG_TOP + 80.)).min(window.rem_size() * 36.).max(window.rem_size() * 12.);
        div().w_full().max_h(height).flex().flex_col().gap_4()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(tr_shared("provider_transfer_title", &[("name", &target.name), ("agent", provider_name(self.provider))])))
            .child(div().id("session-transfer-fields").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_4()
                .child(muted(tr("session_transfer_help")))
                .child(if self.provider == "claude" { self.render_claude_account(cx) } else { self.render_codex_account(cx) })
                .when_some(account.filter(|a| a.credential_id.as_deref().is_none_or(|id| !id.starts_with("codex:"))),
                    |el, _| el.child(alert("transfer-account-invalid", tr("session_transfer_account_removed"))))
                .when(self.quotas.loading, |el| el.child(muted(tr("loading"))))
                .when_some(self.quotas.value.as_ref().and_then(|q| q.as_ref().err()),
                    |el, error| el.child(muted(tr("accounts_failed").replace("{reason}", error))))
                .when_some(quota.filter(|pct| *pct >= 95.), |el, pct| el.child(muted(tr(if pct >= 99. {
                    "session_transfer_quota_full" } else { "session_transfer_quota_low" }).replace("{pct}", &format!("{pct:.0}")))))
                .child(self.render_transfer_model(cx))
                .when(self.models.loading || self.models.value.is_none(), |el| el.child(popup::skeleton("transfer-models-loading", 2)))
                .when(!self.models.loading && self.models.ok().is_some() && !self.has_transfer_models(),
                    |el| el.child(muted(tr("session_transfer_models_empty"))))
                .when(!self.models.loading && self.models.value.as_ref().is_some_and(|v| v.is_err()), |el|
                    el.child(alert("transfer-models-error", format!("{}: {}", tr("create_models_failed"),
                        self.models.value.as_ref().and_then(|v| v.as_ref().err()).cloned().unwrap_or_default())))
                    .child(Button::new("transfer-models-retry").outline().small().label(tr("create_try_again")).disabled(self.creating)
                        .on_click(cx.listener(|this, _, window, cx| { this.load_models(window, cx); cx.notify(); }))))
                .when_some(self.error.clone(), |el, error| el.child(alert("session-transfer-error", error))))
            .when(self.transfer_blocked, |el| el.child(muted(tr("session_transfer_check_session"))))
            .child(div().flex().items_center().justify_end().gap_2()
                .when(self.creating, |el| el.child(div().id("session-transfer-progress").role(Role::Status)
                    .text_sm().text_color(theme::muted()).child(tr("session_transfer_progress"))))
                .child(Button::new("session-transfer-cancel").outline().label(tr("cancel")).disabled(self.creating)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.creating { return; }
                        if this.link.tx.try_send(Envelope { connection: this.link.connection, selection: None,
                            payload: Payload::Transfer(cx.entity_id(), TransferReply::Canceled) }).is_err() {
                            this.error = Some(tr("connection_failed"));
                            cx.notify();
                        }
                    })))
                .child(Button::new("session-transfer-confirm").primary().label(tr_shared("provider_transfer_confirm", &[("agent", provider_name(self.provider))]))
                    .disabled(!self.can_transfer() || self.quotas.loading).loading(self.creating)
                    .on_click(cx.listener(|this, _, _, cx| this.transfer(cx)))))
    }

    /// Manda o pedido; a resposta volta a este diálogo pelo id dele, e só se a conexão ainda for a da abertura.
    fn request(&self, cx: &mut Context<Self>, work: impl FnOnce(Api, Sender) -> Pin<Box<dyn Future<Output = ()> + Send>>) {
        let (me, tx, connection) = (cx.entity_id(), self.link.tx.clone(), self.link.connection);
        let send: Sender = Arc::new(move |reply| {
            let tx = tx.clone();
            Box::pin(async move { let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Create(me, reply) }).await; })
        });
        self.link.runtime.spawn(work(self.link.api.clone(), send));
    }

    /// O servidor voltou: relê só o que falhou enquanto ele estava fora (a tela aberta no meio de um reinício).
    pub(super) fn server_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating { return; }
        let failed = |value: Option<bool>| value == Some(true);
        self.picker.update(cx, |picker, cx| if picker.roots_failed() { picker.load_roots(cx) });
        if failed(self.providers.value.as_ref().map(Result::is_err)) { self.load_providers(cx); }
        if failed(self.configs.value.as_ref().map(Result::is_err)) { self.load_configs(cx); }
        else if failed(self.models.value.as_ref().map(Result::is_err)) { self.load_models(window, cx); }
        cx.notify();
    }

    /// As máquinas vêm da lista do app, já na mão: nada a buscar.
    fn load_servers(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let seq = self.servers.start();
        self.servers.finish(seq, Ok(self.link.servers.clone()));
        cx.notify();
    }

    /// Escolher outra máquina troca só o destino deste diálogo e relê o que é dela (raízes, pastas, contas, modelos); o app
    /// continua na máquina ativa até a sessão nascer, como o `targetServer` do web.
    fn pick_machine(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.pair { return; }
        // Troca à mão desfaz o atalho em espera; o próprio atalho troca a máquina antes de guardar o dele.
        self.wish = None;
        self.machine_touched = true;
        self.menu.set(None);
        // Troca à mão descarta a oferta da regra; voltar à máquina desta tela depois do clique só a desfaz.
        (self.rule_offer, self.rule_seq) = (None, self.rule_seq + 1);
        if key == self.here_key() { cx.notify(); return; }
        if self.creating || self.account_busy || self.baton.is_some() { return; }
        let Some(choice) = self.servers.ok().and_then(|list| list.iter().find(|c| c.key == key)).cloned() else { return };
        match Api::new(&choice.address, &choice.token) {
            Ok(api) => self.link.api = api,
            Err(error) => { self.error = Some(Hangar::failure(&error)); cx.notify(); return; }
        }
        // Outra máquina: o Enviar guardado era para a de antes.
        self.send_waiting = false;
        (self.picked, self.config, self.config_pick) = (None, None, None);
        let api = self.link.api.clone();
        self.picker.update(cx, |picker, cx| picker.set_api(api, cx));
        (self.same_folder, self.error, self.notice, self.created_path, self.asking, self.confirming) = (false, None, None, None, false, false);
        self.headless = true;
        self.headless_owner = None;
        self.headless_touched = false;
        self.agy_touched = false;
        self.headless_saving = false;
        self.branch.clear();
        (self.new_branch, self.base) = (false, String::new());
        (self.existing, self.preset) = (None, None);
        (self.picking, self.agents_open) = (false, false);
        self.worktrees.reset();
        self.new_branch_name.update(cx, |input, cx| input.set_value("", window, cx));
        self.checkout.reset();
        self.sessions.reset();
        self.providers.reset();
        self.provider_touched = false;
        self.configs.reset();
        // As contas Google são da máquina: a escolha da anterior não vale aqui.
        self.drop_agy();
        self.engines.reset();
        self.engine.clear();
        self.model.clear();
        self.effort.clear();
        self.permission.clear();
        self.permission_touched = false;
        self.engine_account.clear();
        self.engine_pick = None;
        self.engine_account_pick = None;
        // O catálogo da outra máquina não vale aqui; o novo vem depois das contas.
        self.models.reset();
        self.defaults_ready = false;
        self.default_saving = false;
        self.default_save_seq += 1;
        self.sync_customizations(window, cx);
        self.service_tier = None;
        self.before = None;
        self.load_target(cx);
        // O arquivo da pasta volta vazio até a pasta nova.
        if !self.compact { self.load_archive(window, cx); }
        cx.notify();
    }

    /// Chips de máquina no topo do diálogo (os do `CreateSessionSheet`): as ligadas e a atual mesmo fora do ar, com uma linha
    /// contando as que sumiram, senão a pessoa não sabe se a máquina foi apagada ou está desligada. No bastão a máquina fica a da
    /// origem: o resumo é arquivo de lá.
    fn render_machines(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.servers.ok()?;
        let shown: Vec<&ServerChoice> = list.iter().filter(|m| !m.offline || self.current_server(m)).collect();
        let hidden = list.len() - shown.len();
        if shown.len() < 2 && hidden == 0 { return None; }
        let locked = self.creating || self.account_busy || self.baton.is_some();
        let hint = match hidden {
            0 => None,
            1 => Some(tr("create_servers_offline_one")),
            n => Some(tr("create_servers_offline").replace("{n}", &n.to_string())),
        };
        let marked = self.shown_key();
        Some(div().flex().flex_col().gap(px(6.))
            .when(shown.len() > 1, |el| el.child(div().id("create-machines").role(Role::Group).aria_label(tr("new_chat_server"))
                .flex().flex_wrap().items_center().gap(px(6.))
                .child(div().text_sm().text_color(theme::muted()).child(tr("new_chat_server")))
                .children(shown.iter().map(|machine| {
                    let on = machine.key == marked;
                    let key = machine.key.clone();
                    let tip = if machine.offline { tr("create_server_offline").replace("{label}", &machine.label) } else { machine.address.clone() };
                    let tip = self.machine_reason(&machine.key).map_or(tip.clone(), |reason| format!("{tip}\n{reason}"));
                    choice(SharedString::from(format!("create-machine-{}", machine.key)), on, cx).small().rounded_full()
                        .when(machine.offline, |b| b.icon(IconName::TriangleAlert))
                        .label(machine.label.clone()).tooltip(tip).disabled(!on && locked)
                        .when(!on, |b| b.on_click(cx.listener(move |this, _, window, cx| this.pick_machine(key.clone(), window, cx))))
                }))))
            .children(hint.map(muted))
            .children(self.render_rule_offer(cx))
            .when(self.baton.is_some() && shown.len() > 1, |el| el.child(muted(tr("create_baton_server_locked").replace("{s}", &self.server_label()))))
            .into_any_element())
    }

    /// O que é da máquina de destino. Contas Codex e o contexto delas só com o Codex escolhido.
    fn load_target(&mut self, cx: &mut Context<Self>) {
        self.picker.update(cx, |picker, cx| picker.load(cx));
        self.load_providers(cx);
        self.load_configs(cx);
        if self.provider == "codex" { self.load_codex(cx); self.load_context(cx); }
        if self.provider == "antigravity" { self.load_agy(cx); }
        self.load_extras(cx);
    }

    /// A Nova conversa abre na máquina que o balanceamento sugere ao servidor ativo (`active`), com o motivo na dica da pílula.
    /// Com pasta já escolhida nada muda: trocar de máquina a tiraria.
    pub(in crate::app) fn ask_placement(&mut self, active: Api, cx: &mut Context<Self>) {
        self.placement_seq += 1;
        (self.placement, self.machine_touched) = (None, false);
        if self.picked.is_some() || self.baton.is_some() { return; }
        let (seq, machines) = (self.placement_seq, self.link.servers.clone());
        self.request(cx, move |_, send| Box::pin(async move {
            send(CreateReply::Placement(seq, super::placement::suggestion(active, machines).await)).await
        }));
    }

    /// A pasta escolhida pode ir para outra máquina, pela regra de projeto ou pela carga: pergunta à máquina marcada. Pasta nova refaz a pergunta.
    fn ask_rule(&mut self, cx: &mut Context<Self>) {
        (self.rule_offer, self.rule_seq) = (None, self.rule_seq + 1);
        if self.baton.is_some() || self.scheduled || self.pair { return; }
        let Some(cwd) = self.picked.clone().filter(|cwd| cwd != NO_PROJECT_CWD) else { return };
        let (seq, machines) = (self.rule_seq, self.link.servers.clone());
        self.rule_pending = Some(seq);
        self.request(cx, move |api, send| Box::pin(async move {
            send(CreateReply::RuleOffer(seq, super::placement::rule_offer(api, machines, cwd).await)).await
        }));
    }

    /// A oferta que vale para a pasta escolhida agora.
    fn offer(&self) -> Option<&super::placement::RuleOffer> {
        self.rule_offer.as_ref().filter(|offer| self.picked.as_deref() == Some(offer.cwd.as_str()))
    }

    /// A carga marcada vale só sem conta ou motor escolhidos aqui, que não vão a outra máquina: escolhê-los volta a pílula para esta.
    fn taken_offer(&self) -> Option<&super::placement::RuleOffer> {
        let local_choice = self.account_touched || !self.engine.is_empty();
        self.offer().filter(|offer| offer.taken && (offer.project.is_some() || !local_choice))
    }

    /// A máquina que a pílula mostra: a da regra depois do clique, senão a desta tela.
    fn shown_key(&self) -> String {
        self.taken_offer().map_or_else(|| self.here_key(), |offer| offer.key.clone())
    }

    fn choice_of(&self, key: &str) -> Option<&ServerChoice> { self.servers.ok().and_then(|list| list.iter().find(|c| c.key == key)) }

    /// O nome da máquina `key` como a pessoa o conhece: o da etiqueta, senão o desta tela.
    fn machine_title(&self, key: &str) -> String {
        self.choice_of(key).map_or_else(|| key.to_owned(), |c| super::tags::machine_name(self.machine_tag(key), &c.label, &c.address))
    }

    /// A pessoa já mexeu na tela (nome, provedor, modelo, conta, modo ou pasta): a sugestão de máquina que chega depois não
    /// troca a máquina, porque a troca desfaria essas escolhas.
    fn edited(&self, cx: &App) -> bool {
        self.provider_touched || self.model_choice_touched || self.account_touched || self.headless_touched || self.picked.is_some()
            || !self.name.read(cx).value().trim().is_empty()
    }

    /// O aviso da regra e o "Abrir na <máquina>", junto da máquina; sem o clique nada muda.
    fn render_rule_offer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let offer = self.offer().filter(|offer| !offer.taken)?;
        let machine = self.machine_title(&offer.key);
        let notice = offer.notice(&machine);
        Some(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).min_w_0()
            .child(div().id("new-chat-rule-notice").max_w(px(260.)).truncate().text_color(theme::faint()).child(notice.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(notice.clone()).build(window, cx)))
            .child(Button::new("new-chat-rule-open").outline().xsmall().label(offer.action(&machine)).disabled(self.creating)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(offer) = this.rule_offer.as_mut() { offer.taken = true; }
                    cx.notify();
                }))))
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_servers(window, cx);
        self.load_target(cx);
        if !self.pair { self.ask_placement(self.link.api.clone(), cx); }
        if self.compact { return; }
        // A continuação trabalha na mesma árvore: a pasta da origem já vem escolhida. Sem pasta conhecida, o nome sai já e a
        // pasta fica por escolher.
        match self.baton.as_ref().map(|b| (b.cwd.clone().filter(|c| !c.is_empty()), b.name.clone())) {
            Some((Some(cwd), _)) => self.pick(cwd, window, cx),
            Some((None, origin)) => self.name.update(cx, |input, cx| input.set_value(successor(&origin, &HashSet::new()), window, cx)),
            None => {}
        }
    }

    /// Abre ou fecha a amostra; lê o resumo só na primeira abertura, ou de novo depois de uma falha.
    fn toggle_baton_preview(&mut self, open: bool, cx: &mut Context<Self>) {
        self.baton_open = open;
        cx.notify();
        let Some(origin) = self.baton.as_ref().map(|b| b.name.clone()) else { return };
        if !open || self.baton_preview.loading || self.baton_preview.ok().is_some() { return; }
        let seq = self.baton_preview.start();
        self.request(cx, move |api, send| Box::pin(async move {
            let text = api.server_bytes(&["sessions", &origin, "bastao"], 30).await.map(|b| String::from_utf8_lossy(&b).into_owned());
            send(CreateReply::Baton(seq, text)).await
        }));
    }

    fn load_providers(&mut self, cx: &mut Context<Self>) {
        let seq = self.providers.start();
        self.request(cx, move |api, send| Box::pin(async move { send(CreateReply::Providers(seq, api.server_read(&["providers"], &[], 30).await)).await }));
    }

    fn load_configs(&mut self, cx: &mut Context<Self>) {
        let seq = self.configs.start();
        (self.model_choice_touched, self.account_touched, self.account_suggested) = (false, false, false);
        (self.switched_from, self.force_account) = (None, false);
        self.request(cx, move |api, send| Box::pin(async move { send(CreateReply::Configs(seq, api.server_read(&["claude-configs"], &[], 15).await)).await }));
    }

    fn request_suggestion(&mut self, cx: &mut Context<Self>) {
        self.suggestion_turn += 1;
        let (seq, models, turn) = (self.configs.seq, self.models.seq, self.suggestion_turn);
        self.suggestion_pending = Some(seq);
        self.request(cx, move |api, send| Box::pin(async move {
            send(CreateReply::ConfigSuggestion(seq, models, turn, api.server_read(&["cotas", "sugestao"], &[], 15).await)).await
        }));
    }

    /// A ordem das contas de `provider` mudou com esta tela aberta: a conta que ninguém escolheu acompanha.
    pub(super) fn follow_account_order(&mut self, provider: &str, cx: &mut Context<Self>) {
        // Retomar uma conversa prende a conta dela.
        if provider != self.provider || self.creating || self.scheduled || self.is_transfer() || self.target().is_some() { return; }
        match provider {
            "claude" if !self.account_touched && !self.configs.loading && self.engine.is_empty() => self.request_suggestion(cx),
            "codex" if !self.codex_touched => self.read_codex(cx),
            "antigravity" if !self.agy_touched => self.load_agy(cx),
            _ => return,
        }
        cx.notify();
    }

    fn load_codex(&mut self, cx: &mut Context<Self>) {
        // A tarefa agendada abre na conta que ela usa: a resposta seleciona essa, não a padrão.
        if !self.is_transfer() && !self.scheduled { self.codex_account.clear(); }
        (self.codex_pick, self.codex_touched) = (None, false);
        self.read_codex(cx);
    }

    fn read_codex(&mut self, cx: &mut Context<Self>) {
        // O número continua do anterior: resposta da ida passada ao Codex não passa por desta.
        let seq = self.codex.start();
        self.request(cx, move |api, send| Box::pin(async move { send(CreateReply::Codex(seq, api.server_read(&["codex-contas"], &[], 30).await)).await }));
    }

    fn load_agy(&mut self, cx: &mut Context<Self>) {
        let seq = self.agy.start();
        self.request(cx, move |api, send| Box::pin(async move { send(CreateReply::Antigravity(seq, api.server_read(&["antigravity-contas"], &[], 60).await)).await }));
    }

    /// O Enviar que esperava uma leitura era para as escolhas de antes: não sai com as novas.
    fn drop_held_send(&mut self) { (self.send_waiting, self.send_after_agy) = (false, false); }

    /// Saiu do Antigravity: a lista em voo cai, senão ela relê o catálogo do provider novo.
    fn drop_agy(&mut self) {
        // O Enviar que esperava esta leitura não volta sozinho quando a pessoa voltar ao Antigravity.
        (self.send_after_agy, self.agy_send_ready) = (false, false);
        let seq = self.agy.seq + 1;
        self.agy = Remote::default();
        self.agy.seq = seq;
        (self.agy_account, self.agy_touched, self.agy_pick) = (String::new(), false, None);
    }

    pub(super) fn root_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = &event.keystroke;
        self.enter_repeat = event.is_held && key.key == "enter";
        let repeat = self.enter_repeat;
        self.picker.update(cx, |picker, _| picker.enter_repeat = repeat);
        if self.compact || self.is_transfer() || key.key != "tab" || !key.modifiers.control || key.modifiers.alt || key.modifiers.platform { return false; }
        if self.creating || self.headless_saving { return true; }
        let reverse = key.modifiers.shift;
        self.picker.update(cx, |picker, cx| picker.cycle_root(reverse, cx));
        true
    }

    /// Escolher a pasta lê as sessões: o nome sugerido não pode repetir, e a pasta com sessão ganha o aviso.
    fn pick(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating { return; }
        let shown = path.clone();
        self.picker.update(cx, |picker, cx| picker.select(shown, cx));
        self.picked_here(path, window, cx);
    }

    /// O que a pasta escolhida muda nesta tela; a lista do seletor já a mostra.
    fn picked_here(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating { return; }
        self.scheduled_touch(&["cwd"]);
        // Outra pasta depois do Enviar guardado: ele era para a de antes.
        if self.picked.as_ref().is_some_and(|picked| *picked != path) { self.drop_held_send(); }
        (self.picked, self.error, self.same_folder, self.create_when_ready) = (Some(path), None, false, false);
        self.ask_rule(cx);
        if self.compact {
            self.menu.set(None);
            self.reset_git();
            self.load_branches(window, cx);
            self.nudge_prewarm(cx);
            cx.notify();
            return;
        }
        let seq = self.sessions.start();
        self.request(cx, move |api, send| Box::pin(async move { send(CreateReply::Sessions(seq, api.sessions().await)).await }));
        self.reset_git();
        self.load_branches(window, cx);
        self.load_archive(window, cx);
        self.sync_customizations(window, cx);
        self.nudge_prewarm(cx);
        cx.notify();
    }

    fn folder_event(&mut self, event: &FolderPickerEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FolderPickerEvent::Picked(path) => self.picked_here(path.clone(), window, cx),
            // No menu compacto a raiz já é a pasta, com o menu ainda aberto.
            FolderPickerEvent::RootPicked(path) => {
                if self.creating { return; }
                if self.picked.as_ref().is_some_and(|picked| picked != path) { self.drop_held_send(); }
                self.picked = Some(path.clone());
                self.reset_git();
                self.load_branches(window, cx);
                self.ask_rule(cx);
            }
            FolderPickerEvent::PickLost => {
                self.drop_held_send();
                (self.picked, self.existing, self.branch, self.new_branch) = (None, None, String::new(), false);
                self.reset_git();
                self.ask_rule(cx);
            }
            FolderPickerEvent::RootsLoaded { matched, first } => {
                // As raízes podem chegar depois de uma pasta já escolhida (bastão, clique): a escolha fica e o git dela é lido.
                // Na releitura, a branch e a worktree já escolhidas também ficam.
                if *matched && !*first { self.refresh_branches(cx); } else if *matched {
                    self.reset_git();
                    self.load_branches(window, cx);
                }
                self.apply_preset(window, cx);
            }
            FolderPickerEvent::Submit => self.submit(cx),
            FolderPickerEvent::Manage => {
                self.menu.set(None);
                // Depois desta atualização: abrir a página relê a tela que emitiu o pedido.
                if let Some(host) = self.prewarm.host.clone() {
                    window.defer(cx, move |window, cx| { let _ = host.update(cx, |hangar, cx| hangar.open_settings(super::settings::Page::ProjectFolders, window, cx)); });
                }
            }
        }
        cx.notify();
    }

    /// A raiz da pasta escolhida: as leituras de git e de branch vão por ela, mesmo com outra raiz aberta no seletor.
    pub(super) fn root_path(&self, cx: &App) -> Option<String> {
        let picker = self.picker.read(cx);
        let chosen = self.picked.as_deref().and_then(|picked| picker.picked_root().or_else(|| picker.root_for(picked).map(|root| root.path)));
        chosen.or_else(|| picker.root_path())
    }

    /// Trocar de provider preserva o modo escolhido e relê as opções e permissões dele.
    fn choose_provider(&mut self, provider: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if provider != self.provider && self.scheduled {
            scheduled_launch::switch_provider(&mut self.scheduled_changed, self.scheduled_original.is_some());
            self.scheduled_touch(&["provider"]);
        }
        self.set_provider(provider, window, cx);
        self.prepare_menu_query(window, cx);
    }

    fn set_provider(&mut self, provider: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_transfer() || self.creating { return; }
        self.provider_touched = true;
        if provider == self.provider { return; }
        self.wish = None;
        (self.provider, self.error, self.access_open) = (provider, None, false);
        self.model.clear();
        self.effort.clear();
        // Vazio = "Padrão": o campo não vai e o servidor usa o modo da conta (Claude) ou Full Access (Codex).
        self.permission.clear();
        self.permission_touched = false;
        if provider == "codex" { self.load_codex(cx); self.load_context(cx); } else { self.drop_context(); self.drop_codex(); }
        if provider == "antigravity" { self.load_agy(cx); } else { self.drop_agy(); }
        self.build_engine_account_pick(window, cx);
        self.load_models(window, cx);
        // A ordem pode ter mudado enquanto a tela estava noutro agente.
        if provider == "claude" { self.follow_account_order(provider, cx); }
        // A tela sem sessão não retoma conversa antiga: o arquivo da pasta não serve a ela.
        if !self.compact { self.load_archive(window, cx); }
        cx.notify();
    }

    /// `save`: o dono grava a escolha como padrão do servidor; sem ele, vale só para esta conversa.
    fn set_headless(&mut self, headless: bool, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.headless_locked() || (!headless && self.agy_locks_headless()) { return; }
        self.scheduled_touch(&["headless"]);
        self.headless = headless;
        self.headless_touched = true;
        self.settle_agy_account(window, cx);
        self.restore_saved_permission();
        self.build_permission_pick(window, cx);
        cx.notify();
        if !save || self.headless_owner != Some(true) { return; }
        self.headless_saving = true;
        let seq = self.jev.seq;
        self.error = None;
        self.request(cx, move |api, send| Box::pin(async move {
            send(CreateReply::HeadlessSaved(seq, api.server_send(reqwest::Method::POST, &["config"],
                Some(json!({"headless_default": headless})), 8).await)).await;
        }));
    }

    /// A pílula da tela sem sessão: vale só para esta conversa, nunca grava o padrão do servidor.
    fn choose_mode(&mut self, headless: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.set(None);
        self.set_headless(headless, false, window, cx);
    }

    /// A conta adicional do Antigravity não herda o padrão: ela só abre sem terminal.
    fn headless_inherited(&self) -> bool { self.headless_owner != Some(true) && !self.headless_touched && !self.agy_extra() }

    /// O modo que a sessão vai ter: a conta adicional do Antigravity força o sem terminal.
    pub(super) fn headless_on(&self) -> bool { self.headless || self.agy_extra() }

    /// Antes da leitura da configuração, o valor à vista ainda não é o padrão do servidor.
    fn headless_unread(&self) -> bool { self.jev.loading && self.headless_owner.is_none() }

    fn headless_locked(&self) -> bool { self.headless_saving || self.creating || self.headless_unread() }

    fn provider_ready(&self) -> Option<bool> {
        if self.providers.loading { return None; }
        Some(self.providers.ok().and_then(|p| p.get(self.provider)).is_none_or(|p| p.disponivel))
    }

    fn codex_ready(&self) -> bool {
        self.provider != "codex" || (!self.codex.loading
            && self.codex.ok().and_then(|list| list.iter().find(|a| a.id == self.codex_account)).is_some_and(|a| a.auth.status == "connected"))
    }

    /// O id da conta Google escolhida, com a padrão no lugar do vazio.
    fn agy_route(&self) -> &str { if self.agy_account.is_empty() { "default" } else { &self.agy_account } }

    fn chosen_agy(&self) -> Option<&AgyAccount> { self.agy.ok()?.iter().find(|a| a.id == self.agy_route()) }

    /// Antigravity numa conta adicional: só abre sem terminal.
    fn agy_extra(&self) -> bool { self.provider == "antigravity" && self.agy_route() != "default" }

    /// A pasta da conta adicional escolhida, que vai como `config_dir`; a padrão vai sem.
    fn agy_extra_dir(&self) -> Option<String> {
        self.chosen_agy().filter(|a| self.agy_extra() && !a.default).map(|a| a.folder.clone())
    }

    /// O `config_dir` da abertura: a padrão à vista vai como `default` quando a ordem do dono abriria outra. A escolhida
    /// à mão vai sempre assim. A tarefa agendada sem escolha só o leva se já o tinha: a ordem vale na hora em que ela roda.
    fn agy_requested_dir(&self) -> Option<String> {
        if self.provider != "antigravity" { return None; }
        self.agy_extra_dir().or_else(|| {
            let original = self.scheduled_original.as_ref();
            let kept = original.is_some_and(|saved| saved["config_dir"] == "default");
            let other_first = self.agy.ok().is_some_and(|list| list.iter().any(|a| a.suggested && !a.default));
            (self.agy_route() == "default" && (kept || self.agy_touched || (other_first && original.is_none() && !self.scheduled))).then(|| "default".to_owned())
        })
    }

    /// A conta adicional prende o sem terminal, menos a que veio só da ordem do dono: pedir o terminal volta à padrão.
    fn agy_locks_headless(&self) -> bool {
        self.agy_extra() && (self.agy_touched || self.scheduled || self.agy.ok().is_none_or(|list| default_agy_account(list).is_none()))
    }

    /// Sem conta escolhida à mão: a primeira da ordem do dono na sessão sem terminal; com ele, a padrão, a única que o agy abre.
    fn settle_agy_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.provider != "antigravity" || self.agy_touched || self.scheduled || self.creating
            || (self.headless_unread() && !self.headless_touched) { return; }
        let Some(accounts) = self.agy.ok() else { return };
        let first = accounts.iter().find(|a| a.suggested && self.headless).or_else(|| default_agy_account(accounts)).or_else(|| accounts.first());
        let Some(id) = first.map(|a| a.id.clone()).filter(|id| id != self.agy_route()) else { return };
        self.agy_account = id;
        self.restore_saved_permission();
        self.build_permission_pick(window, cx);
        self.load_models(window, cx);
        self.build_agy_pick(window, cx);
    }

    fn build_agy_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let accounts = self.agy.ok().cloned().unwrap_or_default();
        let at = accounts.iter().position(|a| a.id == self.agy_route());
        let choices = accounts.iter().map(|a| ModelChoice { id: a.id.clone(), label: a.label(), hint: a.hint() }).collect();
        self.agy_pick = Some(picker(choices, at, false, |this, id, window, cx| { this.wish = None; this.choose_agy_account(id, window, cx) }, window, cx));
    }

    fn choose_agy_account(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating { return; }
        self.agy_touched = true;
        if id == self.agy_route() { return; }
        self.scheduled_touch(&["config_dir", "headless", "model", "effort", "permission_mode"]);
        (self.agy_account, self.error) = (id, None);
        // A lista de permissões segue o modo, que a adicional força.
        self.restore_saved_permission();
        self.build_permission_pick(window, cx);
        self.load_models(window, cx);
    }

    /// A conta Google escolhida lida como sem login.
    fn agy_signed_out(&self) -> bool {
        self.provider == "antigravity" && !self.agy.loading && self.chosen_agy().is_some_and(|a| a.signed_in == Some(false))
    }

    /// Relê a conta do Antigravity quando ela estava sem login (login feito em Contas ou fora do Hangar, foco que
    /// voltou à janela). `true` quando pediu a leitura.
    pub(super) fn recheck_agy(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.agy_signed_out() || self.creating { return false; }
        self.load_agy(cx);
        cx.notify();
        true
    }

    /// A sequência nova descarta a resposta da leitura em voo, então não há duas respostas aplicadas.
    pub(super) fn reload_agy_after_login(&mut self, cx: &mut Context<Self>) {
        if self.provider != "antigravity" || self.creating { return; }
        self.load_agy(cx);
        cx.notify();
    }

    /// O Enviar barrado só pelo "sem login": relê a conta uma vez antes de recusar.
    pub(super) fn recheck_agy_before_send(&mut self, cx: &mut Context<Self>) -> bool {
        if self.can_create(cx) || !self.recheck_agy(cx) { return false; }
        self.send_after_agy = true;
        true
    }

    /// Antigravity: a conta escolhida existe e o agy não disse que ela está sem login.
    fn agy_ready(&self) -> bool {
        self.provider != "antigravity" || (!self.agy.loading && self.chosen_agy().is_some_and(|a| a.signed_in != Some(false)))
    }

    /// O aviso de "sem login", pela conta escolhida.
    fn agy_needs_login(&self) -> String { tr(if self.agy_extra() { "create_agy_needs_login" } else { "create_agy_default_needs_login" }) }

    /// Pasta nova: o nome da branch nova digitado para a anterior não vale aqui.
    fn load_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_branch_name.update(cx, |input, cx| input.set_value("", window, cx));
        self.read_branches(true, cx);
    }

    /// Releitura da mesma pasta (depois de trocar a branch, ao fechar o gerenciador): a lista e a escolha ficam até a
    /// resposta chegar, sem o menu esvaziar no meio.
    pub(super) fn refresh_branches(&mut self, cx: &mut Context<Self>) { self.read_branches(false, cx); }

    fn read_branches(&mut self, fresh: bool, cx: &mut Context<Self>) {
        if self.creating { return; }
        if self.no_project() {
            let seq = self.checkout.start();
            self.checkout.finish(seq, Ok(None));
            self.clear_git();
            let seq = self.worktrees.start();
            self.worktrees.finish(seq, Ok(Vec::new()));
            (self.branch, self.new_branch, self.base, self.existing, self.base_open) = (String::new(), false, String::new(), None, false);
            (self.picking, self.agents_open) = (false, false);
            cx.notify();
            return;
        }
        let (Some(root), Some(path)) = (self.root_path(cx), self.picked.clone()) else { return };
        let seq = self.checkout.start();
        if fresh {
            (self.checkout.value, self.branch, self.new_branch, self.base) = (None, String::new(), false, String::new());
            (self.existing, self.base_open) = (None, false);
            (self.picking, self.agents_open) = (false, false);
            self.load_folder_worktrees(cx);
        }
        self.request(cx, move |api, send| Box::pin(async move {
            let result = api.server_read(&["fs", "branches"], &[("root", root.as_str()), ("path", path.as_str())], 30).await;
            send(CreateReply::Branches(seq, checkout_of(result))).await;
        }));
        self.load_git(cx);
        cx.notify();
    }

    fn load_folder_worktrees(&mut self, cx: &mut Context<Self>) {
        if self.no_project() { return; }
        let Some(folder) = self.picked.clone() else { return };
        let seq = self.worktrees.start();
        // Só o repositório da pasta e sem medir o disco: o menu não mostra espaço.
        self.request(cx, move |api, send| Box::pin(async move {
            let result = api.server_read(&["worktrees"], &[("repo", folder.as_str()), ("sizes", "false")], 30).await;
            send(CreateReply::Worktrees(seq, result)).await
        }));
    }

    /// As worktrees do repositório da pasta escolhida (a pasta é o principal, uma subpasta dele ou uma das worktrees).
    fn folder_worktrees(&self, result: Result<Value, Failure>) -> Result<Vec<super::worktrees::WorktreeStatus>, String> {
        let repos = result.map_err(|e| Hangar::fetch_failure(&e))
            .and_then(|v| serde_json::from_value::<Vec<super::worktrees::WorktreeRepo>>(v["repos"].clone()).map_err(|_| tr("invalid_response")))?;
        let picked = self.picked.clone().unwrap_or_default();
        let inside = |root: &str| super::worktrees::inside(&picked, root);
        Ok(repos.into_iter().find(|r| inside(&r.repo) || r.worktrees.iter().any(|w| inside(&w.path)))
            .map(|r| r.worktrees.into_iter().filter(|w| w.exists).collect()).unwrap_or_default())
    }

    /// Identidade da máquina desta tela: a página de worktrees só a usa se for a mesma.
    pub(super) fn machine(&self) -> String { self.link.api.identity() }

    /// Abre a tela já na pasta (e, com `existing`, com essa worktree escolhida na pílula de branch). Sem as raízes ainda,
    /// fica guardado até elas chegarem.
    pub(super) fn preset_folder(&mut self, folder: String, existing: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating { return; }
        // Outra pasta pedida com a tela já aberta: o Enviar guardado era para a de antes.
        self.drop_held_send();
        self.preset = Some((folder, existing));
        self.apply_preset(window, cx);
    }

    fn apply_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.picker.read(cx).roots_loaded() { return; }
        let Some((folder, existing)) = self.preset.take() else { return };
        if !self.picker.update(cx, |picker, cx| picker.reveal(&folder, cx)) {
            self.error = Some(format!("{} {folder}", tr("create_roots_failed")));
            cx.notify();
            return;
        }
        let location = self.scheduled.then(|| (self.new_branch, self.base.clone()));
        // A pasta pedida ao abrir a tela não é troca da pessoa: o Enviar guardado continua valendo.
        let held = (self.send_waiting, self.send_after_agy);
        self.pick(folder, window, cx);
        (self.send_waiting, self.send_after_agy) = held;
        if let Some((worktree, base)) = location { self.new_branch = worktree; self.base = base; }
        self.existing = existing;
        cx.notify();
    }

    pub(super) fn can_create(&self, cx: &App) -> bool { self.agy_ready() && self.ready_except_agy(cx) }

    /// Só o "sem login" do Antigravity barra: o Enviar fica ativo para o clique também reler a conta.
    pub(super) fn waits_only_for_agy_login(&self, cx: &App) -> bool {
        self.agy_signed_out() && self.ready_except_agy(cx)
    }

    fn ready_except_agy(&self, cx: &App) -> bool {
        !self.is_transfer() && self.defaults_ready && !self.default_saving && !self.customizations.is_open() && !self.creating && !self.headless_saving && !self.jev.loading && (self.pair || self.picked.is_some()) && !self.sessions.loading && (self.scheduled || self.compact || !self.name.read(cx).value().trim().is_empty())
            && self.provider_ready() == Some(true) && self.codex_ready() && self.engine_ready() && !(self.provider == "codex" && self.context_busy)
            && !self.checkout.loading && (self.scheduled || !self.typed_branch_taken(cx))
            && (!self.compact || ((self.provider != "claude" || (!self.configs.loading && self.configs.ok().is_some_and(|list| !list.is_empty())))
                && !self.models.loading && self.models.ok().is_some()))
    }

    /// A base marcada: `base` vazia segue o padrão, para o fetch da abertura poder levá-la à remota.
    fn chosen_base(&self) -> String {
        if !self.base.is_empty() { return self.base.clone(); }
        self.checkout.ok().and_then(Option::as_ref).and_then(default_base).unwrap_or_default()
    }

    /// O corpo do `POST /api/sessions` sem bastão. A reserva manda o mesmo, sem o nome.
    fn open_body(&self, name: &str, cwd: &str, wanted: &str, cx: &App) -> Value {
        let provider = self.provider;
        let text = |s: &str| if s.is_empty() { Value::Null } else { json!(s) };
        let mut body = json!({"name": name, "cwd": cwd, "provider": provider, "model": text(&self.model), "effort": text(&self.effort)});
        if !wanted.is_empty() {
            if let (Some(obj), Value::Object(extra)) = (body.as_object_mut(), worktree_body(wanted, self.new_branch, &self.chosen_base())) {
                obj.extend(extra);
            }
        }
        match provider {
            "claude" => {
                body["config_dir"] = self.requested_config();
                if self.force_account && self.engine.is_empty() { body["force_account"] = json!(true); }
                body["engine"] = text(&self.engine);
                if self.proxy_accounts().is_some() { body["engine_account"] = json!(self.engine_account); }
                if let Some(binding) = self.proxy_binding() { body["engine_binding"] = json!(binding); }
                if !self.permission.is_empty() { body["permission_mode"] = json!(self.permission); }
                // O motor exporta o próprio modelo de subagente: com ele, o campo nem aparece.
                if self.engine.is_empty() && !self.subagent.is_empty() { body["subagent_model"] = json!(self.subagent); }
            }
            "codex" => { body["codex_account"] = json!(self.codex_account); },
            "antigravity" | "kimi" | "opencode" => {
                if !self.permission.is_empty() { body["permission_mode"] = json!(self.permission); }
                // A adicional vai pela pasta dela (e sem terminal, abaixo); sem `config_dir` é a padrão.
                if let Some(dir) = self.agy_requested_dir() { body["config_dir"] = json!(dir); }
            }
            "omp" => { let profile = self.omp.read(cx).value().trim().to_owned(); if !profile.is_empty() { body["omp_profile"] = json!(profile); } }
            _ => {}
        }
        // Escolha incompatível não bloqueia a criação nem vai para outro harness.
        if let Some(tier) = self.service_tier_for_creation() { body["service_tier"] = json!(tier); }
        if has_surfaces(provider) && !self.headless_inherited() {
            body["headless"] = json!(self.headless_on());
            if provider == "codex" && self.headless && !self.permission.is_empty() { body["permission_mode"] = json!(self.permission); }
        }
        // O bastão não leva o Jev (o interruptor nem aparece) e vai por rota própria, que monta, grava e manda o resumo.
        if let Some((on, _)) = self.jev_choice() { body["jev"] = json!(on); }
        if let Some(customizations) = self.customization_payload() { body["claude_customizations"] = json!(customizations); }
        body
    }

    /// O corpo do bastão, que vai por rota própria.
    fn baton_body(&self, name: &str, cwd: &str, cx: &App) -> Value {
        let provider = self.provider;
        let claude = provider == "claude";
        let text = |s: &str| if s.is_empty() { Value::Null } else { json!(s) };
        let omp = self.omp.read(cx).value().trim().to_owned();
        // O Codex com terminal recusa o campo: a permissão dele só existe sem terminal.
        let takes_permission = match provider {
            "codex" => self.headless && !self.headless_inherited(),
            _ => matches!(provider, "claude" | "kimi" | "opencode" | "antigravity"),
        };
        let mut body = json!({"name": name, "cwd": cwd, "provider": provider, "model": text(&self.model), "effort": text(&self.effort),
            "config_dir": if claude { self.requested_config() } else { json!(self.agy_requested_dir()) },
            "engine": if claude { text(&self.engine) } else { Value::Null },
            "permission_mode": if takes_permission { text(&self.permission) } else { Value::Null },
            "omp_profile": if provider == "omp" { text(&omp) } else { Value::Null },
            "headless": has_surfaces(provider) && self.headless_on(),
            "resumo_por_modelo": self.baton_by_model});
        if provider == "codex" { body["codex_account"] = json!(self.codex_account); }
        if claude && self.proxy_accounts().is_some() { body["engine_account"] = json!(self.engine_account); }
        if claude && let Some(binding) = self.proxy_binding() { body["engine_binding"] = json!(binding); }
        if self.headless_inherited() { body.as_object_mut().unwrap().remove("headless"); }
        if let Some(customizations) = self.customization_payload() { body["claude_customizations"] = json!(customizations); }
        body
    }

    /// O agente mostrado na tarefa nova é o que o servidor indicou (ou o Claude, num servidor antigo). Sem indicação, ou com
    /// a lista que falhou, ele não vai no pedido: o servidor decide ou manda escolher.
    fn task_agent_known(&self) -> bool {
        !matches!(self.purpose, SessionDialogPurpose::Tickets) && self.providers.ok().is_some_and(|probes| {
            probes.values().any(|probe| probe.task_default == Some(true)) || probes.values().all(|probe| probe.task_default.is_none())
        })
    }

    pub(super) fn scheduled_touch(&mut self, fields: &[&'static str]) {
        if self.scheduled {
            self.scheduled_changed.extend(fields.iter().copied());
            if fields.iter().any(|field| matches!(*field, "provider" | "model" | "effort" | "config_dir" | "codex_account" | "engine" | "engine_account" | "subagent_model" | "permission_mode" | "service_tier")) {
                self.scheduled_template = None;
            }
        }
    }

    pub(super) fn create(&mut self, mut first: Option<FirstMessage>, cx: &mut Context<Self>) {
        if !self.can_create(cx) || self.compact != first.is_some() { return; }
        if self.scheduled {
            let Some(cwd) = self.picked.clone() else { return };
            let cwd = self.existing.clone().filter(|_| !self.new_branch).unwrap_or(cwd);
            let mut changed = self.scheduled_changed.clone();
            if self.omp.read(cx).value().to_string() != self.scheduled_original.as_ref().and_then(|value| value["omp_profile"].as_str()).unwrap_or_default() { changed.insert("omp_profile"); }
            if self.scheduled_original.as_ref().and_then(|value| value["cwd"].as_str()) != Some(cwd.as_str()) { changed.insert("cwd"); }
            // A conta do Antigravity é a escolhida agora; a adicional leva junto o sem terminal.
            if self.provider == "antigravity" {
                let saved = self.scheduled_original.as_ref().and_then(|value| value["config_dir"].as_str()).map(str::to_owned);
                if saved != self.agy_requested_dir() { changed.insert("config_dir"); }
                if self.agy_extra() { changed.insert("headless"); }
            }
            // Plugins e skills mexidos nesta tela também são escolha: a tarefa nova os guarda.
            if self.scheduled_original.is_none() && self.customization_payload().is_some() { changed.insert("claude_customizations"); }
            let agentless = self.scheduled_original.as_ref().is_none_or(|value| value["provider"].is_null());
            if agentless && (self.provider_touched || (self.scheduled_original.is_none() && self.task_agent_known())) {
                changed.insert("provider");
            }
            let launch = scheduled_launch::merge(self.scheduled_original.as_ref(), self.open_body("", &cwd, "", cx), &changed);
            let mut target = json!({"kind":"new", "launch":launch, "worktree":self.new_branch});
            let base = self.chosen_base();
            if self.new_branch && !base.is_empty() { target["base"] = json!(base); }
            self.creating = true;
            let tx = self.link.tx.clone(); let connection = self.link.connection;
            self.link.runtime.spawn(async move {
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Scheduled(super::scheduled::Reply::Launch(target)) }).await;
            });
            return;
        }
        let Some(cwd) = self.picked.clone().map(|picked| self.session_cwd(picked)) else { return };
        let mut name = if self.compact { basename(&cwd).to_owned() } else { self.name.read(cx).value().trim().to_owned() };
        // Oferta aceita (regra ou carga): o servidor desta tela traduz a pasta e encaminha; a sessão é de lá.
        let there = match self.taken_offer().map(|offer| (offer.server.clone(), offer.key.clone())) {
            None => None,
            Some((server, key)) => match self.choice_of(&key).map(|c| Api::new(&c.address, &c.token)) {
                Some(Ok(api)) => Some((server, api)),
                Some(Err(error)) => { self.error = Some(Hangar::failure(&error)); cx.notify(); return; }
                None => {
                    self.error = Some(tr("placement_rule_machine_missing").replace("{maquina}", &self.machine_title(&key)));
                    self.rule_offer = None;
                    cx.notify();
                    return;
                }
            },
        };
        // A reserva deste mesmo pedido vai no POST (pronta ou ainda subindo no servidor); sem nome digitado pela pessoa, o nome é o dela. A reserva é desta máquina.
        // A reserva nasce sem o pedido do Assistente: ele vai no POST, e a sessão não adota reserva.
        let prewarm_want = self.prewarm_want(cx).filter(|_| there.is_none() && self.assistant.is_none());
        let reserve = prewarm_want.as_ref().and_then(|want| self.prewarm.adoptable(want));
        let inflight_client = if reserve.is_none() {
            prewarm_want.as_ref().and_then(|want| self.prewarm.inflight_client(want))
        } else {
            None
        };
        let default_name = self.compact || name == self.suggested_name;
        let named = reserve.as_ref().filter(|_| default_name).map(|(_, reserved)| reserved.clone());
        if let Some(reserved) = &named { name = reserved.clone(); }
        let provider = self.provider;
        let typed_empty = self.new_branch_name.read(cx).value().trim().is_empty();
        let wanted = self.requested_branch(&name, cx);
        let mut requested_branch = (!wanted.is_empty()).then(|| wanted.clone());
        // Sem nome digitado, a branch é o nome final da sessão, que só sai do `unique_name` abaixo.
        let branch_is_name = self.compact && self.new_branch && typed_empty && self.baton.is_none();
        let mut body = self.open_body(&name, &cwd, &wanted, cx);
        if let Some(task) = &self.assistant {
            body["initial_prompt"] = json!(task.prompt);
            if provider == "antigravity" && let Some(effort) = &task.agy_effort { body["effort"] = json!(effort); }
        }
        let baton = self.baton.as_ref().map(|b| b.name.clone());
        let jev = self.jev_choice().filter(|_| baton.is_none());
        if baton.is_some() { body = self.baton_body(&name, &cwd, cx); }
        // Sonda falhada deixa o Claude por omissão, e isso não é escolha a lembrar.
        if self.provider_touched || self.providers.ok().is_some() {
            body["remember_provider"] = json!(true);
        }
        // Nome digitado diferente do da reserva: o servidor a descartaria, então ela fica para a próxima.
        let adopting_inflight = inflight_client.is_some() && default_name && baton.is_none();
        let auto_name = default_name && named.is_none() && !adopting_inflight;
        let branch_follows_name = self.new_branch && typed_empty && baton.is_none();
        let branches = if branch_is_name { self.branch_names() } else { HashSet::new() };
        let listed: HashSet<String> = self.sessions.ok().map(|list| list.iter().map(|s| s.name.clone()).collect()).unwrap_or_default();
        let name_base = if self.compact { name.clone() } else { self.picked.as_deref().map(basename).unwrap_or_default().to_owned() };
        if let Some((id, _)) = reserve.as_ref().filter(|_| named.is_some()) {
            body["prewarm"] = json!(id);
        } else if adopting_inflight && let Some(client) = inflight_client {
            body["prewarm"] = json!(format!("client:{client}"));
            // Sem nome fixado pelo cliente: o servidor adota o nome da reserva em voo ou deriva um livre se ela falhar.
            if let Some(obj) = body.as_object_mut() { obj.remove("name"); }
        }
        if let Some((server, _)) = &there { super::placement::elsewhere(&mut body, server); }
        if let Some(task) = self.assistant.as_mut() { task.sent = Some(body.clone()); }
        self.born_on = there.as_ref().map(|(_, api)| api.identity());
        if let Some(first) = first.as_mut() {
            let born = super::servers::norm(&self.born_on.clone().unwrap_or_else(|| self.link.api.identity()));
            let moved = born != super::servers::norm(self.link.api.identity_str());
            for r in &mut first.refs {
                super::quotes::seen_from(r, super::grouping::identity_of(&born, &first.ids));
                if moved { super::quotes::drop_account(r); }
            }
        }
        let there = there.map(|(_, api)| api);
        // A renovação para antes do POST: atrasada, ela subiria outra reserva depois da adoção.
        self.prewarm.stop();
        self.create_seq += 1;
        let seq = self.create_seq;
        (self.creating, self.error, self.step, self.started) = (true, None, String::new(), Some(Instant::now()));
        self.clock = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if !this.update(cx, |this, cx| { cx.notify(); this.creating }).unwrap_or(false) { break; }
        }));
        self.request(cx, move |api, send| Box::pin(async move {
            // Onde a sessão nasce: lá ficam o nome livre, a etapa da criação, a lista e a primeira mensagem.
            let born = there.unwrap_or_else(|| api.clone());
            let mut taken = listed;
            if first.is_some() && named.is_none() && !adopting_inflight {
                let sessions = match born.sessions().await {
                    Ok(sessions) => sessions,
                    Err(error) => { send(CreateReply::Created(seq, Err(Hangar::fetch_failure(&error)))).await; return; }
                };
                taken = sessions.into_iter().map(|session| session.name).collect();
                taken.extend(branches);
                name = unique_name(&name, &taken);
                body["name"] = json!(name);
                if branch_is_name {
                    body["branch"] = json!(name);
                    requested_branch = Some(name.clone());
                }
            }
            // O padrão do Jev muda só aqui, ao criar; falhar nele não impede a sessão de nascer com a escolha feita.
            if let Some((on, true)) = jev
                && let Err(error) = api.server_send(reqwest::Method::POST, &["config"], Some(json!({"jev_padrao": on})), 8).await {
                eprintln!("jev-padrao-salvar: {}", error.detail);
            }
            let (poll_api, poll_send, poll_name) = (born.clone(), send.clone(), name.clone());
            let poll = tokio::spawn(async move {
                loop {
                    let step = poll_api.server_read(&["sessions", "creation-progress"], &[("name", poll_name.as_str())], 5).await.ok();
                    poll_send(CreateReply::Step(seq, step.as_ref().and_then(step_text))).await;
                    tokio::time::sleep(STEP_POLL).await;
                }
            });
            let opened = match baton {
                // A reescrita pelo modelo leva até 180 s no servidor.
                Some(origin) => {
                    let result = api.server_send(reqwest::Method::POST, &["sessions", &origin, "bastao"], Some(body), 200).await;
                    poll.abort();
                    handed(&api, result, &name, &cwd).await
                }
                None => {
                    // Noutra máquina a criação pode clonar o repositório lá: o prazo é o do pior caso (`hangar-send` CREATE_TIMEOUT).
                    let wait = if body.get("machine").and_then(|m| m.as_str()).is_some_and(|s| !s.is_empty()) { 900 } else { 120 };
                    // O servidor confere o que a lista não mostra (sobra de sessão fechada, terminal sem linha): o nome que o
                    // app escolheu passa ao seguinte, como no celular.
                    let mut retries = if auto_name { NAME_RETRIES } else { 0 };
                    let result = loop {
                        let result = api.server_send(reqwest::Method::POST, &["sessions"], Some(body.clone()), wait).await;
                        if retries == 0 || !result.as_ref().is_err_and(|error| error.code.as_deref() == Some("erro_nome_em_uso")) { break result; }
                        retries -= 1;
                        taken.insert(name.clone());
                        name = unique_name(&name_base, &taken);
                        body["name"] = json!(name);
                        if branch_follows_name {
                            let branch = branch_from_name(&name);
                            body["branch"] = json!(branch);
                            requested_branch = Some(branch);
                        }
                    };
                    poll.abort();
                    // Na adoção em voo o nome é o da reserva, que o cliente não sabe: achar pelo nome local pegaria outra sessão.
                    opened(&born, result, &name, &cwd, requested_branch.as_deref(), !adopting_inflight).await
                }
            };
            match (first, opened) {
                (Some(FirstMessage { selection, text, refs, files, .. }), Ok(mut opened)) => {
                    // Os anexos sobem pela rota do servidor, na sessão que acabou de nascer; um que falhe segura a mensagem.
                    let (mut uploads, mut saved) = (Vec::new(), Vec::new());
                    let mut failed = None;
                    let mut gaps = Vec::new();
                    for (file, bytes, image, voice) in files {
                        match born.upload(&opened.session.name, &file, composer::mime_for(&file), bytes.to_vec()).await {
                            Ok(up) => {
                                saved.push(up.clone());
                                if let Some(gap) = up.note { gaps.push(format!("{file}: {}", gap.shown())); }
                                uploads.push((image, super::sent_upload(up, voice)));
                            }
                            // O aviso diz qual arquivo segurou a mensagem; ela não saiu, então a falha é certa.
                            Err(error) => { failed = Some(Failure::local(format!("{file}: {}", Hangar::failure(&error)))); break; }
                        }
                    }
                    let message = composer::compose_prompt(&super::quotes::compose_refs(&refs, &text), &uploads, |speech| tr("attach_video_speech").replace("{texto}", speech));
                    let result = match failed { Some(error) => Err(error), None => born.send(&opened.session.name, &message).await };
                    // Como no campo da conversa: o vídeo que foi sem quadros nem fala fica dito, senão o agente o recebe calado.
                    if result.is_ok() && !gaps.is_empty() {
                        let gaps = gaps.join(" ");
                        opened.warning = Some(match opened.warning.take() { Some(warning) => format!("{warning} {gaps}"), None => gaps });
                    }
                    send(CreateReply::CreatedWithInput(seq, selection, text, message, saved, result, Ok(opened))).await;
                }
                (_, opened) => send(CreateReply::Created(seq, opened)).await,
            }
        }));
        cx.notify();
    }

    /// Guarda a resposta que ainda é deste diálogo; a criação que deu certo sai daqui para o `Hangar` abrir a sessão.
    fn receive(&mut self, reply: CreateReply, window: &mut Window, cx: &mut Context<Self>) -> Option<Opened> {
        match reply {
            CreateReply::HeadlessSaved(seq, result) => {
                if seq != self.jev.seq { return None; }
                self.headless_saving = false;
                if let Err(error) = result { self.error = Some(format!("{} {}", tr("session_mode_save_failed"), Hangar::fetch_failure(&error))); }
            }
            CreateReply::ClaudeDefaultSaved(result) => {
                if let Err(error) = result { self.error = Some(tr("create_default_failed").replace("{erro}", &Hangar::fetch_failure(&error))); }
            }
            CreateReply::HarnessDefaultSaved(save_seq, scope_seq, result) => {
                if save_seq != self.default_save_seq { return None; }
                self.default_saving = false;
                match result {
                    Ok(saved) if scope_seq == self.models.seq => self.saved_default = saved,
                    Ok(_) => {},
                    Err(error) => self.error = Some(tr("create_default_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
                }
            }
            CreateReply::Picker(reply) => self.picker.update(cx, |picker, cx| picker.receive(reply, cx)),
            CreateReply::Worktrees(seq, result) => {
                if seq != self.worktrees.seq { return None; }
                let list = self.folder_worktrees(result);
                self.worktrees.finish(seq, list);
            }
            CreateReply::Placement(seq, result) => {
                // Troca à mão enquanto a sugestão vinha: a escolha da pessoa vence.
                if seq != self.placement_seq || self.machine_touched { return None; }
                match result {
                    Err(error) => eprintln!("[nova-conversa] sugestão de máquina não lida: {}", error.detail),
                    Ok(None) => {}
                    Ok(Some((key, text))) => {
                        // Depois de a pessoa mexer na tela, a troca de máquina zeraria o que ela escolheu: fica só o motivo.
                        if key != self.here_key() && !self.edited(cx) {
                            // Troca feita pelo app: o Enviar guardado continua valendo.
                            let waiting = self.send_waiting;
                            self.pick_machine(key.clone(), window, cx);
                            (self.machine_touched, self.send_waiting) = (false, waiting);
                        }
                        self.placement = Some((key, text));
                    }
                }
            }
            CreateReply::RuleOffer(seq, result) => {
                if seq != self.rule_seq { return None; }
                self.rule_pending = None;
                match result {
                    Err(error) => eprintln!("[nova-conversa] máquina da pasta não lida: {}", error.detail),
                    // Máquina trocada à mão: a carga só oferece, como a regra.
                    Ok(offer) => self.rule_offer = offer.map(|offer| super::placement::RuleOffer { taken: offer.taken && !self.machine_touched, ..offer }),
                }
            }
            CreateReply::Branches(seq, result) => {
                if !self.checkout.finish(seq, result) { return None; }
                // Lista nova (fetch, troca ou criação pelo Git): o nome digitado vale de novo pela mesma regra, porque
                // a branch pode ter chegado do remoto, virado a da pasta ou sido aberta em outra worktree.
                if self.new_branch || !self.branch.is_empty() {
                    let typed = self.new_branch_name.read(cx).value().trim().to_owned();
                    self.apply_typed_branch(typed);
                }
            }
            CreateReply::Sessions(seq, result) => {
                if seq != self.sessions.seq { return None; }
                let Some(path) = self.picked.clone() else { return None };
                // Lista que não veio não trava: o nome vai sem desempate, e o backend recusa se repetir. No bastão o nome vem da
                // origem, não da pasta.
                let origin = self.baton.as_ref().map(|b| b.name.clone());
                let name = match &result {
                    Ok(list) => {
                        self.same_folder = list.iter().any(|s| s.cwd.as_deref() == Some(path.as_str()));
                        let taken = list.iter().map(|s| s.name.clone()).collect();
                        match &origin { Some(origin) => successor(origin, &taken), None => unique_name(basename(&path), &taken) }
                    }
                    Err(_) => match &origin { Some(origin) => successor(origin, &HashSet::new()), None => basename(&path).to_owned() },
                };
                self.sessions.finish(seq, result.map_err(|e| Hangar::fetch_failure(&e)));
                self.suggested_name = name.clone();
                self.name.update(cx, |input, cx| input.set_value(name, window, cx));
                if std::mem::take(&mut self.create_when_ready) { self.submit(cx); }
            }
            CreateReply::Providers(seq, result) => {
                let probes = result.map_err(|e| Hangar::fetch_failure(&e))
                    .and_then(|v| serde_json::from_value(v).map_err(|_| tr("invalid_response")));
                if !self.providers.finish(seq, probes) { return None; }
                if !self.provider_touched && !self.model_choice_touched && !self.creating && !self.is_transfer()
                    && self.providers.ok().is_some() {
                    // O `default` é o último usado: a tarefa agendada não o segue.
                    let task = self.scheduled && !matches!(self.purpose, SessionDialogPurpose::Tickets);
                    // Sem padrão marcado, volta ao Claude: o provedor do servidor anterior não vale aqui.
                    let provider = self.providers.ok().and_then(|probes| {
                        PROVIDERS.into_iter().find(|provider| probes.get(*provider)
                            .is_some_and(|probe| probe.disponivel && if task { probe.task_default == Some(true) } else { probe.default }))
                    }).unwrap_or("claude");
                    if provider != self.provider {
                        self.set_provider(provider, window, cx);
                        self.provider_touched = false;
                    }
                }
            }
            CreateReply::Configs(seq, result) => {
                let list = result.map_err(|e| Hangar::fetch_failure(&e))
                    .and_then(|v| serde_json::from_value::<Vec<ConfigDir>>(v).map_err(|_| tr("invalid_response")));
                if !self.configs.finish(seq, list) { return None; }
                if !self.is_transfer() {
                    self.config = self.config.clone().filter(|path| self.scheduled && self.configs.ok().is_some_and(|list| list.iter().any(|c| &c.path == path)))
                        .or_else(|| self.fallback_config());
                }
                (self.switched_from, self.force_account) = (None, false);
                self.leave_exhausted_account();
                self.build_config_pick(window, cx);
                // Lista que falhou também pede o catálogo: sem conta, o backend usa a padrão.
                self.load_models(window, cx);
                if self.provider == "claude" && self.engine.is_empty() && !self.is_transfer() {
                    self.request_suggestion(cx);
                }
                // Depois do pedido da sugestão: a conta do atalho relê o catálogo e a sugestão velha cai.
                self.settle_wish(window, cx);
            }
            CreateReply::ConfigSuggestion(seq, models, turn, result) => {
                // Duas trocas de ordem seguidas: só vale a resposta da última.
                if turn != self.suggestion_turn { return None; }
                if self.suggestion_pending == Some(seq) { self.suggestion_pending = None; }
                // Trocar conta, provider ou motor relê o catálogo e invalida a sugestão inicial.
                if seq != self.configs.seq || models != self.models.seq || self.account_touched || (self.scheduled && self.model_choice_touched) || self.creating || self.account_busy
                    || self.force_account || self.provider != "claude" || !self.engine.is_empty() || self.target().is_some() { return None; }
                let path = result.ok().and_then(|v| v.get("path").and_then(Value::as_str).map(str::to_owned));
                if let Some(path) = path.filter(|p| self.accounts().any(|c| &c.path == p) && self.config.as_ref() != Some(p)) {
                    (self.config, self.account_suggested) = (Some(path), true);
                    self.build_config_pick(window, cx);
                    let kept = self.kept_choice();
                    self.load_models(window, cx);
                    self.wish = self.wish.take().or(kept);
                }
            }
            CreateReply::Customizations(seq, context, result) => self.receive_customizations(seq, context, result, cx),
            CreateReply::Codex(seq, result) => {
                let list = result.map_err(|e| Hangar::fetch_failure(&e))
                    .and_then(|v| serde_json::from_value::<Vec<CodexAccount>>(v).map_err(|_| tr("invalid_response")));
                // Releitura que falhou com a tela pronta: a lista e a conta de antes ficam, com o erro à vista.
                if let Err(error) = &list && seq == self.codex.seq && self.codex.ok().is_some() && !self.codex_account.is_empty()
                    && !self.is_transfer() && !self.scheduled {
                    self.codex.loading = false;
                    self.error = Some(error.clone());
                    self.settle_wish(window, cx);
                    return None;
                }
                if !self.codex.finish(seq, list) { return None; }
                let list = self.codex.ok().cloned().unwrap_or_default();
                let at = choose_codex_account(&list, (self.is_transfer() || self.codex_touched || (self.scheduled && !self.codex_account.is_empty())).then_some(self.codex_account.as_str()));
                let before = self.codex_account.clone();
                if !self.is_transfer() { self.codex_account = at.map(|n| list[n].id.clone()).unwrap_or_default(); }
                let choices = list.iter().map(|a| ModelChoice { id: a.id.clone(), label: a.name.clone(), hint: a.hint() }).collect();
                self.codex_pick = Some(picker(choices, at, false, |this, id, window, cx| {
                    if this.creating { return; }
                    this.scheduled_touch(&["codex_account", "model", "effort", "service_tier", "subagent_model", "permission_mode"]);
                    this.wish = None;
                    (this.codex_account, this.codex_touched) = (id, true);
                    this.error = None;
                    this.load_models(window, cx);
                    if !this.is_transfer() { this.load_archive(window, cx); }
                }, window, cx));
                // Relida com a mesma conta: o catálogo e o que foi escolhido nele continuam valendo.
                if self.is_transfer() || self.scheduled || before.is_empty() || before != self.codex_account {
                    let kept = self.kept_choice();
                    self.load_models(window, cx);
                    self.wish = self.wish.take().or(kept);
                    if !self.is_transfer() { self.load_archive(window, cx); }
                }
                self.settle_wish(window, cx);
            }
            CreateReply::Antigravity(seq, result) => {
                let list = result.map_err(|e| Hangar::fetch_failure(&e))
                    .and_then(|v| serde_json::from_value::<AgyList>(v).map(|l| l.accounts).map_err(|_| tr("invalid_response")));
                if !self.agy.finish(seq, list) { return None; }
                let accounts = self.agy.ok().cloned().unwrap_or_default();
                // A escolhida fica enquanto existir; a tarefa agendada volta na pasta que guardou; senão, a padrão.
                let saved = self.config.as_deref().filter(|_| self.scheduled && self.agy_account.is_empty())
                    .and_then(|dir| accounts.iter().find(|a| a.folder == dir));
                let at = saved.or_else(|| accounts.iter().find(|a| a.id == self.agy_route()))
                    .or_else(|| default_agy_account(&accounts)).or_else(|| accounts.first())
                    .and_then(|chosen| accounts.iter().position(|a| a.id == chosen.id));
                let id = at.map(|n| accounts[n].id.clone()).unwrap_or_default();
                let (before, kept) = (self.agy_route().to_owned(), self.kept_choice());
                // Lista que não veio não apaga a conta escolhida.
                if self.agy.ok().is_some() && id != self.agy_route() && !(id.is_empty() && self.agy_account.is_empty()) {
                    self.agy_account = id;
                    self.restore_saved_permission();
                    self.build_permission_pick(window, cx);
                    self.load_models(window, cx);
                }
                self.build_agy_pick(window, cx);
                self.settle_agy_account(window, cx);
                if before != self.agy_route() { self.wish = self.wish.take().or(kept); }
                self.settle_wish(window, cx);
                // O Enviar que esperou a conta reler: logada agora, a criação segue pelo mesmo caminho. Na tela sem
                // sessão quem envia é o app, que leva o texto do compositor.
                if std::mem::take(&mut self.send_after_agy) {
                    if self.agy_ready() {
                        if self.compact { self.agy_send_ready = true; } else { self.submit(cx); }
                    } else if let Some(Err(error)) = self.agy.value.as_ref() {
                        // A releitura falhou ou passou do prazo: o Enviar diz por que não saiu.
                        self.error = Some(tr("create_agy_recheck_failed").replace("{erro}", error));
                    }
                }
            }
            CreateReply::AccountMode(seq, mode) => {
                if seq != self.models.seq { return None; }
                self.account_mode = mode;
            }
            reply @ (CreateReply::Models(..) | CreateReply::Engines(..) | CreateReply::Config(..) | CreateReply::Quotas(..)
                | CreateReply::Context(..) | CreateReply::Account(..) | CreateReply::Spread(..)) => self.receive_extra(reply, window, cx),
            reply @ (CreateReply::Archive(..) | CreateReply::Preview(..)) => self.receive_archive(reply, cx),
            reply @ (CreateReply::Git(..) | CreateReply::GitDone(..) | CreateReply::GitElsewhere(..)) => self.receive_git(reply, window, cx),
            CreateReply::Baton(seq, result) => {
                // "Não consegui ler" e "o resumo está vazio" são respostas diferentes: a falha nunca vira caixa vazia.
                let view = result.map_err(|e| Hangar::fetch_failure(&e))
                    .map(|text| (!text.trim().is_empty()).then(|| cx.new(|cx| TextViewState::markdown(&safe_markdown(&text), cx))));
                self.baton_preview.finish(seq, view);
            }
            CreateReply::Step(seq, step) => {
                if seq != self.create_seq || !self.creating { return None; }
                if let Some(step) = step { self.step = step; }
            }
            CreateReply::Created(seq, result) | CreateReply::CreatedWithInput(seq, _, _, _, _, _, result) => {
                if seq != self.create_seq || !self.creating { return None; }
                let resumed = self.resuming;
                (self.creating, self.resuming, self.started, self.clock) = (false, false, None, None);
                match result {
                    Ok(opened) => {
                        if self.provider == "opencode" && !resumed { super::controls::offers::remember(&self.model, self.link.runtime.handle()); }
                        // A branch nova já existe: a próxima criação não pode repetir o nome.
                        (self.new_branch, self.base, self.existing) = (false, String::new(), None);
                        self.branch.clear();
                        self.new_branch_name.update(cx, |input, cx| input.set_value("", window, cx));
                        return Some(opened);
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
        self.sync_customizations(window, cx);
        self.nudge_prewarm(cx);
        cx.notify();
        None
    }
}

type Sender = Arc<dyn Fn(CreateReply) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A resposta do POST vira a sessão a abrir. Queda depois de mandar, ou resposta boa ilegível, não diz se ela nasceu: a lista
/// responde, pelo nome que o backend dá (a mesma limpeza) e pela pasta, e o aviso diz que foi achada assim.
pub(super) async fn opened(api: &Api, result: Result<Value, Failure>, name: &str, cwd: &str, branch: Option<&str>, by_name: bool) -> Result<Opened, String> {
    match result {
        Ok(value) => {
            let accounts: Vec<&str> = value.get("avisos").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let notes = if accounts.is_empty() { Vec::new() } else { vec![tr("create_account_notes").replace("{n}", &accounts.join(" · "))] };
            match serde_json::from_value(value.clone()) {
                Ok(session) => Ok(Opened { session, notes, warning: None }),
                Err(_) if by_name => found(api, name, cwd, branch, tr("invalid_response")).await,
                Err(_) => Err(tr("invalid_response")),
            }
        }
        Err(error) if by_name && error.uncertain && error.status.is_none() => found(api, name, cwd, branch, tr("connection_failed")).await,
        Err(error) => Err(Hangar::fetch_failure(&error)),
    }
}

/// A resposta do bastão traz só o nome da sessão nova: a sessão vem da lista. Lista que não responde não desfaz a passagem, que
/// já aconteceu: a sessão abre pelo nome e a lista seguinte completa o resto.
async fn handed(api: &Api, result: Result<Value, Failure>, name: &str, cwd: &str) -> Result<Opened, String> {
    let value = match result {
        Ok(value) => value,
        Err(error) if error.uncertain && error.status.is_none() => return found(api, name, cwd, None, tr("connection_failed")).await,
        Err(error) => return Err(Hangar::fetch_failure(&error)),
    };
    let Some(created) = value.get("name").and_then(Value::as_str).map(str::to_owned) else { return found(api, name, cwd, None, tr("invalid_response")).await };
    let warning = value.get("aviso").and_then(Value::as_str).filter(|a| !a.is_empty()).map(|a| tr("create_baton_summary_failed").replace("{motivo}", a));
    let listed = match api.sessions().await {
        Ok(list) => list.into_iter().find(|s| s.name == created),
        Err(error) => { eprintln!("bastao-lista: {}", error.detail); None }
    };
    let (session, mut notes) = match listed {
        Some(session) => (session, Vec::new()),
        None => (SessionInfo { name: created, cwd: Some(cwd.to_owned()), ..SessionInfo::default() }, vec![tr("create_baton_unlisted")]),
    };
    notes.extend(value.get("avisos").and_then(Value::as_array).into_iter().flatten()
        .filter_map(Value::as_str).map(str::to_owned));
    Ok(Opened { session, notes, warning })
}

/// Campos da worktree no corpo do `POST /api/sessions`; sem base, o backend parte da branch atual.
fn worktree_body(branch: &str, new_branch: bool, base: &str) -> Value {
    if new_branch {
        let mut v = json!({"branch": branch, "new_branch": true});
        if !base.is_empty() { v["base"] = json!(base); }
        v
    } else {
        json!({"branch": branch})
    }
}

// A worktree nasce ao lado do repositório, mesmo quando se escolhe uma subpasta dele.
fn created_here(session: &SessionInfo, name: &str, cwd: &str, branch: Option<&str>) -> bool {
    if session.name != name { return false; }
    match branch {
        // A sessão volta com o caminho já expandido, e o nome foi escolhido livre logo antes do pedido.
        None => cwd == NO_PROJECT_CWD || session.cwd.as_deref() == Some(cwd),
        Some(branch) => session.branch.as_deref() == Some(branch) && session.cwd.as_deref().is_some_and(|path| {
            if path == cwd { return true; }
            let path = path.replace('\\', "/");
            let Some(origin) = path.strip_suffix(&format!("-{name}")) else { return false };
            let cwd = cwd.replace('\\', "/");
            cwd == origin || cwd.starts_with(&format!("{origin}/"))
        }),
    }
}

async fn found(api: &Api, name: &str, cwd: &str, branch: Option<&str>, failure: String) -> Result<Opened, String> {
    let clean = sanitize(name);
    let list = api.sessions().await.map_err(|_| failure.clone())?;
    list.into_iter().find(|s| created_here(s, &clean, cwd, branch))
        .map(|session| Opened { session, notes: vec![tr("create_found_in_list")], warning: None }).ok_or(failure)
}

/// Três níveis no formulário: o título do grupo (`group`), o rótulo do campo (`label`) e a ajuda (`muted`).
fn label(text: String) -> Div { div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(text) }

/// Grupo de campos com o título em caixa alta miúda, como os títulos dos menus; sem campo, o grupo não aparece.
fn group(title: &str, fields: Vec<AnyElement>) -> Option<Div> {
    (!fields.is_empty()).then(|| div().flex().flex_col().gap(px(16.))
        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(tr(title).to_uppercase()))
        .children(fields))
}

pub(super) fn muted(text: String) -> Div { div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text) }

pub(super) fn alert(id: &'static str, text: String) -> Stateful<Div> {
    div().id(id).role(Role::Alert).text_size(px(12.5)).text_color(theme::danger()).whitespace_normal().child(text)
}

/// Opção escolhível (raiz, provider, onde roda): a escolhida com o fundo de destaque suave dos segmentos das Configurações.
pub(super) fn choice(id: impl Into<ElementId>, on: bool, cx: &App) -> Button {
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
        .foreground(if on { theme::accent_text() } else { theme::text() }).hover(theme::hover()).active(theme::hover()))
        .border_1().border_color(if on { theme::accent() } else { theme::border() }).when(on, |b| b.bg(theme::accent_dim()))
}

/// Ação secundária do seletor de pasta: contorno fino do tema, sem bloco cinza; sob o ponteiro, só o fundo mais escuro
/// do tema. O contorno do kit pintava o fundo com a cor da borda.
pub(crate) fn line_button(id: impl Into<ElementId>, cx: &App) -> Button {
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
        .hover(theme::inset()).active(theme::inset()))
        .border_1().border_color(theme::control_border())
}

/// Escolha sem borda do diálogo (abas de raiz, linhas de pasta): realce de passagem neutro; a escolhida com o fundo de
/// destaque suave, que não muda sob o ponteiro, para seleção e passagem não se confundirem.
pub(super) fn soft_choice(id: impl Into<ElementId>, on: bool, idle: Hsla, cx: &App) -> Button {
    let fill = if on { theme::accent_dim() } else { transparent_black() };
    let hover = if on { fill } else { theme::hover() };
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(fill).foreground(if on { theme::accent_text() } else { idle })
        .hover(hover).active(hover)).selected(on)
}

/// Cartão de uma escolha entre duas (onde roda, quem escreve o resumo): o ponto de rádio, o título e o resumo da escolha.
fn option_card(id: &'static str, on: bool, title: String, beta: bool, summary: String, busy: bool, cx: &App) -> Button {
    choice(id, on, cx).flex_1().min_w_0().h_auto().py(px(10.)).px(px(12.)).rounded(px(10.)).selected(on).disabled(busy)
        .accessibility_label(format!("{title}. {summary}"))
        // No topo, não no centro que o botão dá: com resumos de alturas diferentes, os títulos dos dois cartões ficam na mesma linha.
        .child(div().self_start().w_full().flex().items_start().gap(px(10.))
            .child(div().mt(px(3.)).size(px(12.)).flex_shrink_0().rounded_full().border_1()
                .border_color(if on { theme::accent() } else { theme::border_strong() })
                .when(on, |el| el.child(div().m(px(2.)).size(px(6.)).rounded_full().bg(theme::accent()))))
            .child(div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(2.))
                .child(div().flex().items_center().gap(px(6.)).text_sm().font_weight(FontWeight::MEDIUM).child(title)
                    .when(beta, |el| el.child(super::server_config::chip(tr("create_beta"), theme::accent_text(), theme::accent_dim()))))
                .child(div().w_full().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(summary))))
}

impl NewSession {
    /// Modo bastão: quem escreve o resumo e a amostra dele, recolhida (aberta, empurraria o formulário e ainda mostraria um
    /// texto que não é o que vai: a origem segue trabalhando até o envio).
    fn render_baton(&self, cx: &mut Context<Self>) -> Option<Div> {
        let baton = self.baton.as_ref()?;
        let busy = self.creating;
        let author = |id: &'static str, by_model: bool, title: &str, summary: &str| {
            option_card(id, self.baton_by_model == by_model, tr(title), false, tr(summary), busy, cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.baton_by_model = by_model; cx.notify(); }))
        };
        let preview = match self.baton_preview.value.as_ref().filter(|_| !self.baton_preview.loading) {
            None => div().id("create-baton-loading").role(Role::Status).child(muted(tr("loading"))).into_any_element(),
            Some(Err(error)) => alert("create-baton-error", format!("{} {error}", tr("create_baton_preview_failed"))).into_any_element(),
            Some(Ok(None)) => muted(tr("create_baton_preview_empty")).into_any_element(),
            // Títulos no tamanho do texto, como no web: é um documento lido numa caixa pequena, não uma página.
            Some(Ok(Some(view))) => div().text_sm().text_color(theme::muted()).child(TextView::new(view).selectable(true).scrollable(false)
                .style({
                    let (font, size) = theme::original_code_typography(cx);
                    gpui_kit::component::text::TextViewStyle::default().heading_font_size(|_, _| px(14.))
                        .code_block(StyleRefinement::default().font_family(font.clone()).text_size(size))
                        .inline_code_font_family(font)
                })).into_any_element(),
        };
        let this = cx.entity().downgrade();
        Some(div().flex().flex_col().gap(px(16.))
            .child(div().flex().flex_col().gap(px(6.))
                .child(label(tr("create_baton_author")))
                .child(div().id("create-baton-author").role(Role::Group).aria_label(tr("create_baton_author")).flex().gap(px(12.))
                    .child(author("create-baton-hangar", false, "create_baton_hangar", "create_baton_hangar_summary"))
                    .child(author("create-baton-model", true, "create_baton_model", "create_baton_model_summary"))))
            .child(div().flex().flex_col().gap(px(8.))
                .child(div().child(Disclosure::new("create-baton-preview", self.baton_open, tr("create_baton_preview"), true)
                    .on_change(move |open, cx| { let _ = this.update(cx, |this, cx| this.toggle_baton_preview(open, cx)); })))
                .when(self.baton_open, |el| el
                    .child(muted(tr("create_baton_preview_note").replace("{n}", &baton.name)))
                    .child(div().id("create-baton-sample").max_h(px(220.)).overflow_y_scroll().p(px(12.)).rounded(px(8.))
                        .bg(theme::inset()).child(preview)))))
    }

    fn enter_in_name(&mut self, cx: &mut Context<Self>) {
        if self.enter_repeat { return; }
        if enter_action(self.compact || self.is_transfer(), self.picked.is_some(), None) == EnterAction::Submit { self.submit(cx); }
    }

    /// A ação do botão do formulário, também a do Enter: retoma a conversa escolhida ou cria. Com o nome sugerido ainda
    /// chegando, a criação espera por ele em vez de o Enter se perder.
    fn submit(&mut self, cx: &mut Context<Self>) {
        if matches!(self.purpose,SessionDialogPurpose::Tickets) {self.choose_ticket_repository(cx);return;}
        if !self.scheduled && self.target().is_some() { return self.resume(cx); }
        if self.can_create(cx) { self.create(None, cx); }
        else if self.sessions.loading && !self.creating { self.create_when_ready = true; }
        else { self.recheck_agy_before_send(cx); }
    }

    fn render_left(&self, cx: &mut Context<Self>) -> Div {
        // O título é a alça do diálogo: arrastá-lo leva a janela junto.
        let title = div().id("create-drag-title").cursor_grab().text_xl().font_weight(FontWeight::SEMIBOLD)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, _| this.drag_start = Some((event.position, this.offset))))
            .on_drag(DialogDrag, |_, _, _, cx| cx.new(|_| DialogDrag))
            .child(if self.scheduled { tr_shared("scheduled_folder", &[]) } else { tr(if self.baton.is_some() { "create_baton_title" } else { "create_title" }) });
        let column = div().w(relative(0.45)).flex_shrink_0().h_full().min_h_0().pr(px(20.)).border_r_1().border_color(theme::border()).flex().flex_col()
            .gap(px(14.)).child(match &self.baton {
                Some(b) => div().flex().flex_col().gap(px(4.)).child(title)
                    .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("create_baton_origin").replace("{n}", &b.name))),
                None => div().child(title),
            });
        // Com uma conversa escolhida, a coluna larga vira a leitura dela: a pasta já está escolhida.
        if let Some(c) = self.target() { return column.child(self.render_preview(c, cx)); }
        column
            .children(self.render_machines(cx))
            .child({ let machine = self.server_label(); self.picker.update(cx, |picker, cx| picker.render_dialog(&machine, cx)) })
    }

    fn render_codex_account(&self, cx: &mut Context<Self>) -> Div {
        let account = self.codex.ok().and_then(|list| list.iter().find(|a| a.id == self.codex_account)).cloned();
        div().flex().flex_col().gap(px(6.))
            .child(label(tr("create_codex_account")))
            .map(|el| match (&self.codex_pick, self.codex.value.as_ref()) {
                (_, _) if self.codex.loading => el.child(div().id("create-codex-loading").role(Role::Status).child(muted(tr("loading")))),
                (_, Some(Err(error))) => el.child(alert("create-codex-error", error.clone())),
                (Some((pick, _)), _) => el.child(Select::new(pick).disabled(self.creating).accessibility_label(tr("create_codex_account"))),
                _ => el,
            })
            .when(self.is_transfer() && !self.codex.loading && self.codex.ok().is_some_and(|l| l.is_empty()),
                |el| el.child(muted(tr("session_transfer_accounts_empty"))))
            .when(self.is_transfer() && !self.codex.loading && self.codex.ok().is_some_and(|l| !l.is_empty()) && account.is_none(),
                |el| el.child(alert("transfer-account-removed", tr("session_transfer_account_removed"))))
            .when(self.is_transfer() && !self.codex.loading && self.codex.value.as_ref().is_some_and(|v| v.is_err()), |el|
                el.child(Button::new("transfer-accounts-retry").outline().small().label(tr("create_try_again")).disabled(self.creating)
                    .on_click(cx.listener(|this, _, _, cx| { this.load_codex(cx); cx.notify(); }))))
            .when_some(account, |el, a| el.child(muted(a.hint())).children(self.render_codex_quota(a.credential_id.as_deref()))
                .children(a.sync.issues.iter().enumerate().map(|(n, issue)| {
                    let text = crate::i18n::tr_web(&issue.code, &issue.params).or_else(|| crate::i18n::tr_web("codex_account_error_unknown", &HashMap::new()))
                        .unwrap_or_else(|| issue.code.clone());
                    let ready = a.sync.status == "ready";
                    div().id(SharedString::from(format!("create-codex-issue-{n}"))).role(if ready { Role::Status } else { Role::Alert })
                        .text_size(px(12.5)).whitespace_normal().text_color(if ready { theme::muted() } else { theme::danger() }).child(text)
                })))
    }

    /// A conta Google: a padrão ou uma adicional, que só abre sem terminal; abaixo, o login dela ou a falha da leitura.
    fn render_agy_account(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.chosen_agy().filter(|_| !self.agy.loading);
        let signed_out = self.agy_signed_out();
        div().flex().flex_col().gap(px(6.))
            .child(label(tr("create_agy_account")))
            .map(|el| match (&self.agy_pick, self.agy.value.as_ref()) {
                _ if self.agy.loading => el.child(div().id("create-agy-loading").role(Role::Status).child(muted(tr("loading")))),
                (_, Some(Err(error))) => el.child(alert("create-agy-error", error.clone()))
                    .child(div().child(Button::new("create-agy-retry").outline().small().label(tr("create_try_again")).disabled(self.creating)
                        .on_click(cx.listener(|this, _, _, cx| { this.load_agy(cx); cx.notify(); })))),
                (Some((pick, _)), _) => el.child(Select::new(pick).disabled(self.creating).accessibility_label(tr("create_agy_account"))),
                _ => el,
            })
            .when_some(chosen, |el, a| el.child(muted(a.hint())))
            .when(self.agy_extra(), |el| el.child(muted(tr("agy_extra_headless_only"))))
            .when(signed_out, |el| el.child(alert("create-agy-signed-out", self.agy_needs_login())))
    }

    /// O pedido do cartão do Assistente, inteiro e marcado como vindo dele, com conteúdo de terceiros.
    fn render_assistant_request(&self) -> Option<Div> {
        let task = self.assistant.as_ref()?;
        Some(div().flex().flex_col().gap(px(6.))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD)
                .child(chrome::small_icon(IconName::Sparkles, 13., theme::accent())).child(tr("assistant_request_title")))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::muted())
                .child(chrome::small_icon(IconName::TriangleAlert, 13., theme::warning())).child(div().whitespace_normal().child(tr("assistant_request_third_party"))))
            .child(div().id("create-assistant-request").max_h(px(220.)).overflow_y_scroll().p(px(10.)).rounded(px(8.)).border_1()
                .border_color(theme::border()).bg(theme::inset()).text_sm().whitespace_normal().child(task.prompt.clone())))
    }

    fn render_form(&self, path: &str, cx: &mut Context<Self>) -> Div {
        let checking = self.sessions.loading;
        let ready = self.provider_ready();
        let probe_error = self.providers.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
        let missing = ready == Some(false);
        let busy = self.creating;
        // Largura pelo nome e quebra de linha: em partes iguais, os nomes longos não cabem com todos os agentes na trilha.
        let providers = provider_track().flex_wrap()
            .children(PROVIDERS.iter().map(|&p| {
                let available = self.providers.ok().and_then(|m| m.get(p)).is_none_or(|probe| probe.disponivel);
                provider_segment(p, self.provider == p, cx).flex_auto().px(px(6.)).disabled(!available || busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_provider(p, window, cx)))
            }));
        let target = self.target().cloned();
        let fresh = target.is_none();
        let claude = (self.provider == "claude").then(|| self.render_claude_account(cx));
        let codex = (self.provider == "codex").then(|| self.render_codex_account(cx));
        let agy = (self.provider == "antigravity").then(|| self.render_agy_account(cx));
        let modes = (!self.scheduled && fresh && has_surfaces(self.provider)).then(|| {
            let codex = self.provider == "codex";
            let inherited = self.headless_inherited();
            let mode = |id: &'static str, on: bool, title: String, beta: bool, summary: String, headless: bool| {
                option_card(id, on, title, beta, summary, busy || self.headless_saving || self.headless_unread() || (!headless && self.agy_locks_headless()), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.set_headless(headless, true, window, cx)))
            };
            let help = match (self.provider, self.headless_on()) {
                ("codex", false) => "create_mode_tmux_help_codex", ("codex", true) => "create_mode_headless_help_codex",
                ("antigravity", false) => "create_mode_tmux_help_agy", ("antigravity", true) => "create_mode_headless_help_agy",
                ("opencode", false) => "create_mode_tmux_help_opencode", ("opencode", true) => "create_mode_headless_help_opencode",
                (_, false) => "create_mode_tmux_help", (_, true) => "create_mode_headless_help",
            };
            let this = cx.entity().downgrade();
            div().flex().flex_col().gap(px(8.))
                .child(label(tr("create_mode")))
                .when(inherited, |el| el.child(muted(tr("session_mode_server_default"))))
                .child(div().id("create-modes").role(Role::Group).aria_label(tr("create_mode")).flex().gap(px(12.))
                    .child(mode("create-mode-tmux", !self.headless_on() && !inherited, tr("create_mode_tmux"), false,
                        tr(mode_summary(false, codex)), false))
                    .child(mode("create-mode-headless", self.headless_on() && !inherited, tr("create_mode_headless"), false,
                        tr(mode_summary(true, codex)), true)))
                .when(self.agy_extra(), |el| el.child(muted(tr("agy_extra_headless_only"))))
                .child(div().child(Disclosure::new("create-difference", self.difference, tr("create_mode_difference"), true)
                    .on_change(move |open, cx| { let _ = this.update(cx, |this, cx| { this.difference = open; cx.notify(); }); })))
                .when(self.difference, |el| el.child(muted(tr(help))))
        });
        // O destino no topo, com a mesma pasta em destaque das linhas da lista ao lado.
        let destination = div().flex().items_center().gap(px(12.)).pr(px(28.))
            .child(div().size(px(36.)).flex_shrink_0().rounded(px(10.)).bg(theme::accent_dim()).flex().items_center().justify_center()
                .child(chrome::small_icon(IconName::FolderOpen, 18., theme::accent())))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().truncate().text_base().font_weight(FontWeight::SEMIBOLD).child(basename(path).to_owned()))
                .child(div().font_family(theme::MONO).text_size(px(11.5)).text_color(theme::muted()).whitespace_normal().child(path.to_owned())));
        let head = div().flex().flex_col().gap(px(8.)).child(destination)
            .when(checking, |el| el.child(div().id("create-checking").role(Role::Status).child(muted(tr("create_checking")))))
            .when(!self.scheduled && !checking && self.same_folder, |el| el.child(div().id("create-same-folder").role(Role::Status).child(muted(tr("create_same_folder")))));
        let field = |title: String, control: AnyElement| div().flex().flex_col().gap(px(6.)).child(label(title)).child(control).into_any_element();
        // Retomar pelo proxy recebe modelo; nome, modo, esforço e permissão continuam fora desse pedido.
        let session = [
            (fresh && !self.scheduled).then(|| field(tr("create_name"), Input::new(&self.name).disabled(busy).aria_label(tr("create_name")).into_any_element())),
            (fresh && self.baton.is_none() && !matches!(self.purpose,SessionDialogPurpose::Tickets)).then(|| self.render_branch_field(cx)).flatten(),
            Some(div().flex().flex_col().gap(px(6.)).child(label(tr("create_provider"))).child(providers)
                .when_some(probe_error, |el, error| el.child(muted(tr("create_probe_failed").replace("{erro}", &error))
                    .id("create-probe-error").role(Role::Alert)))
                .when(missing, |el| el.child(alert("create-provider-missing", tr("create_provider_missing").replace("{p}", self.provider))))
                .into_any_element()),
            codex.map(IntoElement::into_any_element),
            agy.map(IntoElement::into_any_element),
            self.render_engine().map(IntoElement::into_any_element),
            claude.map(IntoElement::into_any_element),
        ];
        let run = [
            modes.map(IntoElement::into_any_element),
            (!self.scheduled).then(|| self.render_resume(cx)).flatten().map(IntoElement::into_any_element),
            (fresh && self.provider == "omp").then(|| self.render_omp().into_any_element()),
            self.render_baton(cx).map(IntoElement::into_any_element),
        ];
        let agent = [
            (fresh || self.proxy_accounts().is_some()).then(|| self.render_trio(!fresh)).flatten().map(IntoElement::into_any_element),
            fresh.then(|| self.render_fast_choice(cx)).flatten().map(IntoElement::into_any_element),
            self.render_engine_context(cx).map(IntoElement::into_any_element),
            (fresh && !self.scheduled).then(|| self.render_default_check(cx)).flatten().map(IntoElement::into_any_element),
            (fresh && self.provider == "codex").then(|| self.render_context(cx).into_any_element()),
            (!self.scheduled).then(|| self.render_customizations_row(cx)).flatten().map(IntoElement::into_any_element),
            self.render_more(cx).map(IntoElement::into_any_element),
        ];
        let groups = [("create_group_session", session.into_iter().flatten().collect()), ("create_group_run", run.into_iter().flatten().collect()),
            ("create_group_agent", agent.into_iter().flatten().collect())].into_iter().filter_map(|(title, fields)| group(title, fields));
        let fields = div().flex().flex_col().gap(px(20.)).pb(px(8.))
            .child(head)
            .children(self.render_assistant_request())
            .when(!checking, |el| el.children(groups.map(|g| g.pt(px(20.)).border_t_1().border_color(theme::border()))));
        let can = self.can_create(cx);
        let seconds = self.started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let step = if self.step.is_empty() { tr("create_creating") } else { self.step.clone() };
        // Uma ação primária só: com uma conversa escolhida, o botão continua aquela conversa em vez de criar.
        let submit = match &target {
            Some(c) => Button::new("create-resume-submit").primary().large().w_full().label(self.resume_label(c)).loading(busy).disabled(busy || !self.resume_ready())
                .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            None => Button::new("create-submit").primary().large().w_full()
                .label(if self.scheduled { tr_shared("scheduled_save", &[]) } else { tr(if busy { "create_creating" } else if self.baton.is_some() { "create_baton_submit" } else { "create_submit" }) })
                .loading(busy).disabled(!can && !busy).on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
        };
        let footer = div().flex_shrink_0().pt(px(12.)).border_t_1().border_color(theme::border()).flex().flex_col().gap(px(8.))
            .when_some(self.error.clone(), |el, error| el.child(alert("create-error", error)))
            .child(submit)
            .when(busy && !self.resuming, |el| el.child(div().id("create-step").role(Role::Status).child(muted(tr("create_step_time")
                .replace("{passo}", &step).replace("{segundos}", &seconds.to_string())))));
        div().flex_1().min_w_0().h_full().min_h_0().pl(px(20.)).flex().flex_col().gap(px(12.))
            .child(div().id("create-form").flex_1().min_h_0().overflow_y_scroll().child(fields))
            .child(footer)
    }
}

/// Linha dos menus da tela sem sessão: o nome, a dica à direita e o visto na escolhida.
pub(super) fn menu_row(id: impl Into<ElementId>, on: bool, label: String, hint: String) -> Button { menu_row_with(id, on, label, hint, None) }

/// A mesma linha com uma segunda linha sob o nome: a cota da conta.
fn menu_row_with(id: impl Into<ElementId>, on: bool, label: String, hint: String, below: Option<AnyElement>) -> Button {
    menu_row_marked(id, on, None, label, hint, below)
}

/// A linha com a marca da etiqueta à esquerda (ícone na cor dela), como na placa das abas.
pub(crate) fn menu_row_marked(id: impl Into<ElementId>, on: bool, mark: Option<AnyElement>, label: String, hint: String, below: Option<AnyElement>) -> Button {
    popup::row(id, on).accessibility_label(label.clone()).child(div().w_full().flex().items_center().gap_2()
        .children(mark.map(|mark| div().flex_shrink_0().child(mark)))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(label))
            .children(below))
        .when(!hint.is_empty(), |el| el.child(div().flex_shrink_0().max_w(px(170.)).truncate().text_xs().text_color(theme::muted()).child(hint)))
        .when(on, |el| el.child(chrome::small_icon(IconName::Check, 16., theme::accent()))))
}

/// A busca dos menus, sem caixa, sobre o nome e a dica; `query` já vem em minúsculas.
pub(super) fn wanted(query: &str, label: &str, hint: &str) -> bool {
    query.is_empty() || label.to_lowercase().contains(query) || hint.to_lowercase().contains(query)
}

/// Pílula quieta acima e abaixo do compositor: texto apagado com ícone, a seta do menu e o realce enquanto aberto.
/// A pílula quieta sem ação: a seta só aparece em quem abre menu.
pub(crate) fn quiet_button(id: &'static str, icon: IconName, text: String, chevron: bool, cx: &App) -> Button {
    tinted_button(id, icon, text, chevron, [theme::muted(), theme::faint(), transparent_black()], cx)
}

/// A pílula quieta com as cores do texto, do ícone e do fundo.
fn tinted_button(id: &'static str, icon: IconName, text: String, chevron: bool, [ink, mark, fill]: [Hsla; 3], cx: &App) -> Button {
    Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(theme::hover()).active(theme::hover()))
        .h(px(26.)).px(px(8.)).rounded(px(6.))
        .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5))
            .child(chrome::small_icon(icon, 14., mark))
            .child(div().max_w(px(220.)).truncate().child(text))
            .when(chevron, |el| el.child(chrome::small_icon(IconName::ChevronDown, 12., mark))))
}

fn quiet_pill(menu: Menu, open: bool, icon: IconName, text: String, aria: String, disabled: bool, cx: &mut Context<NewSession>) -> Div {
    let label = format!("{aria}: {text}");
    popup::anchor(div(), menu.anchor()).child(quiet_button(menu.anchor(), icon, text, true, cx)
        .selected(open).disabled(disabled).accessibility_label(label)
        .on_click(cx.listener(move |this, _, window, cx| this.toggle_menu(menu, window, cx))))
}

/// A pílula quieta com a marca de etiqueta no lugar do ícone; `tip` diz por inteiro o que o texto curto resume.
#[allow(clippy::too_many_arguments)]
fn mark_pill(menu: Menu, open: bool, mark: AnyElement, text: String, alert: Option<String>, aria: String, tip: Option<String>, disabled: bool,
    cx: &mut Context<NewSession>) -> Div {
    let label = match &alert { Some(alert) => format!("{aria}: {text} · {alert}"), None => format!("{aria}: {text}") };
    popup::anchor(div(), menu.anchor()).child(Button::new(menu.anchor())
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
        .h(px(26.)).px(px(8.)).rounded(px(6.)).selected(open).disabled(disabled).accessibility_label(label)
        .when_some(tip, |button, tip| button.tooltip(tip))
        .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5))
            .child(mark)
            .child(div().max_w(px(320.)).truncate().child(text))
            .children(alert.map(|alert| div().flex().gap(px(4.)).flex_shrink_0()
                .child(div().text_color(theme::faint()).child("·")).child(div().text_color(theme::danger()).child(alert))))
            .child(chrome::small_icon(IconName::ChevronDown, 12., theme::faint())))
        .on_click(cx.listener(move |this, _, window, cx| this.toggle_menu(menu, window, cx))))
}

/// Ícone da etiqueta da máquina na cor dela; sem etiqueta, o monitor apagado de antes.
fn machine_mark(tag: Option<&super::tags::Tag>, id: &str, size: f32) -> AnyElement {
    let (icon, color) = machine_look(tag, id);
    chrome::small_icon(icon, size, color).into_any_element()
}

/// Ícone e cor da máquina: os da etiqueta; sem etiqueta, o notebook na cor da máquina, a mesma da barra de baixo.
fn machine_look(tag: Option<&super::tags::Tag>, id: &str) -> (IconName, Hsla) {
    let color = tag.and_then(|t| t.color.as_deref()).and_then(theme::tag_color).unwrap_or_else(|| theme::server_color(id));
    (tag.map_or(IconName::Laptop, |t| super::tags::machine_icon(&t.icon)), color)
}

/// O quadrado da máquina no menu "Rodar em": o ícone na cor dela sobre um fundo da mesma cor, apagado.
fn machine_tile(tag: Option<&super::tags::Tag>, id: &str) -> AnyElement {
    let (icon, color) = machine_look(tag, id);
    div().size(px(30.)).flex_shrink_0().rounded(px(8.)).bg(color.opacity(0.16)).flex().items_center().justify_center()
        .child(chrome::small_icon(icon, 16., color)).into_any_element()
}

/// O grupo da conta pelo prefixo do id: as do CLIProxy entram no Codex, como na pílula de conta; prefixo fora dos agentes
/// e das chaves de API (ou sem prefixo) cai num grupo só de outras contas, vazio.
fn account_group(id: &str) -> &str {
    match id.split_once(':').map_or("", |(p, _)| p) {
        "cliproxy" => "codex",
        p if p == "chave" || PROVIDERS.contains(&p) => p,
        _ => "",
    }
}

/// As contas da máquina por agente, na ordem dos agentes da tela: (agente, nomes em ordem). As chaves de API (`chave:`)
/// formam um grupo só depois dos agentes; as outras contas vêm por último.
fn account_groups(accounts: &HashMap<String, super::tags::Badge>) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (id, badge) in accounts {
        let provider = account_group(id);
        let name = badge.name.trim().to_owned();
        match groups.iter_mut().find(|(p, _)| p == provider) {
            Some((_, names)) => names.push(name),
            None => groups.push((provider.to_owned(), vec![name])),
        }
    }
    let rank = |p: &str| PROVIDERS.iter().position(|known| *known == p).unwrap_or(PROVIDERS.len() + usize::from(p.is_empty()));
    groups.sort_by_key(|g| rank(&g.0));
    for (_, names) in &mut groups { names.sort(); }
    groups
}

/// O nome do agente na dica das contas.
fn agent_title(provider: &str) -> String {
    match provider {
        "chave" => tr("agents_keys"),
        "" => tr("new_chat_machine_other_accounts"),
        p => provider_name(p).to_owned(),
    }
}

/// Ícone da etiqueta da conta na cor dela (`provider` desenha o logo do agente); sem etiqueta, o usuário apagado.
fn account_mark(badge: Option<&super::tags::Badge>, provider: &str, size: f32) -> AnyElement {
    let Some(badge) = badge else { return chrome::small_icon(IconName::CircleUser, size, theme::faint()).into_any_element() };
    let color = badge.color.as_deref().and_then(theme::tag_color).unwrap_or_else(theme::faint);
    match super::tags::account_icon(&badge.icon) {
        Some(icon) => chrome::small_icon(icon, size, color).into_any_element(),
        None => super::tags::provider_mark(provider, size, color),
    }
}

impl NewSession {
    pub(super) fn toggle_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.menu.get() != Some(menu) && !self.creating;
        // Quem abre um menu vai trocar uma escolha: o Enviar guardado não sai com ela pela metade.
        if open { self.drop_held_send(); }
        self.access_open = false;
        let leaving_account = self.menu.get() == Some(Menu::Account) && !(open && menu == Menu::Account);
        self.menu.set(open.then_some(menu));
        if leaving_account && self.leave_exhausted_account() { self.build_config_pick(window, cx); self.load_models(window, cx); }
        if open && menu == Menu::Folder { self.picker.update(cx, |picker, cx| picker.focus_search(window, cx)); }
        // No menu de branch a busca só aparece nas listas internas; quem as abre põe o foco nela.
        else if open {
            self.prepare_menu_query(window, cx);
            self.menu_query.update(cx, |input, cx| { input.set_value("", window, cx); if !matches!(menu, Menu::Branch | Menu::Mode) { input.focus(window, cx); } });
        }
        // O menu da máquina traz também onde o agente trabalha: abre com o mesmo começo do de branch.
        if open && (menu == Menu::Branch || menu == Menu::Machine && !self.no_project()) { (self.picking, self.base_open) = (false, false); self.git_opened(cx); }
        cx.notify();
    }

    /// O texto da busca dos menus de lista, já em minúsculas.
    pub(super) fn menu_filter(&self, cx: &App) -> String { self.menu_query.read(cx).value().trim().to_lowercase() }

    pub(super) fn menu_search(&self) -> Div {
        div().px(px(4.)).pb(px(4.)).child(Input::new(&self.menu_query).h(px(32.)).aria_label(tr("ctl_search"))
            .prefix(chrome::small_icon(IconName::Search, 14., theme::faint())))
    }

    pub(super) fn menu_list(id: &'static str, rows: Vec<AnyElement>) -> AnyElement {
        if rows.is_empty() {
            return div().px(px(8.)).py(px(16.)).text_size(px(12.)).text_color(theme::muted()).text_center().child(tr("ctl_no_results")).into_any_element();
        }
        div().id(id).max_h(px(260.)).overflow_y_scroll().flex().flex_col().children(rows).into_any_element()
    }

    pub(super) fn menu_failure(id: &'static str, error: String, retry: fn(&mut Self, &mut Window, &mut Context<Self>), cx: &mut Context<Self>) -> AnyElement {
        div().p(px(8.)).flex().flex_col().items_start().gap(px(6.))
            .child(alert(id, error))
            .child(Button::new(SharedString::from(format!("{id}-retry"))).outline().xsmall().label(tr("retry"))
                .on_click(cx.listener(move |this, _, window, cx| { retry(this, window, cx); cx.notify(); })))
            .into_any_element()
    }

    /// A chave desta máquina, no formato de `ServerChoice::key`.
    fn here_key(&self) -> String { super::servers::norm(&self.link.api.identity()) }

    fn current_server(&self, choice: &ServerChoice) -> bool { choice.key == self.here_key() }

    fn server_label(&self) -> String {
        self.servers.ok().and_then(|list| list.iter().find(|c| self.current_server(c))).map(|c| c.label.clone())
            .unwrap_or_else(|| self.link.api.identity().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_owned())
    }

    /// Acima do compositor, a pasta no título ("O que vamos fazer em [pasta]?") e, embaixo dele, começar sem projeto num
    /// clique; sem projeto, a linha volta para a escolha da pasta. `hint`: a tecla de "sem projeto", quando há uma.
    pub(super) fn render_top_pills(&self, hint: Option<AnyElement>, cx: &mut Context<Self>) -> Div {
        let open = self.menu.get() == Some(Menu::Folder);
        let folders_ready = self.picker.read(cx).roots_ready();
        let disabled = !folders_ready || self.creating;
        let quiet = |cx: &App| ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
            .hover(theme::hover()).active(theme::hover());
        let title = div().flex().flex_wrap().justify_center().items_center().gap(px(6.)).text_size(px(24.)).text_color(theme::text());
        let line = div().flex().justify_center().items_center().gap(px(4.)).text_size(px(12.5)).text_color(theme::faint());
        if self.no_project() {
            let choose = popup::anchor(div(), Menu::Folder.anchor()).child(Button::new(Menu::Folder.anchor()).custom(quiet(cx))
                .h(px(22.)).px(px(4.)).rounded(px(6.)).selected(open).disabled(disabled)
                .child(div().text_size(px(12.5)).child(tr("new_chat_choose_folder")))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Folder, window, cx))));
            return div().flex().flex_col().items_center().gap(px(8.)).pb(px(14.))
                .child(title.child(tr("new_chat_hero")))
                .child(line.child(tr("new_chat_no_project_line")).child("·").child(choose))
                .children(self.render_recents(cx));
        }
        let folder = self.picked.as_deref().map(basename).filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| tr("new_chat_folder"));
        let trigger = popup::anchor(div(), Menu::Folder.anchor()).child(Button::new(Menu::Folder.anchor())
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .h(px(36.)).px(px(8.)).rounded(px(8.)).selected(open).disabled(disabled)
            .accessibility_label(format!("{}: {folder}", tr("new_chat_folder")))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(24.)).font_weight(FontWeight::SEMIBOLD)
                .child(chrome::small_icon(IconName::Folder, 18., theme::muted()))
                .child(div().max_w(px(360.)).truncate().child(folder))
                .child(chrome::small_icon(IconName::ChevronDown, 16., theme::faint())))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Folder, window, cx))));
        let without = Button::new("new-chat-no-project").custom(quiet(cx)).h(px(22.)).px(px(4.)).rounded(px(6.))
            .disabled(self.creating).accessibility_label(tr("new_chat_no_project_hint"))
            .child(div().text_size(px(12.5)).child(tr("new_chat_start_without_project")))
            .on_click(cx.listener(|this, _, window, cx| this.pick(NO_PROJECT_CWD.to_owned(), window, cx)));
        div().flex().flex_col().items_center().gap(px(6.)).pb(px(14.))
            .child(title.child(tr("new_chat_hero_in")).child(trigger).child("?"))
            .child(line.child(without).children(hint.map(|key| div().font_family(theme::MONO).text_size(px(11.)).child(key))))
            .children(self.render_recents(cx))
    }

    /// O nome da pasta escolhida, para o texto de exemplo do campo da Central; sem projeto, nenhum.
    pub(in crate::app) fn folder_name(&self) -> Option<String> {
        if self.no_project() { return None; }
        self.picked.as_deref().map(basename).filter(|s| !s.is_empty()).map(str::to_owned)
    }

    /// A pasta numa pílula da linha de escolhas da Central, com o mesmo menu do título da tela sem sessão.
    pub(super) fn render_folder_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu.get() == Some(Menu::Folder);
        let folders_ready = self.picker.read(cx).roots_ready();
        let disabled = !folders_ready || self.creating;
        let folder = if self.no_project() { tr("new_chat_choose_folder") } else { self.folder_name().unwrap_or_else(|| tr("new_chat_folder")) };
        popup::anchor(div(), Menu::Folder.anchor()).child(Button::new(Menu::Folder.anchor())
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .h(px(26.)).px(px(8.)).rounded(px(6.)).selected(open).disabled(disabled)
            .accessibility_label(format!("{}: {folder}", tr("new_chat_folder")))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD)
                .child(chrome::small_icon(IconName::Folder, 14., theme::muted()))
                .child(div().max_w(px(220.)).truncate().child(folder))
                .child(chrome::small_icon(IconName::ChevronDown, 12., theme::faint())))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Folder, window, cx)))).into_any_element()
    }

    /// A branch onde o agente vai trabalhar, ao lado da pasta na Central, com o menu dela. Presa em outra pasta, fica em âmbar:
    /// é ela que segura o Enviar.
    pub(super) fn render_branch_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        // Branches que não vieram: o Git da pasta, com o erro e o tentar de novo, continua a um clique.
        let failed = self.checkout.value.as_ref().is_some_and(Result::is_err);
        let text = self.branch_label(cx).or_else(|| self.git_label().filter(|_| failed).map(|(git, _)| git)).filter(|_| !self.no_project())?;
        let held = self.holds_branch(cx);
        let colors = if held { [theme::warning_text(), theme::warning_text(), theme::warning().opacity(0.14)] }
            else { [theme::muted(), theme::faint(), transparent_black()] };
        let label = format!("{}: {text}", tr("create_checkout_branch"));
        Some(popup::anchor(div(), Menu::Branch.anchor()).child(tinted_button(Menu::Branch.anchor(), IconName::GitBranch, text, true, colors, cx)
            .selected(self.menu.get() == Some(Menu::Branch)).disabled(self.creating || self.checkout.loading).accessibility_label(label)
            .when_some(self.branch_pill_label(cx), |button, tip| button.tooltip(tip))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Branch, window, cx)))))
    }

    /// As últimas pastas usadas nesta máquina, entre o título e o compositor: um clique escolhe a pasta, como o menu dela.
    fn recent_folders(&self, cx: &App) -> Vec<String> {
        if self.baton.is_some() || self.scheduled { return Vec::new(); }
        self.picker.read(cx).recent_folders(4)
    }

    /// Há recentes a mostrar e elas cabem: o mesmo teste que decide se a linha é desenhada.
    pub(in crate::app) fn recents_drawn(&self, cx: &App) -> bool { self.recents_fit && !self.recent_folders(cx).is_empty() }

    fn render_recents(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.recents_fit || self.baton.is_some() || self.scheduled { return None; }
        let room = self.room.clone();
        // A altura da linha (que quebra em janela estreita) entra na conta de caber da tela.
        let measure = canvas(move |bounds, _, _| {
            let mut m = room.get();
            (m[2], m[4]) = (f32::from(bounds.size.height), m[3]);
            room.set(m);
        }, |_, _, _, _| {}).absolute().inset_0().into_any_element();
        self.picker.update(cx, |picker, cx| picker.render_recents(4, true, Some(measure), cx)).map(|row| row.pt(px(8.)).into_any_element())
    }

    fn no_project(&self) -> bool { self.picked.as_deref() == Some(NO_PROJECT_CWD) }

    /// O atalho de teclado: a tela nova já sem projeto.
    pub(in crate::app) fn choose_no_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.no_project() && !self.creating { self.pick(NO_PROJECT_CWD.to_owned(), window, cx); }
    }

    /// A etiqueta da máquina `key` (endereço normalizado), se o servidor dela mandou uma.
    fn machine_tag(&self, key: &str) -> Option<&super::tags::Tag> { self.tags.get(key)?.machine.as_ref() }

    /// As contas da máquina `key` sob o nome dela no menu: o logo do agente (ou o ícone da etiqueta) e o nome, até cinco.
    fn machine_accounts(&self, key: &str) -> Option<AnyElement> {
        // Um item por agente: o nome da conta quando é uma, "N contas" quando são mais. Nenhum agente some: sem espaço, os
        // nomes encolhem com "…" e, se ainda não couber, a linha quebra. A lista inteira fica na dica da linha.
        let groups = account_groups(&self.tags.get(key)?.accounts);
        if groups.is_empty() { return None; }
        Some(div().w_full().min_w_0().overflow_hidden().flex().flex_wrap().items_center().gap_x(px(10.)).gap_y(px(2.))
            .text_xs().text_color(theme::muted())
            .children(groups.into_iter().map(|(provider, names)| {
                let mark = match provider.as_str() {
                    "chave" => chrome::small_icon(IconName::KeyRound, 11., theme::muted()).into_any_element(),
                    "" => chrome::small_icon(IconName::CreditCard, 11., theme::muted()).into_any_element(),
                    p => super::tags::provider_mark(p, 11., theme::muted()),
                };
                // "N contas" e os logos nunca encolhem; só o nome de uma conta cede, guardando umas três letras e o "…".
                let single = names.len() == 1;
                let text = if single { names[0].clone() } else { tr("new_chat_machine_accounts").replace("{n}", &names.len().to_string()) };
                div().flex().items_center().gap(px(4.))
                    .map(|el| if single { el.min_w(px(46.)).flex_shrink_1() } else { el.flex_shrink_0() })
                    .child(div().flex_shrink_0().child(mark))
                    .child(if single { div().min_w(px(30.)).truncate().child(text) } else { div().whitespace_nowrap().child(text) })
            }))
            .into_any_element())
    }

    /// A dica da linha da máquina: todas as contas, uma linha por agente.
    fn accounts_tip(&self, key: &str) -> Option<String> {
        let groups = account_groups(&self.tags.get(key)?.accounts);
        (!groups.is_empty()).then(|| groups.iter().map(|(provider, names)| format!("{}: {}", agent_title(provider), names.join(", ")))
            .collect::<Vec<_>>().join("\n"))
    }

    /// Id da máquina desta tela na lista de servidores; sem a lista ainda, o endereço, que só muda a cor.
    fn machine_id(&self) -> String {
        self.servers.ok().and_then(|list| list.iter().find(|c| self.current_server(c))).map(|c| c.id.clone())
            .unwrap_or_else(|| self.link.api.identity())
    }

    /// A etiqueta da conta `id` (o id de `/api/credenciais`), lida na máquina desta tela.
    fn account_badge(&self, id: &str) -> Option<&super::tags::Badge> {
        self.tags.get(&self.here_key())?.accounts.get(id)
    }

    /// Onde o agente trabalha, curto, para a pílula de baixo; o texto completo da branch vai na dica. Sem Git, nada.
    fn place_label(&self) -> Option<String> {
        match (self.checkout.loading, self.checkout.ok()) {
            (true, _) => Some(tr("create_checkout_loading")),
            (false, Some(Some(_))) if self.new_branch || !self.branch.is_empty() => Some(tr("new_chat_place_new")),
            (false, Some(Some(_))) if self.existing.is_some() =>
                Some(tr_shared("worktree_menu_pill_existente", &[("nome", self.existing.as_deref().map(basename).unwrap_or_default())])),
            (false, Some(Some(_))) => Some(tr("new_chat_place_here")),
            _ => None,
        }
    }

    /// Abaixo do compositor, à esquerda: onde roda (a máquina e, com pasta Git, onde o agente trabalha, num menu só, como o
    /// "Run on" do t3code) e a conta; máquina e conta com a marca da etiqueta delas.
    /// `central`: dentro da caixa, onde a branch tem a própria pílula e a troca de conta pela cota é dita ao lado do nome.
    pub(super) fn render_bottom_pills(&self, central: bool, cx: &mut Context<Self>) -> Div {
        let open = self.menu.get();
        let (account, credential) = match self.provider {
            "claude" if self.proxy_accounts().is_some() => (Some((self.proxy_account().map(|a|
                if a.label.is_empty() { a.email.clone() } else { a.label.clone() }).unwrap_or_else(|| tr("create_proxy_choose_account")), tr("create_chatgpt_account"))),
                self.proxy_account().map(|a| a.credential_id.clone())),
            "claude" => (self.configs.ok().filter(|list| !list.is_empty()).map(|list| {
                let label = list.iter().find(|c| Some(&c.path) == self.config.as_ref()).map(|c| c.label.clone()).unwrap_or_else(|| tr("create_default"));
                (label, tr("create_claude_account"))
            // Sem escolha, a padrão é a conta ativa: a etiqueta dela, como na linha do menu.
            }), self.config.clone().or_else(|| self.configs.ok().and_then(|list| list.iter().find(|c| c.active)).map(|c| c.path.clone()))
                .map(|path| format!("claude:{path}"))),
            "codex" => (self.codex.ok().filter(|list| !list.is_empty()).map(|list| {
                let label = list.iter().find(|a| a.id == self.codex_account).map(|a| a.name.clone()).unwrap_or_else(|| tr("create_default"));
                (label, tr("create_codex_account"))
            }), self.codex.ok().and_then(|list| list.iter().find(|a| a.id == self.codex_account)).and_then(|a| a.credential_id.clone())),
            // Com uma conta Google só, não há o que escolher.
            "antigravity" => (self.agy.ok().filter(|list| list.len() > 1)
                .map(|_| (self.chosen_agy().map(AgyAccount::label).unwrap_or_else(|| tr("create_agy_default")), tr("create_agy_account"))),
                self.chosen_agy().map(|a| a.credential.clone())),
            _ => (None, None),
        };
        let badge = credential.as_deref().and_then(|id| self.account_badge(id)).cloned();
        // A conta forçada acima do limite mostra o uso na pílula, na cor do menu de contas.
        let forced = self.forced_window().map(|(window, pct)| format!("{window} {}%", pct.round()))
            .or_else(|| (central && self.quota_rule_applies() && self.switched_from.is_some()).then(|| tr("new_chat_account_switched")));
        // Com a oferta aceita (regra ou carga), a pílula mostra a máquina dela; a pasta continua a escolhida aqui.
        let shown = self.shown_key();
        let tag = self.machine_tag(&shown).cloned();
        let (machine, mark_id) = match self.taken_offer().and(self.choice_of(&shown)) {
            Some(choice) => (super::tags::machine_name(tag.as_ref(), &choice.label, &choice.address), choice.id.clone()),
            None => (super::tags::machine_name(tag.as_ref(), &self.server_label(), &self.link.api.identity()), self.machine_id()),
        };
        let place = if central || self.no_project() { None } else { self.place_label() };
        let text = place.map_or_else(|| machine.clone(), |place| format!("{machine} · {place}"));
        div().flex().items_center().gap(px(2.)).when(!central, |el| el.pt(px(2.)).pl(px(6.)))
            .child(mark_pill(Menu::Machine, open == Some(Menu::Machine), machine_mark(tag.as_ref(), &mark_id, 14.), text, None, tr("new_chat_where"),
                self.machine_pill_tip(cx), self.pair && self.picked.is_none(), cx))
            .children(self.render_rule_offer(cx))
            .children(account.map(|(label, aria)| {
                let label = badge.as_ref().map(|b| b.name.trim()).filter(|n| !n.is_empty()).map_or(label, str::to_owned);
                let pill = mark_pill(Menu::Account, open == Some(Menu::Account), account_mark(badge.as_ref(), self.provider, 14.), label, forced.clone(), aria, None,
                    self.configs.loading || self.codex.loading || self.agy.loading, cx);
                // A pílula só aparece com a conta adicional: é ela que a dica aponta.
                if self.provider == "antigravity" { popup::anchor(pill, crate::tour::anchors::CREATE_AGY_ACCOUNT) } else { pill }
            }))
            .children(self.render_mode_pill(open == Some(Menu::Mode), cx))
    }

    /// O motivo do balanceamento na linha da máquina sugerida, também quando ela não foi marcada porque a pessoa já mexeu.
    fn machine_reason(&self, key: &str) -> Option<String> {
        self.placement.as_ref().filter(|(suggested, _)| suggested == key).map(|(_, text)| tr("new_chat_machine_suggested").replace("{motivo}", text))
    }

    /// A dica da pílula de máquina: o motivo da sugestão, enquanto a máquina é a sugerida, e a branch.
    fn machine_pill_tip(&self, cx: &App) -> Option<String> {
        let reason = self.machine_reason(&self.here_key()).filter(|_| self.taken_offer().is_none());
        let rule = self.taken_offer().map(|offer| offer.notice(&self.machine_title(&offer.key)));
        let lines = [reason, rule, self.branch_pill_label(cx).filter(|_| !self.no_project())].into_iter().flatten().collect::<Vec<_>>();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Com ou sem terminal, só para esta conversa; antes da escolha mostra o padrão do servidor.
    fn render_mode_pill(&self, open: bool, cx: &mut Context<Self>) -> Option<Div> {
        if self.scheduled || self.target().is_some() || !has_surfaces(self.provider) { return None; }
        // Sem ser dono, o padrão do servidor não é lido: a pílula não afirma um modo que ele pode não ter.
        let inherited = self.headless_inherited();
        let text = tr(if inherited { "session_mode_server_default" } else if self.headless_on() { "create_mode_headless" } else { "create_mode_tmux" });
        let from_server = !self.headless_touched && !inherited && !self.agy_extra();
        let label = if from_server { format!("{}: {text}, {}", tr("create_mode"), tr("session_mode_server_default")) } else { format!("{}: {text}", tr("create_mode")) };
        let id = Menu::Mode.anchor();
        Some(popup::anchor(div(), id).child(quiet_button(id, IconName::SquareTerminal, text, true, cx)
            .selected(open).disabled(self.headless_locked())
            .accessibility_label(label)
            .when(from_server, |button| button.tooltip(tr("session_mode_server_default")))
            .when(self.agy_extra(), |button| button.tooltip(tr("agy_extra_headless_only")))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Mode, window, cx)))))
    }

    /// A pílula única de branch: onde o agente trabalha e, depois, a situação do Git da pasta.
    fn branch_pill_label(&self, cx: &App) -> Option<String> {
        // O resumo do Git é da pasta: a worktree que parte da remota não está atrás dela.
        let from_upstream = self.new_branch && self.checkout.ok().and_then(Option::as_ref)
            .is_some_and(|c| !c.branches.contains(&self.chosen_base()));
        match (self.branch_label(cx), self.git_label()) {
            (Some(branch), Some((_, false))) if from_upstream => Some(branch),
            (Some(branch), Some((git, false))) => Some(format!("{branch} · {git}")),
            (Some(branch), _) => Some(branch),
            (None, git) => git.map(|(git, _)| git),
        }
    }

    /// O texto da pílula de branch (e do campo no formulário): a pasta principal, a worktree escolhida ou a nova.
    fn branch_label(&self, cx: &App) -> Option<String> {
        match (self.checkout.loading, self.checkout.ok()) {
            (true, _) => Some(tr("create_checkout_loading")),
            (false, Some(Some(_))) if self.new_branch => {
                let typed = self.new_branch_name.read(cx).value().trim().to_string();
                let branch = if typed.is_empty() { tr_shared("worktree_menu_nome_sessao", &[]) } else { typed };
                Some(tr_shared("worktree_menu_pill_nova", &[("branch", &branch)]))
            }
            (false, Some(Some(_))) if !self.branch.is_empty() => Some(tr_shared("worktree_menu_pill_nova", &[("branch", &self.branch)])),
            (false, Some(Some(_))) if self.existing.is_some() =>
                Some(tr_shared("worktree_menu_pill_existente", &[("nome", self.existing.as_deref().map(basename).unwrap_or_default())])),
            (false, Some(Some(checkout))) => Some(checkout.current.clone().unwrap_or_else(|| tr("create_checkout_current"))),
            _ => None,
        }
    }

    /// O mesmo menu da pílula de branch, no formulário: o Git da pasta, onde o agente trabalha e a troca de branch.
    fn render_branch_field(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let failed = self.checkout.value.as_ref().filter(|_| !self.checkout.loading).and_then(|v| v.as_ref().err())
            .map(|e| alert("create-checkout-error", tr("create_checkout_failed").replace("{reason}", e)));
        let branch = self.branch_pill_label(cx);
        if branch.is_none() && failed.is_none() { return None; }
        let opened = self.menu.get();
        let trigger = |id: &'static str, icon: IconName, text: String, aria: String, disabled: bool| Button::new(id).outline()
            .disabled(self.creating || disabled).accessibility_label(format!("{aria}: {text}"))
            .child(div().w_full().flex().items_center().gap(px(8.))
                .child(chrome::small_icon(icon, 14., theme::faint()))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(text))
                .child(chrome::small_icon(IconName::ChevronDown, 12., theme::faint())));
        let popover = |id: &'static str, menu: Menu, width: f32, button: Button, cx: &mut Context<Self>| {
            let view = cx.entity();
            // A superfície do kit sai (fundo, sombra, margem) e entra a dos menus do compositor: vidro, não bloco opaco.
            Popover::new(id).anchor(Anchor::TopLeft).open(opened == Some(menu)).bg(transparent_black()).shadow(Vec::new()).p_0()
                .on_open_change({ let view = view.clone(); move |open, window, cx| view.update(cx, |this, cx| {
                    if (this.menu.get() == Some(menu)) != *open { this.toggle_menu(menu, window, cx); }
                }) })
                .trigger(button)
                .content(move |_, _, cx| view.update(cx, |this, cx|
                    chrome::popover(div().w(px(width)).child(this.render_menu(menu, px(480.), cx)).into_any_element(), false)))
        };
        let branch = branch.map(|text| popover("create-branch-menu", Menu::Branch, 416.,
            trigger("create-branch", IconName::GitBranch, text, tr("create_checkout_branch"), self.checkout.loading).w_full(), cx));
        Some(div().flex().flex_col().gap(px(6.)).child(label(tr("create_checkout_branch")))
            .children(branch).children(failed).into_any_element())
    }

    /// A conta da conversa fechada aberta, abaixo do compositor: Claude troca pelo menu (com a cota de cada conta), Codex só
    /// mostra a de origem (o servidor recusa outra), os demais não têm conta.
    pub(super) fn render_reopen_account(&self, provider: &str, codex_label: String, cx: &mut Context<Self>) -> Option<Div> {
        let row = div().flex().items_center().gap(px(2.)).pt(px(2.)).pl(px(6.));
        match provider {
            "claude" | "" => {
                let list = self.configs.ok().filter(|list| !list.is_empty())?;
                let chosen = self.reopen_config.clone().flatten();
                // Conta fora da lista (pasta antiga) aparece pelo nome da pasta; sem caminho é a do servidor.
                let label = list.iter().find(|c| Some(&c.path) == chosen.as_ref()).map(|c| c.label.clone())
                    .or_else(|| chosen.as_deref().map(|p| basename(p).to_owned())).unwrap_or_else(|| tr("create_default"));
                Some(row.child(quiet_pill(Menu::Account, self.menu.get() == Some(Menu::Account), IconName::CircleUser, label,
                    tr("create_claude_account"), self.configs.loading, cx)))
            }
            "codex" => Some(row.child(div().id("reopen-codex-account").h(px(26.)).px(px(8.)).flex().items_center().gap(px(6.))
                .text_size(px(12.5)).text_color(theme::muted()).aria_label(format!("{}: {codex_label}", tr("create_codex_account")))
                .child(chrome::small_icon(IconName::CircleUser, 14., theme::faint()))
                .child(div().max_w(px(220.)).truncate().child(codex_label)))),
            _ => None,
        }
    }

    /// O que impede ou explica o envio, abaixo das pílulas: a criação em voo, a falha dela, ou a leitura que faltou.
    /// O nome que a sessão da tela sem sessão vai ter (a pasta; o desempate do servidor pode somar um número) e o agente.
    pub(super) fn opening_name(&self) -> String {
        if self.no_project() { return "sessao".to_owned(); }
        self.existing.as_deref().filter(|_| !self.new_branch).or(self.picked.as_deref()).map(basename).unwrap_or_default().to_owned()
    }
    pub(super) fn provider(&self) -> &'static str { self.provider }
    /// O passo da criação em curso e os segundos desde o pedido.
    pub(super) fn progress(&self) -> (String, u64) { (self.step.clone(), self.started.map(|t| t.elapsed().as_secs()).unwrap_or(0)) }

    pub(super) fn note(&self, cx: &App) -> Option<(String, bool)> {
        if self.creating { return Some((tr("new_chat_sending"), false)); }
        fn failed<T>(remote: &Remote<T>) -> Option<&String> { remote.value.as_ref().filter(|_| !remote.loading)?.as_ref().err() }
        let claude = self.provider == "claude";
        [
            self.error.clone(),
            self.proxy_note(),
            // No aceite a pasta é opcional: falha das raízes (que se repete sozinha) vai só ao log.
            self.picker.read(cx).roots_failure().filter(|_| !self.pair).map(|e| format!("{} {e}", tr("create_roots_failed"))),
            failed(&self.providers).cloned(),
            failed(&self.configs).filter(|_| claude).cloned(),
            failed(&self.codex).filter(|_| self.provider == "codex").cloned(),
            failed(&self.agy).filter(|_| self.provider == "antigravity").cloned(),
            (self.provider == "antigravity" && !self.agy.loading && self.agy.ok().is_some() && !self.agy_ready()).then(|| self.agy_needs_login()),
            failed(&self.models).map(|e| format!("{}: {e}", tr("create_models_failed"))),
            failed(&self.checkout).map(|e| tr("create_checkout_failed").replace("{reason}", e)),
            // Na tela sem sessão quem fala da pasta que falta é o cartão "Falta pouco".
            (self.picker.read(cx).roots_empty() && !self.pair && !self.compact).then(|| tr("new_chat_no_roots")),
            (claude && !self.configs.loading && self.configs.ok().is_some_and(Vec::is_empty)).then(|| tr("new_chat_no_accounts")),
            (self.provider_ready() == Some(false)).then(|| tr("create_provider_missing").replace("{p}", self.provider)),
        ].into_iter().flatten().next().map(|text| (text, true))
    }

    /// O menu aberto, preso à pílula dele; `room` é a altura livre para a lista de pastas.
    pub(super) fn render_menu(&mut self, menu: Menu, room: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let query = self.menu_filter(cx);
        let body = match menu {
            Menu::Folder => { let full = self.pair; return self.picker.update(cx, |picker, cx| picker.render_compact(full, cx)).p_3().max_h(room).into_any_element() }
            Menu::Model => return self.render_model_menu(cx).into_any_element(),
            Menu::Mode => {
                let (codex, current, inherited, extra) = (self.provider == "codex", self.headless_on(), self.headless_inherited(), self.agy_locks_headless());
                let locked = self.headless_locked();
                let row = |id: &'static str, headless: bool, cx: &mut Context<Self>| mode_row(id, current == headless && !inherited, headless, codex)
                    .disabled(locked || (extra && !headless)).on_click(cx.listener(move |this, _, window, cx| this.choose_mode(headless, window, cx)));
                return mode_menu(row("new-chat-mode-tmux", false, cx), row("new-chat-mode-headless", true, cx), extra).into_any_element();
            }
            // O Git da pasta e as worktrees passam da altura livre em tela baixa: o menu rola dentro dela.
            Menu::Branch => return div().id("new-chat-branch-menu").max_h(room).overflow_y_scroll().p(px(popup::INSET))
                .flex().flex_col().gap(px(2.)).when(self.picking, |el| el.child(self.menu_search()))
                .child(self.render_branch_menu(&query, cx)).into_any_element(),
            // As listas internas de worktree e de branch tomam o menu inteiro, como no de branch.
            Menu::Machine if self.picking || self.git_branching() => return div().id("new-chat-where-menu").max_h(room)
                .overflow_y_scroll().p(px(popup::INSET)).flex().flex_col().gap(px(2.)).when(self.picking, |el| el.child(self.menu_search()))
                .child(self.render_branch_menu(&query, cx)).into_any_element(),
            // No aceite de par a máquina é a da caixa da Empresa: o menu traz só onde o agente trabalha.
            Menu::Machine if self.pair => return div().id("new-chat-where-menu").max_h(room).overflow_y_scroll().p(px(popup::INSET))
                .flex().flex_col().gap(px(2.)).child(self.render_branch_menu(&query, cx)).into_any_element(),
            Menu::Machine => {
                let machines = match (&self.servers.value, self.servers.ok()) {
                    _ if self.servers.loading => popup::skeleton("new-chat-machines", 2).into_any_element(),
                    (Some(Err(error)), _) => Self::menu_failure("new-chat-machines-error", error.clone(), |this, window, cx| this.load_servers(window, cx), cx),
                    (_, Some(list)) => {
                        let shown = self.shown_key();
                        let rows = list.iter().filter(|c| wanted(&query, &c.label, &c.address)).map(|choice| {
                            let current = choice.key == shown;
                            let key = choice.key.clone();
                            let tag = self.machine_tag(&choice.key);
                            let name = super::tags::machine_name(tag, &choice.label, &choice.address);
                            // Etiqueta com outro nome: o nome desta tela fica ao lado, menor, para reconhecer a máquina.
                            // A atual fica só com o visto, como no celular: o "atual" escrito tirava a largura das contas. O leitor de
                            // tela ainda ouve "atual".
                            let hint = [(name != choice.label).then(|| choice.label.clone()), choice.offline.then(|| tr("new_chat_machine_offline"))]
                                .into_iter().flatten().collect::<Vec<_>>().join(" · ");
                            let aria = [Some(name.clone()), (!hint.is_empty()).then(|| hint.clone()), current.then(|| tr("create_current"))]
                                .into_iter().flatten().collect::<Vec<_>>().join(", ");
                            let tip = [self.machine_reason(&choice.key), self.accounts_tip(&choice.key)].into_iter().flatten().collect::<Vec<_>>();
                            let tip = (!tip.is_empty()).then(|| tip.join("\n"));
                            menu_row_marked(SharedString::from(format!("new-chat-machine-{}", choice.key)), current,
                                Some(machine_tile(tag, &choice.id)), name, hint, self.machine_accounts(&choice.key))
                                .accessibility_label(aria)
                                .when_some(tip, |row, tip| row.tooltip(tip))
                                .when(!current, |row| row.on_click(cx.listener(move |this, _, window, cx| this.pick_machine(key.clone(), window, cx))))
                                .into_any_element()
                        }).collect();
                        Self::menu_list("new-chat-machine-list", rows)
                    }
                    _ => div().into_any_element(),
                };
                let place = (!self.no_project() && self.branch_pill_label(cx).is_some()).then(|| self.render_branch_menu(&query, cx));
                return div().id("new-chat-where-menu").max_h(room).overflow_y_scroll().p(px(popup::INSET))
                    .flex().flex_col().gap(px(2.))
                    .child(popup::title(tr("new_chat_run_on"), None))
                    .child(self.menu_search())
                    .child(machines)
                    .when_some(place, |el, place| el.child(popup::separator()).child(place))
                    .into_any_element();
            }
            Menu::Account if self.reopen_config.is_some() => {
                let chosen = self.reopen_config.clone().flatten();
                // `config_dir` nulo no resume = a conta dona da conversa, que aqui é a do servidor.
                let default = self.reopen_default.then(|| menu_row(SharedString::from("reopen-account-default"), chosen.is_none(),
                    tr("create_default"), String::new())
                    .on_click(cx.listener(|this, _, _, cx| { this.menu.set(None); this.reopen_config = Some(None); cx.notify(); }))
                    .into_any_element()).filter(|_| wanted(&query, &tr("create_default"), ""));
                let rows = default.into_iter().chain(self.accounts().filter(|c| wanted(&query, &c.label, "")).map(|c| {
                    let path = c.path.clone();
                    let quota = self.quota_line(format!("reopen-account-quota-{path}"), &format!("claude:{path}"));
                    menu_row_with(SharedString::from(format!("reopen-account-{path}")), chosen.as_ref() == Some(&c.path), c.label.clone(),
                        if c.active { tr("create_current") } else { String::new() }, quota)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu.set(None);
                            this.reopen_config = Some(Some(path.clone()));
                            cx.notify();
                        }))
                        .into_any_element()
                })).collect();
                Self::menu_list("reopen-account-list", rows)
            }
            Menu::Account if self.proxy_accounts().is_some() => {
                let rows = self.proxy_accounts().unwrap_or_default().iter().filter(|a| wanted(&query, &a.label, &a.email)).map(|account| {
                    let id = account.account.clone();
                    let quota = self.quota_line(format!("new-chat-engine-quota-{id}"), &account.credential_id);
                    let mark = account_mark(self.account_badge(&account.credential_id), "codex", 14.);
                    menu_row_marked(SharedString::from(format!("new-chat-engine-account-{id}")), id == self.engine_account, Some(mark),
                        if account.label.is_empty() { account.email.clone() } else { account.label.clone() }, account.email.clone(), quota)
                        .disabled(self.creating || self.engines.loading)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.creating { return; }
                            this.menu.set(None);
                            if this.engine_account != id {
                                this.engine_account = id.clone();
                                this.build_engine_account_pick(window, cx);
                                this.load_models(window, cx);
                            }
                            cx.notify();
                        })).into_any_element()
                }).collect();
                div().when_some(self.proxy_note(), |el, note| el.child(alert("new-chat-proxy-error", note)))
                    .child(Self::menu_list("new-chat-engine-accounts", rows)).into_any_element()
            }
            Menu::Account if self.provider == "antigravity" => {
                let rows = self.agy.ok().into_iter().flatten().filter(|a| wanted(&query, &a.label(), &a.hint())).map(|account| {
                    let id = account.id.clone();
                    let mark = account_mark(self.account_badge(&account.credential), "antigravity", 14.);
                    menu_row_marked(SharedString::from(format!("new-chat-agy-{id}")), id == self.agy_route(), Some(mark), account.label(), account.hint(), None)
                        .disabled(self.creating)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.menu.set(None);
                            this.choose_agy_account(id.clone(), window, cx);
                            cx.notify();
                        }))
                        .into_any_element()
                }).collect();
                Self::menu_list("new-chat-agy-list", rows)
            }
            Menu::Account if self.provider == "codex" => {
                let rows = self.codex.ok().into_iter().flatten().filter(|a| wanted(&query, &a.name, &a.hint())).map(|account| {
                    let id = account.id.clone();
                    let quota = account.credential_id.as_deref().and_then(|c| self.quota_line(format!("new-chat-codex-quota-{id}"), c));
                    let mark = account_mark(account.credential_id.as_deref().and_then(|c| self.account_badge(c)), "codex", 14.);
                    menu_row_marked(SharedString::from(format!("new-chat-codex-{id}")), account.id == self.codex_account, Some(mark),
                        account.name.clone(), account.hint(), quota)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.menu.set(None);
                            this.wish = None;
                            this.codex_touched = true;
                            if this.codex_account != id { this.codex_account = id.clone(); this.load_models(window, cx); }
                            cx.notify();
                        }))
                        .into_any_element()
                }).collect();
                Self::menu_list("new-chat-account-list", rows)
            }
            Menu::Account => {
                let rows = self.accounts().filter(|c| wanted(&query, &c.label, "")).map(|c| {
                        let path = c.path.clone();
                        let quota = self.quota_line(format!("new-chat-account-quota-{path}"), &format!("claude:{path}"));
                        let on = Some(&c.path) == self.config.as_ref();
                        let mark = account_mark(self.account_badge(&format!("claude:{path}")), "claude", 14.);
                        menu_row_marked(SharedString::from(format!("new-chat-account-{path}")), on, Some(mark), c.label.clone(),
                            if c.active { tr("create_current") } else { String::new() }, quota)
                            .disabled(!on && self.account_exhausted(&c.path))
                            .accessibility_label(Some(self.config_hint(c)).filter(|h| !h.is_empty())
                                .map_or_else(|| c.label.clone(), |hint| format!("{}, {hint}", c.label)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.menu.set(None);
                                (this.model_choice_touched, this.account_touched) = (true, true);
                                // A mesma conta mantém o "abrir nela mesmo assim"; outra passa pela regra dos 95%.
                                if this.config.as_ref() != Some(&path) { this.pick_account(path.clone(), window, cx); }
                                cx.notify();
                            }))
                            .into_any_element()
                    }).collect();
                Self::menu_list("new-chat-account-list", rows)
            }
        };
        // A troca de conta por cota cheia, com a volta, dita onde a conta se escolhe.
        let note = (menu == Menu::Account && self.reopen_config.is_none()).then(|| self.render_account_note(cx)).flatten();
        div().p(px(popup::INSET)).flex().flex_col().gap(px(2.)).children(note.map(|note| note.px(px(8.)).py(px(6.))))
            .child(self.menu_search()).child(body).into_any_element()
    }

    /// O menu único da pílula de branch: no topo o Git da pasta (situação, Fetch, Pull), no meio onde o agente trabalha
    /// (direto na pasta, numa worktree nova ou numa que já existe) e no fim a troca e criação da branch da pasta; a lista
    /// das worktrees e a troca de branch abrem como telas internas.
    fn render_branch_menu(&self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        // Sem a leitura das branches, o Git da pasta (com o erro dele) continua alcançável.
        let Some(Some(checkout)) = self.checkout.ok() else { return div().children(self.render_git_head(cx)).into_any_element() };
        if self.picking { return self.render_existing_menu(query, cx); }
        if self.git_branching() { return self.render_git_branches(cx); }
        let git_head = (!self.scheduled).then(|| self.render_git_head(cx)).flatten();
        let git_entry = (!self.scheduled).then(|| self.render_git_branch_entry(cx)).flatten();
        let current = checkout.current.clone().unwrap_or_else(|| tr("create_checkout_current"));
        // Worktree nova: de uma branch nova (`new_branch`) ou de uma que já existe (`branch`).
        let fresh = self.new_branch || !self.branch.is_empty();
        let chosen = self.existing.as_deref().filter(|_| !self.new_branch);
        let below = |text: String| Some(div().truncate().text_xs().text_color(theme::muted()).child(text).into_any_element());
        let folder = self.picked.as_deref().map(basename).unwrap_or_default().to_owned();
        let option_icon = |icon: IconName| Some(chrome::small_icon(icon, 15., theme::muted()).into_any_element());
        let here = menu_row_marked("new-chat-branch-main", !fresh && chosen.is_none(), option_icon(IconName::Folder), tr_shared("worktree_menu_pasta", &[]), String::new(),
                below(tr_shared("worktree_menu_pasta_dica", &[("pasta", &folder), ("branch", &current)])))
            .disabled(self.creating)
            .on_click(cx.listener(|this, _, _, cx| {
                if this.creating { return; }
                (this.new_branch, this.existing) = (false, None);
                this.branch.clear();
                this.menu.set(None);
                cx.notify();
            }));
        // O menu fica aberto: de onde parte, o nome e a pasta da worktree nova aparecem logo abaixo.
        let new = menu_row_marked("new-chat-branch-new", fresh, option_icon(IconName::Plus), tr_shared(if self.scheduled { "scheduled_worktree" } else { "worktree_menu_nova" }, &[]), String::new(),
                below(tr_shared("worktree_menu_nova_dica", &[])))
            .disabled(self.creating)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.creating { return; }
                if this.new_branch || !this.branch.is_empty() { return; }
                this.existing = None;
                // O campo guarda o que foi digitado antes de trocar de opção: vale de novo a mesma regra.
                let typed = this.new_branch_name.read(cx).value().trim().to_owned();
                this.apply_typed_branch(typed);
                if !this.scheduled { this.new_branch_name.update(cx, |input, cx| input.focus(window, cx)); }
                cx.notify();
            }));
        let summary = match self.worktrees.ok() {
            _ if self.worktrees.loading => tr("create_checkout_loading"),
            None => self.worktrees.value.as_ref().and_then(|v| v.as_ref().err()).cloned().unwrap_or_default(),
            Some(_) if chosen.is_some() => chosen.map(basename).unwrap_or_default().to_owned(),
            Some(list) if list.is_empty() => tr_shared("worktree_menu_nenhuma", &[]),
            Some(list) => {
                let total = if list.len() == 1 { tr_shared("worktree_menu_uma", &[]) }
                    else { tr_shared("worktree_menu_n", &[("n", &list.len().to_string())]) };
                match list.iter().filter(|w| !w.sessions.is_empty()).count() {
                    0 => total,
                    busy => format!("{total} · {}", tr_shared("worktree_menu_n_em_uso", &[("n", &busy.to_string())])),
                }
            }
        };
        let existing = popup::row("new-chat-branch-existing", chosen.is_some()).accessibility_label(tr_shared("worktree_menu_existente", &[]))
            .disabled(self.creating)
            .child(div().w_full().flex().items_center().gap_2()
                .child(div().flex_shrink_0().child(chrome::small_icon(IconName::Copy, 15., theme::muted())))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(tr_shared("worktree_menu_existente", &[])))
                    .when(!summary.is_empty(), |el| el.child(div().truncate().text_xs().text_color(theme::muted()).child(summary))))
                .when(chosen.is_some(), |el| el.child(chrome::small_icon(IconName::Check, 16., theme::accent())))
                .child(chrome::small_icon(IconName::ChevronRight, 14., theme::faint())))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.creating { return; }
                this.picking = true;
                this.menu_query.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }));
        let has_git = git_head.is_some();
        div().flex().flex_col().gap(px(2.))
            .children(git_head).when(has_git, |el| el.child(popup::separator()))
            .child(popup::title(tr_shared("worktree_menu_titulo", &[]), None))
            .child(here)
            .child(new)
            .children(fresh.then(|| self.render_new_worktree_fields(checkout, cx)))
            .child(existing)
            .children(self.occupied_notice())
            .when(git_entry.is_some(), |el| el.child(popup::separator()))
            .children(git_entry)
            .into_any_element()
    }

    /// De onde a worktree nova parte, a branch dela e a pasta onde vai nascer.
    fn render_new_worktree_fields(&self, checkout: &Checkout, cx: &mut Context<Self>) -> AnyElement {
        let label = worktree_field_label;
        let line = || div().flex().items_center().gap_3();
        let chosen = self.chosen_base();
        let bases: Vec<AnyElement> = if !(self.new_branch && self.base_open) { Vec::new() } else {
            base_choices(checkout).into_iter().map(|(b, behind)| {
                let base = b.clone();
                base_row(SharedString::from(format!("new-chat-base-{b}")), chosen == b, b, behind)
                    .on_click(cx.listener(move |this, _, _, cx| { this.base = base.clone(); this.base_open = false; cx.notify(); }))
                    .into_any_element()
            }).collect()
        };
        let left_out = commits_left_out(checkout, &chosen).filter(|_| self.new_branch)
            .map(|(branch, ahead)| tr_shared("worktree_menu_commits_left_out",&[("branch", branch), ("n", &ahead.to_string())]));
        let typed = self.new_branch_name.read(cx).value().trim().to_string();
        // Branch que já existe (escrita no nome): a worktree abre nela; a base não vale para ela.
        let notice = if !self.branch.is_empty() {
            let remote = checkout.remotes.contains(&self.branch).then(|| tr_shared("worktree_nova_so_remoto", &[]));
            Some(tr_shared("worktree_menu_ja_existe", &[("branch", &self.branch)]) + &remote.map(|r| format!(" ({r})")).unwrap_or_default())
        } else {
            let wanted = self.wanted_branch(cx);
            if wanted.is_empty() { None }
            else if checkout.current.as_deref() == Some(wanted.as_str()) {
                Some(tr_shared("worktree_menu_ja_aberta", &[("branch", &wanted), ("pasta", self.picked.as_deref().map(basename).unwrap_or_default())]))
            } else {
                checkout.elsewhere.get(&wanted).map(|at| tr_shared("worktree_menu_ja_aberta", &[("branch", &wanted), ("pasta", basename(&at.path))]))
            }
        };
        let folder = checkout.worktree_parent.as_ref().map(|parent| {
            let sep = if parent.contains('\\') && !parent.contains('/') { '\\' } else { '/' };
            // O nome da pasta é o da branch passado pelo `sanitize`, como na abertura da sessão no servidor.
            let stem = if typed.is_empty() { tr_shared("worktree_menu_nome_sessao", &[]) }
                else { Some(sanitize(&typed)).filter(|s| !s.is_empty()).unwrap_or_else(|| "worktree".into()) };
            format!("{}{sep}{stem}", parent.trim_end_matches(['/', '\\']))
        });
        // Recuo igual ao texto das opções (o da linha do popover), para o quadro ficar sob a opção que o abriu.
        div().mx(px(8.)).mt(px(2.)).mb(px(6.)).p(px(12.)).rounded(px(8.)).border_1().border_color(theme::border())
            .flex().flex_col().gap(px(10.))
            .child(line().child(label("worktree_menu_parte_de")).child(div().flex_1().min_w_0().child(base_button("new-chat-branch-base", chosen)
                .disabled(!self.new_branch || self.creating)
                .on_click(cx.listener(|this, _, _, cx| { this.base_open = !this.base_open; cx.notify(); })))))
            .when(!bases.is_empty(), |el| el.child(Self::menu_list("new-chat-base-list", bases)))
            .children(left_out.map(worktree_warning))
            .when(!self.scheduled, |el| el.child(line().child(label("worktree_menu_branch"))
                .child(div().flex_1().min_w_0().child(Input::new(&self.new_branch_name).small().aria_label(tr_shared("worktree_nome_branch", &[]))))))
            .children(notice.filter(|_| !self.scheduled).map(worktree_warning))
            .children(folder.map(|path| line().child(label("worktree_menu_pasta_destino"))
                .child(div().flex_1().min_w_0().text_xs().text_color(theme::muted()).whitespace_normal().child(path))))
            .when(checkout.dirty, |el| el.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("create_checkout_dirty"))))
            .into_any_element()
    }

    /// O submenu das worktrees que já existem: as em uso primeiro e as de subagente agrupadas no fim.
    fn render_existing_menu(&self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        use super::worktrees::{age_days, is_agent, stale_days, title};
        let now = super::side::now_seconds();
        let row = |w: &super::worktrees::WorktreeStatus, cx: &mut Context<Self>| {
            let on = !self.new_branch && self.existing.as_deref() == Some(w.path.as_str());
            let stale = stale_days(w, now);
            let hint = match (w.sessions.first(), stale, age_days(w, now)) {
                (Some(name), _, _) => tr_shared("worktree_menu_em_uso", &[("nome", name)]),
                (None, Some(d), _) => tr_shared("worktree_parada_dias", &[("n", &d.to_string())]),
                (None, None, Some(d)) if d > 0 => tr_shared("worktree_dias_atras", &[("n", &d.to_string())]),
                _ => String::new(),
            };
            let color = if !w.sessions.is_empty() { theme::accent() } else if stale.is_some() { theme::warning_text() } else { theme::faint() };
            let (path, busy) = (w.path.clone(), !w.sessions.is_empty());
            popup::row(SharedString::from(format!("new-chat-worktree-{}", w.path)), on).accessibility_label(title(w)).disabled(self.creating)
                .child(div().w_full().flex().items_center().gap_2()
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color))
                    .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(title(w)))
                    .when(!hint.is_empty(), |el| el.child(div().flex_shrink_0().max_w(px(170.)).truncate().text_xs().text_color(theme::muted()).child(hint)))
                    .when(on, |el| el.child(chrome::small_icon(IconName::Check, 16., theme::accent()))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.creating { return; }
                    (this.new_branch, this.existing) = (false, Some(path.clone()));
                    this.branch.clear();
                    // Ocupada, o menu fica aberto para o aviso de que outra sessão já trabalha nela.
                    if !busy { this.picking = false; this.menu.set(None); }
                    cx.notify();
                }))
                .into_any_element()
        };
        let body = match (&self.worktrees.value, self.worktrees.ok()) {
            _ if self.worktrees.loading => popup::skeleton("new-chat-worktrees", 2).into_any_element(),
            (Some(Err(error)), _) => Self::menu_failure("new-chat-worktrees-error", error.clone(),
                |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| this.load_folder_worktrees(cx), cx),
            (_, Some(list)) => {
                let found: Vec<_> = list.iter().filter(|w| wanted(query, &title(w), w.branch.as_deref().unwrap_or(""))).collect();
                let (agents, mut mine): (Vec<_>, Vec<_>) = found.into_iter().partition(|w| is_agent(w));
                mine.sort_by_key(|w| w.sessions.is_empty());
                let mut rows: Vec<AnyElement> = mine.into_iter().map(|w| row(w, cx)).collect();
                // Com busca, as de subagente que casam aparecem soltas: a busca acha qualquer uma.
                if !query.is_empty() { rows.extend(agents.into_iter().map(|w| row(w, cx))); }
                else if !agents.is_empty() {
                    rows.push(popup::row("new-chat-worktree-agents", false).accessibility_label(tr_shared("worktree_subagentes", &[]))
                        .child(div().w_full().flex().items_center().gap_2()
                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(theme::muted()).child(tr_shared("worktree_subagentes", &[])))
                            .child(div().text_xs().text_color(theme::muted()).child(agents.len().to_string()))
                            .child(chrome::small_icon(if self.agents_open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint())))
                        .on_click(cx.listener(|this, _, _, cx| { this.agents_open = !this.agents_open; cx.notify(); }))
                        .into_any_element());
                    if self.agents_open { rows.extend(agents.into_iter().map(|w| row(w, cx))); }
                }
                Self::menu_list("new-chat-worktree-list", rows)
            }
            _ => div().into_any_element(),
        };
        let back = popup::row("new-chat-existing-back", false).accessibility_label(tr("costs_back"))
            .child(div().w_full().flex().items_center().gap_2()
                .child(chrome::small_icon(IconName::ChevronLeft, 14., theme::faint()))
                .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(tr_shared("worktree_menu_existentes", &[]))))
            .on_click(cx.listener(|this, _, _, cx| { this.picking = false; cx.notify(); }));
        div().child(back).child(body).children(self.occupied_notice()).into_any_element()
    }

    /// Na worktree nova, o nome de uma branch que já existe (e não está aberta em nenhuma pasta) abre a worktree nela;
    /// qualquer outro nome é branch nova.
    fn apply_typed_branch(&mut self, typed: String) {
        let known = self.checkout.ok().and_then(Option::as_ref).is_some_and(|c| c.current.as_deref() != Some(typed.as_str())
            && !c.elsewhere.contains_key(&typed) && c.branches.iter().chain(&c.remotes).any(|b| *b == typed));
        (self.new_branch, self.branch) = if known { (false, typed) } else { (true, String::new()) };
    }

    /// Branch nova com o nome de uma que já está aberta (nesta pasta ou em outra): o servidor recusaria, o menu já avisa.
    fn typed_branch_taken(&self, cx: &App) -> bool {
        let Some(checkout) = self.checkout.ok().and_then(Option::as_ref).filter(|_| self.new_branch) else { return false };
        let wanted = self.wanted_branch(cx);
        !wanted.is_empty() && (checkout.current.as_deref() == Some(wanted.as_str()) || checkout.elsewhere.contains_key(&wanted))
    }

    fn branch_names(&self) -> HashSet<String> { self.checkout.ok().and_then(Option::as_ref).map(branch_names).unwrap_or_default() }

    /// O nome da branch nova como a criação o manda: o digitado, ou em branco o nome da sessão (a pasta no compacto).
    fn wanted_branch(&self, cx: &App) -> String {
        let typed = self.new_branch_name.read(cx).value().trim().to_owned();
        if !typed.is_empty() { return typed; }
        // No aceite de par a branch automática é a do nome do aceite, a mesma que o pedido leva.
        if self.pair { return branch_from_name(&self.pair_name); }
        // No compacto a criação usa o nome único da sessão, que também pula as branches que já existem: a mesma regra aqui.
        if self.compact {
            let mut taken: HashSet<String> = self.sessions.ok().into_iter().flatten().map(|s| s.name.clone()).collect();
            taken.extend(self.branch_names());
            unique_name(self.picked.as_deref().map(basename).unwrap_or_default(), &taken)
        } else { branch_from_name(self.name.read(cx).value().trim()) }
    }

    /// Aviso de que a worktree escolhida já tem outra sessão trabalhando nela.
    fn occupied_notice(&self) -> Option<Div> {
        let name = self.existing.as_ref().filter(|_| !self.new_branch)
            .and_then(|p| self.worktrees.ok()?.iter().find(|w| &w.path == p)?.sessions.first().cloned())?;
        Some(div().px(px(8.)).py(px(4.)).text_xs().text_color(theme::warning_text()).whitespace_normal()
            .child(tr_shared("worktree_menu_ocupada", &[("nome", &name)])))
    }

}

impl NewSession {
    fn choose_ticket_repository(&mut self,cx: &mut Context<Self>) {
        if self.creating {return;}
        let Some(cwd)=self.picked.clone() else {return;};
        self.creating=true;
        let (tx,connection,server,dialog)=(self.link.tx.clone(),self.link.connection,self.link.api.identity(),cx.entity_id());
        self.link.runtime.spawn(async move {
            let _=tx.send(Envelope {connection,selection:None,payload:Payload::Tickets(super::mission::Reply {server,dialog,cwd})}).await;
        });
    }
}

impl NewSession {
    /// Worktree que já existe: a sessão nasce dentro dela, sem pedir worktree nova.
    fn session_cwd(&self, picked: String) -> String { self.existing.clone().filter(|_| !self.new_branch).unwrap_or(picked) }

    /// A branch que a abertura pede: na worktree nova, o nome digitado ou o da sessão; senão, a escolhida.
    fn requested_branch(&self, name: &str, cx: &App) -> String {
        let typed = self.new_branch_name.read(cx).value().trim().to_owned();
        if !self.new_branch { self.branch.clone() } else if typed.is_empty() { branch_from_name(name) } else { typed }
    }

    /// O nome digitado no aceite de par: a branch automática da worktree nova sai dele.
    pub(in crate::app) fn set_pair_name(&mut self, name: String, cx: &mut Context<Self>) {
        if self.pair_name != name { self.pair_name = name; cx.notify(); }
    }

    /// O pedido de abertura que vai no `new_session` do aceite: o mesmo da nova conversa, sem `cwd` quando não há pasta.
    pub(in crate::app) fn pair_body(&self, name: &str, cx: &App) -> Value {
        let cwd = self.picked.clone().filter(|p| p != NO_PROJECT_CWD).map(|picked| self.session_cwd(picked));
        let wanted = if cwd.is_some() { self.requested_branch(name, cx) } else { String::new() };
        let mut body = self.open_body(name, cwd.as_deref().unwrap_or_default(), &wanted, cx);
        if cwd.is_none() && let Some(obj) = body.as_object_mut() { obj.remove("cwd"); }
        // Como na criação: o agente escolhido vira o padrão da próxima conversa.
        if self.provider_touched || self.providers.ok().is_some() { body["remember_provider"] = json!(true); }
        body
    }

    /// Abre um menu das escolhas do aceite de fora (a prévia de debug do diálogo).
    #[cfg(debug_assertions)]
    pub(in crate::app) fn show_pair_menu(&mut self, menu: Menu, cx: &mut Context<Self>) { self.menu.set(Some(menu)); cx.notify(); }

    /// O aceite em voo trava as escolhas, como a criação.
    pub(in crate::app) fn set_pair_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.creating = busy;
        if busy { self.menu.set(None); }
        cx.notify();
    }

    fn clear_folder(&mut self, cx: &mut Context<Self>) {
        if self.creating { return; }
        (self.picked, self.existing, self.branch, self.new_branch) = (None, None, String::new(), false);
        self.menu.set(None);
        self.reset_git();
        self.picker.update(cx, |picker, cx| picker.clear_pick(cx));
        cx.notify();
    }

    /// As escolhas da nova sessão dentro do diálogo do aceite: a pasta (recentes e o seletor da nova conversa, aberto logo
    /// abaixo do campo) e as mesmas pílulas de agente, conta e modo. Num diálogo modal os menus não flutuam: abrem embaixo.
    pub(in crate::app) fn render_pair_choices(&mut self, cx: &mut Context<Self>) -> Div {
        let open = self.menu.get();
        let room = px(340.);
        let section = |text: String| div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text);
        let boxed = |menu: AnyElement| div().id("pair-new-menu").max_h(room + px(24.)).overflow_y_scroll().rounded(px(12.))
            .border_1().border_color(theme::border()).bg(theme::elevated()).child(menu);
        let folder = self.picked.as_deref().filter(|p| *p != NO_PROJECT_CWD).map(basename).filter(|n| !n.is_empty()).map(str::to_owned);
        let folder_open = open == Some(Menu::Folder);
        let ready = self.picker.read(cx).roots_ready();
        let field = div().w_full().flex().items_center().gap(px(4.))
            .child(Button::new("pair-new-folder").outline().small().flex_1().justify_start().selected(folder_open).disabled(!ready || self.creating)
                .accessibility_label(format!("{}: {}", tr_shared("company_inbox_new_folder", &[]),
                    folder.clone().unwrap_or_else(|| tr_shared("company_inbox_new_no_folder", &[]))))
                .child(div().w_full().flex().items_center().gap(px(8.))
                    .child(chrome::small_icon(if folder.is_some() { IconName::FolderOpen } else { IconName::Folder }, 14., theme::accent()))
                    .child(div().flex_1().min_w_0().truncate().text_left().font_weight(FontWeight::SEMIBOLD)
                        .child(folder.clone().unwrap_or_else(|| tr_shared("company_inbox_new_no_folder", &[]))))
                    .child(chrome::small_icon(if folder_open { IconName::ChevronUp } else { IconName::ChevronDown }, 12., theme::faint())))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Folder, window, cx))))
            .when(folder.is_some(), |el| el.child(Button::new("pair-new-folder-clear").ghost().small().icon(IconName::Close)
                .disabled(self.creating).accessibility_label(tr_shared("company_inbox_new_clear_folder", &[]))
                .on_click(cx.listener(|this, _, _, cx| this.clear_folder(cx)))));
        let recents = self.picker.update(cx, |picker, cx| picker.render_recents(4, false, None, cx));
        // Sem raízes o campo fica desligado: o motivo aparece embaixo dele, discreto, porque a pasta é opcional.
        let roots_reason = {
            let picker = self.picker.read(cx);
            picker.roots_failure().map(|e| format!("{} {e}", tr("create_roots_failed")))
                .or_else(|| picker.roots_empty().then(|| tr("new_chat_no_roots")))
        };
        let other_menu = open.filter(|m| *m != Menu::Folder).map(|menu| boxed(self.render_menu(menu, room, cx)));
        let folder_menu = folder_open.then(|| boxed(self.render_menu(Menu::Folder, room, cx)));
        div().flex().flex_col().gap(px(8.))
            .child(section(tr_shared("company_inbox_new_folder", &[])))
            .children(recents)
            .child(field)
            .children(roots_reason.map(|text| div().id("pair-new-roots").role(Role::Status).text_sm().text_color(theme::muted()).whitespace_normal().child(text)))
            .children(folder_menu)
            .child(section(tr_shared("company_inbox_new_how", &[])))
            .child(div().flex().flex_wrap().items_center().gap(px(4.))
                .child(self.render_model_pill(cx))
                .child(self.render_bottom_pills(false, cx)))
            .children(other_menu)
            .children(self.note(cx).filter(|_| !self.creating).map(|(text, warning)| div().id("pair-new-note")
                .role(if warning { Role::Alert } else { Role::Status }).text_sm().whitespace_normal()
                .text_color(if warning { theme::warning() } else { theme::muted() }).child(text)))
    }
}

impl Render for NewSession {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_transfer() { return self.render_transfer(window, cx); }
        // A tela sem sessão é desenhada pelo `Hangar` (`render_new_chat`), em volta do compositor dele.
        if self.compact { return div(); }
        let height = body_height(window.viewport_size().height);
        if matches!(self.purpose,SessionDialogPurpose::Tickets) {
            return self.dialog_drag(div().h(height).w_full().flex().flex_col().gap(px(12.))
                .child(self.render_left(cx).w_full().flex_1().min_h_0())
                .child(div().text_sm().text_color(theme::muted()).whitespace_normal()
                    .child(self.picked.clone().unwrap_or_else(||tr("mission_repository_hint"))))
                .child(Button::new("tickets-repository-save").primary().label(tr("mission_repository_save")).disabled(self.picked.is_none() || self.creating)
                    .on_click(cx.listener(|this,_,_,cx|this.choose_ticket_repository(cx)))), cx);
        }
        let right = match self.picked.clone() {
            _ if self.customizations.is_open() => self.render_customizations(cx),
            Some(path) => self.render_form(&path, cx),
            None => div().flex_1().min_w_0().h_full().pl(px(20.)).flex().flex_col().items_center().justify_center().gap(px(6.))
                .child(div().size(px(88.)).mb(px(12.)).rounded_full().bg(theme::hover()).flex().items_center().justify_center()
                    .child(div().size(px(60.)).rounded_full().bg(theme::accent_dim()).border_1().border_color(theme::accent_focus())
                        .flex().items_center().justify_center().child(chrome::small_icon(IconName::FolderOpen, 26., theme::accent()))))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("create_empty_title")))
                .child(div().max_w(px(320.)).text_center().text_sm().text_color(theme::muted()).whitespace_normal().child(tr(if self.scheduled {"mission_folder_hint"} else {"create_empty_sub"}))),
        };
        self.dialog_drag(div().h(height).w_full().flex().child(self.render_left(cx)).child(right), cx)
    }
}

impl NewSession {
    /// O título arrasta o diálogo. O deslocamento guardado é só o que cabe na janela: excesso faria o arrasto seguinte
    /// começar parado na borda, desfazendo a sobra.
    fn dialog_drag(&self, body: Div, cx: &mut Context<Self>) -> Div {
        body.on_drag_move(cx.listener(|this, event: &DragMoveEvent<DialogDrag>, window, cx| {
            use gpui_kit::component::ActiveTheme;
            let Some((start, base)) = this.drag_start else { return };
            let view = window.viewport_size();
            let tickets = matches!(this.purpose, SessionDialogPurpose::Tickets);
            // O preenchimento de 20 e a borda do `popup::dialog` e, nos seletores de agendado e Tickets, a linha do título.
            let chrome = px(if this.scheduled { 42. + 44. } else { 42. });
            // O kit mantém o diálogo a essa distância das bordas: o que passar dela não move nada.
            let margin = cx.theme().spacing_tokens().lg;
            let room = point(((view.width - dialog_width(view.width, tickets)) / 2. - margin).max(px(0.)),
                ((view.height - body_height(view.height) - chrome) / 2. - margin).max(px(0.)));
            let moved = base + (event.event.position - start);
            this.offset = point(moved.x.max(-room.x).min(room.x), moved.y.max(-room.y).min(room.y));
            // A posição é do diálogo, desenhado pela raiz da janela: só ela redesenhando o move.
            window.refresh();
        }))
    }
}

/// A largura do diálogo da Nova sessão e dos seletores de pasta que o reaproveitam.
fn dialog_width(view: Pixels, tickets: bool) -> Pixels { (view * 0.94).min(px(if tickets { 760. } else { 1320. })) }

/// A altura do corpo: o resto da janela abaixo do topo, até a altura do web.
fn body_height(view: Pixels) -> Pixels { (view - px(DIALOG_TOP + 16. + 40.)).min(px(760.)).max(px(320.)) }

/// O arrasto do diálogo pelo título; não desenha nada sob o ponteiro, quem anda é o próprio diálogo.
#[derive(Clone)]
struct DialogDrag;

impl Render for DialogDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { Empty }
}

/// O primeiro nome livre a partir de `branch`: `fix/cep` ocupada vira `fix/cep-2`.
fn free_branch(taken: &HashSet<String>, branch: &str) -> String {
    (2..).map(|n| format!("{branch}-{n}")).find(|name| !taken.contains(name)).unwrap_or_default()
}

/// Toda branch que a cópia nova não pode criar: as locais, as remotas e as abertas em outra worktree.
fn branch_names(checkout: &Checkout) -> HashSet<String> {
    checkout.current.iter().chain(&checkout.branches).chain(&checkout.remotes).chain(checkout.elsewhere.keys()).cloned().collect()
}

/// O que segura o Enviar da tela sem sessão, com o que cada caso precisa para o aviso e para o botão que resolve.
enum Block {
    /// O Enviar já foi dado e sai sozinho quando as leituras terminarem.
    Queued,
    /// A branch da cópia nova já está aberta em `folder`; `here`: é a própria pasta escolhida.
    Branch { branch: String, folder: String, here: bool },
    Folder,
    Unready,
    Note(String, bool),
}

impl NewSession {
    /// Alguma leitura de que a criação depende ainda não voltou.
    fn reading(&self, cx: &App) -> bool {
        let picker = self.picker.read(cx);
        self.default_saving || self.headless_saving || self.jev.loading || self.sessions.loading || self.checkout.loading || self.configs.loading
            || self.models.loading || self.providers.loading || self.codex.loading || self.agy.loading || self.engines.loading
            || (self.provider == "codex" && self.context_busy)
            || (self.picked.is_none() && !picker.roots_loaded() && picker.roots_failure().is_none())
    }

    /// O Enviar guardado espera também a cota, a sugestão de conta e a oferta de máquina: sem elas a conversa nasceria na conta
    /// cheia ou na máquina errada.
    fn settling(&self, cx: &App) -> bool {
        self.reading(cx) || (self.quotas.loading && self.quotas.value.is_none()) || self.rule_pending == Some(self.rule_seq)
            || self.suggestion_pending == Some(self.configs.seq)
    }

    /// Por que o Enviar não sai. Lendo e sem Enviar pendente, nada: a leitura costuma acabar antes de a pessoa notar.
    fn block(&self, cx: &App) -> Option<Block> {
        let note = self.note(cx).map(|(text, warning)| Block::Note(text, warning));
        if self.creating || self.can_create(cx) { return note.or(self.send_waiting.then_some(Block::Queued)); }
        if let Some((branch, path)) = self.held_branch(cx) {
            let folder = path.as_deref().or(self.picked.as_deref()).map(basename).unwrap_or_default().to_owned();
            return Some(Block::Branch { branch, folder, here: path.is_none() });
        }
        if note.is_some() { return note; }
        if self.send_waiting { return Some(Block::Queued); }
        if self.reading(cx) { return None; }
        if self.picked.is_none() { return Some(Block::Folder); }
        if !self.codex_ready() { return Some(Block::Note(tr("new_chat_block_codex"), true)); }
        Some(Block::Unready)
    }

    /// A worktree onde a branch está aberta; `None` quando é a própria pasta escolhida.
    fn taken_path(&self, branch: &str) -> Option<String> {
        let checkout = self.checkout.ok()?.as_ref()?;
        if checkout.current.as_deref() == Some(branch) { return None; }
        checkout.elsewhere.get(branch).map(|at| at.path.clone())
    }

    /// Troca a cópia nova pela pasta onde a branch já está aberta.
    fn open_where_branch_is(&mut self, cx: &mut Context<Self>) {
        let Some((_, path)) = self.held_branch(cx) else { return };
        self.existing = path;
        self.new_branch = false;
        self.branch.clear();
        cx.notify();
    }

    /// Mantém a cópia nova, com o primeiro nome de branch livre.
    fn use_free_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating { return; }
        let name = free_branch(&self.branch_names(), &self.wanted_branch(cx));
        self.new_branch_name.update(cx, |input, cx| input.set_value(name, window, cx));
        (self.new_branch, self.existing) = (true, None);
        self.branch.clear();
        cx.notify();
    }

    /// A branch pedida para a cópia nova que já está aberta, com a worktree dela (`None`: a própria pasta escolhida).
    fn held_branch(&self, cx: &App) -> Option<(String, Option<String>)> {
        if self.creating || self.checkout.loading || !self.typed_branch_taken(cx) { return None; }
        let branch = self.wanted_branch(cx);
        let path = self.taken_path(&branch);
        Some((branch, path))
    }

    pub(super) fn holds_branch(&self, cx: &App) -> bool { self.held_branch(cx).is_some() }

    /// O Enviar já foi dado e sai sozinho quando a leitura terminar.
    pub(super) fn send_pending(&self) -> bool { self.send_waiting || self.send_after_agy }

    /// O Enter abre na pasta escolhida quando a branch pedida já está nela. Aberta em outra worktree, só o clique: pode haver
    /// outra sessão trabalhando lá.
    fn enter_resolves(&self, cx: &App) -> bool { matches!(self.held_branch(cx), Some((_, None))) }

    /// O botão de enviar tem o que fazer: criar ou esperar a leitura. Com a branch presa, quem resolve são os botões do aviso.
    pub(super) fn takes_send(&self, cx: &App) -> bool {
        self.can_create(cx) || self.waits_only_for_agy_login(cx) || (!self.creating && self.reading(cx) && !self.holds_branch(cx))
    }

    /// O Enviar que ainda não pode criar: resolve o que o Enter resolve ou fica guardado até as leituras voltarem.
    /// `true` quando ficou guardado.
    pub(super) fn hold_send(&mut self, cx: &mut Context<Self>) -> bool {
        if self.enter_resolves(cx) { self.open_where_branch_is(cx); }
        // Já guardado, outro Enter não fura a espera da cota e da máquina.
        let waits = if self.send_waiting { self.settling(cx) } else { !self.can_create(cx) && self.reading(cx) };
        self.send_waiting = !self.creating && waits;
        cx.notify();
        self.send_waiting
    }

    /// As leituras voltaram e o Enviar guardado pode sair. Ainda barrado, ele cai e o aviso diz o motivo.
    fn take_held_send(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.send_waiting || self.settling(cx) { return false; }
        self.send_waiting = false;
        cx.notify();
        self.can_create(cx)
    }
}

/// O que falta para a primeira conversa: a conta do assistente escolhido e a pasta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FirstSteps { account: bool, folder: bool }

impl Hangar {
    fn on_active_server(&self, view: &NewSession) -> bool {
        self.api.as_ref().is_some_and(|api| api.identity_str() == view.link.api.identity_str())
    }

    fn first_steps(&self, view: &NewSession, cx: &App) -> FirstSteps {
        // As contas lidas são as do servidor ligado; noutra máquina, ou com um motor no lugar da conta, não valem.
        let account = self.on_active_server(view) && view.engine.is_empty() && matches!(view.provider, "claude" | "codex")
            && self.first_login_missing(view.provider);
        FirstSteps { account, folder: view.picker.read(cx).roots_empty() && !view.no_project() }
    }

    /// "Falta pouco para a primeira conversa": só o que falta, cada item com o botão que resolve.
    fn render_first_steps(&self, view: &Entity<NewSession>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let steps = self.first_steps(view.read(cx), cx);
        if steps == FirstSteps::default() { return None; }
        let provider = view.read(cx).provider;
        let row = |badge: AnyElement, title: String, hint: String, action: Button| div().flex().flex_wrap().items_center().gap(px(12.)).child(badge)
            .child(div().flex_1().min_w(px(180.)).flex().flex_col().gap(px(1.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).whitespace_normal().child(title))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(hint)))
            .child(action.small());
        let badge = |color: Hsla| div().size(px(35.)).flex_shrink_0().rounded(px(9.)).bg(color).flex().items_center().justify_center();
        let account = steps.account.then(|| {
            let (color, _) = theme::provider(provider);
            let (title, name) = if provider == "codex" { ("new_chat_first_account_codex", "codex") } else { ("new_chat_first_account_claude", "claude") };
            row(badge(color.opacity(0.22)).children(chrome::provider_logo(name, 18., color)).into_any_element(), tr(title), tr("new_chat_first_account_hint"),
                Button::new("new-chat-first-account").primary().label(tr("setup_account_enter")).on_click(cx.listener(move |this, _, window, cx| {
                    this.open_settings(super::settings::Page::Accounts, window, cx);
                    this.first_login_start(provider, window, cx);
                })))
        });
        let folder = steps.folder.then(|| {
            let (target, loopback) = (view.clone(), view.read(cx).link.api.is_loopback());
            let active = self.on_active_server(view.read(cx));
            row(badge(theme::raised()).child(chrome::small_icon(IconName::Folder, 18., theme::text())).into_any_element(), tr("new_chat_first_folder"),
                tr("new_chat_first_folder_hint"),
                Button::new("new-chat-first-folder").outline().label(tr("new_chat_first_folder_pick")).on_click(cx.listener(move |this, _, window, cx| {
                    // O seletor do sistema só enxerga este computador; no servidor ligado a pasta entra pela página dele, e nos outros
                    // resta digitar o caminho.
                    if !loopback && active { return this.open_settings(super::settings::Page::ProjectFolders, window, cx); }
                    if !loopback { return target.update(cx, |view, cx| view.toggle_menu(Menu::Folder, window, cx)); }
                    let picker = target.read(cx).picker.clone();
                    picker.update(cx, |picker, cx| picker.add_from_system(window, cx));
                })))
        });
        let refused = view.read(cx).picker.read(cx).refused().map(|why| div().id("new-chat-first-error").role(Role::Alert).text_size(px(12.5))
            .text_color(theme::danger_text()).whitespace_normal().child(why));
        Some(div().id("new-chat-first-steps").w_full().flex().flex_col().gap(px(11.)).px(px(16.)).py(px(14.)).rounded(px(13.))
            .border_1().border_color(theme::border()).bg(theme::boxed())
            .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child(tr("new_chat_first_title")))
            .children(account).children(folder).children(refused).into_any_element())
    }

    /// O aviso do que segura o Enviar, com os botões que resolvem.
    pub(super) fn render_new_chat_block(&mut self, id: &'static str, view: &Entity<NewSession>, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Falha, branch presa e aviso de outra ação vêm antes: o cartão só ocupa o lugar vazio ou o da pasta por escolher.
        let current = view.read(cx).block(cx);
        if !self.action_feedback.contains_key(&new_chat_key()) && matches!(current, None | Some(Block::Folder))
            && let Some(card) = self.render_first_steps(view, cx) { return Some(card); }
        // A branch presa traz a saída nos botões: o aviso de outra ação não a cobre.
        let block = match (current, self.action_feedback.get(&new_chat_key()).cloned()) {
            (Some(block @ Block::Branch { .. }), _) => block,
            (_, Some((text, warning))) => Block::Note(text, warning),
            // Texto ou anexo trocado depois do Enviar guardado: ele não sai mais, e a caixa não promete.
            (Some(Block::Queued), None) if self.held_send.as_ref() != Some(&self.new_chat_snapshot(cx)) => return None,
            (block, None) => block?,
        };
        let (text, hint, warning, actions): (String, Option<String>, bool, Vec<AnyElement>) = match block {
            Block::Queued => (tr("new_chat_block_queued"), None, false, Vec::new()),
            Block::Note(text, warning) => (text, None, warning, Vec::new()),
            Block::Branch { branch, folder, here } => {
                let (there, copy) = (view.clone(), view.clone());
                let open = tr("new_chat_block_open_there").replace("{pasta}", &folder);
                let create = tr("new_chat_block_create").replace("{branch}", &free_branch(&view.read(cx).branch_names(), &branch));
                let face = |text: String, key: bool| div().flex().items_center().gap(px(6.)).child(div().max_w(px(240.)).truncate().child(text))
                    .when(key, |el| el.child(div().opacity(0.65).child("↵")));
                let actions = vec![
                    Button::new("new-chat-block-open").primary().small().accessibility_label(open.clone()).child(face(open, here))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            there.update(cx, |view, cx| view.open_where_branch_is(cx));
                            this.submit(false, false, window, cx);
                        })).into_any_element(),
                    Button::new("new-chat-block-create").outline().small().accessibility_label(create.clone()).child(face(create, false))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            copy.update(cx, |view, cx| view.use_free_branch(window, cx));
                            this.submit(false, false, window, cx);
                        })).into_any_element(),
                ];
                (tr("new_chat_block_branch").replace("{branch}", &branch).replace("{pasta}", &folder), Some(tr("new_chat_block_branch_hint")), true, actions)
            }
            Block::Folder => {
                let target = view.clone();
                let actions = vec![Button::new("new-chat-block-folder").outline().small().label(tr("new_chat_block_pick_folder"))
                    .on_click(move |_, window, cx| target.update(cx, |view, cx| view.toggle_menu(Menu::Folder, window, cx))).into_any_element()];
                (tr("new_chat_block_folder"), None, true, actions)
            }
            Block::Unready => {
                let target = view.clone();
                let actions = vec![Button::new("new-chat-block-retry").outline().small().label(tr("retry"))
                    .on_click(move |_, window, cx| target.update(cx, |view, cx| { view.load_models(window, cx); cx.notify(); })).into_any_element()];
                (tr("new_chat_block_unready"), None, true, actions)
            }
        };
        let row = div().id(id).role(if warning { Role::Alert } else { Role::Status }).w_full().flex().flex_wrap().items_center().gap(px(8.)).px(px(10.));
        Some(row.when(warning, |el| el.py(px(8.)).rounded(px(8.)).bg(theme::warning().opacity(0.12))
                .child(chrome::small_icon(IconName::TriangleAlert, 16., theme::warning_text())))
            .child(div().flex_1().min_w(px(220.)).flex().flex_col().gap(px(1.))
                .child(div().whitespace_normal().text_size(px(13.)).when(hint.is_some(), |el| el.font_weight(FontWeight::SEMIBOLD))
                    .text_color(if warning { theme::text() } else { theme::muted() }).child(text))
                .children(hint.map(|hint| div().whitespace_normal().text_size(px(12.5)).text_color(theme::muted()).child(hint))))
            .child(div().flex().flex_wrap().gap(px(8.)).children(actions)).into_any_element())
    }

    /// Só para fotografar no build de debug: `HANGAR_NATIVE_OPEN=new-chat:<estado>` monta o estado da galeria quando as leituras acabam.
    #[cfg(debug_assertions)]
    fn new_chat_from_env(&mut self, view: &Entity<NewSession>, window: &mut Window, cx: &mut Context<Self>) {
        static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Some(state) = std::env::var("HANGAR_NATIVE_OPEN").ok().and_then(|open| open.strip_prefix("new-chat:").map(str::to_owned)) else { return };
        let ready = { let view = view.read(cx); view.checkout.ok().is_some() && !view.reading(cx) && view.quotas.ok().is_some() };
        if !ready || SHOWN.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        self.composer.update(cx, |input, cx| input.set_value("Arrume o cálculo do frete quando o CEP é de outro estado", window, cx));
        view.update(cx, |view, cx| {
            let branch = match state.as_str() { "taken" => "fix/frete", "copy" | "branch" => "fix/cupom", _ => "" };
            if !branch.is_empty() {
                view.new_branch_name.update(cx, |input, cx| input.set_value(branch, window, cx));
                view.apply_typed_branch(branch.to_owned());
            }
            match state.as_str() {
                "branch" => view.toggle_menu(Menu::Branch, window, cx),
                "folder" => view.toggle_menu(Menu::Folder, window, cx),
                "account" => view.toggle_menu(Menu::Account, window, cx),
                _ => {}
            }
            cx.notify();
        });
    }
}

impl Hangar {
    pub(super) fn open_scheduled_launch(&mut self, api: Api, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.scheduled.chooser.as_ref().and_then(WeakEntity::upgrade).map(|editor| editor.read(cx).target.clone());
        self.open_launch_picker(api,previous,false,window,cx);
    }

    pub(super) fn open_ticket_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api)=self.api.clone() else {return};
        let previous=self.ticket_repository().map(|cwd|json!({"launch":{"cwd":cwd}}));
        self.open_launch_picker(api,previous,true,window,cx);
    }

    fn open_launch_picker(&mut self, api: Api, previous: Option<Value>, tickets: bool, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.new_session_link(api, Vec::new());
        let dialog = cx.new(|cx| {
            let mut view = NewSession::new(link, None, window, cx);
            view.scheduled = true;
            if tickets {view.purpose=SessionDialogPurpose::Tickets;}
            if let Some(target) = previous {
                let launch = target["launch"].clone();
                if let Some(provider) = launch["provider"].as_str().and_then(|p| PROVIDERS.iter().copied().find(|known| *known == p)) {
                    view.provider = provider;
                    view.provider_touched = true;
                }
                view.scheduled_original = launch["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(|_| launch.clone());
                view.omp.update(cx, |input, cx| input.set_value(launch["omp_profile"].as_str().unwrap_or_default(), window, cx));
                view.jev_on = launch["jev"].as_bool().unwrap_or(false);
                view.config = launch["config_dir"].as_str().map(str::to_owned);
                view.account_touched = view.config.is_some();
                view.codex_account = launch["codex_account"].as_str().unwrap_or_default().to_owned();
                view.engine = launch["engine"].as_str().unwrap_or_default().to_owned();
                view.engine_account = launch["engine_account"].as_str().unwrap_or_default().to_owned();
                if let Some(headless) = launch["headless"].as_bool() { view.headless = headless; view.headless_touched = true; }
                if let Some(folder) = launch["cwd"].as_str() { view.preset = Some((folder.to_owned(), None)); }
                view.new_branch = target["worktree"].as_bool().unwrap_or(false);
                view.base = target["base"].as_str().unwrap_or_default().to_owned();
                view.scheduled_template = launch.is_object().then_some(launch);
            }
            view.load(window, cx);
            view
        });
        self.new_session = Some(dialog.clone());
        let weak = cx.entity().downgrade();
        let width = dialog_width(window.viewport_size().width, tickets);
        window.open_dialog(cx, move |d, _, cx| {
            let weak = weak.clone();
            let busy = dialog.read(cx).creating;
            let closed_view=dialog.clone();
            popup::dialog(d).w(width).centered().offset(dialog.read(cx).offset).title(if tickets {tr("mission_folder_options")} else {tr_shared("scheduled_advanced", &[])}).keyboard(!busy).close_button(!busy)
                .child(dialog.clone()).overlay_closable(false).on_ok(enter_to_focused)
                .on_close(move |_, _, cx| { let submitted=closed_view.read(cx).creating; let _ = weak.update(cx, |this, cx| { this.new_session = None;
                    if tickets && !submitted {this.cancel_ticket_action();}
                    if !tickets { if let Some(editor) = this.scheduled.chooser.take() { let _ = editor.update(cx, |editor, cx| { editor.choosing = false; cx.notify(); }); } }
                    cx.notify(); }); })
        });
    }

    pub(super) fn open_transfer(&mut self, target: Target, source_life: String, source_jsonl: String, account: String,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.new_session.as_ref().is_some_and(|d| d.read(cx).creating) { return; }
        let Some(api) = self.machine_api(&target.server) else {
            window.push_notification(Notification::error(self.machine_error(&target.server)), cx);
            return;
        };
        self.focus_origin(&target, window, cx);
        let link = self.new_session_link(api, Vec::new());
        let dialog = cx.new(|cx| NewSession::for_transfer(link, target.clone(), source_life, source_jsonl, account, window, cx));
        self.new_session = Some(dialog.clone());
        let weak = cx.entity().downgrade();
        let width = (window.viewport_size().width * 0.94).min(px(640.));
        window.open_dialog(cx, move |d, _, cx| {
            let busy = dialog.read(cx).creating;
            let (weak, me, target) = (weak.clone(), dialog.entity_id(), target.clone());
            popup::dialog(d).w(width).margin_top(px(DIALOG_TOP)).child(dialog.clone())
                .keyboard(!busy).overlay_closable(!busy).close_button(!busy).on_ok(enter_to_focused)
                .on_close(move |_, window, cx| { let _ = weak.update(cx, |this, cx| {
                    if transfer_dialog_matches(this.new_session.as_ref().map(Entity::entity_id), me) {
                        this.new_session = None;
                        this.focus_origin(&target, window, cx);
                        cx.notify();
                    }
                }); })
        });
        cx.notify();
    }

    pub(super) fn receive_agent_transfer(&mut self, dialog: EntityId, reply: TransferReply, window: &mut Window, cx: &mut Context<Self>) {
        if !transfer_dialog_matches(self.new_session.as_ref().map(Entity::entity_id), dialog) { return; }
        let Some(entity) = self.new_session.clone() else { return };
        if matches!(&reply, TransferReply::Canceled) {
            if entity.read(cx).creating { return; }
            let SessionDialogPurpose::TransferConversation { target, .. } = &entity.read(cx).purpose else { return };
            let target = target.clone();
            self.new_session = None;
            window.close_dialog(cx);
            self.focus_origin(&target, window, cx);
            cx.notify();
            return;
        }
        let request = match &reply { TransferReply::Requested(request) | TransferReply::Finished(request, _) => request, TransferReply::Canceled => return };
        if !entity.read(cx).accepts_transfer(request) { return; }
        match reply {
            TransferReply::Canceled => {}
            TransferReply::Requested(request) => {
                if !self.target_session(&request.target).is_some_and(|s| request.source_matches(s)) {
                    entity.update(cx, |d, cx| {
                        d.creating = false;
                        d.transfer_blocked = true;
                        d.error = Some(tr("session_transfer_source_changed"));
                        cx.notify();
                    });
                    return;
                }
                self.sidebar.moving.insert(request.target.clone(), (Instant::now(), None));
                let api = entity.read(cx).link.api.clone();
                let (tx, connection) = (self.tx.clone(), self.connection);
                self.runtime.spawn(async move {
                    let result = transferred(&api, &request).await;
                    let _ = tx.send(Envelope { connection, selection: None,
                        payload: Payload::Transfer(dialog, TransferReply::Finished(request, result)) }).await;
                });
            }
            TransferReply::Finished(request, result) => {
                self.sidebar.moving.remove(&request.target);
                let result = result.and_then(|session| {
                    // O mesmo nome recriado durante o pedido não recebe a resposta da vida anterior.
                    let current = self.target_session(&request.target);
                    if current.is_some_and(|s| !(s.lifecycle_id.as_deref() == Some(request.source_life.as_str())
                        && s.jsonl.as_deref().unwrap_or("") == request.source_jsonl.as_str()) && s.transfer_id != session.transfer_id) {
                        return Err(Failure::local("session_transfer_source_changed"));
                    }
                    Ok(session)
                });
                entity.update(cx, |d, cx| {
                    d.creating = false;
                    if let Err(error) = &result {
                        d.transfer_blocked = error.uncertain || error.detail.contains("session_transfer_source_changed")
                            || error.detail.contains("session_transfer_restore_failed") || error.status.is_none();
                        d.error = Some(transfer_failure(error));
                    }
                    cx.notify();
                });
                match result {
                    Ok(session) => {
                        self.tour_event(crate::tour::TourEvent::AccountMoved, cx);
                        if self.is_active_key(&request.target.server) {
                            if let Some(row) = self.sessions.iter_mut().find(|s| s.name == request.target.name) { *row = session.clone(); }
                        } else if let Some(list) = self.remote.get_mut(&request.target.server) {
                            if let Some(row) = list.sessions.iter_mut().find(|s| s.name == request.target.name) { *row = session.clone(); }
                        }
                        let open = self.selected_target().as_ref() == Some(&request.target);
                        self.new_session = None;
                        window.close_dialog(cx);
                        if open {
                            self.rebind_open_session(session, window, cx);
                            self.load_session_accounts(cx);
                            self.composer.update(cx, |input, cx| input.focus(window, cx));
                        }
                        self.sidebar_sessions_changed(window, cx);
                    }
                    Err(_) => {
                        if self.selected_target().as_ref() == Some(&request.target) {
                            let list = self.sessions_of(&request.target.server).to_vec();
                            self.follow_open(&list, window, cx);
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    /// Sem sessão escolhida e com servidor: a faixa de baixo vira a tela de nova conversa.
    pub(super) fn new_chat_screen(&self) -> bool { self.selected.is_none() && self.api.is_some() }

    /// Onde o compositor guarda anexos e menções: a sessão aberta ou, na tela sem sessão antes do Enviar, a conversa por nascer.
    /// Com a criação em voo não há onde pôr: o que já foi anexado segue com ela.
    pub(super) fn composer_key(&self) -> Option<SessionKey> {
        composer_key_for(
            self.selected.as_ref(),
            self.session_server().as_deref(),
            self.new_chat_screen() && self.opening.is_none() && self.reopen.is_none(),
        )
    }

    /// A máquina escolhida nos chips da tela sem sessão, que é onde a conversa vai nascer.
    pub(super) fn new_chat_api(&self, cx: &App) -> Option<Api> {
        self.new_chat.as_ref().filter(|_| self.new_chat_screen()).map(|view| view.read(cx).link.api.clone())
    }

    /// O provider que a tela sem sessão vai criar (o texto do campo diz a quem se escreve).
    pub(super) fn new_chat_provider(&self, cx: &App) -> &'static str {
        self.new_chat.as_ref().map(|view| view.read(cx).provider).unwrap_or("claude")
    }

    /// A pílula de modelo e esforço, dentro do compositor da tela sem sessão.
    pub(super) fn new_chat_pills(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.new_chat.clone().map(|view| view.update(cx, |view, cx| view.render_model_pill(cx).into_any_element())).into_iter().collect()
    }

    /// O campo de conversa da Central: as mesmas peças da nova conversa (compositor, pasta, máquina, conta e terminal),
    /// numa coluna só e sem o título grande, para a Central criar a sessão igual à tela sem sessão.
    pub(super) fn render_central_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(api) = self.api.clone() else { return div().into_any_element() };
        let view = self.ensure_new_chat(api, window, cx);
        let tags = &self.tags;
        view.update(cx, |view, _| if view.tags != *tags { view.tags = tags.clone(); });
        #[cfg(debug_assertions)]
        self.new_chat_from_env(&view, window, cx);
        let composer = self.render_composer(false, false, false, 0, false, false, window, cx);
        div().w_full().flex().flex_col().gap(px(8.))
            .child(composer)
            .children(self.first_chat_tutorial())
            .into_any_element()
    }

    /// Nova conversa sem sessão, no desenho do Zeron: o fundo da janela, o compositor no meio, máquina e pasta acima dele,
    /// conta e branch abaixo. Enviar cria a sessão com essas escolhas e manda a mensagem (`NewSession::create`).
    pub(super) fn render_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(api) = self.api.clone() else {
            return div().flex_1().flex().items_center().justify_center().text_color(theme::muted()).child(tr("choose_session")).into_any_element();
        };
        self.home_usage_opened(cx);
        let view = self.ensure_new_chat(api, window, cx);
        view.update(cx, |view, _| view.reopen_config = None);
        if self.opening.is_some() && view.read(cx).creating { return self.render_opening(view, window, cx); }
        let hint = gpui_kit::component::kbd::Kbd::global_binding_for_action(&super::NewChatNoProject, window)
            .map(|key| key.appearance(false).into_any_element());
        let tags = &self.tags;
        let recent = self.machine_recents(&super::servers::norm(&view.read(cx).link.api.identity()));
        // O compositor e as pílulas têm a vez: as recentes entram só se o conteúdo sem elas, somado à linha delas, cabe na
        // área. A conta parte do conteúdo sem a linha, que não muda com a decisão: ela não fica indo e voltando.
        let room = view.read(cx).room.clone();
        let [area, content, row, width, row_width] = room.get();
        let drawn = view.read(cx).recents_drawn(cx);
        // A linha medida noutra largura (antes de a janela mudar) não vale: estima-se uma linha só, e a medida corrige.
        // Conta também o vão que a coluna do título põe antes da linha (o `gap` de `render_top_pills`), que só existe com ela.
        let gap = if view.read(cx).no_project() { 8. } else { 6. };
        let needed = gap + if row > 0. && (row_width - width).abs() < 0.5 { row } else { 36. };
        let without = content - if drawn { needed } else { 0. };
        // Antes da primeira medida, mostra: o caso comum é caber, e assim a caixa não pula ao abrir a tela.
        let fit = area <= 0. || without + needed <= area;
        let (top, bottom, account_note) = view.update(cx, |view, cx| {
            if view.tags != *tags { view.tags = tags.clone(); }
            view.picker.update(cx, |picker, _| if picker.recent != recent { picker.recent = recent; });
            view.recents_fit = fit;
            (view.render_top_pills(hint, cx), view.render_bottom_pills(false, cx), view.render_account_note(cx))
        });
        // Anexo recusado (grande demais, ilegível) avisa aqui, onde a tela sem sessão mostra os avisos dela.
        let block = self.render_new_chat_block("new-chat-note", &view, cx);
        let composer = self.render_composer(false, false, false, 0, false, false, window, cx);
        // A tela chega como um objeto só, descendo 10 px até o lugar (o `settle-down` do kit, no tempo do `fade-in`).
        let settle = motion::enter("new-chat-in", motion::FADE_IN, window, cx);
        // O fundo pertence à janela; a tela vazia nunca o cobre com uma superfície opaca. O compositor fica um pouco acima do meio.
        // Mede a área e o conteúdo; mudou, redesenha a janela e a faixa de baixo (a tela é desenhada por uma das duas).
        let (hangar, strip) = (cx.entity_id(), self.panes.bottom.entity_id());
        let measure = move |slot: usize| {
            let room = room.clone();
            canvas(move |bounds, _, cx| {
                let mut m = room.get();
                let (height, width) = (f32::from(bounds.size.height), f32::from(bounds.size.width));
                let changed = (m[slot] - height).abs() > 0.5 || slot == 0 && (m[3] - width).abs() > 0.5;
                if changed {
                    m[slot] = height;
                    if slot == 0 { m[3] = width; }
                    room.set(m);
                    App::notify(cx, hangar); App::notify(cx, strip);
                }
            }, |_, _, _, _| {}).absolute().inset_0()
        };
        div().id("new-chat").size_full().overflow_y_scroll().flex().flex_col().relative().child(measure(0))
            .child(motion::settle_down(div(), settle).my_auto().pb(rems(4.)).w_full().flex_shrink_0().flex().flex_col().relative().child(measure(1))
                .child(landing_column(self.render_home_usage(cx)).mb_6())
                .child(landing_column(popup::anchor(top, super::landing::TOP)))
                .child(composer)
                .child(landing_column(div().flex().flex_col().gap_1().child(popup::anchor(bottom, super::landing::BOTTOM))
                    .children(account_note.map(|note| note.px(px(14.))))
                    .children(block)))
                .children(self.first_chat_tutorial()))
            .into_any_element()
    }

    /// A view da tela sem sessão, refeita quando a conexão ou a lista de máquinas mudam. A conversa fechada aberta usa a
    /// mesma, pelas contas e cotas que ela já lê.
    pub(super) fn ensure_new_chat(&mut self, api: Api, window: &mut Window, cx: &mut Context<Self>) -> Entity<NewSession> {
        if self.new_chat.as_ref().is_none_or(|view| { let link = &view.read(cx).link; link.connection != self.connection || link.servers_rev != self.servers_rev }) {
            let link = self.new_session_link(api, self.server_choices());
            self.new_chat_folders.set(None);
            let host = cx.entity().downgrade();
            self.new_chat = Some(cx.new(|cx| {
                let mut view = NewSession::new(link, None, window, cx);
                view.compact = true;
                view.picker.update(cx, |picker, _| picker.set_compact(true));
                view.prewarm.host = Some(host);
                view.menu = self.new_chat_folders.clone();
                cx.defer_in(window, |view, window, cx| view.load(window, cx));
                view
            }));
            cx.observe(self.new_chat.as_ref().unwrap(), |this, _, cx| {
                this.follow_new_chat_machine(cx);
                this.follow_folder_rows(cx);
                this.check_dictation_owner(cx);
                this.redraw(panes::Area::Bottom, cx);
            }).detach();
        }
        self.follow_new_chat_machine(cx);
        self.follow_folder_rows(cx);
        self.new_chat.clone().unwrap()
    }

    /// Só o dono muda as pastas, e a página é a do servidor ligado: com a conversa noutra máquina, ela mostraria as erradas.
    fn follow_folder_rows(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.new_chat.clone() else { return };
        let view = view.read(cx);
        let add = !self.server_entry(&super::servers::norm(view.link.api.identity_str())).is_some_and(|s| s.invite);
        let (picker, manage) = (view.picker.clone(), add && self.on_active_server(view));
        if (picker.read(cx).add_row, picker.read(cx).manage_row) != (add, manage) {
            picker.update(cx, |picker, cx| { (picker.add_row, picker.manage_row) = (add, manage); cx.notify(); });
        }
    }

    fn follow_new_chat_machine(&mut self, cx: &App) {
        let Some(server) = self.new_chat.as_ref().map(|view| super::servers::norm(view.read(cx).link.api.identity_str())) else { return };
        self.new_chat_refs_on(server);
    }

    fn new_session_link(&self, api: Api, servers: Vec<ServerChoice>) -> Link {
        Link { api, runtime: self.runtime.clone(), tx: self.tx.clone(), connection: self.connection, servers, servers_rev: self.servers_rev }
    }

    /// As pastas recentes da máquina, da lista que a janela já recebe, sem leitura própria. Convidado não vê as pastas de quem
    /// o convidou, como no celular.
    fn machine_recents(&self, machine: &str) -> Vec<recents::RecentCwd> {
        if self.server_entry(machine).is_some_and(|s| s.invite) { return Vec::new(); }
        let sessions = if machine == self.active_key() { Some(self.sessions.as_slice()) }
            else { self.remote.get(machine).map(|list| list.sessions.as_slice()) };
        sessions.map(recents::recent_cwds).unwrap_or_default()
    }

    /// As telas de nova sessão vivas: a sem sessão, o diálogo e a do aceite de par. As respostas das leituras voltam a elas.
    pub(super) fn new_session_views(&self) -> Vec<Entity<NewSession>> {
        let pair = self.pair_new_chat.as_ref().and_then(WeakEntity::upgrade);
        [self.new_chat.clone(), self.new_session.clone(), pair].into_iter().flatten().collect()
    }

    /// As escolhas da sessão nova que o aceite de par abre na máquina `api`, com as recentes e as etiquetas dela.
    pub(super) fn pair_new_session(&mut self, api: Api, window: &mut Window, cx: &mut Context<Self>) -> Entity<NewSession> {
        let recent = self.machine_recents(&super::servers::norm(&api.identity()));
        let tags = self.tags.clone();
        let link = self.new_session_link(api, self.server_choices());
        let view = cx.new(|cx| {
            let mut view = NewSession::for_pair_accept(link, window, cx);
            view.tags = tags;
            view.picker.update(cx, |picker, _| picker.recent = recent);
            cx.defer_in(window, |view, window, cx| view.load(window, cx));
            view
        });
        self.pair_new_chat = Some(view.downgrade());
        view
    }

    /// O diálogo de nova sessão já no Claude com o motor `engine`, como o `open_launch_picker` preenche: os campos entram
    /// antes de os motores chegarem, e a chegada deles monta o seletor nessa escolha.
    pub(super) fn open_new_session_with_engine(&mut self, engine: String, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.new_session.as_ref().map(|d| d.entity_id());
        self.open_new_session(None, window, cx);
        let Some(dialog) = self.new_session.clone().filter(|d| Some(d.entity_id()) != before) else { return };
        dialog.update(cx, |d, cx| {
            (d.provider, d.provider_touched, d.engine) = ("claude", true, engine);
            cx.notify();
        });
    }

    /// Com `baton`, o mesmo diálogo cria a sessão que continua aquela (o "Continuar em outra conta" do menu da sessão).
    pub(super) fn open_new_session(&mut self, baton: Option<Baton>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_session_on(baton.as_ref().map(|b| b.server.clone()), baton, window, cx);
    }

    /// Iniciar de um cartão do Assistente: o diálogo na máquina `place` (a da frase), com a frase e o pedido já postos. O
    /// cartão é marcado em `task.server`, a dona.
    pub(super) fn open_assistant_task(&mut self, task: AssistantTask, place: String, choices: TaskChoices, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.new_session.as_ref().map(|d| d.entity_id());
        self.open_new_session_on(Some(place), None, window, cx);
        let Some(dialog) = self.new_session.clone().filter(|d| Some(d.entity_id()) != before) else { return };
        dialog.update(cx, |d, cx| {
            d.assistant = Some(task);
            // A máquina veio da frase: a sugestão do balanceamento não a troca.
            d.machine_touched = true;
            d.apply_task_choices(choices, window, cx);
            cx.notify();
        });
    }

    /// `server`: a máquina do diálogo; sem ela, a ativa.
    fn open_new_session_on(&mut self, server: Option<String>, baton: Option<Baton>, window: &mut Window, cx: &mut Context<Self>) {
        let api = match &server {
            Some(server) => self.machine_api(server),
            None => self.api.clone(),
        };
        let Some(api) = api else {
            if let Some(server) = &server { window.push_notification(Notification::error(self.machine_error(server)), cx); }
            return;
        };
        let link = self.new_session_link(api, self.server_choices());
        let dialog = cx.new(|cx| NewSession::new(link, baton, window, cx));
        let picker = dialog.read(cx).picker.clone();
        let host = cx.entity().downgrade();
        dialog.update(cx, |d, cx| { d.prewarm.host = Some(host); d.load(window, cx) });
        self.new_session = Some(dialog.clone());
        let weak = cx.entity().downgrade();
        let width = dialog_width(window.viewport_size().width, false);
        window.open_dialog(cx, move |d, _, cx| {
            // Criando, o diálogo não fecha: ele é o único lugar onde o resultado aparece, como o Adicionar de Máquinas.
            let busy = dialog.read(cx).creating || dialog.read(cx).headless_saving;
            let (weak, me) = (weak.clone(), dialog.entity_id());
            let (cancel, closing) = (dialog.clone(), dialog.downgrade());
            popup::dialog(d).w(width).centered().offset(dialog.read(cx).offset).child(dialog.clone()).keyboard(!busy).overlay_closable(!busy).close_button(!busy)
                .on_ok(enter_to_focused)
                .on_cancel(move |_, window, cx| !cancel.update(cx, |dialog, cx| dialog.cancel_customizations(window, cx)))
                .on_close(move |_, _, cx| {
                    let _ = closing.update(cx, |dialog, _| { dialog.prewarm.closed = true; drop(dialog.prewarm.release()); });
                    let _ = weak.update(cx, |this, _| {
                        if this.new_session.as_ref().is_some_and(|d| d.entity_id() == me) {
                            this.popup_tip_closed();
                            this.new_session = None;
                        }
                    });
                })
        });
        picker.update(cx, |picker, cx| picker.focus_search(window, cx));
    }

    /// O login do Antigravity pode ter mudado (Contas, o `agy` fora do Hangar, a janela de volta ao foco): a tela de
    /// criação que leu "sem login" relê a conta.
    /// `after_login`: relê mesmo com uma leitura em voo, que pode ter saído antes do login.
    pub(super) fn recheck_new_chat_agy(&mut self, after_login: bool, cx: &mut Context<Self>) {
        for view in self.new_session_views() {
            view.update(cx, |view, cx| { if after_login { view.reload_agy_after_login(cx); } else { view.recheck_agy(cx); } });
        }
    }

    /// A lista de pastas do servidor ligado mudou: as telas de criação dele a releem.
    pub(super) fn reload_new_chat_roots(&mut self, cx: &mut Context<Self>) {
        for view in self.new_session_views() {
            if !self.on_active_server(view.read(cx)) { continue; }
            let picker = view.read(cx).picker.clone();
            picker.update(cx, |picker, cx| picker.load_roots(cx));
        }
    }

    /// Uma pasta que acabou de entrar no servidor ligado: a nova conversa abre nela.
    pub(super) fn open_new_root(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(server) = self.api.as_ref().map(|api| super::servers::norm(api.identity_str())) else { return };
        // Na primeira instalação ainda não há nova conversa aberta: quando abrir, ela parte da pasta lembrada.
        let remembered = path.clone();
        self.runtime.spawn_blocking(move || crate::appearance::remember_root(&remembered));
        for view in self.new_session_views() {
            view.update(cx, |view, cx| if super::servers::norm(view.link.api.identity_str()) == server {
                view.picker.update(cx, |picker, cx| picker.open_added(path.clone(), cx));
            });
        }
    }

    /// A ordem das contas de `provider` mudou na máquina `server`: as telas de criação dela releem a conta sugerida.
    pub(super) fn follow_account_order(&mut self, server: &str, provider: &str, cx: &mut Context<Self>) {
        for view in self.new_session_views() {
            view.update(cx, |view, cx| if super::servers::norm(view.link.api.identity_str()) == server { view.follow_account_order(provider, cx); });
        }
    }

    pub(super) fn receive_create(&mut self, dialog: EntityId, reply: CreateReply, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entity) = self.new_session_views().into_iter().find(|d| d.entity_id() == dialog) else { return };
        let compact = entity.read(cx).compact;
        let first = match &reply {
            CreateReply::CreatedWithInput(_, selection, text, message, _, result, _) => Some((*selection, text.clone(), message.clone(), result.clone())),
            _ => None,
        };
        let saved = if let CreateReply::CreatedWithInput(_, _, _, _, saved, ..) = &reply { saved.clone() } else { Vec::new() };
        let finished = matches!(&reply, CreateReply::Created(..) | CreateReply::CreatedWithInput(..));
        let Some(Opened { session, notes, warning }) = entity.update(cx, |d, cx| d.receive(reply, window, cx)) else {
            // A conta relida depois do Enviar barrado está logada: o Enviar da tela sem sessão vai de novo.
            // Texto, anexo ou conversa trocados durante a releitura: o envio não sai com o que a pessoa não mandou.
            if compact && entity.update(cx, |d, _| std::mem::take(&mut d.agy_send_ready)) {
                self.resend_held(window, cx);
                return;
            }
            // O Enviar dado com as opções carregando espera os eventos desta resposta: a raiz que acabou de chegar escolhe a pasta.
            if compact && entity.read(cx).send_waiting {
                let entity = entity.clone();
                cx.defer_in(window, move |this, window, cx| if entity.update(cx, |d, cx| d.take_held_send(cx)) { this.resend_held(window, cx); });
            }
            // A tela sem sessão já mostrava a mensagem como enviada: volta com o erro dela e o texto no campo.
            if compact && finished && !entity.read(cx).creating { self.fail_opening(window, cx); cx.notify(); }
            return;
        };
        self.tour_event(crate::tour::TourEvent::SessionCreated, cx);
        // A mensagem enviada da tela sem sessão segue na conversa da sessão nova; a chegada já começou no Enviar.
        let opening = if compact { self.opening.take() } else { None };
        // Criar não desfaz a escolha de outra conversa feita enquanto o pedido estava em voo.
        let current = first.as_ref().is_none_or(|(selection, ..)| *selection == self.selection && self.selected.is_none());
        // Nasceu em outra máquina: abre lá sem trocar o servidor ativo. A lista guardada já a inclui, para a leitura
        // que chega primeiro não fechá-la.
        let server = entity.read(cx).born_on.clone().unwrap_or_else(|| entity.read(cx).link.api.identity());
        let target = super::servers::norm(&server);
        if let Some(task) = entity.read(cx).assistant.clone() { self.assistant_dialog_started(task, &target, &session, cx); }
        if let Some(list) = self.remote.get_mut(&target).filter(|l| l.loaded && !l.sessions.iter().any(|s| s.name == session.name)) {
            list.sessions.push(session.clone());
        }
        // Sessão nova começa sem o histórico de uma anterior encerrada com o mesmo nome, qualquer que seja o harness.
        self.clear_input_history(&server, &session.name);
        if let Some((_, text, _, result)) = first.as_ref() && result.is_ok() {
            self.record_input_history(&server, &session.name, text);
        }
        // A sessão sem transcript também tem campo: a chave é a que o compositor dela usa.
        if let Some((_, _, message, result)) = first.as_ref() {
            let key = SessionKey::for_open_chat(&server, &session).unwrap_or_else(new_chat_key);
            self.settle_first_refs(key, &target, result.is_ok().then_some(message.as_str()));
        }
        // Sessão ainda sem transcript não tem chave: a primeira mensagem que falhou não tem onde esperar.
        let unkeyed = first.as_ref().filter(|_| SessionKey::new(&server, &session).is_none())
            .and_then(|(_, text, _, result)| result.as_ref().err().map(|error| (text.clone(), Self::failure(error))));
        // Chaves e seleção valem só na máquina onde a sessão nasceu.
        if let Some((_, text, message, result)) = first.as_ref()
            && let Some(key) = SessionKey::new(&server, &session) {
            self.drafts.entry(key.clone()).or_insert_with(|| text.clone());
            if result.is_err() { self.dictation.return_clips(&new_chat_key(), &key, text); }
            if result.is_err() && self.selected_key().as_ref() == Some(&key) && self.composer.read(cx).value().is_empty() {
                self.composer.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
            }
            self.delivery.begin(key.clone(), message.clone(), HashSet::new());
            if result.is_err() { self.delivery.mark_history(&key, text.clone()); }
            self.receive_sent(key.clone(), message.clone(), text.clone(), result.clone(), window, cx);
            // Não entregues, os anexos da tela sem sessão ficam no campo da sessão nova, para mandar de novo.
            if result.is_err() && let Some(mut list) = self.attachments.remove(&new_chat_key()) {
                // Pelo caminho, a mensagem incerta que aparecer na conversa os tira do campo.
                for (attachment, up) in list.iter_mut().zip(saved) { attachment.state = AttachState::Uploaded(up); }
                self.attachments.entry(key).or_default().extend(list);
            }
        }
        if first.is_some() && unkeyed.is_none() && let Some(list) = self.attachments.remove(&new_chat_key()) {
            for attachment in list {
                if let Some(voice) = &attachment.voice { voice.forget(); }
                if let Some(image) = attachment.image { release_image(image, window, cx); }
            }
        }
        // A fala segue a conversa que nasceu; os outros anexos ficam na tela de nova conversa.
        if unkeyed.is_some() && let Some(key) = SessionKey::for_open_chat(&server, &session) { self.unattach_voices(&new_chat_key(), &key); }
        let home = if compact { self.new_chat.take() } else {
            self.new_session = None;
            window.close_dialog(cx);
            None
        };
        let takes_messages = session.takes_messages();
        let key = SessionKey::new(&server, &session);
        if current { self.select_on(&target, session, window, cx); }
        // Os anexos ficam na tela de nova conversa; o texto volta ao campo.
        if let Some((text, error)) = unkeyed {
            if current && self.composer.read(cx).value().is_empty() {
                if let Some(key) = self.composer_key() { self.dictation.return_clips(&new_chat_key(), &key, &text); }
                self.composer.update(cx, |input, cx| input.set_value(text, window, cx));
            }
            window.push_notification(Notification::warning(tr("first_message_not_sent").replace("{erro}", &error)).autohide(false), cx);
        }
        let sent =first.as_ref().is_some_and(|(.., result)| result.is_ok());
        self.dictation.forget_sent(&new_chat_key(), sent);
        match opening.filter(|_| current) {
            // O envio que falhou volta ao campo pelo rascunho, com o aviso da entrega; a bolha não fica.
            Some(opening) => if sent {
                let sent = first.as_ref().map(|(_, _, message, _)| message.clone()).unwrap_or_default();
                self.opening = Some(super::landing::Opening { key, sent, ..opening });
                self.sync_rows(cx);
            },
            None => if let Some(home) = home.filter(|_| current && !cx.reduce_motion()) { self.start_landing(home, window); },
        }
        // O fechar devolveu o foco ao botão que abriu; a sessão nova é onde se escreve em seguida, como no clique na aba.
        if current && takes_messages { self.composer.update(cx, |input, cx| input.focus(window, cx)); }
        for note in notes { window.push_notification(Notification::info(note), cx); }
        // Fica até ser fechado, como o `alert` do web: quem pediu o resumo do modelo tem de saber que recebeu o do Hangar.
        if let Some(warning) = warning { window.push_notification(Notification::warning(warning).autohide(false), cx); }
        cx.notify();
    }

    /// Botão "Nova sessão" da barra lateral e o "+" das abas: o foco fica nele, para o diálogo devolvê-lo ao fechar.
    pub(super) fn new_session_button(&self, tabs: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let id: &'static str = if tabs { "tabs-new-session" } else { "sidebar-new-session" };
        let weak = cx.entity().downgrade();
        let button = if tabs {
            Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
                .icon(chrome::small_icon(IconName::Plus, 16., theme::muted())).size(px(28.)).rounded(px(6.)).flex_shrink_0().tooltip_with_action(tr("create_title"), &super::OpenNewSession, None)
        } else {
            // O `.cta-new` do web: pílula cheia no destaque, com o rótulo curto; o nome inteiro fica no leitor de tela.
            Button::new(id).primary().icon(IconName::Plus).label(super::costs::web("lista_nova_curto")).h(px(36.)).px(px(12.)).rounded_full()
                .font_weight(FontWeight::SEMIBOLD).flex_shrink_0().tooltip_with_action(tr("create_title"), &super::OpenNewSession, None)
                .when(theme::classic(), |el| el.h(px(33.)).rounded(px(9.)).font_weight(FontWeight::MEDIUM).text_size(px(13.5))
                    .custom(ButtonCustomVariant::new(cx).color(theme::text()).foreground(theme::background())
                        .hover(theme::text().opacity(0.9)).active(theme::text().opacity(0.82))))
        };
        FocusOnClick { id: id.into(), button: button.accessibility_label(tr("create_title")).disabled(self.api.is_none()), open: Rc::new(move |window, cx| {
            let _ = weak.update(cx, |this, cx| this.open_new_session(None, window, cx));
        }) }
    }
}

#[cfg(test)]
mod tests {
    use super::{Failure, HashSet, basename, json, sanitize, successor, tr, unique_name};

    #[test]
    fn detached_head_base_is_first_local_branch() {
        let checkout = super::checkout_of(Ok(json!({"current": null, "branches": ["dev", "main"],
            "remotes": ["r"], "dirty": false}))).unwrap().unwrap();
        assert_eq!(super::default_base(&checkout).as_deref(), Some("dev"));
    }

    #[test]
    fn free_branch_skips_every_name_already_taken() {
        let taken = super::branch_names(&super::checkout_of(Ok(json!({"current": "fix/cep", "branches": ["fix/cep", "fix/cep-2"], "remotes": ["fix/cep-3"], "dirty": false,
            "elsewhere": {"fix/cep-4": {"path": "/w/fix/cep-4"}}}))).unwrap().unwrap());
        assert_eq!(super::free_branch(&taken, "fix/cep"), "fix/cep-5");
        assert_eq!(super::free_branch(&taken, "fix/pix"), "fix/pix-2");
    }

    #[test]
    fn new_session_falls_back_to_the_default_google_account() {
        let accounts: Vec<super::AgyAccount> = serde_json::from_value(json!([
            {"id":"trabalho", "padrao":false, "pasta":"/h/.antigravity-trabalho", "logado":true, "termos_aceitos":false},
            {"id":"default", "padrao":true, "pasta":"/h/.gemini", "logado":false, "termos_aceitos":true}
        ])).unwrap();
        // Sem escolha, a padrão: a adicional logada não a substitui.
        assert_eq!(super::default_agy_account(&accounts).map(|a| a.signed_in), Some(Some(false)));
        assert!(super::default_agy_account(&accounts[..1]).is_none());
        assert!(super::default_agy_account(&[]).is_none());
        assert!(super::AGY_TERMINAL_PERMISSIONS.iter().all(|mode| *mode != "manual"), "com terminal o agy não abre no que pergunta");
        assert!(super::AGY_HEADLESS_PERMISSIONS.contains(&"manual"), "sem terminal o agy abre no que pergunta");
        assert!(super::has_surfaces("antigravity") && super::has_surfaces("claude") && super::has_surfaces("codex") && super::has_surfaces("opencode"));
        assert!(!super::has_surfaces("pi") && !super::has_surfaces("kimi") && !super::has_surfaces("omp"));
    }

    #[test]
    fn new_session_uses_connected_codex_account_when_default_is_disconnected() {
        let accounts: Vec<super::CodexAccount> = serde_json::from_value(json!([
            {"id":"default", "name":"Default", "is_default":true, "auth":{"status":"disconnected"}},
            {"id":"gpt", "name":"GPT", "is_default":false, "auth":{"status":"connected"}}
        ])).unwrap();
        assert_eq!(super::choose_codex_account(&accounts, None), Some(1));
        assert_eq!(super::choose_codex_account(&accounts, Some("default")), Some(0));
    }

    #[test]
    fn transfer_keeps_clicked_account_and_rejects_removed_account() {
        let accounts: Vec<super::CodexAccount> = serde_json::from_value(json!([
            {"id":"account-a", "name":"A", "is_default":true}, {"id":"account-b", "name":"B", "is_default":false}
        ])).unwrap();
        assert_eq!(super::choose_codex_account(&accounts, Some("account-b")), Some(1));
        assert_eq!(super::choose_codex_account(&accounts, Some("removed")), None);
        assert_eq!(super::choose_codex_account(&accounts, None), Some(0));
        assert_eq!(super::choose_codex_account(&accounts[1..], None), Some(0));
        assert_eq!(super::choose_codex_account(&[], Some("account-b")), None);
    }

    #[test]
    fn new_codex_session_prefers_connected_account_over_disconnected_default() {
        let accounts: Vec<super::CodexAccount> = serde_json::from_value(json!([
            {"id":"old", "name":"Old", "is_default":true, "auth":{"status":"disconnected"}},
            {"id":"ready", "name":"Ready", "auth":{"status":"connected"}}
        ])).unwrap();
        assert_eq!(super::choose_codex_account(&accounts, None), Some(1));
        assert_eq!(super::choose_codex_account(&accounts, Some("old")), Some(0));
    }

    #[test]
    fn new_codex_session_starts_on_the_first_account_of_the_owner_order() {
        let accounts: Vec<super::CodexAccount> = serde_json::from_value(json!([
            {"id":"default", "name":"Default", "is_default":true, "auth":{"status":"connected"}},
            {"id":"first", "name":"First", "suggested":true, "auth":{"status":"connected"}}
        ])).unwrap();
        assert_eq!(super::choose_codex_account(&accounts, None), Some(1));
        assert_eq!(super::choose_codex_account(&accounts, Some("default")), Some(0));
    }

    fn transfer_request() -> super::TransferRequest {
        super::TransferRequest { target: super::Target::new("server-a", "same-name"), source_life: "k:original".into(),
            source_jsonl: "/original.jsonl".into(), credential_id: "codex:/registered".into(), model: None, effort: None, seq: 1 }
    }

    #[test]
    fn transfer_captures_server_life_history_and_dialog_without_default_overrides() {
        let request = transfer_request();
        let selected_later = super::Target::new("server-b", "same-name");
        assert_ne!(request.target, selected_later);
        assert_eq!(request.body(), json!({"credential_id":"codex:/registered", "source_life":"k:original",
            "source_jsonl":"/original.jsonl", "model":null, "effort":null}));
        let dialog = super::EntityId::from(1);
        let replacement = super::EntityId::from(2);
        assert!(super::transfer_dialog_matches(Some(dialog), dialog));
        assert!(!super::transfer_dialog_matches(Some(replacement), dialog));
        assert!(!super::transfer_dialog_matches(None, dialog));
        let mut source = super::SessionInfo { provider: "claude".into(), name: "same-name".into(), state: "idle".into(),
            conta: Some("claude:/account".into()), lifecycle_id: Some("k:original".into()), jsonl: Some("/original.jsonl".into()),
            ..Default::default() };
        assert!(request.source_matches(&source));
        source.lifecycle_id = Some("k:recreated".into());
        assert!(!request.source_matches(&source));
        source.lifecycle_id = Some("k:original".into());
        source.jsonl = Some("/switched.jsonl".into());
        assert!(!request.source_matches(&source));
    }

    #[test]
    fn transfer_errors_keep_recovery_code_and_backend_reason() {
        for code in ["session_transfer_restore_failed", "session_transfer_source_changed"] {
            let error = Failure { status: Some(409), detail: format!("{code}: backend reason"), retry_after: None, uncertain: false, code: None };
            let text = super::transfer_failure(&error);
            assert!(text.starts_with(&tr(code)));
            assert!(text.ends_with("backend reason"));
            assert!(!text.contains(&format!("{code}:")));
        }
    }

    #[test]
    fn transfer_requires_effective_choices_and_preserves_native_defaults() {
        let mut request = transfer_request();
        let native = json!({"model":"native-resolved-model", "effort":"ultra"});
        assert_eq!(request.confirmed_choices(&native), Some(("native-resolved-model", Some("ultra"))));
        assert!(request.model.is_none() && request.effort.is_none());
        let native_without_effort = json!({"model":"native-resolved-model", "effort":null});
        assert_eq!(request.confirmed_choices(&native_without_effort), Some(("native-resolved-model", None)));
        for invalid in [
            json!({"effort":null}), json!({"model":null,"effort":null}), json!({"model":12,"effort":null}),
            json!({"model":"","effort":null}), json!({"model":"default","effort":null}),
            json!({"model":"model with spaces","effort":null}), json!({"model":"--flag","effort":null}),
            json!({"model":"native-resolved-model"}), json!({"model":"native-resolved-model","effort":12}),
            json!({"model":"native-resolved-model","effort":""}), json!({"model":"native-resolved-model","effort":"default"}),
            json!({"model":"native-resolved-model","effort":"HIGH"}), json!({"model":"native-resolved-model","effort":"high-level"}),
        ] {
            assert!(request.confirmed_choices(&invalid).is_none(), "{invalid}");
        }
        request.model = Some("selected-model".into());
        request.effort = Some("high".into());
        let confirmed = json!({"model":"selected-model","effort":"high"});
        assert_eq!(request.confirmed_choices(&confirmed), Some(("selected-model", Some("high"))));
        for different in [native, native_without_effort, json!({"model":"selected-model","effort":null}),
            json!({"model":"selected-model","effort":"low"}), json!({"model":"another-model","effort":"high"})] {
            assert!(request.confirmed_choices(&different).is_none(), "{different}");
        }
    }

    #[tokio::test]
    async fn transfer_posts_to_captured_server_and_requires_published_session() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for case in [0, 1, 2, 3, 4, 5, 6, 7, 8] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let api = super::Api::new(&format!("http://{}", listener.local_addr().unwrap()), "test").unwrap();
            let server = tokio::spawn(async move {
                let mut captured = Vec::new();
                let mut replies = vec![json!({"ok":case != 0, "provider":"codex", "conta":"codex:/registered", "transfer_id":"transfer-a",
                    "model":"native-resolved-model", "effort":if matches!(case, 7 | 8) {json!("ultra")} else {serde_json::Value::Null}})];
                if case != 0 {
                    let mut session = json!({"name":"same-name", "provider":"codex", "conta":"codex:/registered",
                    "transfer_id":if case == 2 {"other-transfer"} else {"transfer-a"},
                    "transfer_phase":if case == 3 {"publishing"} else {"complete"},
                    "lifecycle_id":"k:original", "jsonl":"/destination.jsonl"});
                    if case == 4 { session.as_object_mut().unwrap().remove("transfer_phase"); }
                    if case == 5 { session["model"] = json!("other-model"); }
                    if case == 6 { session["effort"] = json!("high"); }
                    if case == 7 { session["model"] = json!("native-resolved-model"); session["effort"] = json!("ultra"); }
                    if case == 8 { session["effort"] = serde_json::Value::Null; }
                    replies.push(json!([session]));
                }
                for reply in replies {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut bytes = Vec::new();
                    let mut chunk = [0; 4096];
                    loop {
                        let n = stream.read(&mut chunk).await.unwrap();
                        if n == 0 { break; }
                        bytes.extend_from_slice(&chunk[..n]);
                        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&bytes[..end]);
                            let length = headers.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:")
                                .and_then(|l| l.trim().parse::<usize>().ok())).unwrap_or(0);
                            if bytes.len() >= end + 4 + length { break; }
                        }
                    }
                    captured.push(String::from_utf8(bytes).unwrap());
                    let body = reply.to_string();
                    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                }
                captured
            });
            let result = super::transferred(&api, &transfer_request()).await;
            assert_eq!(result.is_ok(), matches!(case, 1 | 7));
            let captured = tokio::time::timeout(std::time::Duration::from_secs(2), server).await.unwrap().unwrap();
            assert!(captured[0].starts_with("POST /api/sessions/same-name/conta "));
            let body = captured[0].split_once("\r\n\r\n").unwrap().1;
            assert_eq!(serde_json::from_str::<serde_json::Value>(body).unwrap(), transfer_request().body());
            assert_eq!(captured.len(), if case != 0 { 2 } else { 1 });
            if case != 0 { assert!(captured[1].starts_with("GET /api/sessions ")); }
        }
    }

    #[test]
    fn checkout_hides_only_unsupported_or_non_git_and_rejects_old_folders() {
        let failure = |status, detail: &str| Err(Failure { status: Some(status), detail: detail.into(), retry_after: None, uncertain: false, code: None });
        assert!(super::checkout_of(failure(404, "Not Found")).unwrap().is_none());
        assert!(super::checkout_of(failure(409, "fatal: not a git repository (or any of the parent directories): .git")).unwrap().is_none());
        assert_eq!(super::checkout_of(failure(409, "fatal: bad config")).unwrap_err(), "fatal: bad config");
        assert!(super::checkout_of(Ok(json!({}))).is_err());
        let checkout = super::checkout_of(Ok(json!({"current": "main", "branches": ["main", "feature"],
            "remotes": ["remote-feature"], "dirty": true}))).unwrap().unwrap();
        assert_eq!(checkout.current.as_deref(), Some("main"));
        assert_eq!(checkout.branches, ["main", "feature"]);
        assert_eq!(checkout.remotes, ["remote-feature"]);
        assert!(checkout.dirty);
        let mut pending = super::Remote::default();
        let old = pending.start();
        let current = pending.start();
        assert!(pending.finish(current, Ok(None)));
        assert!(!pending.finish(old, Ok(Some(checkout))));
        assert!(matches!(pending.ok(), Some(None)));
        let created = super::SessionInfo { name: "api".into(), cwd: Some("/projects/repo-api".into()),
            branch: Some("feature".into()), ..Default::default() };
        assert!(super::created_here(&created, "api", "/projects/repo/src", Some("feature")));
        assert!(!super::created_here(&created, "api", "/projects/repo/src", None));
        assert!(super::created_here(&created, "api", super::NO_PROJECT_CWD, None));
        assert!(!super::created_here(&created, "outra", super::NO_PROJECT_CWD, None));
        assert!(!super::created_here(&created, "api", "/other/repo", Some("feature")));
        assert!(!super::created_here(&created, "api", "/projects/other-repo", Some("feature")));
        assert!(!super::created_here(&created, "api", "/projects/repo", Some("main")));
    }

    #[test]
    fn stale_branch_defaults_to_its_upstream_and_says_what_stays_out() {
        let checkout = super::checkout_of(Ok(json!({"current": "main", "branches": ["dev", "main", "copia"], "remotes": [], "dirty": true,
            "upstreams": {"main": {"upstream": "origin/main", "ahead": 1, "behind": 112}, "copia": {"upstream": "origin/main", "ahead": 2, "behind": 5}}}))).unwrap().unwrap();
        assert_eq!(super::default_base(&checkout).as_deref(), Some("origin/main"));
        assert_eq!(super::base_choices(&checkout), [("origin/main".to_string(), 0), ("main".to_string(), 112), ("dev".to_string(), 0), ("copia".to_string(), 5)]);
        assert_eq!(super::commits_left_out(&checkout, "origin/main"), Some(("main", 1)));
        assert_eq!(super::commits_left_out(&checkout, "main"), None);
        let other_name = super::checkout_of(Ok(json!({"current": "feat", "branches": ["feat"], "remotes": [], "dirty": false,
            "upstreams": {"feat": {"upstream": "origin/main", "ahead": 5, "behind": 3}}}))).unwrap().unwrap();
        assert_eq!(super::default_base(&other_name).as_deref(), Some("feat"));
        let shared = super::checkout_of(Ok(json!({"current": "main", "branches": ["main", "copia"], "remotes": [], "dirty": false,
            "upstreams": {"main": {"upstream": "origin/main", "ahead": 0, "behind": 3}, "copia": {"upstream": "origin/main", "ahead": 2, "behind": 3}}}))).unwrap().unwrap();
        assert_eq!(super::commits_left_out(&shared, "origin/main"), None);
        let old_server = super::checkout_of(Ok(json!({"current": "main", "branches": ["main"], "remotes": [], "dirty": false}))).unwrap().unwrap();
        assert_eq!(super::default_base(&old_server).as_deref(), Some("main"));
    }

    #[test]
    fn the_successor_takes_the_next_free_letter() {
        let taken: HashSet<String> = ["pm18368-t24b", "pm18368-t24c"].into_iter().map(String::from).collect();
        assert_eq!(successor("pm18368-t24", &HashSet::new()), "pm18368-t24b");
        assert_eq!(successor("pm18368-t24", &taken), "pm18368-t24d");
        assert_eq!(successor("São Paulo", &HashSet::new()), "Sao-Paulob");
        assert_eq!(successor("日本", &HashSet::new()), "sessao");
    }

    #[test]
    fn names_follow_the_backend_rule_and_never_repeat() {
        assert_eq!(sanitize("Área de trabalho"), "Area-de-trabalho");
        assert_eq!(sanitize("  São Paulo  "), "Sao-Paulo");
        assert_eq!(sanitize("api.v2b"), "api-v2b");
        assert_eq!(sanitize("日本"), "");
        assert_eq!(sanitize("3º Turno ½"), "3o-Turno-12");
        let taken: HashSet<String> = ["api-v2b", "api-v2b-2"].into_iter().map(String::from).collect();
        assert_eq!(unique_name("api.v2b", &taken), "api-v2b-3");
        assert_eq!(unique_name("日本", &HashSet::new()), "sessao");
    }

    #[test]
    fn session_name_comes_from_the_last_folder() {
        assert_eq!(basename("/home/x/pessoal/hangar/"), "hangar");
        // Pasta de servidor Windows: o nome da sessão é a última pasta, não "C--Users-Jefferson-Batista".
        assert_eq!(unique_name(basename(r"C:\Users\Jefferson Batista"), &HashSet::new()), "Jefferson-Batista");
    }

}

#[cfg(test)]
mod worktree_tests {
    use super::worktree_body;

    #[test]
    fn body_for_new_branch() {
        assert_eq!(worktree_body("nova", true, "develop"),
                   serde_json::json!({"branch": "nova", "new_branch": true, "base": "develop"}));
        assert_eq!(worktree_body("x", false, ""), serde_json::json!({"branch": "x"}));
    }
}

/// Onde o compositor guarda anexos: qualquer sessão que aceita mensagens (inclusive antes do primeiro transcript)
/// ou, na tela sem sessão, a conversa por nascer.
fn composer_key_for(selected: Option<&SessionInfo>, server: Option<&str>, new_chat_ready: bool) -> Option<SessionKey> {
    if let Some(session) = selected {
        return session.takes_messages().then(|| SessionKey::for_open_chat(server?, session)).flatten();
    }
    new_chat_ready.then(new_chat_key)
}

#[cfg(test)]
mod account_group_tests {
    use super::{account_groups, HashMap};
    use super::super::tags::Badge;

    fn badge(name: &str) -> Badge { Badge { name: name.to_owned(), icon: "credit-card".to_owned(), color: None } }

    #[test]
    fn one_item_per_agent_in_screen_order_with_keys_last() {
        let accounts: HashMap<String, Badge> = [
            ("antigravity:/g", "Google (padrão)"), ("chave:openrouter", "OpenRouter"), ("codex:/b", "jeffer1312"),
            ("claude:/b", "Felizardo 2"), ("codex:/a", "claude-200-2"), ("claude:/a", "Felizardo"),
        ].into_iter().map(|(id, name)| (id.to_owned(), badge(name))).collect();
        let groups = account_groups(&accounts);
        let order: Vec<&str> = groups.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(order, ["claude", "codex", "antigravity", "chave"]);
        assert_eq!(groups[0].1, ["Felizardo", "Felizardo 2"]);
        assert_eq!(groups[2].1, ["Google (padrão)"]);
        assert!(account_groups(&HashMap::new()).is_empty());
    }

    #[test]
    fn cliproxy_joins_codex_and_unknown_prefixes_share_one_last_group() {
        let accounts: HashMap<String, Badge> = [
            ("estranho:x", "Zeta"), ("sem-prefixo", "Alfa"), ("cliproxy:cpa-1", "ChatGPT Pro"), ("codex:/a", "jeffer1312"),
            ("chave:openrouter", "OpenRouter"),
        ].into_iter().map(|(id, name)| (id.to_owned(), badge(name))).collect();
        let groups = account_groups(&accounts);
        let order: Vec<&str> = groups.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(order, ["codex", "chave", ""]);
        assert_eq!(groups[0].1, ["ChatGPT Pro", "jeffer1312"]);
        assert_eq!(groups[2].1, ["Alfa", "Zeta"]);
    }

    #[test]
    fn composer_key_allows_attachments_before_first_message_in_antigravity_and_kimi() {
        use crate::api::dto::SessionInfo;
        use crate::delivery::SessionKey;
        for provider in ["antigravity", "kimi"] {
            let opening = SessionInfo {
                name: format!("{provider}-nova"),
                provider: provider.into(),
                state: "idle".into(),
                tracked: Some(false),
                jsonl: None,
                lifecycle_id: Some("k:life-1".into()),
                ..Default::default()
            };
            assert!(opening.waiting_for_first_input(), "{provider} deve esperar primeira entrada");
            let key = super::composer_key_for(Some(&opening), Some("http://local"), false);
            assert_eq!(
                key,
                Some(SessionKey { server: "http://local".into(), name: opening.name.clone(), jsonl: "opening:k:life-1".into() }),
                "{provider} deve aceitar anexos antes da primeira mensagem"
            );
        }
        let read_only = SessionInfo {
            name: "par".into(),
            provider: "claude".into(),
            state: "idle".into(),
            tracked: Some(true),
            jsonl: Some("/p/a.jsonl".into()),
            guest_kind: Some("pair".into()),
            ..Default::default()
        };
        assert_eq!(super::composer_key_for(Some(&read_only), Some("http://local"), false), None);
        assert_eq!(super::composer_key_for(None, None, true), Some(super::new_chat_key()));
    }
}
