//! O cartão de sugestão do Assistente: a frase "Abrir no … em … com … na conta …" (ou "Mandar para …"), o menu de cada
//! parte, o Iniciar que cria a sessão direto, o Mandar e o descarte com Desfazer. A lógica pura repete a do
//! `assistantSuggestion.ts` do core, que o celular usa.
use super::*;
use super::board::{Weight, page_button, page_off};
use super::feed::logo_image;
use super::pending::since;
use super::super::controls::effort_label;
use super::super::create::{self, CodexAccount, ConfigDir};
use super::super::create::choices::{CLAUDE_EFFORTS, ModelOption, QuotaLine, catalog_models, fixed_levels, quota_of};
use super::super::folder_picker::{folder_key, root_of};
use super::super::grouping::identity_of;
use crate::composer::basename;
use gpui_kit::base::Button as Press;
use gpui_kit::component::input::{InputEvent, InputState};
use hangar_api::assistant::{DismissReason, IntegrationLogo, Opened, source_name};

/// Quanto o aviso do descarte segura o Desfazer.
pub(super) const UNDO_FOR: Duration = Duration::from_secs(5);
/// O ✓ do botão antes de o cartão virar "Aberta no …".
const DONE_FLASH: Duration = Duration::from_millis(700);
/// A troca de valor de uma parte da frase e a saída do cartão descartado.
const SWAP: Duration = Duration::from_millis(220);
const LEAVE: Duration = Duration::from_millis(260);
/// A passagem do painel para o verde quando a sessão abre.
const OPENED_TINT: Duration = Duration::from_millis(300);
/// Largura do menu de uma parte da frase.
pub(super) const MENU_WIDTH: f32 = 320.;
/// A espera depois da última tecla antes de conferir o caminho digitado na máquina.
const TYPED_WAIT: Duration = Duration::from_millis(300);
/// Teto das pastas de projeto que a busca mostra: a máquina pode ter centenas.
const PROJECTS_SHOWN: usize = 50;
/// Os níveis do Codex quando o modelo escolhido não diz os dele.
const CODEX_EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
/// O código do servidor para nome de sessão já usado: outra tela criou no meio.
const NAME_TAKEN: &str = "erro_nome_em_uso";
/// O teto do servidor para o nome da sessão, em bytes.
const NAME_MAX: usize = 64;
/// A versão do servidor que aceita `opened` no `start`: o mais velho recusa o corpo inteiro.
const OPENED_API: u32 = 51;
/// O código do servidor para o Desfazer de um descarte que não é mais o atual do cartão.
const NOT_DISMISSED: &str = "assistant_card_not_dismissed";

/// As escolhas da frase. `machine` `None` = a máquina dona do Assistente; `account` `None` = automática.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Launch {
    pub(super) machine: Option<String>,
    pub(super) cwd: Option<String>,
    pub(super) provider: Option<String>,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) account: Option<String>,
}

/// Uma parte da escolha que abre menu; `Dismiss` é o "Dispensar" da barra de ações.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Token { Machine, Folder, Agent, Account, Target, Dismiss }

impl Token {
    fn key(self) -> &'static str {
        match self { Token::Machine => "machine", Token::Folder => "folder", Token::Agent => "agent", Token::Account => "account",
            Token::Target => "target", Token::Dismiss => "dismiss" }
    }
    fn searchable(self) -> bool { matches!(self, Token::Machine | Token::Folder | Token::Account | Token::Target) }
}

fn clean(value: Option<&str>) -> Option<String> { value.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned) }

/// Os níveis do agente no cartão: os da Nova sessão, e no Antigravity os do Claude, que o servidor junta ao modelo.
fn card_levels(provider: &str) -> Option<&'static [&'static str]> {
    if provider == "antigravity" { Some(&CLAUDE_EFFORTS) } else { fixed_levels(provider) }
}

/// O esforço que o agente aceita: o da lista fechada dele; no Codex e no OpenCode, qualquer um, que o modelo decide.
fn effort_fits(provider: &str, effort: &str) -> bool { card_levels(provider).is_none_or(|levels| levels.contains(&effort)) }

/// O esforço que segue com o modelo escolhido: só o que o menu do modelo oferece; senão, o padrão.
fn effort_for(provider: &str, effort: Option<String>, model_efforts: Option<&[String]>) -> Option<String> {
    effort.filter(|e| menu_efforts(provider, model_efforts).contains(e))
}

/// O nome da sessão que o Iniciar cria: a pasta limpa como no servidor e, em uso, com `-2`, `-3`…, sempre no teto dele.
fn session_name(folder: &str, taken: &HashSet<String>) -> String {
    let base = Some(create::sanitize(folder)).filter(|s| !s.is_empty()).unwrap_or_else(|| "sessao".into());
    std::iter::once(String::new()).chain((2..).map(|n| format!("-{n}"))).map(|suffix| fit_name(&base, &suffix))
        .find(|name| !taken.contains(name)).unwrap_or(base)
}

/// A base cede espaço ao sufixo, como o `fit_name` do servidor, sem partir uma letra.
fn fit_name(base: &str, suffix: &str) -> String {
    let mut cut = base.len().min(NAME_MAX.saturating_sub(suffix.len()));
    while !base.is_char_boundary(cut) { cut -= 1; }
    format!("{}{suffix}", base[..cut].trim_end_matches('-'))
}

/// Os valores iniciais da frase: o que o Assistente sugeriu. A máquina que é a própria dona vira `None`; o esforço que o
/// agente não tem sai.
pub(super) fn launch_from(body: &CardBody, own: Option<&str>) -> Launch {
    let CardBody::Task { cwd, provider, machine, model, effort, account, .. } = body else { return Launch::default() };
    let provider = clean(provider.as_deref());
    let agent = provider.as_deref().unwrap_or("claude");
    Launch {
        machine: clean(machine.as_deref()).filter(|m| Some(m.as_str()) != own),
        cwd: clean(cwd.as_deref()), model: clean(model.as_deref()), effort: clean(effort.as_deref()).filter(|e| effort_fits(agent, e)),
        account: clean(account.as_deref()), provider,
    }
}

/// As partes trocadas em relação à sugestão, na ordem da frase: elas ganham o ponto e o "voltar à sugestão".
pub(super) fn edited(initial: &Launch, current: &Launch) -> Vec<Token> {
    let mut out = Vec::new();
    if initial.machine != current.machine { out.push(Token::Machine); }
    if initial.cwd != current.cwd { out.push(Token::Folder); }
    if (&initial.provider, &initial.model, &initial.effort) != (&current.provider, &current.model, &current.effort) { out.push(Token::Agent); }
    if initial.account != current.account { out.push(Token::Account); }
    out
}

/// O corpo do `POST /api/sessions` do Iniciar, no servidor dono do Assistente. Escolher a própria dona não manda
/// `machine`; conta automática não manda conta, e o servidor escolhe a de mais folga.
pub(super) fn quick_body(prompt: &str, launch: &Launch, name: &str, own: Option<&str>) -> Value {
    let mut body = json!({ "name": name, "initial_prompt": prompt });
    let mut put = |key: &str, value: &Option<String>| if let Some(value) = value { body[key] = json!(value); };
    put("cwd", &launch.cwd);
    put("provider", &launch.provider);
    put("model", &launch.model);
    put("effort", &launch.effort);
    match launch.provider.as_deref().unwrap_or("claude") {
        "claude" => put("config_dir", &launch.account),
        "codex" => put("codex_account", &launch.account),
        _ => {}
    }
    let elsewhere = launch.machine.as_deref().is_some_and(|m| Some(m) != own);
    if elsewhere { put("machine", &launch.machine); }
    // Noutra máquina a padrão vai escrita: omitida, lá abriria a primeira da ordem do dono.
    if launch.provider.as_deref() == Some("antigravity")
        && let Some(dir) = launch.account.as_deref().filter(|a| elsewhere || *a != "default")
    {
        body["config_dir"] = json!(dir);
    }
    body
}

/// A conta em que a sessão nasceu, como as listas a identificam: Claude pelo config dir (`config_dir` da criação, ou
/// `conta` = `claude:<dir>`), Codex pelo id da conta (`codex_account`).
pub(super) fn session_account(session: &SessionInfo) -> Option<String> {
    if session.provider == "codex" { return clean(session.codex_account.as_deref()); }
    if session.provider == "antigravity" { return clean(session.config_dir.as_deref()); }
    clean(session.config_dir.as_deref()).or_else(|| clean(session.conta.as_deref().and_then(|c| c.strip_prefix("claude:"))))
}

/// O nome que o `start` grava: noutra máquina, `máquina::nome` (o formato do `send_to`), para o "Abrir sessão" achar onde.
pub(super) fn started_session(machine: Option<&str>, own: Option<&str>, name: &str) -> String {
    match machine.filter(|m| Some(*m) != own) { Some(machine) => format!("{machine}::{name}"), None => name.to_owned() }
}

/// `máquina::nome` em máquina e nome; só o nome fica na máquina `fallback` (cartão antigo, que guardava a máquina à parte).
pub(super) fn session_place<'a>(session: &'a str, fallback: Option<&'a str>) -> (Option<&'a str>, &'a str) {
    match session.split_once("::") { Some((machine, name)) => (Some(machine), name), None => (fallback, session) }
}

/// O erro que o servidor deixou no cartão: o Mandar recusado volta a aberto com ele, e o cartão falho ou incerto o mantém.
pub(super) fn card_failure(card: &Card) -> Option<String> {
    matches!(card.state, CardState::Open | CardState::Failed | CardState::Uncertain).then(|| clean(card.error.as_deref())).flatten()
}

/// Cartões de tarefa abertos, sem os que estão saindo; resposta e aprovação não são sugestões.
pub(super) fn open_suggestions<'a>(cards: impl Iterator<Item = &'a Card>, leaving: impl Fn(&str) -> bool) -> usize {
    cards.filter(|c| matches!(c.body, CardBody::Task { .. }) && card_open(c) && !leaving(&c.id)).count()
}

/// O que vai no `start`: o que a sessão criada diz que abriu (conta, modelo e esforço, também os escolhidos pelo servidor);
/// o pedido da frase só onde a resposta não diz.
pub(super) fn opened_of(launch: &Launch, session: Option<&SessionInfo>) -> Opened {
    let from = |value: Option<&str>| clean(value);
    Opened {
        machine: launch.machine.clone(),
        cwd: session.and_then(|s| from(s.cwd.as_deref())).or_else(|| launch.cwd.clone()),
        provider: session.and_then(|s| from(Some(s.provider.as_str()))).or_else(|| launch.provider.clone()),
        model: session.and_then(|s| from(s.model.as_deref())).or_else(|| launch.model.clone()),
        effort: session.and_then(|s| from(s.effort.as_deref())).or_else(|| launch.effort.clone()),
        account: session.and_then(session_account).or_else(|| launch.account.clone()),
        account_auto: launch.account.is_none(),
    }
}

/// "nenhuma sugestão aberta", "1 sugestão aberta", "N sugestões abertas".
pub(super) fn open_count_text(n: usize) -> String {
    match n {
        0 => tr_shared("assistant_suggest_count_none", &[]),
        1 => tr_shared("assistant_suggest_count_one", &[]),
        n => tr_shared("assistant_suggest_count_many", &[("n", &n.to_string())]),
    }
}

/// O rodapé: as tarefas abertas da conversa carregada são "sugestões"; sem ela, o número do evento conta as ações também e
/// fica com o texto de cartões abertos. Sem nenhum dos dois, nada.
pub(super) fn footer_count_text(tasks: Option<usize>, event: Option<usize>) -> Option<String> {
    match (tasks, event) {
        (Some(tasks), _) => Some(open_count_text(tasks)),
        (None, Some(0)) => Some(tr("assistant_no_cards")),
        (None, Some(1)) => Some(tr("assistant_open_cards_1")),
        (None, Some(n)) => Some(tr("assistant_open_cards").replace("{n}", &n.to_string())),
        (None, None) => None,
    }
}

/// O aviso com Desfazer e a barra do tempo (`UNDO_FOR`).
pub(super) fn undo_toast(id: &str, text: String, button: Button, cx: &App) -> AnyElement {
    let bar = div().absolute().left_0().bottom_0().h(px(2.)).w_full().bg(theme::accent());
    let bar = if cx.reduce_motion() { bar.into_any_element() } else {
        bar.with_animation(SharedString::from(format!("{id}-bar")), Animation::new(UNDO_FOR), |el, t| el.w(relative(1. - t))).into_any_element()
    };
    let toast = div().id(SharedString::from(id.to_owned())).relative().overflow_hidden().h(px(42.)).pl(px(16.)).pr(px(8.)).flex().items_center().gap(px(14.))
        .rounded(px(12.)).bg(theme::popup_fill(theme::raised())).border_1().border_color(theme::glass_border()).shadow(theme::popover_shadow())
        .role(Role::Status).text_size(px(13.)).text_color(theme::text())
        .child(text)
        .child(button.xsmall().ghost().label(tr_shared("assistant_suggest_undo", &[])))
        .child(bar);
    if cx.reduce_motion() { return toast.into_any_element(); }
    div().relative().child(toast).with_animation(SharedString::from(format!("{id}-in")), Animation::new(motion::PAGE_TOAST.duration())
        .with_easing(motion::ease_out), |el, t| el.opacity(t).top(px(16. * (1. - t)))).into_any_element()
}

fn undo_text(cards: &[Dismissed]) -> String {
    match cards {
        [one] => match one.reason {
            DismissReason::Done => tr("assistant_sug_undo_done"),
            DismissReason::Later => tr_shared("assistant_suggest_toast_later", &[]),
            DismissReason::Never => tr_shared("assistant_suggest_toast_never", &[]),
        },
        _ => tr_shared("assistant_suggest_toast_many", &[("n", &cards.len().to_string())]),
    }
}

/// O que os menus de uma máquina mostram, lido dela quando um menu que precisa abre.
#[derive(Default)]
pub(super) struct Lists {
    providers: Remote<Vec<String>>,
    claude: Remote<Vec<ConfigDir>>,
    codex: Remote<Vec<CodexAccount>>,
    quotas: Remote<Vec<QuotaLine>>,
    models: HashMap<String, Remote<Vec<ModelOption>>>,
    /// As pastas de projeto da máquina, como a Nova sessão lista: as raízes liberadas e o que há dentro delas.
    projects: Remote<Projects>,
    /// Cada caminho digitado na busca da pasta, conferido na máquina: existe ou não.
    typed: HashMap<String, Remote<Typed>>,
}

/// As pastas de projeto da máquina. `error`: a leitura de alguma raiz falhou (as outras seguem na lista).
#[derive(Clone, Debug, Default)]
struct Projects { roots: Vec<String>, folders: Vec<String>, error: Option<String> }

/// O caminho digitado conferido na máquina. `Use` leva o caminho como a máquina o resolveu (o `~` já aberto).
#[derive(Clone, Debug, PartialEq)]
enum Typed { Use(String), Missing, Outside, Failed(String) }

/// O que a pessoa digitou na busca da pasta, quando é caminho: absoluto (`/…`, `C:\…`, `\\servidor\…`) ou a pasta
/// pessoal (`~`, `~/…`), que o servidor abre. O resto é busca.
fn typed_folder(query: &str) -> Option<String> {
    let q = query.trim();
    let b = q.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    (q == "~" || q.starts_with("~/") || q.starts_with('/') || q.starts_with("\\\\") || drive).then(|| q.to_owned())
}

/// A resposta do `GET /api/fs/scan` para o caminho digitado: a pasta que a máquina resolveu, ou o motivo de não servir.
fn typed_reply(result: Result<Value, Failure>, typed: &str) -> Result<Typed, (Option<u16>, String)> {
    match result {
        Ok(value) => match value.get("error").and_then(Value::as_str) {
            Some(code) => Ok(Typed::Failed(super::super::folder_picker::scan_of(Ok(json!({ "entries": [], "error": code }))).ok()
                .and_then(|s| s.error).unwrap_or_else(|| code.to_owned()))),
            None if !typed.starts_with('~') => Ok(Typed::Use(typed.to_owned())),
            // Só o `~` precisa da pasta que o servidor abriu; o antigo não a diz, e "~/x" literal criaria a sessão no lugar errado.
            None => Ok(value.get("path").and_then(Value::as_str).map_or_else(|| Typed::Failed(tr_shared("assistant_suggest_path_server_old", &[])), |path| Typed::Use(path.to_owned()))),
        },
        Err(error) if error.status == Some(404) => Ok(Typed::Missing),
        Err(error) => Err((error.status, Hangar::fetch_failure(&error))),
    }
}

/// O "Default (recommended)" que o catálogo de modelos traz: é a mesma escolha que o "padrão" do menu.
fn is_catalog_default(model: &ModelOption) -> bool {
    model.id.eq_ignore_ascii_case("default") || model.value().eq_ignore_ascii_case("default") || model.label().to_ascii_lowercase().starts_with("default (")
}


/// Um descarte confirmado: o Desfazer cita o id dele.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Dismissed { card: String, reason: DismissReason, dismissal: String }

/// Os descartes que o aviso ainda pode desfazer, todos gravados no mesmo servidor (`owner`, a chave do app): outro
/// descarte dentro da janela entra no mesmo aviso.
#[derive(Debug, PartialEq)]
pub(super) struct Undo { owner: String, cards: Vec<Dismissed>, seq: u64 }

/// Soma o descarte ao aviso aberto (ou abre um) e reinicia a janela do Desfazer. Descarte gravado noutro servidor começa
/// outro aviso: o Desfazer vai a quem gravou.
fn stack_undo(undo: Option<Undo>, owner: &str, dismissed: Dismissed, seq: u64) -> Undo {
    let mut cards = undo.filter(|u| u.owner == owner).map(|u| u.cards).unwrap_or_default();
    cards.retain(|d| d.card != dismissed.card);
    cards.push(dismissed);
    Undo { owner: owner.to_owned(), cards, seq }
}

/// O aviso depois de uma restauração de `card` que terminou: sai o erro dela, e o aviso que ela mostrava passa ao de outra
/// restauração que ainda falha, ou some. O aviso de outra origem fica, mesmo com o mesmo texto.
fn notice_after_restore(notice: Option<Notice>, errors: &mut HashMap<String, String>, card: &str) -> Option<Notice> {
    forget_unshown_restore_errors(notice.as_ref(), errors);
    if errors.remove(card).is_none() { return notice; }
    if notice.as_ref().is_some_and(|n| n.restore.as_deref() == Some(card)) { restore_notice(errors) } else { notice }
}

/// O aviso de um erro do Desfazer que ainda vale.
fn restore_notice(errors: &HashMap<String, String>) -> Option<Notice> {
    errors.iter().next().map(|(card, text)| Notice { text: text.clone(), restore: Some(card.clone()) })
}

/// Os erros do Desfazer valem enquanto o aviso mostra um deles: o aviso zerado ou trocado por outro não os traz de volta.
fn forget_unshown_restore_errors(notice: Option<&Notice>, errors: &mut HashMap<String, String>) {
    if !notice.and_then(|n| n.restore.as_ref()).is_some_and(|card| errors.contains_key(card)) { errors.clear(); }
}

/// Os erros do Desfazer são do lote do aviso (`undo`): o lote que venceu ou deu lugar a outro leva os dele, e o aviso que
/// mostrava um deles sai.
fn prune_restore_errors(undo: Option<&Undo>, notice: Option<Notice>, errors: &mut HashMap<String, String>) -> Option<Notice> {
    errors.retain(|card, _| undo.is_some_and(|u| u.cards.iter().any(|d| &d.card == card)));
    notice.filter(|n| n.restore.as_ref().is_none_or(|card| errors.contains_key(card)))
}

/// Tira do aviso o descarte que o servidor já desfez (ou que não é mais o atual); o aviso vazio sai.
fn drop_restored(undo: Option<Undo>, card: &str, dismissal: &str) -> Option<Undo> {
    let mut undo = undo?;
    undo.cards.retain(|d| !(d.card == card && d.dismissal == dismissal));
    (!undo.cards.is_empty()).then_some(undo)
}

/// Um id para o descarte, que o cliente dá para achar o próprio descarte quando a resposta se perde. Sem o sorteio, o
/// tempo com um contador: dois descartes no mesmo instante não dividem o id.
pub(super) fn new_dismissal() -> String {
    static FALLBACK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut raw = [0u8; 8];
    match ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw) {
        Ok(()) => raw.iter().map(|b| format!("{b:02x}")).collect(),
        Err(error) => {
            eprintln!("[assistente] sorteio do id do descarte falhou ({error}); vai o tempo com um contador");
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            format!("{nanos:x}{:x}", FALLBACK.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        }
    }
}

/// A chave do catálogo de modelos na lista da máquina, por agente e conta: cada conta tem o dela. Sem conta, a automática,
/// que o servidor lê na padrão.
fn models_key(provider: &str, account: Option<&str>) -> String {
    match account { Some(account) if matches!(provider, "claude" | "codex") => format!("{provider}\u{1f}{account}"), _ => provider.to_owned() }
}

/// A consulta do catálogo de modelos: a conta vai no campo que o servidor lê de cada agente.
fn model_query(provider: &str, account: Option<&str>) -> Vec<(&'static str, String)> {
    let mut query = vec![("provider", provider.to_owned())];
    match (provider, account) {
        ("claude", Some(account)) => query.push(("config_dir", account.to_owned())),
        ("codex", Some(account)) => query.push(("codex_account", account.to_owned())),
        _ => {}
    }
    query
}

/// A conta da frase no agente `provider`: a escolhida só vale no agente dela.
fn account_for<'a>(launch: &'a Launch, provider: &str) -> Option<&'a str> {
    if launch.provider.as_deref().unwrap_or("claude") == provider { launch.account.as_deref() } else { None }
}

/// O `start` leva `opened` só ao servidor que se sabe novo.
fn sends_opened(api_level: Option<u32>) -> bool { api_level.is_some_and(|level| level >= OPENED_API) }

/// O cartão relido depois de um descarte sem resposta clara.
#[derive(Debug, PartialEq)]
enum Reread { Mine, Open, Elsewhere, Missing }

fn reread_dismissal(card: Option<&Card>, mine: &str) -> Reread {
    match card {
        None => Reread::Missing,
        // Sem id gravado, o servidor é anterior a ele: o escondido é este descarte, só que sem Desfazer.
        Some(card) if card.state == CardState::Hidden && !card.is_expired() && !card.is_superseded() && card.dismissal.as_deref().is_none_or(|d| d == mine) => Reread::Mine,
        Some(card) if card.state == CardState::Open => Reread::Open,
        Some(_) => Reread::Elsewhere,
    }
}

/// Uma sessão que o Iniciar criou e o `start` não marcou: o próximo Iniciar só marca, sem abrir outra. `owner`: a chave
/// da dona do cartão no clique; a marca vai a ela mesmo que a dona mude no meio.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Created { session: String, opened: Opened, owner: String }

/// O que o POST do diálogo levou de pasta, agente, modelo, esforço e conta; a conta que não foi é a automática.
fn sent_launch(body: &Value) -> Launch {
    let text = |key: &str| clean(body.get(key).and_then(Value::as_str));
    let provider = text("provider");
    let account = match provider.as_deref().unwrap_or("claude") { "claude" | "antigravity" => text("config_dir"), "codex" => text("codex_account"), _ => None };
    Launch { machine: None, cwd: text("cwd"), provider, model: text("model"), effort: text("effort"), account }
}

/// O fim de um Iniciar.
#[derive(Debug, PartialEq)]
pub(super) enum Settle { Marked(Card), Unmarked(Created, String), Failed(String) }

/// Uma criação sem confirmação (a resposta se perdeu ou veio ilegível): a sessão pode ter nascido, e o próximo Iniciar
/// confere na máquina (`key`, a chave do app) antes de criar outra.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Attempt { key: String, name: String, cwd: String }

/// O que a criação devolveu: a sessão (e o `start`) ou a tentativa que ficou sem resposta.
enum Begun { Created(Created, Result<Value, Failure>), Unsure(Attempt) }

/// A sessão da tentativa incerta na lista da máquina: o mesmo nome na mesma pasta.
fn attempt_landed<'a>(attempt: &Attempt, list: &'a [SessionInfo]) -> Option<&'a SessionInfo> {
    list.iter().find(|s| s.name == attempt.name && s.cwd.as_deref().is_some_and(|cwd| create::recents::same_path(cwd, &attempt.cwd)))
}

/// O corpo do `start`: servidor anterior ao `opened` recusa o corpo com ele, e ali vai só a sessão.
fn start_body(created: &Created, opened: bool) -> Value {
    if opened { json!({ "session": created.session, "opened": created.opened }) } else { json!({ "session": created.session }) }
}

/// As pastas sugeridas no menu: a do cartão só na máquina que ele sugeriu; noutra, só a escolhida (que ela conhece).
fn suggested_folders(card_cwd: Option<&str>, on_card_machine: bool, current: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = card_cwd.filter(|_| on_card_machine).map(str::to_owned).into_iter().collect();
    if let Some(cwd) = current && !out.iter().any(|c| c == cwd) { out.insert(0, cwd.to_owned()); }
    out
}

/// O fim do Iniciar pelo que voltou: a criação (`Err`: nada nasceu) e o `start`. Sessão criada com o cartão sem marca
/// (erro ou resposta ilegível) fica guardada, e o erro diz o nome dela.
pub(super) fn settle_start(result: Result<(Created, Result<Value, String>), String>) -> Settle {
    let (created, marked) = match result { Ok(done) => done, Err(error) => return Settle::Failed(error) };
    match marked.and_then(|value| serde_json::from_value::<Card>(value).map_err(|_| tr("invalid_response"))) {
        Ok(card) => Settle::Marked(card),
        Err(error) => {
            let text = tr_shared("assistant_suggest_start_failed", &[("session", &created.session), ("error", &error)]);
            Settle::Unmarked(created, text)
        }
    }
}

/// A pasta que sobrevive à troca de máquina: só a que a máquina nova conhece.
fn folder_on_machine(cwd: Option<String>, known: &[String]) -> Option<String> {
    cwd.filter(|cwd| known.iter().any(|k| create::recents::same_path(k, cwd)))
}

/// Os esforços do menu de agente: a lista fechada do agente; no Codex, os do modelo ou, sem eles, os comuns do Codex; no
/// OpenCode, só os do modelo.
fn menu_efforts(provider: &str, model_efforts: Option<&[String]>) -> Vec<String> {
    match card_levels(provider) {
        Some(levels) => levels.iter().map(|e| (*e).to_owned()).collect(),
        None if provider == "codex" => model_efforts.filter(|e| !e.is_empty()).map_or_else(|| CODEX_EFFORTS.map(String::from).to_vec(), <[String]>::to_vec),
        None => model_efforts.unwrap_or_default().to_vec(),
    }
}

/// O menu aberto de uma parte da frase.
pub(in crate::app) struct Menu {
    card: String,
    token: Token,
    /// A peça onde o menu se prende (cartão, parte e lugar da conversa).
    pub(in crate::app) anchor: String,
    /// A máquina da frase quando o menu abriu (a chave do app): as listas são dela.
    key: Option<String>,
    query: Option<Entity<InputState>>,
    focus: FocusHandle,
    /// Quem tinha o foco ao abrir: o Esc o devolve.
    origin: Option<FocusHandle>,
    highlight: usize,
    /// O agente do segmentado do menu de agente.
    tab: String,
    /// As linhas já filtradas e o porquê, refeitos na busca, na troca de agente e na chegada de uma lista.
    sections: Sections,
    why: Option<String>,
    _query_events: Option<Subscription>,
}

/// O estado dos cartões de sugestão da conversa do Assistente.
#[derive(Default)]
pub(in crate::app) struct Suggest {
    /// A frase como o dono deixou, pelo cartão; sem entrada, a sugestão do Assistente.
    choices: HashMap<String, Launch>,
    /// O alvo do "Mandar para" trocado no menu, pelo cartão.
    targets: HashMap<String, String>,
    /// Cartões com destino que o dono trocou, no menu dele, por abrir sessão nova: a frase vira a de abertura, com o Iniciar.
    new_session: HashSet<String>,
    pub(in crate::app) menu: Option<Menu>,
    /// Listas por máquina (a chave do app).
    lists: HashMap<String, Lists>,
    /// Cartões saindo depois do descarte: quando começou e a altura que tinham.
    leaving: HashMap<String, (Instant, f32)>,
    undo: Option<Undo>,
    undo_seq: u64,
    /// Sessões criadas cujo cartão ficou sem marca, pelo cartão.
    created: HashMap<String, Created>,
    /// Criações sem confirmação, pelo cartão.
    unsure: HashMap<String, Attempt>,
    /// O erro do Desfazer que falhou, pelo cartão: a restauração que termina tira só o dela do aviso.
    restore_errors: HashMap<String, String>,
    /// Quando o Iniciar deu certo, para o ✓ do botão.
    done: HashMap<String, Instant>,
}

/// A dona do Assistente e os ids das máquinas, lidos uma vez por desenho ou ação: os ids saem de um mapa montado na hora.
pub(super) struct Machines { owner: Option<String>, own_id: Option<String>, ids: HashMap<String, String> }

impl Machines {
    /// A chave do app da máquina `machine` (id de peer); `None` é a dona.
    fn key(&self, machine: Option<&str>) -> Option<String> {
        let Some(id) = machine.filter(|id| Some(*id) != self.own_id.as_deref()) else { return self.owner.clone() };
        self.ids.keys().find(|key| identity_of(key, &self.ids) == Some(id)).cloned()
    }

    fn is_owner(&self, key: &str) -> bool { self.owner.as_deref() == Some(key) }
}

/// O que uma linha do menu escolhe.
#[derive(Clone, Debug, PartialEq)]
enum Pick { Machine(Option<String>), Folder(String), Model(Option<String>), Effort(String), Account(Option<String>), Target(String), NewSession, Dismiss(DismissReason) }

/// A marca à esquerda da linha.
#[derive(Clone)]
enum Mark {
    Icon(IconName, Hsla),
    /// O logo do agente (o desenho dele em `assets/providers`), ou a letra quando não há desenho.
    Logo(String),
    /// A marca do Assistente, girando enquanto `true`: a conta automática, que ele escolhe.
    Assistant(SharedString, bool),
    /// Sem marca: a linha que repetiria a do vizinho (o modelo, abaixo do agente já escolhido).
    Blank,
}

#[derive(Clone)]
struct Item {
    pick: Pick,
    label: String,
    desc: Option<String>,
    meta: String,
    /// Folga da conta, de 0 a 1.
    bar: Option<f32>,
    dot: Option<Hsla>,
    mark: Mark,
    selected: bool,
    disabled: bool,
    danger: bool,
}

impl Item {
    fn new(pick: Pick, label: impl Into<String>, mark: Mark) -> Self {
        Self { pick, label: label.into(), desc: None, meta: String::new(), bar: None, dot: None, mark, selected: false, disabled: false, danger: false }
    }
    fn wanted(&self, query: &str) -> bool {
        query.is_empty() || self.label.to_lowercase().contains(query) || self.desc.as_deref().is_some_and(|d| d.to_lowercase().contains(query))
    }
}

type Sections = Vec<(String, Vec<Item>)>;

fn mark_view(mark: &Mark, size: f32) -> Div {
    let tile = div().size(px(size)).flex_shrink_0().rounded(px(5.)).flex().items_center().justify_center();
    match mark {
        Mark::Icon(icon, color) => tile.child(chrome::small_icon(icon.clone(), size - 4., *color)),
        Mark::Logo(provider) => {
            let (color, glyph) = theme::provider(provider);
            match chrome::provider_logo(provider, size - 4., color) {
                Some(logo) => tile.child(logo),
                None => tile.bg(color.opacity(0.16)).text_size(px(size * 0.6)).font_weight(FontWeight::BOLD).text_color(color).child(glyph),
            }
        }
        Mark::Assistant(key, running) => tile.child(AssistantMark::new(key.clone(), size - 2., if *running { MarkMode::Running } else { MarkMode::Still })
            .colors(theme::text(), theme::accent_text())),
        Mark::Blank => div(),
    }
}

fn provider_mark(provider: &str) -> Mark { Mark::Logo(provider.to_owned()) }

/// O que uma tecla faz com o foco no próprio cartão: ↵ aciona o principal, ⌘⌫ (Ctrl+⌫ fora do macOS) abre o Dispensar.
#[derive(Debug, PartialEq, Eq)]
enum CardKey { Primary, Dismiss }

fn card_key(key: &str, modifiers: &Modifiers) -> Option<CardKey> {
    let command = if cfg!(target_os = "macos") { modifiers.platform } else { modifiers.control };
    match key {
        "enter" if !modifiers.modified() => Some(CardKey::Primary),
        "backspace" if command && !modifiers.shift && !modifiers.alt => Some(CardKey::Dismiss),
        _ => None,
    }
}

/// A tecla do Dispensar como o sistema a escreve.
const DISMISS_KEYS: &str = if cfg!(target_os = "macos") { "⌘⌫" } else { "Ctrl ⌫" };

impl Hangar {
    pub(super) fn suggestion_machines(&self) -> Machines {
        let owner = self.assistant.owner.clone();
        let ids = self.identities();
        let own_id = owner.as_ref().and_then(|owner| ids.get(owner).cloned()
            .or_else(|| self.assistant.machines.iter().find(|m| &m.key == owner).and_then(|m| m.status.ready()).map(|s| s.machine.clone())))
            .filter(|id| !id.is_empty());
        Machines { owner, own_id, ids }
    }

    fn suggestion_api(&self, key: &str) -> Option<Api> {
        if self.assistant.owner.as_deref() == Some(key) { return self.assistant_api(); }
        self.machine_api(key).or_else(|| self.server_choices().into_iter().find(|c| c.key == key).and_then(|c| Api::new(&c.address, &c.token).ok()))
    }

    fn suggestion_initial(&self, card: &Card, machines: &Machines) -> Launch { launch_from(&card.body, machines.own_id.as_deref()) }

    /// A conta da frase do cartão do menu aberto, no agente `provider`.
    fn suggestion_menu_account(&self, provider: &str) -> Option<String> {
        let menu = self.assistant.suggest.menu.as_ref()?;
        let card = self.assistant_card(&menu.card)?;
        account_for(&self.suggestion_launch(card, &self.suggestion_machines()), provider).map(str::to_owned)
    }

    /// A frase de agora: a do dono, ou a sugestão.
    fn suggestion_launch(&self, card: &Card, machines: &Machines) -> Launch {
        self.assistant.suggest.choices.get(&card.id).cloned().unwrap_or_else(|| self.suggestion_initial(card, machines))
    }

    /// As sessões que a lista do app tem de uma máquina.
    fn machine_session_list(&self, key: &str) -> &[SessionInfo] {
        if key == self.active_key() { return &self.sessions; }
        self.remote.get(key).map(|list| list.sessions.as_slice()).unwrap_or_default()
    }

    pub(super) fn suggestion_machine_text(&self, machines: &Machines, machine: Option<&str>, cx: &App) -> String {
        match machines.key(machine) {
            Some(key) => self.machine_label(&key, cx),
            None => machine.unwrap_or_default().to_owned(),
        }
    }

    fn suggestion_account_text(&self, key: Option<&str>, provider: &str, account: Option<&str>) -> String {
        let Some(account) = account else { return tr_shared("assistant_suggest_auto", &[]) };
        let lists = key.and_then(|key| self.assistant.suggest.lists.get(key));
        let found = match provider {
            "codex" => lists.and_then(|l| l.codex.ok()).and_then(|list| list.iter().find(|a| a.id == account || a.name == account).map(|a| a.name.clone())),
            _ => lists.and_then(|l| l.claude.ok()).and_then(|list| list.iter().find(|a| a.path == account || a.label == account).map(|a| a.label.clone())),
        };
        found.unwrap_or_else(|| basename(account).trim_start_matches(".claude-").trim_start_matches(".codex-").to_owned())
    }

    fn suggestion_model_text(&self, key: Option<&str>, provider: &str, account: Option<&str>, model: &str) -> String {
        key.and_then(|key| self.assistant.suggest.lists.get(key)).and_then(|l| l.models.get(&models_key(provider, account))).and_then(Remote::ok)
            .and_then(|list| list.iter().find(|m| m.value() == model || m.id == model)).map_or_else(|| model.to_owned(), ModelOption::label)
    }

    /// Os esforços que o catálogo da máquina dá ao modelo; `None` sem catálogo lido ou sem o modelo nele.
    fn suggestion_model_efforts(&self, key: Option<&str>, provider: &str, account: Option<&str>, model: &str) -> Option<Vec<String>> {
        key.and_then(|key| self.assistant.suggest.lists.get(key)).and_then(|l| l.models.get(&models_key(provider, account))).and_then(Remote::ok)
            .and_then(|list| list.iter().find(|m| m.value() == model || m.id == model)).map(|m| m.efforts.clone())
    }

    fn suggestion_agent_text(&self, key: Option<&str>, launch: &Launch) -> String {
        let provider = launch.provider.as_deref().unwrap_or("claude");
        let mut parts = vec![create::provider_name(provider).to_owned()];
        if let Some(model) = &launch.model { parts.push(self.suggestion_model_text(key, provider, launch.account.as_deref(), model)); }
        if let Some(effort) = &launch.effort { parts.push(effort_label(effort)); }
        parts.join(" · ")
    }

    /// O cartão manda o pedido a uma sessão viva (Mandar) em vez de abrir outra (Iniciar): aberto, com destino que o dono não
    /// trocou por sessão nova; depois de usado, pelo que fez.
    pub(super) fn suggestion_sends(&self, card: &Card) -> bool {
        match card.state {
            CardState::Started => false,
            CardState::Sent => true,
            CardState::Open | CardState::Hidden => card_body_send_to(card).is_some() && !self.assistant.suggest.new_session.contains(&card.id),
            _ => card_body_send_to(card).is_some(),
        }
    }

    /// O cartão de tarefa saindo da conversa ou já escondido pelo dono: não aparece.
    pub(super) fn suggestion_gone(&self, card: &Card) -> bool {
        card.state == CardState::Hidden && !card.is_expired() && !card.is_superseded() && !self.assistant.suggest.leaving.contains_key(&card.id)
    }

    /// Cartões abertos que a conversa mostra, sem os que estão saindo.
    pub(super) fn suggestion_open_count(&self) -> Option<usize> {
        let list = self.assistant.messages.ok()?;
        Some(open_suggestions(list.iter().filter_map(|m| m.card.as_ref()), |id| self.assistant.suggest.leaving.contains_key(id)))
    }

    // ------------------------------------------------------------------------------------------------- desenho

    /// O cartão inteiro: a fonte (da pendência ligada, quando há), o título, o porquê, a citação e a frase.
    pub(super) fn render_suggestion_card(&self, place: &str, card: &Card, why: &[String], feed: &FeedCache, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let CardBody::Task { title, context, .. } = &card.body else { return div().into_any_element() };
        if self.suggestion_gone(card) { return div().into_any_element(); }
        let pending = feed.task_pending(&card.id, &self.assistant.pendings);
        let machines = self.suggestion_machines();
        let integrations = self.assistant_owner().and_then(|o| o.status.ready()).map(|s| s.integrations.as_slice()).unwrap_or_default();
        let group = SharedString::from(format!("assistant-sug-{place}-{}", card.id));
        let logo = pending.and_then(|p| integrations.iter().find(|i| i.id == p.source).and_then(|i| i.logo)
            .or_else(|| match p.source.as_str() { s if s.starts_with("slack") => Some(IntegrationLogo::Slack), s if s.starts_with("gmail") => Some(IntegrationLogo::Gmail), _ => None }));
        // Sem app de origem, a marca do Assistente: gira enquanto a sugestão espera e assenta quando ela abre.
        let source = div().size(px(32.)).flex_shrink_0().rounded(px(8.)).flex().items_center().justify_center().bg(theme::raised())
            .border_1().border_color(theme::border_strong())
            .child(match logo {
                Some(logo) => img(logo_image(logo)).size(px(18.)).object_fit(ObjectFit::Contain).into_any_element(),
                None if pending.is_some_and(|p| p.source == "hangar") => chrome::small_icon(IconName::SquareTerminal, 17., theme::muted()).into_any_element(),
                None => AssistantMark::new(SharedString::from(format!("{group}-mark")), 18., if card_open(card) { MarkMode::Running } else { MarkMode::Still })
                    .colors(theme::text(), theme::accent_text()).into_any_element(),
            });
        let meta: Vec<String> = pending.map(|p| {
            [p.who.clone().filter(|w| !w.trim().is_empty()), Some(source_name(&p.source, integrations).to_owned()), Some(since(&p.at)).filter(|s| !s.is_empty())]
                .into_iter().flatten().collect()
        }).unwrap_or_default();
        let meta = (!meta.is_empty()).then(|| div().flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::faint())
            .children(meta.into_iter().enumerate().flat_map(|(n, text)| {
                let dot = (n > 0).then(|| div().size(px(3.)).rounded_full().bg(theme::faint()).into_any_element());
                let text = if n == 0 { div().text_color(theme::muted()).child(text) } else { div().child(text) };
                dot.into_iter().chain([text.into_any_element()])
            })));
        let badge = self.render_suggestion_badge(card, &machines);
        // O porquê: o que a mensagem diz embaixo do link, ou a pendência; sem nenhum, o pedido do cartão.
        let reason: Vec<String> = if !why.is_empty() { why.to_vec() }
            else { pending.map(|p| p.why.clone()).filter(|w| !w.trim().is_empty()).map_or_else(|| vec![context.clone()], |w| vec![w]) };
        let quote = pending.and_then(|p| p.quote.clone()).filter(|q| !q.trim().is_empty());
        let top = div().flex().items_start().gap(px(12.))
            .child(source)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().flex().flex_wrap().items_center().gap(px(8.))
                    .child(div().min_w_0().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title.clone()))
                    .children(badge))
                .children(meta));
        // O foco do cartão vive enquanto ele está na tela (estado por chave): some junto com o cartão.
        let focus = window.use_keyed_state(SharedString::from(format!("{group}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let focused = focus.is_focused(window);
        let body = div().id(group.clone()).group(group.clone()).relative().w_full().p(px(16.)).pb(px(14.)).rounded(px(14.))
            .bg(theme::ask_card_bg()).border_1().border_color(theme::border()).shadow(theme::card_shadow())
            // O hover vem depois do foco no GPUI: com o foco, ele apagaria o anel.
            .when(!focused, |el| el.hover(|s| s.border_color(theme::border_strong())))
            .map(|el| {
                let (id, anchor, mine) = (card.id.clone(), format!("{group}-dismiss"), focus.clone());
                // Os atalhos ↵ e ⌘⌫ do cartão não entram no cadastro de teclas (keyboard.rs): valem só com o foco no próprio
                // cartão, como o ↵ de um botão focado, e não competem com atalho global nenhum.
                el.track_focus(&focus).focus(|s| s.border_color(theme::accent()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| if !mine.contains_focused(window, cx) { mine.focus(window, cx) })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        // Só com o foco no próprio cartão: num seletor ou botão dele, o ↵ é daquele controle.
                        if !focus.is_focused(window) { return; }
                        match card_key(&event.keystroke.key, &event.keystroke.modifiers) {
                            // O ↵ segurado não repete: o cartão que virou aberto não abre a sessão sozinho.
                            Some(CardKey::Primary) => if !event.is_held { this.suggestion_primary(&id, window, cx) },
                            // O mesmo bloqueio do botão: com o Iniciar em andamento ou o ✓ na tela, dispensar não vale.
                            Some(CardKey::Dismiss) => if this.assistant_card(&id).is_some_and(card_open)
                                && !this.assistant.busy.contains(&id) && !this.suggestion_flash(&id) {
                                this.toggle_suggestion_menu(id.clone(), Token::Dismiss, anchor.clone(), window, cx);
                            },
                            None => return,
                        }
                        cx.stop_propagation();
                    }))
            })
            .child(top)
            .children(reason.into_iter().map(|line| div().ml(px(44.)).mt(px(8.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(line)))
            .children(quote.map(|q| div().ml(px(44.)).mt(px(8.)).pl(px(11.)).py(px(6.)).pr(px(10.)).border_l_2().border_color(theme::accent().opacity(0.35))
                .rounded_r(px(8.)).bg(theme::hover()).text_size(px(12.5)).text_color(theme::body_text()).whitespace_normal().child(q)))
            .child(div().mt(px(12.)).child(self.render_suggestion_launch(&group, card, &machines, true, focused, cx)));
        let body = popup::anchor(div().w_full(), format!("{group}-frame")).child(body);
        match self.assistant.suggest.leaving.get(&card.id).copied() {
            // Saindo: a altura fecha e o cartão apaga, sem esperar a resposta do servidor.
            Some((_, height)) if !cx.reduce_motion() => div().w_full().overflow_hidden().child(body)
                .with_animation(SharedString::from(format!("{group}-leave")), Animation::new(LEAVE).with_easing(motion::ease_out), move |el, t| {
                    el.h(px(height * (1. - t))).opacity(1. - t).mt(px(-10. * t))
                }).into_any_element(),
            Some(_) => div().into_any_element(),
            None => body.into_any_element(),
        }
    }

    /// O selo ao lado do título: a sessão aberta trabalhando, ou o pedido entregue.
    fn render_suggestion_badge(&self, card: &Card, machines: &Machines) -> Option<AnyElement> {
        let pill = || div().h(px(22.)).px(px(9.)).rounded_full().flex().items_center().gap(px(6.)).text_size(px(12.))
            .text_color(theme::success_text()).bg(theme::success().opacity(0.12));
        match card.state {
            CardState::Started => {
                let stored = card.session.as_deref().filter(|s| !s.is_empty())?;
                let (machine, session) = session_place(stored, card.opened.as_ref().and_then(|o| o.machine.as_deref()));
                let session = session.to_owned();
                let key = machines.key(machine);
                let state = key.as_deref().and_then(|key| self.target_session(&super::super::sidebar::Target::new(key, &session))).map(|s| s.state.clone());
                let working = state.as_deref() == Some("working");
                let dot = div().size(px(7.)).rounded_full().bg(theme::success());
                let dot = if working { div().child(dot).with_animation(SharedString::from(format!("assistant-sug-live-{}", card.id)),
                    Animation::new(motion::PULSE).repeat(), |el, t| el.opacity(0.45 + 0.55 * (1. - motion::pulse_wave(t)))).into_any_element() }
                    else { dot.into_any_element() };
                let text = if working { format!("{session} · {}", tr("assistant_sug_working")) } else { session };
                Some(pill().child(dot).child(text).into_any_element())
            }
            CardState::Sent => Some(pill().child(chrome::small_icon(IconName::Check, 13., theme::success_text())).child(tr_shared("assistant_suggest_delivered", &[])).into_any_element()),
            _ if card.is_superseded() => {
                let text = if card.superseded_by.as_deref() == Some("direct") {
                    tr("assistant_card_superseded_direct")
                } else {
                    tr("assistant_card_superseded")
                };
                Some(
                    div()
                        .h(px(22.))
                        .px(px(9.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .text_color(theme::muted())
                        .bg(theme::raised())
                        .child(text)
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    /// O ✓ do Iniciar que acabou de dar certo ainda na tela.
    fn suggestion_flash(&self, card: &str) -> bool { self.assistant.suggest.done.get(card).is_some_and(|at| at.elapsed() < DONE_FLASH) }

    fn suggestion_menu_open(&self, card: &str, token: Token, anchor: &str) -> bool {
        self.assistant.suggest.menu.as_ref().is_some_and(|m| m.card == card && m.token == token && m.anchor == anchor)
    }

    /// A escolha em lista (rótulo à esquerda, valor à direita) e, embaixo, "voltar à sugestão" e o Iniciar (ou Mandar);
    /// aberta, só leitura com "Abrir sessão". `place` separa o mesmo cartão desenhado em dois lugares.
    /// `standalone`: o cartão solto, com o Dispensar dele e a barra como a faixa de baixo do cartão; dentro da pendência
    /// quem dispensa é a pendência, e a escolha fica num painel.
    /// `focused`: o cartão tem o foco, e as ações mostram as teclas ↵ e ⌘⌫.
    pub(super) fn render_suggestion_launch(&self, place: &str, card: &Card, machines: &Machines, standalone: bool, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let CardBody::Task { send_to, .. } = &card.body else { return div().into_any_element() };
        let open = card_open(card);
        let sends = self.suggestion_sends(card);
        let busy = self.assistant.busy.contains(&card.id);
        let flash = self.suggestion_flash(&card.id);
        let settled = !open;
        let id = card.id.clone();
        let token = |token: Token, mark: Mark, value: String, sub: Option<String>, changed: bool, cx: &mut Context<Self>| {
            let anchor = format!("{place}-{}", token.key());
            let expanded = self.suggestion_menu_open(&id, token, &anchor);
            let (card, anchor_for_click) = (id.clone(), anchor.clone());
            let label = div().min_w_0().flex().items_center().gap(px(5.)).overflow_hidden()
                .child(div().flex_shrink_0().child(value.clone()))
                .children(sub.map(|s| div().min_w_0().truncate().text_color(theme::faint()).child(s)));
            // A troca de valor entra com um esmaecer curto; a primeira vista não anima.
            let label = if changed && !cx.reduce_motion() {
                div().relative().min_w_0().child(label).with_animation(SharedString::from(format!("{anchor}-v-{value}")), Animation::new(SWAP).with_easing(motion::ease_out),
                    |el, t| el.opacity(t).top(px(3. * (1. - t)))).into_any_element()
            } else { label.into_any_element() };
            // Aberto, um seletor com caixa e seta; depois de iniciado, só o texto do que abriu.
            let button = Press::new(SharedString::from(format!("{anchor}-token"))).relative().w_full().h(px(36.)).pl(px(if settled { 2. } else { 10. })).pr(px(8.))
                .gap(px(8.)).rounded(px(8.)).text_size(px(13.)).text_color(theme::text()).whitespace_nowrap()
                .accessibility_label(value.clone())
                .child(mark_view(&mark, 18.))
                .child(div().flex_1().min_w_0().child(label))
                .when(!settled, |el| el.cursor_pointer().bg(theme::raised()).border_1()
                    .border_color(if expanded { theme::accent() } else { theme::border_strong() })
                    .hover(|s| s.border_color(theme::text().opacity(0.3))).focus_visible(|s| s.border_color(theme::accent()))
                    .child(chrome::small_icon(if expanded { IconName::ChevronUp } else { IconName::ChevronDown }, 13., if expanded { theme::text() } else { theme::muted() }))
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_suggestion_menu(card.clone(), token, anchor_for_click.clone(), window, cx))))
                .when(changed && !settled, |el| el.child(div().absolute().top(px(-3.)).right(px(-3.)).size(px(8.)).rounded_full().bg(theme::accent())
                    .border_2().border_color(theme::ask_card_bg())));
            popup::anchor(div().w_full(), anchor).child(button).into_any_element()
        };
        // O nome pequeno em cima e o seletor embaixo; aos pares, a grade fica em 4 colunas no cartão largo e em 2 no estreito
        // (3 + 1 nunca aparece). Mais estreito que dois seletores, o par encolhe e um desce para baixo do outro, sem recorte.
        let cell = |label: String, value: AnyElement| div().flex_1().min_w(px(140.)).flex().flex_col().gap(px(4.))
            .child(div().pl(px(2.)).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(label))
            .child(value).into_any_element();
        let pair = |a: AnyElement, b: AnyElement| div().flex_1().flex_basis(px(300.)).min_w_0().flex().flex_wrap().gap(px(8.)).child(a).child(b).into_any_element();
        let shared = |key: &str| tr_shared(key, &[]);
        let initial = self.suggestion_initial(card, machines);
        let current = self.suggestion_launch(card, machines);
        let fields = if let Some(target) = send_to.as_ref().filter(|_| sends) {
            let target = self.assistant.suggest.targets.get(&card.id).cloned().filter(|_| open).or_else(|| card.session.clone().filter(|_| !open)).unwrap_or_else(|| target.clone());
            let changed = open && target != *send_to.as_ref().unwrap_or(&target);
            let value = token(Token::Target, Mark::Icon(IconName::SquareTerminal, theme::muted()), target, None, changed, cx);
            div().w_full().child(cell(shared(if open { "assistant_suggest_send_to" } else { "assistant_suggest_sent_to" }), value)).into_any_element()
        } else {
            let (launch, auto) = match card.opened.clone().filter(|_| !open) {
                None => (current.clone(), false),
                Some(o) => (Launch { machine: o.machine, cwd: o.cwd, provider: o.provider, model: o.model, effort: o.effort, account: o.account }, o.account_auto),
            };
            let changed = if open { edited(&initial, &launch) } else { Vec::new() };
            let key = machines.key(launch.machine.as_deref());
            let provider = launch.provider.clone().unwrap_or_else(|| "claude".into());
            let own = key.as_deref().is_some_and(|k| machines.is_owner(k));
            let machine_sub = own.then(|| format!("· {}", shared("assistant_suggest_assistant_machine")));
            let machine = token(Token::Machine, Mark::Icon(IconName::Monitor, theme::muted()), self.suggestion_machine_text(machines, launch.machine.as_deref(), cx),
                machine_sub, changed.contains(&Token::Machine), cx);
            let folder = launch.cwd.as_deref().map(basename).filter(|f| !f.is_empty()).map_or_else(|| tr("assistant_sug_pick_folder"), str::to_owned);
            let folder_sub = launch.cwd.as_deref().map(|cwd| match crate::app::search::home_short(cwd) { s if s == "~" => "· ~/".to_owned(), s => format!("· {s}") });
            let folder = token(Token::Folder, Mark::Icon(IconName::Folder, theme::muted()), folder, folder_sub, changed.contains(&Token::Folder), cx);
            // O agente em destaque e o modelo e o esforço em cinza ao lado.
            let agent_text = self.suggestion_agent_text(key.as_deref(), &launch);
            let (agent_main, agent_sub) = match agent_text.split_once(" · ") { Some((a, b)) => (a.to_owned(), Some(format!("· {b}"))), None => (agent_text, None) };
            let agent = token(Token::Agent, provider_mark(&provider), agent_main, agent_sub, changed.contains(&Token::Agent), cx);
            // Sem conta, a automática com o que ela faz ao lado; aberta por ela, o nome da escolhida com "automática" ao lado.
            let (account, sub) = match launch.account.as_deref() {
                None => (shared("assistant_suggest_auto_title"), Some(format!("· {}", shared("assistant_suggest_auto_sub")))),
                Some(account) => (self.suggestion_account_text(key.as_deref(), &provider, Some(account)), auto.then(|| format!("· {}", shared("assistant_suggest_auto")))),
            };
            let mark = if launch.account.is_none() || auto { Mark::Assistant(SharedString::from(format!("{place}-account-mark")), open) }
                else { Mark::Icon(IconName::UserRound, theme::muted()) };
            let account = token(Token::Account, mark, account, sub, changed.contains(&Token::Account) || (auto && !open), cx);
            div().w_full().flex().flex_wrap().gap(px(8.))
                .child(pair(cell(shared("assistant_suggest_row_machine"), machine), cell(shared("assistant_suggest_row_folder"), folder)))
                .child(pair(cell(shared("assistant_suggest_row_agent"), agent), cell(shared("assistant_suggest_row_account"), account)))
                .into_any_element()
        };
        // Trocar o destino por sessão nova também é mudança: o "voltar à sugestão" volta ao Mandar.
        let changed_any = open && if sends { self.assistant.suggest.targets.contains_key(&card.id) }
            else { initial != current || send_to.is_some() };
        let actions = self.render_suggestion_actions(place, card, sends, changed_any, busy, flash, standalone, focused, cx);
        // O erro local é da tentativa que não abriu; o cartão já aberto ou entregue não o mostra mais.
        let local = self.assistant.card_errors.get(&card.id).filter(|_| !matches!(card.state, CardState::Started | CardState::Sent));
        let error = local.cloned().or_else(|| card_failure(card))
            .map(|e| div().id(SharedString::from(format!("{place}-error"))).role(Role::Alert).text_xs().text_color(theme::danger_text()).whitespace_normal().child(e));
        let started = matches!(card.state, CardState::Started | CardState::Sent);
        let session = card.session.as_deref().filter(|s| !s.is_empty()).map(|s| session_place(s, None).1.to_owned());
        let status = match (card.state, session) {
            (CardState::Started, Some(s)) => tr_shared("assistant_suggest_status_started", &[("session", &s)]),
            (CardState::Started, None) => shared("assistant_suggest_status_started_plain"),
            (CardState::Sent, Some(s)) => tr_shared("assistant_suggest_status_sent", &[("session", &s)]),
            (CardState::Sent, None) => shared("assistant_suggest_status_sent_plain"),
            _ if open => shared(if sends { "assistant_suggest_status_send" } else { "assistant_suggest_status_open" }),
            // A falha já aparece na linha do erro, embaixo do painel.
            (CardState::Failed, _) => String::new(),
            _ => state_text(card).unwrap_or_default(),
        };
        // Só o Iniciar desta tela anima a passagem para o verde; o cartão que já chega aberto aparece pronto.
        let fresh = started && !cx.reduce_motion() && self.assistant.suggest.done.get(&card.id).is_some_and(|at| at.elapsed() < OPENED_TINT * 2);
        // A barra de ações: o estado à esquerda, as ações à direita; aberta, ela e o painel passam a verde.
        let tint = |el: Div, t: f32| el.bg(theme::success().opacity(0.06 * t)).border_color(theme::success().opacity(0.18 * t));
        // Solto, a barra ocupa a borda de baixo do cartão: as margens negativas desfazem o respiro dele (16 dos lados, 14 embaixo).
        let bar = div().min_h(px(48.)).flex().flex_wrap().items_center().gap(px(12.)).pl(px(16.)).pr(px(10.)).py(px(8.)).border_t_1()
            .map(|el| if standalone { el.mt(px(16.)).mx(px(-16.)).mb(px(-14.)).rounded_b(px(13.)).bg(theme::text().opacity(0.025)) } else { el.w_full() })
            .when(!started, |el| el.border_color(theme::border()))
            .child(div().flex_1().min_w(px(160.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(status))
            .child(div().ml_auto().child(actions));
        if standalone {
            let error = error.map(|e| e.mt(px(10.)));
            let bar = if fresh {
                bar.with_animation(SharedString::from(format!("{place}-opened")), Animation::new(OPENED_TINT).with_easing(motion::ease_out), move |el, t| tint(el, t)).into_any_element()
            } else if started { tint(bar, 1.).into_any_element() } else { bar.into_any_element() };
            return div().w_full().flex().flex_col().child(fields).children(error).child(bar).into_any_element();
        }
        let panel = div().w_full().flex().flex_col().rounded(px(12.)).overflow_hidden().border_1()
            .bg(if started { theme::success().opacity(0.04) } else { theme::inset() })
            .border_color(if started { theme::success().opacity(0.18) } else { theme::border() })
            .child(div().w_full().p(px(12.)).child(fields));
        let bar = if fresh {
            bar.with_animation(SharedString::from(format!("{place}-opened")), Animation::new(OPENED_TINT).with_easing(motion::ease_out), move |el, t| tint(el, t)).into_any_element()
        } else if started { tint(bar, 1.).into_any_element() } else { bar.into_any_element() };
        div().w_full().flex().flex_col().gap(px(6.)).child(panel.child(bar)).children(error).into_any_element()
    }

    /// O principal pelo teclado: aberto, o Iniciar (ou o Mandar); aberta ou entregue, abre a sessão.
    fn suggestion_primary(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.assistant_card(id).cloned() else { return };
        if card_open(&card) {
            if !self.assistant.busy.contains(id) && !self.suggestion_flash(id) { self.suggestion_go(id, window, cx); }
            return;
        }
        if let Some(session) = card.session.clone().filter(|s| !s.is_empty() && matches!(card.state, CardState::Started | CardState::Sent)) {
            let machine = card.opened.as_ref().and_then(|o| o.machine.clone());
            self.open_suggestion_session(machine.as_deref(), &session, window, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_suggestion_actions(&self, place: &str, card: &Card, send: bool, changed: bool, busy: bool, flash: bool, dismissable: bool, focused: bool,
        cx: &mut Context<Self>) -> AnyElement {
        let id = card.id.clone();
        let row = div().flex_shrink_0().flex().items_center().gap(px(6.));
        let keycap = |keys: &'static str, on: Hsla| div().flex_none().px(px(5.)).py(px(1.)).rounded(px(5.)).bg(on.opacity(0.16))
            .font_family(theme::MONO).text_size(px(10.5)).text_color(on).child(keys);
        if !card_open(card) && !flash {
            let open = match card.state {
                CardState::Started | CardState::Sent => card.session.clone().filter(|s| !s.is_empty()),
                _ => None,
            };
            let label = if card.state == CardState::Sent { tr_shared("assistant_suggest_view_session", &[]) } else { tr("assistant_open_session") };
            return row.children(open.map(|session| {
                let machine = card.opened.as_ref().and_then(|o| o.machine.clone());
                let ink = gpui::white();
                Press::new(SharedString::from(format!("{place}-open"))).h(px(32.)).pl(px(12.)).pr(px(6.)).gap(px(8.)).rounded(px(7.)).cursor_pointer()
                    .bg(theme::success()).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
                    .hover(|s| s.opacity(0.92)).focus_visible(|s| s.border_2().border_color(theme::accent()))
                    .accessibility_label(label.clone())
                    .child(chrome::small_icon(IconName::ExternalLink, 14., ink)).child(label).when(focused, |el| el.child(keycap("↵", ink)))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_suggestion_session(machine.as_deref(), &session, window, cx)))
            })).into_any_element();
        }
        let reset = changed.then(|| {
            let card = id.clone();
            Press::new(SharedString::from(format!("{place}-reset"))).px(px(6.)).py(px(4.)).rounded(px(6.)).cursor_pointer().text_size(px(12.))
                .text_color(theme::accent_text()).hover(|s| s.bg(theme::accent_dim())).focus_visible(|s| s.bg(theme::accent_dim()))
                .child(tr_shared("assistant_suggest_reset", &[]))
                .on_click(cx.listener(move |this, _, _, cx| this.reset_suggestion(&card, cx)))
        });
        // Com o Iniciar ou o Mandar em andamento, ou o ✓ ainda na tela, dispensar não vale.
        let locked = busy || flash;
        let anchor = format!("{place}-dismiss");
        let menu_open = self.suggestion_menu_open(&id, Token::Dismiss, &anchor);
        let dismiss = {
            let (card, anchor) = (id.clone(), anchor.clone());
            Press::new(SharedString::from(format!("{place}-dismiss-button"))).h(px(32.)).pl(px(10.)).pr(px(6.)).gap(px(8.)).rounded(px(7.)).cursor_pointer()
                .text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(if locked { theme::faint() } else { theme::muted() })
                .hover(|s| s.bg(theme::hover()).text_color(theme::text())).focus_visible(|s| s.bg(theme::hover()))
                .when(menu_open, |el| el.bg(theme::hover()).text_color(theme::text()))
                .disabled(locked)
                .accessibility_label(tr_shared("assistant_suggest_dismiss", &[]))
                .child(tr_shared("assistant_suggest_dismiss_action", &[])).when(focused, |el| el.child(popup::key_hint(DISMISS_KEYS)))
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_suggestion_menu(card.clone(), Token::Dismiss, anchor.clone(), window, cx)))
        };
        let dismiss = dismissable.then(|| popup::anchor(div().flex_shrink_0(), anchor).child(dismiss));
        let divider = dismissable.then(|| div().flex_none().mx(px(4.)).w(px(1.)).h(px(16.)).bg(theme::border_strong()));
        let (label, icon) = if send { (tr_shared("assistant_suggest_send", &[]), IconName::ArrowRight) } else { (tr("assistant_start"), IconName::Zap) };
        let go = if flash {
            page_button(Button::new(SharedString::from(format!("{place}-go"))).small().primary().icon(IconName::Check).label(label), Weight::Full, cx)
        } else {
            let card = id.clone();
            page_off(page_button(Button::new(SharedString::from(format!("{place}-go"))).small().primary().icon(icon).label(label), Weight::Full, cx), busy).loading(busy)
                .when(focused, |el| el.child(div().ml(px(2.)).px(px(5.)).rounded(px(5.)).bg(theme::on_accent().opacity(0.12)).font_family(theme::MONO).text_size(px(11.)).child("↵")))
                .on_click(cx.listener(move |this, _, window, cx| this.suggestion_go(&card, window, cx)))
        };
        row.children(reset).children(dismiss).children(divider).child(go).into_any_element()
    }

    /// O aviso do descarte no pé da conversa, com o Desfazer e a barra do tempo.
    pub(super) fn render_suggestion_undo(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let undo = self.assistant.suggest.undo.as_ref()?;
        let button = Button::new("assistant-undo-button").on_click(cx.listener(|this, _, _, cx| this.restore_suggestion(cx)));
        let toast = undo_toast(&format!("assistant-undo-{}", undo.seq), undo_text(&undo.cards), button, cx);
        Some(div().absolute().bottom(px(14.)).left_0().right_0().flex().justify_center()
            .child(div().relative().child(self.mark_cover(panes::Area::Assistant)).child(toast)).into_any_element())
    }

    // ------------------------------------------------------------------------------------------------- menu

    fn toggle_suggestion_menu(&mut self, card: String, token: Token, anchor: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.suggestion_menu_open(&card, token, &anchor) { self.close_suggestion_menu(window, cx); return; }
        let Some(found) = self.assistant_card(&card).cloned() else { return };
        let machines = self.suggestion_machines();
        let launch = self.suggestion_launch(&found, &machines);
        let key = machines.key(launch.machine.as_deref());
        let query = token.searchable().then(|| {
            let placeholder = tr(match token { Token::Machine => "assistant_sug_search_machine", Token::Folder => "assistant_sug_search_folder",
                Token::Account => "assistant_sug_search_account", _ => "assistant_sug_search_session" });
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        });
        let sub = query.as_ref().map(|input| cx.subscribe_in(input, window, |this, _, event: &InputEvent, _, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            this.typed_folder_changed(cx);
            this.refresh_suggestion_menu(cx);
            // A busca nova realça o primeiro resultado.
            if let Some(menu) = this.assistant.suggest.menu.as_mut() { menu.highlight = 0; }
        }));
        let focus = cx.focus_handle();
        let origin = window.focused(cx);
        let tab = launch.provider.clone().unwrap_or_else(|| "claude".into());
        // A conferência de um caminho digitado vale enquanto o menu está aberto: a pasta pode ter sido criada depois.
        if token == Token::Folder && let Some(lists) = key.as_ref().and_then(|k| self.assistant.suggest.lists.get_mut(k)) { lists.typed.values_mut().for_each(Remote::reset); }
        let menu = Menu { card, token, anchor, key: key.clone(), query, focus, origin, highlight: 0, tab: tab.clone(), sections: Vec::new(), why: None, _query_events: sub };
        match &menu.query { Some(input) => input.update(cx, |input, cx| input.focus(window, cx)), None => menu.focus.focus(window, cx) }
        self.assistant.suggest.menu = Some(menu);
        if let Some(key) = key { self.load_suggestion_lists(&key, token, &tab, cx); }
        self.refresh_suggestion_menu(cx);
        // O realce começa no escolhido.
        if let Some(menu) = self.assistant.suggest.menu.as_mut() {
            let selected = menu_items(menu).position(|i| i.selected && !i.disabled).unwrap_or(0);
            menu.highlight = selected;
        }
    }

    /// Fecha o menu de uma parte da frase; diz se havia um. `window` devolve o foco a quem o abriu.
    pub(in crate::app) fn close_suggestion_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.assistant.suggest.menu.take() else { return false };
        if let Some(origin) = menu.origin { origin.focus(window, cx); }
        cx.notify();
        true
    }

    /// Refaz as linhas do menu aberto: ao abrir, na busca, na troca de agente e na chegada de uma lista.
    fn refresh_suggestion_menu(&mut self, cx: &mut Context<Self>) {
        let Some((sections, why)) = self.suggestion_sections(cx) else { return };
        if let Some(menu) = self.assistant.suggest.menu.as_mut() {
            // Uma lista que chega insere linhas antes: o realce segue a opção, não a posição.
            let old = menu_items(menu).nth(menu.highlight).map(|i| i.pick.clone());
            (menu.sections, menu.why) = (sections, why);
            menu.highlight = highlight_after(old.as_ref(), &menu.sections);
        }
        cx.notify();
    }

    /// A ida ao servidor de cada lista que o menu de `token` precisa e ainda não foi lida nem está a caminho: o de agente
    /// lê os agentes e os modelos; o de conta, as contas do agente e a cota.
    fn load_suggestion_lists(&mut self, key: &str, token: Token, provider: &str, cx: &mut Context<Self>) {
        let Some(api) = self.suggestion_api(key) else { return };
        let lists = self.assistant.suggest.lists.entry(key.to_owned()).or_default();
        type Put = fn(&mut Lists, u64, Result<Value, String>);
        let mut work: Vec<(u64, &'static str, Put)> = Vec::new();
        match token {
            Token::Folder if fresh(&lists.projects) => {
                let seq = lists.projects.start();
                let (api, key) = (api.clone(), key.to_owned());
                run_no_window(&self.runtime, async move { let read = async {
                    let roots = api.server_read(&["fs", "roots"], &[], 15).await.map_err(|e| Self::fetch_failure(&e))?;
                    let roots: Vec<String> = serde_json::from_value::<Vec<super::super::folder_picker::Root>>(roots).map_err(|_| tr("invalid_response"))?
                        .into_iter().map(|r| r.path).collect();
                    let scans = futures::future::join_all(roots.iter().map(|root| {
                        let api = api.clone();
                        async move { super::super::folder_picker::scan_of(api.server_read(&["fs", "scan"], &[("root", root.as_str())], 15).await) }
                    })).await;
                    // A raiz que não leu fica de fora com o motivo à vista; as outras seguem.
                    let mut error = None;
                    let mut folders = Vec::new();
                    for (root, scan) in roots.iter().zip(scans) {
                        match scan {
                            Ok(scan) => {
                                if let Some(why) = scan.error { error.get_or_insert(format!("{root}: {why}")); }
                                folders.extend(scan.entries.into_iter().map(|e| e.path));
                            }
                            Err(why) => { error.get_or_insert(format!("{root}: {why}")); }
                        }
                    }
                    Ok::<_, String>(Projects { roots, folders, error })
                }; Ok::<_, Failure>(read.await) }, cx, move |this: &mut Self, result, cx| {
                    this.assistant.suggest.lists.entry(key).or_default().projects.finish(seq, result.map_err(|e| Self::fetch_failure(&e)).and_then(|r| r));
                    this.check_typed_folder(cx);
                    this.refresh_suggestion_menu(cx);
                });
            }
            Token::Agent if fresh(&lists.providers) => work.push((lists.providers.start(), "providers", |l, seq, r| {
                let parsed = r.and_then(|v| serde_json::from_value::<HashMap<String, create::Probe>>(v).map_err(|_| tr("invalid_response")))
                    .map(|map| create::PROVIDERS.into_iter().filter(|p| map.get(*p).is_some_and(|probe| probe.disponivel)).map(str::to_owned).collect());
                l.providers.finish(seq, parsed);
            })),
            Token::Account if matches!(provider, "claude" | "codex") => {
                if provider == "claude" && fresh(&lists.claude) {
                    work.push((lists.claude.start(), "claude-configs", |l, seq, r| { l.claude.finish(seq, parsed(r)); }));
                }
                if provider == "codex" && fresh(&lists.codex) {
                    work.push((lists.codex.start(), "codex-contas", |l, seq, r| { l.codex.finish(seq, parsed(r)); }));
                }
                if fresh(&lists.quotas) { work.push((lists.quotas.start(), "cotas", |l, seq, r| { l.quotas.finish(seq, parsed(r)); })); }
            }
            _ => {}
        }
        for (seq, path, put) in work {
            let (api, key) = (api.clone(), key.to_owned());
            run_no_window(&self.runtime, async move { api.server_read(&[path], &[], TIMEOUT * 2).await }, cx, move |this: &mut Self, result, cx| {
                if path == "cotas" && let Err(error) = &result {
                    eprintln!("[assistente] cota das contas não veio de {key}: {}", error.detail);
                }
                put(this.assistant.suggest.lists.entry(key).or_default(), seq, result.map_err(|e| Self::fetch_failure(&e)));
                this.refresh_suggestion_menu(cx);
            });
        }
        if token == Token::Agent { self.load_suggestion_models(key, provider, cx); }
    }

    /// O catálogo de modelos do agente na conta que a frase do menu aberto escolheu: o servidor lê o de cada conta.
    fn load_suggestion_models(&mut self, key: &str, provider: &str, cx: &mut Context<Self>) {
        let Some(api) = self.suggestion_api(key) else { return };
        let account = self.suggestion_menu_account(provider);
        let entry = models_key(provider, account.as_deref());
        let remote = self.assistant.suggest.lists.entry(key.to_owned()).or_default().models.entry(entry.clone()).or_default();
        if !fresh(remote) { return; }
        let seq = remote.start();
        let key = key.to_owned();
        let query = model_query(provider, account.as_deref());
        // A primeira leitura do OpenCode sobe o serviço dele antes de listar.
        let seconds = if provider == "opencode" { 60 } else { TIMEOUT * 2 };
        run_no_window(&self.runtime, async move {
            let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            api.server_read(&["model-options"], &query, seconds).await
        }, cx, move |this: &mut Self, result, cx| {
            let parsed = result.map_err(|e| Self::fetch_failure(&e)).and_then(|v| catalog_models(&v));
            this.assistant.suggest.lists.entry(key).or_default().models.entry(entry).or_default().finish(seq, parsed);
            this.refresh_suggestion_menu(cx);
        });
    }

    /// `HANGAR_NATIVE_PREVIEW=assistant-suggestion`: as listas de amostra da máquina `key`, sem rede.
    #[cfg(debug_assertions)]
    pub(super) fn preview_suggestion_lists(&mut self, key: &str) {
        let lists = self.assistant.suggest.lists.entry(key.to_owned()).or_default();
        lists.providers.set(Ok(create::PROVIDERS.iter().map(|p| (*p).to_owned()).collect()));
        let models = catalog_models(&serde_json::json!({ "models": [{ "id": "default", "name": "Default (recommended)" }, { "id": "opus", "name": "Opus" },
            { "id": "sonnet", "name": "Sonnet" }, { "id": "haiku", "name": "Haiku" }] }));
        lists.models.entry(models_key("claude", None)).or_default().set(models);
        let folders = ["hangar", "promedico-web", "ms-laudo-ia", "pmedico-marketplace"].map(|f| format!("/home/jefferson/sistemas/{f}")).to_vec();
        lists.projects.set(Ok(Projects { roots: vec!["/home/jefferson".into(), "/home/jefferson/sistemas".into()], folders, error: None }));
    }

    /// A busca da pasta mudou: confere o caminho digitado 300 ms depois da última tecla, para não ir à máquina a cada letra.
    fn typed_folder_changed(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.assistant.suggest.menu.as_ref().filter(|m| m.token == Token::Folder) else { return };
        let typed = menu.query.as_ref().map(|q| q.read(cx).value().to_string()).unwrap_or_default();
        if typed_folder(&typed).is_none() { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPED_WAIT).await;
            let _ = this.update(cx, |this, cx| {
                let now = this.assistant.suggest.menu.as_ref().and_then(|m| m.query.as_ref()).map(|q| q.read(cx).value().to_string());
                if now.as_deref() == Some(typed.as_str()) { this.check_typed_folder(cx); }
            });
        }).detach();
    }

    /// Confere na máquina o caminho que está na busca da pasta, uma vez por caminho enquanto o menu está aberto: o "Usar
    /// <caminho>" só aparece com ele lá. O absoluto vai à raiz que o contém; o `~`, que só o servidor sabe abrir, é
    /// tentado em cada raiz até uma aceitá-lo.
    fn check_typed_folder(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.assistant.suggest.menu.as_ref().filter(|m| m.token == Token::Folder) else { return };
        let Some(key) = menu.key.clone() else { return };
        let typed = menu.query.as_ref().map(|q| q.read(cx).value().to_string()).unwrap_or_default();
        let Some(path) = typed_folder(&typed) else { return };
        let Some(api) = self.suggestion_api(&key) else { return };
        let lists = self.assistant.suggest.lists.entry(key.clone()).or_default();
        let Some(roots) = lists.projects.ok().map(|p| p.roots.clone()) else { return };
        let candidates: Vec<String> = if path.starts_with('~') { roots } else { root_of(&path, &roots).cloned().into_iter().collect() };
        let check = lists.typed.entry(path.clone()).or_default();
        if !fresh(check) { return; }
        let seq = check.start();
        let wanted = path.clone();
        run_no_window(&self.runtime, async move {
            for root in &candidates {
                let query: Vec<(&str, &str)> = if folder_key(&path) == folder_key(root) { vec![("root", root.as_str())] } else { vec![("root", root.as_str()), ("path", path.as_str())] };
                match typed_reply(api.server_read(&["fs", "scan"], &query, 15).await, &path) {
                    Ok(found) => return Ok(found),
                    // O `~` fora desta raiz (400 escapa, 403 não liberada): a próxima pode tê-lo.
                    Err((Some(400 | 403), _)) if path.starts_with('~') => {}
                    Err((_, why)) => return Ok(Typed::Failed(why)),
                }
            }
            Ok::<_, Failure>(Typed::Outside)
        }, cx, move |this: &mut Self, result, cx| {
            let found = result.map_err(|e| Self::fetch_failure(&e));
            if let Some(check) = this.assistant.suggest.lists.get_mut(&key).and_then(|l| l.typed.get_mut(&wanted)) { check.finish(seq, found); }
            this.refresh_suggestion_menu(cx);
        });
    }

    /// As seções do menu aberto, já filtradas pela busca, e o porquê do Assistente.
    fn suggestion_sections(&self, cx: &App) -> Option<(Sections, Option<String>)> {
        let menu = self.assistant.suggest.menu.as_ref()?;
        let card = self.assistant_card(&menu.card)?;
        let CardBody::Task { send_to, reasons, cwd: suggested_cwd, .. } = &card.body else { return None };
        let machines = self.suggestion_machines();
        let launch = self.suggestion_launch(card, &machines);
        let query = menu.query.as_ref().map(|q| q.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let key = menu.key.as_deref();
        let lists = key.and_then(|k| self.assistant.suggest.lists.get(k));
        let reason = |r: &Option<String>| r.clone().filter(|r| !r.trim().is_empty());
        let mut sections: Sections = Vec::new();
        let why = match menu.token {
            Token::Machine => {
                let mut choices = self.server_choices();
                choices.sort_by_key(|c| !machines.is_owner(&c.key));
                let items = choices.into_iter().map(|c| {
                    let own = machines.is_owner(&c.key);
                    let id = if own { None } else { identity_of(&c.key, &machines.ids).map(str::to_owned) };
                    let has = launch.cwd.as_deref().is_some_and(|cwd| create::recents::recent_cwds(self.machine_session_list(&c.key)).iter()
                        .any(|r| create::recents::same_path(&r.path, cwd)));
                    let mut item = Item::new(Pick::Machine(id.clone()), self.machine_label(&c.key, cx), Mark::Icon(IconName::Monitor, theme::muted()));
                    item.dot = Some(if c.offline { theme::faint() } else { theme::success() });
                    item.meta = if c.offline { tr("assistant_sug_offline") } else if has { tr_shared("assistant_suggest_has_folder", &[]) } else { tr("assistant_sug_online") };
                    item.disabled = c.offline || (!own && id.is_none());
                    item.selected = if own { launch.machine.is_none() } else { id.is_some() && launch.machine == id };
                    item
                }).filter(|i| i.wanted(&query)).collect::<Vec<_>>();
                sections.push((tr_shared("assistant_suggest_machines", &[]), items));
                reason(&reasons.machine)
            }
            Token::Folder => {
                let on_card_machine = launch.machine == self.suggestion_initial(card, &machines).machine;
                let suggested = suggested_folders(suggested_cwd.as_deref(), on_card_machine, launch.cwd.as_deref());
                let recents: Vec<String> = key.map(|k| create::recents::recent_cwds(self.machine_session_list(k)).into_iter().map(|r| r.path)
                    .filter(|p| !suggested.contains(p)).take(12).collect()).unwrap_or_default();
                let item = |path: String| {
                    let mut item = Item::new(Pick::Folder(path.clone()), basename(&path), Mark::Icon(IconName::Folder, theme::muted()));
                    item.selected = launch.cwd.as_deref() == Some(path.as_str());
                    item.desc = Some(path);
                    item
                };
                // O caminho digitado: escolhível quando a máquina o tem; senão a linha diz por que não. Sem as raízes da
                // máquina (a leitura falhou) não há como conferir: vale como foi digitado, como antes.
                let projects = lists.and_then(|l| l.projects.value.as_ref());
                let typed = menu.query.as_ref().map(|q| q.read(cx).value().to_string()).unwrap_or_default();
                if let Some(path) = typed_folder(&typed) {
                    let check = lists.and_then(|l| l.typed.get(&path)).and_then(|c| c.value.as_ref());
                    let (pick, label) = match (projects, check) {
                        (Some(Err(_)), _) => (Some(path.clone()), tr("assistant_sug_use_folder").replace("{path}", &path)),
                        (_, Some(Ok(Typed::Use(found)))) => (Some(found.clone()), tr("assistant_sug_use_folder").replace("{path}", found)),
                        (_, Some(Ok(Typed::Missing))) => (None, tr("assistant_sug_folder_missing").replace("{path}", &path)),
                        (_, Some(Ok(Typed::Outside))) => (None, tr("assistant_sug_folder_outside").replace("{path}", &path)),
                        (_, Some(Ok(Typed::Failed(why)) | Err(why))) => (None, tr("ctl_failed").replace("{reason}", why)),
                        (_, None) => (None, tr("assistant_sug_checking_folder").replace("{path}", &path)),
                    };
                    let mut use_it = Item::new(Pick::Folder(pick.clone().unwrap_or_default()), label,
                        Mark::Icon(if pick.is_some() { IconName::FolderOpen } else { IconName::Folder }, theme::muted()));
                    use_it.disabled = pick.is_none();
                    sections.push((String::new(), vec![use_it]));
                }
                let projects = projects.and_then(|p| p.as_ref().ok());
                sections.push((tr("assistant_sug_suggested"), suggested.iter().cloned().map(item).filter(|i| i.wanted(&query)).collect()));
                let machine = self.suggestion_machine_text(&machines, launch.machine.as_deref(), cx);
                sections.push((tr("assistant_sug_recent_on").replace("{maquina}", &machine), recents.iter().cloned().map(item).filter(|i| i.wanted(&query)).collect()));
                // As pastas de projeto que a Nova sessão mostra: sem busca, as primeiras; com busca, todas as que casam.
                let shown: Vec<String> = projects.map(|p| p.folders.iter().filter(|f| !suggested.contains(f) && !recents.contains(f)).cloned().collect()).unwrap_or_default();
                let limit = if query.is_empty() { 30 } else { PROJECTS_SHOWN };
                sections.push((tr("assistant_sug_projects_on").replace("{maquina}", &machine), shown.into_iter().map(item).filter(|i| i.wanted(&query)).take(limit).collect()));
                reason(&reasons.cwd)
            }
            Token::Agent => {
                let tab = menu.tab.as_str();
                let models = lists.and_then(|l| l.models.get(&models_key(tab, account_for(&launch, tab)))).and_then(Remote::ok);
                let current = launch.provider.as_deref().unwrap_or("claude") == tab;
                // O padrão tira a escolha de modelo sem mexer na conta.
                // O agente já está no segmentado: os modelos não repetem o logo dele em cada linha.
                let mut default = Item::new(Pick::Model(None), tr_shared("assistant_suggest_model_default", &[]), Mark::Blank);
                default.desc = Some(tr_shared("assistant_suggest_model_default_hint", &[("agent", create::provider_name(tab))]));
                // O "default" gravado no cartão é o mesmo padrão: a linha dele fica marcada.
                default.selected = current && launch.model.as_deref().is_none_or(|m| m.eq_ignore_ascii_case("default"));
                // O "Default" do catálogo é o mesmo "padrão" acima: uma linha só.
                let items: Vec<Item> = std::iter::once(default).chain(models.into_iter().flatten().filter(|m| !is_catalog_default(m)).map(|m| {
                    let mut item = Item::new(Pick::Model(Some(m.value())), m.label(), Mark::Blank);
                    item.selected = current && launch.model.as_deref().is_some_and(|v| v == m.value() || v == m.id);
                    item
                })).collect();
                sections.push((tr_shared("assistant_suggest_model", &[]), items));
                let chosen = models.and_then(|list| list.iter().find(|m| current && launch.model.as_deref() == Some(m.value().as_str())));
                let efforts = menu_efforts(tab, chosen.map(|m| m.efforts.as_slice()));
                if !efforts.is_empty() {
                    sections.push((tr_shared("assistant_suggest_effort", &[]), efforts.into_iter().map(|e| {
                        let mut item = Item::new(Pick::Effort(e.clone()), effort_label(&e), Mark::Icon(IconName::Zap, theme::muted()));
                        item.selected = current && launch.effort.as_deref() == Some(e.as_str());
                        if e == "high" { item.meta = tr("assistant_sug_recommended"); }
                        if e == "low" { item.meta = tr("assistant_sug_fast"); }
                        item
                    }).collect()));
                }
                reason(&reasons.agent)
            }
            Token::Account => {
                let provider = launch.provider.as_deref().unwrap_or("claude");
                let mut auto = Item::new(Pick::Account(None), tr_shared("assistant_suggest_auto_title", &[]), Mark::Assistant("assistant-sug-auto-row".into(), true));
                auto.desc = Some(tr("assistant_sug_auto_desc"));
                auto.selected = launch.account.is_none();
                // O uso como a Nova sessão mostra: a janela de sessão ou de semana mais cheia, sem as que já viraram.
                let now = chrono::Local::now().timestamp() as f64;
                let used = |id: &str| lists.and_then(|l| l.quotas.ok()).and_then(|q| quota_of(q, id)).and_then(|q| q.used(now));
                let account_item = |value: String, label: String, pct: Option<f64>| {
                    let mut item = Item::new(Pick::Account(Some(value.clone())), label, Mark::Icon(IconName::UserRound, theme::muted()));
                    item.selected = launch.account.as_deref() == Some(value.as_str());
                    if let Some(pct) = pct {
                        item.meta = tr_shared("assistant_suggest_used", &[("pct", &format!("{}", pct.round() as i64))]);
                        item.bar = Some((1. - pct / 100.).clamp(0., 1.) as f32);
                    }
                    item
                };
                let mut items = vec![auto];
                match provider {
                    "claude" => items.extend(lists.and_then(|l| l.claude.ok()).into_iter().flatten()
                        .map(|a| account_item(a.path.clone(), a.label.clone(), used(format!("claude:{}", a.path).as_str())))),
                    "codex" => items.extend(lists.and_then(|l| l.codex.ok()).into_iter().flatten()
                        .map(|a| account_item(a.id.clone(), a.name.clone(), a.credential_id.as_deref().and_then(used)))),
                    _ => {}
                }
                sections.push((tr("assistant_sug_account_of").replace("{agente}", create::provider_name(provider)), items.into_iter().filter(|i| i.wanted(&query)).collect()));
                reason(&reasons.account)
            }
            Token::Target => {
                let current = self.assistant.suggest.targets.get(&card.id).cloned().or_else(|| send_to.clone()).unwrap_or_default();
                let mut items: Vec<Item> = Vec::new();
                for key in self.group_machines() {
                    let prefix = if machines.is_owner(&key) { String::new() } else {
                        let Some(id) = identity_of(&key, &machines.ids) else { continue };
                        format!("{id}::")
                    };
                    let machine = self.machine_label(&key, cx);
                    for s in self.machine_session_list(&key) {
                        let value = format!("{prefix}{}", s.name);
                        let mut item = Item::new(Pick::Target(value.clone()), s.name.clone(), Mark::Icon(IconName::SquareTerminal, theme::muted()));
                        let working = s.state == "working";
                        item.meta = format!("{machine} · {}", tr(if working { "assistant_sug_working" } else { "assistant_sug_stopped" }));
                        item.dot = working.then(theme::success);
                        item.selected = value == current;
                        items.push(item);
                    }
                }
                items.sort_by_key(|i| !i.selected);
                if !items.iter().any(|i| i.selected) && !current.is_empty() {
                    let mut item = Item::new(Pick::Target(current.clone()), current.clone(), Mark::Icon(IconName::SquareTerminal, theme::muted()));
                    item.selected = true;
                    items.insert(0, item);
                }
                sections.push((tr("assistant_sug_sessions"), items.into_iter().filter(|i| i.wanted(&query)).collect()));
                // A sessão sugerida pode ter morrido: o cartão abre uma nova com a máquina, a pasta e o agente dele.
                let mut fresh = Item::new(Pick::NewSession, tr_shared("assistant_suggest_new_session", &[]), Mark::Icon(IconName::Plus, theme::muted()));
                fresh.desc = Some(tr_shared("assistant_suggest_new_session_hint", &[]));
                sections.push((String::new(), vec![fresh].into_iter().filter(|i| i.wanted(&query)).collect()));
                None
            }
            Token::Dismiss => {
                let item = |reason: DismissReason, key: &str, icon: IconName| {
                    let mut item = Item::new(Pick::Dismiss(reason), tr_shared(&format!("assistant_suggest_dismiss_{key}"), &[]), Mark::Icon(icon, theme::muted()));
                    item.desc = Some(tr_shared(&format!("assistant_suggest_dismiss_{key}_hint"), &[]));
                    item.danger = reason == DismissReason::Never;
                    if item.danger { item.mark = Mark::Icon(IconName::Ban, theme::danger_text()); }
                    item
                };
                sections.push((tr("assistant_sug_dismiss"), vec![item(DismissReason::Done, "done", IconName::Check), item(DismissReason::Later, "later", IconName::Clock),
                    item(DismissReason::Never, "never", IconName::Ban)]));
                None
            }
        };
        Some((sections.into_iter().filter(|(_, items)| !items.is_empty()).collect(), why))
    }

    /// O conteúdo do menu preso à parte da frase: o porquê, a busca, o segmentado do agente, as seções e as teclas.
    pub(in crate::app) fn render_suggestion_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.assistant.suggest.menu.as_ref()?;
        let (token, focus, highlight, tab) = (menu.token, menu.focus.clone(), menu.highlight, menu.tab.clone());
        let models_entry = models_key(&tab, self.suggestion_menu_account(&tab).as_deref());
        let typed = menu.query.as_ref().map(|q| q.read(cx).value().trim().to_owned()).unwrap_or_default();
        let lists = menu.key.as_deref().and_then(|k| self.assistant.suggest.lists.get(k));
        let mut column = div().w(px(MENU_WIDTH)).p(px(popup::INSET + 2.)).flex().flex_col();
        if let Some(why) = menu.why.clone() {
            column = column.child(div().flex().items_start().gap(px(8.)).px(px(10.)).pt(px(8.)).pb(px(10.)).mb(px(4.)).border_b_1().border_color(theme::border())
                .text_size(px(12.)).text_color(theme::muted())
                .child(div().mt(px(1.)).child(chrome::small_icon(IconName::Sparkles, 14., theme::accent_text())))
                .child(div().flex_1().min_w_0().whitespace_normal().child(why)));
        }
        if let Some(input) = &menu.query {
            column = column.child(div().pb(px(4.)).child(Input::new(input).h(px(34.)).aria_label(tr("ctl_search"))
                .prefix(chrome::small_icon(IconName::Search, 14., theme::faint()))));
        }
        if token == Token::Agent {
            let providers: Vec<String> = lists.and_then(|l| l.providers.ok()).cloned()
                .unwrap_or_else(|| vec![tab.clone()]);
            // O segmentado da Nova sessão (logo e nome com respiro); os que não cabem descem para a linha de baixo.
            let segments = providers.into_iter().map(|p| {
                let pick = p.clone();
                create::provider_segment(&p, p == tab, cx).flex_auto().px(px(10.))
                    .on_click(cx.listener(move |this, _, _, cx| this.suggestion_tab(pick.clone(), cx)))
            });
            column = column.child(div().id("assistant-sug-providers").role(Role::Group).aria_label(tr("create_provider_aria")).flex().flex_wrap()
                .gap(px(2.)).p(px(3.)).mx(px(2.)).mb(px(6.)).rounded(px(11.)).bg(theme::inset()).children(segments));
            let models = lists.and_then(|l| l.models.get(&models_entry));
            if let Some(error) = lists.and_then(|l| failed(&l.providers)).or_else(|| models.and_then(failed)) {
                column = column.child(self.render_suggestion_failure(error, cx));
            } else if models.is_none_or(|r| r.loading || r.value.is_none()) {
                column = column.child(popup::skeleton("assistant-sug-models", 3));
            }
        }
        let mut projects_loading = false;
        if token == Token::Folder {
            // Raiz ou projeto que não leu: o motivo à vista, com o "tentar de novo", e não uma lista mais curta calada.
            let projects = lists.map(|l| &l.projects);
            if let Some(error) = projects.and_then(failed) {
                column = column.child(self.render_suggestion_failure(error, cx));
            } else if let Some(error) = projects.and_then(Remote::ok).and_then(|p| p.error.clone()) {
                column = column.child(self.render_suggestion_failure(&error, cx));
            }
            projects_loading = menu.key.is_some() && projects.is_none_or(|r| r.loading || r.value.is_none());
        }
        if token == Token::Account {
            let accounts = lists.and_then(|l| match tab.as_str() { "claude" => failed(&l.claude), "codex" => failed(&l.codex), _ => None });
            // Sem a cota a conta ainda se escolhe: só as barras de uso somem, e a falha fica no log.
            if let Some(error) = accounts {
                column = column.child(self.render_suggestion_failure(error, cx));
            }
        }
        let mut n = 0;
        let mut list = div().id("assistant-sug-menu-list").max_h(px(300.)).overflow_y_scroll().flex().flex_col();
        for (title, items) in &menu.sections {
            if !title.is_empty() { list = list.child(popup::title(title.clone(), None)); }
            for item in items {
                list = list.child(self.render_suggestion_row(item, n == highlight, n, cx));
                n += 1;
            }
        }
        // As pastas de projeto entram no fim da lista: enquanto a máquina não responde, o lugar delas mostra que carrega.
        if projects_loading { list = list.child(popup::skeleton("assistant-sug-projects", 3)); }
        if n == 0 && token != Token::Agent && !projects_loading {
            let text = if typed.is_empty() { tr("ctl_no_results") } else { tr_shared("assistant_suggest_no_match", &[("query", &typed)]) };
            list = list.child(div().px(px(10.)).py(px(14.)).text_center().text_size(px(12.5)).text_color(theme::faint()).child(text));
        }
        let hint = |keys: &'static str, text: &str| div().flex().items_center().gap(px(4.)).child(popup::key_hint(keys)).child(text.to_owned());
        let footer = div().mt(px(4.)).pt(px(8.)).px(px(10.)).pb(px(4.)).border_t_1().border_color(theme::border()).flex().gap(px(12.))
            .text_size(px(11.)).text_color(theme::faint())
            .child(hint("↑↓", &tr("assistant_sug_key_move"))).child(hint("↵", &tr("assistant_sug_key_pick"))).child(hint("esc", &tr("assistant_sug_key_close")));
        Some(column.id("assistant-sug-menu").track_focus(&focus).role(Role::Menu)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.suggestion_menu_key(event, window, cx)))
            .child(list).child(footer).into_any_element())
    }

    /// A lista que não veio, com o "tentar de novo" que relê só as que falharam.
    fn render_suggestion_failure(&self, error: &str, cx: &mut Context<Self>) -> AnyElement {
        div().px(px(10.)).py(px(8.)).flex().flex_col().items_start().gap(px(6.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal()
            .child(tr("ctl_failed").replace("{reason}", error))
            .child(Button::new("assistant-sug-retry").outline().xsmall().label(tr("ctl_retry"))
                .on_click(cx.listener(|this, _, _, cx| this.retry_suggestion_lists(cx))))
            .into_any_element()
    }

    fn retry_suggestion_lists(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.assistant.suggest.menu.as_ref() else { return };
        let Some(key) = menu.key.clone() else { return };
        let (token, tab) = (menu.token, menu.tab.clone());
        // A leitura das pastas que veio pela metade (uma raiz falhou) também se refaz.
        if token == Token::Folder && let Some(lists) = self.assistant.suggest.lists.get_mut(&key) { lists.projects.reset(); lists.typed.values_mut().for_each(Remote::reset); }
        self.load_suggestion_lists(&key, token, &tab, cx);
        self.refresh_suggestion_menu(cx);
    }

    fn render_suggestion_row(&self, item: &Item, highlighted: bool, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let pick = item.pick.clone();
        let meta = div().ml_auto().flex_shrink_0().flex().items_center().gap(px(8.)).text_size(px(11.5)).text_color(theme::faint())
            .children(item.dot.map(|color| div().size(px(7.)).rounded_full().bg(color)))
            .children(item.bar.map(|free| div().w(px(54.)).h(px(4.)).rounded(px(2.)).bg(theme::hover()).overflow_hidden()
                .child(div().h_full().rounded(px(2.)).w(relative(free)).bg(if free < 0.1 { theme::danger() } else if free < 0.2 { theme::warning() } else { theme::success() }))))
            .when(!item.meta.is_empty(), |el| el.child(item.meta.clone()));
        let label = div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
            .child(div().truncate().text_size(px(13.)).text_color(if item.danger { theme::danger_text() } else { theme::text() }).child(item.label.clone()))
            .children(item.desc.clone().map(|d| div().truncate().text_size(px(11.5)).text_color(theme::faint()).child(d)));
        let check = div().w(px(14.)).flex_shrink_0().when(item.selected, |el| el.child(chrome::small_icon(IconName::Check, 14., theme::accent_text())));
        popup::row(SharedString::from(format!("assistant-sug-opt-{at}")), highlighted).min_h(px(36.)).disabled(item.disabled)
            .when(item.disabled, |el| el.opacity(0.42))
            .aria_selected(item.selected).accessibility_label(item.label.clone())
            .child(div().w_full().flex().items_center().gap(px(10.)).child(mark_view(&item.mark, 22.)).child(label).child(meta).child(check))
            .on_click(cx.listener(move |this, _, window, cx| this.suggestion_pick(pick.clone(), window, cx)))
            .into_any_element()
    }

    fn suggestion_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.assistant.suggest.menu.as_mut() else { return };
        // A escolha de cada linha, `None` na desabilitada.
        let picks: Vec<Option<Pick>> = menu_items(menu).map(|i| (!i.disabled).then(|| i.pick.clone())).collect();
        match event.keystroke.key.as_str() {
            "escape" => { self.close_suggestion_menu(window, cx); }
            "down" | "up" if !picks.is_empty() => {
                let step = if event.keystroke.key == "down" { 1 } else { picks.len() - 1 };
                let mut next = menu.highlight.min(picks.len() - 1);
                for _ in 0..picks.len() {
                    next = (next + step) % picks.len();
                    if picks[next].is_some() { break; }
                }
                menu.highlight = next;
                cx.notify();
            }
            "enter" => {
                if let Some(pick) = picks.get(menu.highlight).cloned().flatten() { self.suggestion_pick(pick, window, cx); }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn suggestion_tab(&mut self, provider: String, cx: &mut Context<Self>) {
        let Some(menu) = self.assistant.suggest.menu.as_mut() else { return };
        menu.tab = provider.clone();
        if let Some(key) = menu.key.clone() { self.load_suggestion_models(&key, &provider, cx); }
        self.refresh_suggestion_menu(cx);
        if let Some(menu) = self.assistant.suggest.menu.as_mut() { menu.highlight = 0; }
    }

    fn suggestion_pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.assistant.suggest.menu.as_ref() else { return };
        let (id, tab, menu_key) = (menu.card.clone(), menu.tab.clone(), menu.key.clone());
        let Some(card) = self.assistant_card(&id).cloned() else { return };
        let machines = self.suggestion_machines();
        let mut launch = self.suggestion_launch(&card, &machines);
        match pick {
            Pick::Dismiss(reason) => { self.close_suggestion_menu(window, cx); self.dismiss_suggestion(&id, reason, cx); return; }
            Pick::Target(target) => {
                if card_body_send_to(&card).as_deref() == Some(target.as_str()) { self.assistant.suggest.targets.remove(&id); }
                else { self.assistant.suggest.targets.insert(id.clone(), target); }
                self.close_suggestion_menu(window, cx);
                return;
            }
            Pick::NewSession => {
                self.assistant.suggest.targets.remove(&id);
                self.assistant.suggest.new_session.insert(id.clone());
                self.close_suggestion_menu(window, cx);
                return;
            }
            Pick::Machine(machine) => {
                // Outra máquina: as contas são de lá, e a pasta só fica se a de lá a conhece (recente, ou a sugerida nela).
                if launch.machine != machine {
                    launch.account = None;
                    let mut known: Vec<String> = machines.key(machine.as_deref())
                        .map(|key| create::recents::recent_cwds(self.machine_session_list(&key)).into_iter().map(|r| r.path).collect()).unwrap_or_default();
                    let initial = self.suggestion_initial(&card, &machines);
                    if machine == initial.machine { known.extend(initial.cwd); }
                    launch.cwd = folder_on_machine(launch.cwd.take(), &known);
                }
                launch.machine = machine;
            }
            Pick::Folder(path) => launch.cwd = Some(path),
            Pick::Model(model) => {
                if launch.provider.as_deref().unwrap_or("claude") != tab { launch.account = None; }
                // O esforço segue só se o modelo novo o oferece; senão volta ao padrão.
                let efforts = model.as_deref().and_then(|model| self.suggestion_model_efforts(menu_key.as_deref(), &tab, account_for(&launch, &tab), model));
                launch.effort = effort_for(&tab, launch.effort.take(), efforts.as_deref());
                (launch.provider, launch.model) = (Some(tab), model);
            }
            Pick::Effort(effort) => {
                if launch.provider.as_deref().unwrap_or("claude") != tab { (launch.provider, launch.model, launch.account) = (Some(tab), None, None); }
                launch.effort = Some(effort);
            }
            Pick::Account(account) => launch.account = account,
        }
        if launch == self.suggestion_initial(&card, &machines) { self.assistant.suggest.choices.remove(&card.id); }
        else { self.assistant.suggest.choices.insert(card.id.clone(), launch); }
        self.close_suggestion_menu(window, cx);
    }

    fn reset_suggestion(&mut self, id: &str, cx: &mut Context<Self>) {
        self.assistant.suggest.choices.remove(id);
        self.assistant.suggest.targets.remove(id);
        self.assistant.suggest.new_session.remove(id);
        cx.notify();
    }

    // ------------------------------------------------------------------------------------------------- ações

    /// Iniciar ou Mandar, pelo cartão.
    pub(super) fn suggestion_go(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.assistant_card(id).cloned() else { return };
        if self.suggestion_sends(&card) { self.send_suggestion(id, cx) } else { self.start_suggestion(&card, window, cx) }
    }

    /// Cria a sessão direto, com o que a frase mostra, e marca o cartão com o que abriu de fato. Sem pasta, o diálogo de
    /// nova sessão escolhe, com o resto da frase já posto.
    fn start_suggestion(&mut self, card: &Card, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(created) = self.assistant.suggest.created.get(&card.id).cloned() { self.mark_suggestion_started(&card.id, created, cx); return; }
        if let Some(attempt) = self.assistant.suggest.unsure.get(&card.id).cloned() { self.reconcile_suggestion(&card.id, attempt, window, cx); return; }
        let machines = self.suggestion_machines();
        let launch = self.suggestion_launch(card, &machines);
        if launch.cwd.is_none() { self.open_suggestion_dialog(card, &launch, &machines, window, cx); return; }
        self.create_suggestion(&card.id, cx);
    }

    /// O diálogo de nova sessão para o Iniciar sem pasta: na máquina da frase, com agente, conta, modelo e esforço dela; o
    /// cartão continua marcado na dona.
    fn open_suggestion_dialog(&mut self, card: &Card, launch: &Launch, machines: &Machines, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(server), Some(prompt)) = (self.assistant.owner.clone(), card.body.task_prompt()) else { return };
        let place = match (launch.machine.as_deref(), machines.key(launch.machine.as_deref())) {
            (_, Some(key)) => key,
            (None, None) => server.clone(),
            // A máquina escolhida não está na lista: abrir na dona trocaria a escolha sem dizer.
            (Some(machine), None) => {
                window.push_notification(Notification::error(tr("assistant_sug_machine_missing").replace("{maquina}", machine)), cx);
                return;
            }
        };
        // O diálogo não tem nível para o Antigravity: o esforço do cartão vai à parte, direto na criação.
        let agy = launch.provider.as_deref() == Some("antigravity");
        let choices = create::TaskChoices { provider: launch.provider.as_deref().and_then(known_provider), account: launch.account.clone(),
            model: launch.model.clone(), effort: launch.effort.clone().filter(|_| !agy), cwd: launch.cwd.clone() };
        let task = create::AssistantTask { server, card: card.id.clone(), prompt, agy_effort: launch.effort.clone().filter(|_| agy), sent: None };
        self.open_assistant_task(task, place, choices, window, cx);
    }

    /// A criação com a pasta da frase; sem pasta, nada (o próximo Iniciar abre o diálogo).
    fn create_suggestion(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(card) = self.assistant_card(id).cloned() else { return };
        let Some(prompt) = card.body.task_prompt() else { return };
        let machines = self.suggestion_machines();
        let launch = self.suggestion_launch(&card, &machines);
        let Some(cwd) = launch.cwd.clone() else { return };
        let (Some(api), Some(owner)) = (self.assistant_api(), self.assistant.owner.clone()) else {
            return self.suggestion_blocked(id, tr("assistant_err_unavailable"), cx);
        };
        if !self.assistant.busy.insert(card.id.clone()) { return; }
        self.assistant.card_errors.remove(&card.id);
        let key = machines.key(launch.machine.as_deref());
        let mut taken: HashSet<String> = key.as_deref().map(|key| self.machine_session_list(key).iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        let with_opened = self.suggestion_sends_opened();
        let own = machines.own_id;
        let remote = launch.machine.as_deref().is_some_and(|m| Some(m) != own.as_deref());
        let id = card.id.clone();
        let done_id = id.clone();
        run_no_window(&self.runtime, async move {
            // Noutra máquina a criação pode clonar o repositório lá: o prazo é o do pior caso.
            let post = |name: &str| api.server_send(reqwest::Method::POST, &["sessions"], Some(quick_body(&prompt, &launch, name, own.as_deref())),
                if remote { 900 } else { 120 });
            let mut name = session_name(basename(&cwd), &taken);
            let mut created = post(&name).await;
            // Nome em uso: outra tela criou no meio; tenta o próximo livre uma vez.
            if created.as_ref().is_err_and(|e| e.code.as_deref() == Some(NAME_TAKEN)) {
                taken.insert(name);
                name = session_name(basename(&cwd), &taken);
                created = post(&name).await;
            }
            // Sem resposta clara, a sessão de mesmo nome e pasta na lista não prova que é a deste pedido (outra tela pode tê-la
            // aberto): o cartão fica sem marca, e o próximo Iniciar confere na máquina antes de criar outra.
            if unanswered(&created) && let Some(key) = key {
                if let Err(error) = &created { eprintln!("[assistente] criação da sessão {name} sem resposta clara: {}", error.detail); }
                return Ok(Begun::Unsure(Attempt { key, name, cwd }));
            }
            let session = create::opened(&api, created, &name, &cwd, None, false).await.map_err(Failure::local)?.session;
            let created = Created { opened: opened_of(&launch, Some(&session)), session: started_session(launch.machine.as_deref(), own.as_deref(), &session.name),
                owner };
            let marked = mark_started(&api, &id, &created, with_opened).await;
            Ok(Begun::Created(created, marked))
        }, cx, move |this: &mut Self, result, cx| this.suggestion_begun(&done_id, result, cx));
        cx.notify();
    }

    /// O Iniciar depois de uma criação sem resposta: sem a sessão de mesmo nome e pasta, cria de novo. Com ela, não marca o
    /// cartão: sem a resposta da criação nada prova que é a deste pedido (outra tela pode ter aberto o mesmo nome), e o
    /// dono confere nela antes de o próximo Iniciar abrir outra.
    fn reconcile_suggestion(&mut self, id: &str, attempt: Attempt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.suggestion_api(&attempt.key) else {
            self.assistant.card_errors.insert(id.to_owned(), tr("assistant_sug_start_unsure").replace("{session}", &attempt.name));
            cx.notify();
            return;
        };
        if !self.assistant.busy.insert(id.to_owned()) { return; }
        self.assistant.card_errors.remove(id);
        let done_id = id.to_owned();
        let listed = spawn_request(&self.runtime, async move {
            let list = api.sessions().await?;
            Ok::<_, Failure>(attempt_landed(&attempt, &list).map(|session| session.name.clone()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = listed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.assistant.busy.remove(&done_id);
                match result {
                    Ok(Some(session)) => {
                        this.assistant.suggest.unsure.remove(&done_id);
                        this.assistant.card_errors.insert(done_id.clone(), tr("assistant_sug_start_found").replace("{session}", &session));
                    }
                    // Nada nasceu: o Iniciar segue como o primeiro, e a frase que perdeu a pasta (outra máquina) abre o diálogo.
                    Ok(None) => {
                        this.assistant.suggest.unsure.remove(&done_id);
                        if let Some(card) = this.assistant_card(&done_id).cloned() { this.start_suggestion(&card, window, cx); }
                    }
                    // Sem a lista de lá não dá para saber: a tentativa fica para a próxima.
                    Err(error) => { this.assistant.card_errors.insert(done_id.clone(), Self::assistant_failure(&error)); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// O Iniciar pelo diálogo terminou: marca o cartão como o Iniciar direto, com o que abriu e, nascida noutra máquina
    /// (`born`, a chave do app), com `máquina::nome`. Sem o id dela, o nome sozinho apontaria para a dona: o cartão fica
    /// sem a sessão.
    pub(in crate::app) fn assistant_dialog_started(&mut self, task: create::AssistantTask, born: &str, session: &SessionInfo, cx: &mut Context<Self>) {
        let here = super::super::servers::norm(born) == super::super::servers::norm(&task.server);
        let machines = self.suggestion_machines();
        let machine = if here { None } else { identity_of(born, &machines.ids).map(str::to_owned) };
        if !here && machine.is_none() { return self.assistant_task_started(&task.server, task.card, None, cx); }
        // O que o diálogo mandou vale onde a sessão não diz: a troca de agente nele limpa modelo, esforço e conta do cartão.
        let launch = match &task.sent {
            Some(body) => sent_launch(body),
            None => self.assistant_card(&task.card).map(|card| self.suggestion_launch(card, &machines)).unwrap_or_default(),
        };
        let launch = Launch { machine: machine.clone(), ..launch };
        let created = Created { opened: opened_of(&launch, Some(session)),
            session: started_session(machine.as_deref(), machines.own_id.as_deref(), &session.name), owner: task.server };
        self.mark_suggestion_started(&task.card, created, cx);
    }

    /// O servidor dono aceita `opened` no `start`; sem a versão lida, só a sessão: o anterior recusaria o corpo.
    fn suggestion_sends_opened(&self) -> bool { sends_opened(self.assistant_owner().and_then(|m| m.api_level)) }

    /// O Iniciar de novo de um cartão cuja sessão já nasceu: só o `start`, com a sessão e o que abriu, na dona do clique
    /// (`created.owner`), com a versão dela. Sem a conexão dela, a sessão fica guardada e o próximo Iniciar tenta só a marca.
    fn mark_suggestion_started(&mut self, id: &str, created: Created, cx: &mut Context<Self>) {
        let owner = self.assistant.machines.iter().find(|m| m.key == created.owner);
        let with_opened = sends_opened(owner.and_then(|m| m.api_level));
        let Some(api) = owner.map(|m| m.api.clone()).or_else(|| self.machine_api(&created.owner)) else {
            let error = self.machine_error(&created.owner);
            self.assistant.suggest.created.insert(id.to_owned(), created);
            return self.suggestion_blocked(id, error, cx);
        };
        if !self.assistant.busy.insert(id.to_owned()) { return; }
        self.assistant.card_errors.remove(id);
        let (card, done_id) = (id.to_owned(), id.to_owned());
        run_no_window(&self.runtime, async move {
            let marked = mark_started(&api, &card, &created, with_opened).await;
            Ok((created, marked))
        }, cx, move |this: &mut Self, result, cx| this.suggestion_settled(&done_id, result, cx));
        cx.notify();
    }

    fn suggestion_begun(&mut self, id: &str, result: Result<Begun, Failure>, cx: &mut Context<Self>) {
        match result {
            Ok(Begun::Unsure(attempt)) => {
                self.assistant.busy.remove(id);
                self.assistant.card_errors.insert(id.to_owned(), tr("assistant_sug_start_unsure").replace("{session}", &attempt.name));
                self.assistant.suggest.unsure.insert(id.to_owned(), attempt);
                cx.notify();
            }
            Ok(Begun::Created(created, marked)) => self.suggestion_settled(id, Ok((created, marked)), cx),
            Err(error) => self.suggestion_settled(id, Err(error), cx),
        }
    }
    fn suggestion_settled(&mut self, id: &str, result: Result<(Created, Result<Value, Failure>), Failure>, cx: &mut Context<Self>) {
        self.assistant.busy.remove(id);
        let result = result.map(|(created, marked)| (created, marked.map_err(|e| Self::assistant_failure(&e)))).map_err(|e| Self::assistant_failure(&e));
        match settle_start(result) {
            Settle::Marked(card) => {
                self.assistant.suggest.created.remove(id);
                self.assistant.suggest.done.insert(id.to_owned(), Instant::now());
                self.assistant.suggest.choices.remove(id);
                self.assistant_replace_card(card);
                // O ✓ fica um instante; depois o cartão mostra o que abriu.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DONE_FLASH).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                }).detach();
            }
            // A sessão nasceu e o cartão ficou sem marca: o próximo Iniciar só marca, e a conversa relida mostra o cartão.
            Settle::Unmarked(created, error) => {
                self.assistant.suggest.created.insert(id.to_owned(), created);
                self.assistant.card_errors.insert(id.to_owned(), error);
                self.load_assistant_messages(false, cx);
            }
            Settle::Failed(error) => { self.assistant.card_errors.insert(id.to_owned(), error); }
        }
    }

    /// Mandar: o servidor entrega o pedido à sessão que a frase mostra no clique (a trocada no menu, ou a do cartão) e devolve
    /// o cartão entregue ou falho.
    fn send_suggestion(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(card) = self.assistant_card(id) else { return };
        let Some(session) = send_target(self.assistant.suggest.targets.get(id).map(String::as_str), card) else {
            return self.suggestion_blocked(id, tr("assistant_sug_unavailable"), cx);
        };
        let Some(api) = self.assistant_api() else { return self.suggestion_blocked(id, tr("assistant_err_unavailable"), cx) };
        self.assistant_card_action_on(api, id.to_owned(), "send", Some(json!({ "session": session })), cx);
    }

    /// O Iniciar ou o Mandar que não tem como sair diz o porquê no cartão, em vez de não fazer nada.
    fn suggestion_blocked(&mut self, id: &str, error: String, cx: &mut Context<Self>) {
        self.assistant.card_errors.insert(id.to_owned(), error);
        cx.notify();
    }

    /// Descarta: o cartão começa a sair na hora; a resposta confirma e abre o aviso com o Desfazer. Sem resposta clara, o
    /// cartão relido diz se o descarte gravado é este (pelo id que o cliente deu).
    fn dismiss_suggestion(&mut self, id: &str, reason: DismissReason, cx: &mut Context<Self>) {
        let (Some(api), Some(owner)) = (self.assistant_api(), self.assistant.owner.clone()) else { return };
        if !self.assistant.busy.insert(id.to_owned()) { return; }
        self.assistant.card_errors.remove(id);
        let height = self.suggestion_height(id).unwrap_or(220.);
        self.assistant.suggest.leaving.insert(id.to_owned(), (Instant::now(), height));
        let (card, dismissal) = (id.to_owned(), new_dismissal());
        let mine = dismissal.clone();
        let before = self.assistant.messages.ok().and_then(|list| reread_before(list, id));
        run_no_window(&self.runtime, async move {
            let sent = api.server_send(reqwest::Method::POST, &["assistant", "cards", &card, "dismiss"], Some(json!({ "reason": reason, "dismissal": dismissal })),
                TIMEOUT).await;
            let unsure = match &sent { Ok(value) => serde_json::from_value::<Card>(value.clone()).is_err(), Err(error) => error.uncertain };
            // A janela da conversa que contém o cartão: o carregado de páginas antigas não está na mais nova.
            let query: Vec<(&str, &str)> = match before.as_deref() { Some(next) => vec![("before", next), ("limit", PAGE)], None => vec![("limit", PAGE)] };
            let reread = if unsure { Some(api.server_read(&["assistant", "messages"], &query, TIMEOUT).await) } else { None };
            Ok::<_, Failure>((sent, reread))
        }, cx, {
            let id = id.to_owned();
            move |this: &mut Self, result, cx| {
                this.assistant.busy.remove(&id);
                let Ok((sent, reread)) = result else { return };
                let dismissed = Dismissed { card: id.clone(), reason, dismissal: mine.clone() };
                match sent.map(serde_json::from_value::<Card>) {
                    Ok(Ok(card)) => return this.suggestion_dismissed(&owner, dismissed, card, cx),
                    Err(error) if !error.uncertain => {
                        // Volta para o lugar: nada mudou no servidor.
                        this.assistant.suggest.leaving.remove(&id);
                        this.assistant.card_errors.insert(id.clone(), Self::assistant_failure(&error));
                        if error.code.as_deref() == Some("assistant_card_not_open") { this.load_assistant_messages(false, cx); }
                        return;
                    }
                    Ok(Err(error)) => eprintln!("[assistente] resposta ilegível ao descartar o cartão {id}: {error}"),
                    Err(_) => {}
                }
                let list = match reread {
                    Some(Ok(value)) => parse_messages(&value),
                    Some(Err(error)) => Err(error.detail),
                    None => Err("sem releitura".to_owned()),
                };
                let list = match list {
                    Ok(list) => list,
                    // A releitura falhou: não se sabe se gravou, e não é o cartão fora da página (que manda reler a conversa).
                    Err(error) => {
                        eprintln!("[assistente] releitura do descarte do cartão {id} falhou: {error}");
                        this.assistant.suggest.leaving.remove(&id);
                        this.assistant.card_errors.insert(id.clone(), tr("assistant_err_uncertain"));
                        cx.notify();
                        return;
                    }
                };
                let found = list.into_iter().rev().find_map(|m| m.card.filter(|c| c.id == id));
                match reread_dismissal(found.as_ref(), &mine) {
                    Reread::Mine => if let Some(card) = found { this.suggestion_dismissed(&owner, dismissed, card, cx) },
                    // O descarte não gravou: o cartão volta e pode ser descartado de novo.
                    Reread::Open => {
                        this.assistant.suggest.leaving.remove(&id);
                        if let Some(card) = found { this.assistant_replace_card(card); }
                        this.assistant.card_errors.insert(id.clone(), tr("assistant_sug_dismiss_failed"));
                    }
                    Reread::Elsewhere => {
                        this.assistant.suggest.leaving.remove(&id);
                        if let Some(card) = found { this.assistant_replace_card(card); }
                    }
                    Reread::Missing => {
                        this.assistant.suggest.leaving.remove(&id);
                        this.assistant.card_errors.insert(id.clone(), tr("assistant_err_uncertain"));
                        this.load_assistant_messages(false, cx);
                    }
                }
                cx.notify();
            }
        });
        cx.notify();
    }

    /// O descarte confirmado: o cartão escondido e o aviso com o Desfazer, que vai ao servidor que o gravou.
    /// O servidor anterior ao id do descarte não o grava nem desfaz: o cartão sai sem o aviso.
    fn suggestion_dismissed(&mut self, owner: &str, mut dismissed: Dismissed, card: Card, cx: &mut Context<Self>) {
        let recorded = card.dismissal.clone();
        let id = dismissed.card.clone();
        self.assistant_replace_card(card);
        if let Some(dismissal) = recorded {
            dismissed.dismissal = dismissal;
            self.assistant.suggest.undo_seq += 1;
            let seq = self.assistant.suggest.undo_seq;
            self.assistant.suggest.undo = Some(stack_undo(self.assistant.suggest.undo.take(), owner, dismissed, seq));
            self.assistant.notice = prune_restore_errors(self.assistant.suggest.undo.as_ref(), self.assistant.notice.take(),
                &mut self.assistant.suggest.restore_errors);
            self.arm_suggestion_undo(seq, cx);
        }
        // Terminada a saída, o cartão escondido some de vez (sem a margem da animação).
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVE).await;
            let _ = this.update(cx, |this, cx| { this.assistant.suggest.leaving.remove(&id); cx.notify(); });
        }).detach();
        cx.notify();
    }

    /// A janela do Desfazer: passado o tempo, o aviso `seq` sai.
    fn arm_suggestion_undo(&self, seq: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.assistant.suggest.undo.as_ref().is_some_and(|u| u.seq == seq) {
                    this.assistant.suggest.undo = None;
                    this.assistant.notice = prune_restore_errors(None, this.assistant.notice.take(), &mut this.assistant.suggest.restore_errors);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// A altura do cartão desenhado, para a saída fechar dela até zero.
    fn suggestion_height(&self, id: &str) -> Option<f32> {
        let suffix = format!("-{id}-frame");
        popup::frame_height(&suffix)
    }

    /// Desfazer: os cartões do aviso voltam a abertos (e a pendência que o "Já resolvi" fechou reabre, pelo servidor), no
    /// servidor que gravou o descarte. Só sai do aviso o que o servidor confirmou; o que falhou fica para repetir.
    fn restore_suggestion(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.assistant.suggest.undo.as_ref() else { return };
        let owner = undo.owner.clone();
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == owner).map(|m| m.api.clone()).or_else(|| self.machine_api(&owner)) else {
            self.assistant.notice = Some(self.machine_error(&owner).into());
            cx.notify();
            return;
        };
        let pending: Vec<Dismissed> = undo.cards.iter().filter(|d| !self.assistant.busy.contains(&d.card)).cloned().collect();
        if pending.is_empty() { return; }
        // A janela recomeça no clique: o aviso não vence com as restaurações a caminho.
        self.assistant.suggest.undo_seq += 1;
        let seq = self.assistant.suggest.undo_seq;
        if let Some(undo) = self.assistant.suggest.undo.as_mut() { undo.seq = seq; }
        self.arm_suggestion_undo(seq, cx);
        for dismissed in pending {
            self.assistant.busy.insert(dismissed.card.clone());
            self.assistant.suggest.leaving.remove(&dismissed.card);
            let api = api.clone();
            let (card, dismissal) = (dismissed.card.clone(), dismissed.dismissal.clone());
            run_no_window(&self.runtime, async move {
                Ok::<_, Failure>(api.server_send(reqwest::Method::POST, &["assistant", "cards", &card, "restore"], Some(json!({ "dismissal": dismissal })), TIMEOUT).await)
            }, cx, move |this: &mut Self, result, cx| {
                this.assistant.busy.remove(&dismissed.card);
                let Ok(restored) = result else { return };
                let (card, dismissal) = (dismissed.card.as_str(), dismissed.dismissal.as_str());
                match restored.map(serde_json::from_value::<Card>) {
                    Ok(Ok(updated)) => {
                        this.assistant.suggest.undo = drop_restored(this.assistant.suggest.undo.take(), card, dismissal);
                        this.settle_restore_notice(card);
                        this.assistant_replace_card(updated);
                    }
                    Ok(Err(error)) => {
                        eprintln!("[assistente] resposta ilegível ao restaurar o cartão {card}: {error}");
                        this.assistant.suggest.undo = drop_restored(this.assistant.suggest.undo.take(), card, dismissal);
                        this.settle_restore_notice(card);
                        this.load_assistant_messages(false, cx);
                    }
                    // Este descarte já não é o atual do cartão: não há o que desfazer, e a conversa relida mostra como ficou.
                    Err(error) if error.code.as_deref() == Some(NOT_DISMISSED) => {
                        this.assistant.suggest.undo = drop_restored(this.assistant.suggest.undo.take(), card, dismissal);
                        this.settle_restore_notice(card);
                        this.load_assistant_messages(false, cx);
                    }
                    // O que falhou fica no aviso, com a janela reaberta para tentar de novo.
                    Err(error) => {
                        let text = Self::assistant_failure(&error);
                        forget_unshown_restore_errors(this.assistant.notice.as_ref(), &mut this.assistant.suggest.restore_errors);
                        this.assistant.suggest.restore_errors.insert(card.to_owned(), text.clone());
                        this.assistant.notice = Some(Notice { text, restore: Some(card.to_owned()) });
                        if let Some(undo) = this.assistant.suggest.undo.as_mut() {
                            this.assistant.suggest.undo_seq += 1;
                            undo.seq = this.assistant.suggest.undo_seq;
                            let seq = undo.seq;
                            this.arm_suggestion_undo(seq, cx);
                        }
                    }
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    fn settle_restore_notice(&mut self, card: &str) {
        self.assistant.notice = notice_after_restore(self.assistant.notice.take(), &mut self.assistant.suggest.restore_errors, card);
    }

    /// "Abrir sessão" / "Ver na sessão": `máquina::nome` abre naquela máquina; só o nome, na `machine` do cartão (id de
    /// peer) ou, sem ela, na dona.
    pub(super) fn open_suggestion_session(&mut self, machine: Option<&str>, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (machine, name) = session_place(session, machine);
        match self.suggestion_machines().key(machine) {
            Some(key) => self.open_assistant_session_on(key, name.to_owned(), window, cx),
            None => window.push_notification(Notification::warning(tr("search_session_gone").replace("{name}", name)), cx),
        }
    }
}

/// O `start` do cartão com a sessão criada e, no servidor que aceita, o que ela abriu de fato.
async fn mark_started(api: &Api, card: &str, created: &Created, with_opened: bool) -> Result<Value, Failure> {
    api.server_send(reqwest::Method::POST, &["assistant", "cards", card, "start"], Some(start_body(created, with_opened)), TIMEOUT).await
}

/// A criação sem resposta clara: caiu depois de mandar, ou a resposta boa veio ilegível. A recusa do servidor não entra.
fn unanswered(created: &Result<Value, Failure>) -> bool {
    match created { Ok(value) => serde_json::from_value::<SessionInfo>(value.clone()).is_err(), Err(error) => error.uncertain }
}

/// O erro da lista que já voltou; a que está sendo relida não mostra o erro velho.
fn failed<T>(remote: &Remote<T>) -> Option<&str> {
    if remote.loading { return None; }
    remote.value.as_ref()?.as_ref().err().map(String::as_str)
}

/// A lista ainda não lida (ou que falhou) e sem pedido a caminho.
fn fresh<T>(remote: &Remote<T>) -> bool { remote.value.as_ref().is_none_or(Result::is_err) && !remote.loading }

fn parsed<T: serde::de::DeserializeOwned>(read: Result<Value, String>) -> Result<T, String> {
    read.and_then(|value| serde_json::from_value(value).map_err(|_| tr("invalid_response")))
}

/// As linhas do menu, na ordem das seções.
fn menu_items(menu: &Menu) -> impl Iterator<Item = &Item> { menu.sections.iter().flat_map(|(_, items)| items) }

/// O realce depois de refeitas as linhas: a mesma opção, se ainda está lá e escolhível; senão a escolhida, ou a primeira.
fn highlight_after(old: Option<&Pick>, sections: &Sections) -> usize {
    let items: Vec<&Item> = sections.iter().flat_map(|(_, items)| items).collect();
    old.and_then(|pick| items.iter().position(|i| &i.pick == pick && !i.disabled))
        .or_else(|| items.iter().position(|i| i.selected && !i.disabled)).unwrap_or(0)
}

/// A mensagem seguinte ao cartão `id` na conversa carregada: a releitura pede as anteriores a ela, a janela que o contém.
/// Sem seguinte (o cartão é o último), a página mais nova já o traz.
fn reread_before(list: &[Message], id: &str) -> Option<String> {
    let at = list.iter().position(|m| m.card.as_ref().is_some_and(|c| c.id == id))?;
    list.get(at + 1).map(|m| m.id.clone())
}

/// O destino do Mandar: o que a frase mostra, o trocado no menu ou o do cartão.
fn send_target(edited: Option<&str>, card: &Card) -> Option<String> { edited.map(str::to_owned).or_else(|| card_body_send_to(card)) }

fn card_body_send_to(card: &Card) -> Option<String> {
    match &card.body { CardBody::Task { send_to, .. } => clean(send_to.as_deref()), _ => None }
}

#[cfg(test)]
mod tests {
    use super::{Attempt, CardKey, card_key, Created, Dismissed, Item, Launch, Mark, NAME_MAX, Pick, Reread, Settle, Token, attempt_landed, card_failure, drop_restored,
        edited, effort_for, folder_on_machine, highlight_after, launch_from, menu_efforts, model_query, models_key, forget_unshown_restore_errors, new_dismissal, notice_after_restore,
        prune_restore_errors, sent_launch, Notice, Undo,
        footer_count_text, open_count_text, open_suggestions, opened_of, quick_body, reread_before, reread_dismissal, send_target, sends_opened, session_account, session_name, session_place,
        settle_start, stack_undo, start_body, started_session, suggested_folders, root_of, typed_folder, typed_reply, Typed};
    use std::collections::{HashMap, HashSet};
    use crate::api::dto::SessionInfo;
    use hangar_api::assistant::{Card, CardBody, CardState, DismissReason, Opened, TaskReasons};
    use serde_json::json;

    fn task(machine: Option<&str>, account: Option<&str>) -> CardBody {
        CardBody::Task { title: "Medir os hooks".into(), context: "O doctor mostra 70 s.".into(), cwd: Some("/home/j/promedico/pmedico".into()),
            provider: Some("claude".into()), links: vec!["https://x.dev/1".into()], machine: machine.map(str::to_owned), model: Some("opus".into()),
            effort: Some("high".into()), account: account.map(str::to_owned), send_to: None, reasons: TaskReasons::default() }
    }

    #[test]
    fn assistant_suggestion_own_machine_is_the_owner_and_edits_are_tracked_per_part() {
        let initial = launch_from(&task(Some("notebook"), None), Some("notebook"));
        assert_eq!(initial.machine, None, "a própria dona não vira máquina");
        assert_eq!(launch_from(&task(Some("casa"), None), Some("notebook")).machine.as_deref(), Some("casa"));
        let mut current = initial.clone();
        assert!(edited(&initial, &current).is_empty());
        current.effort = Some("max".into());
        current.account = Some("/home/j/.claude-junior".into());
        assert_eq!(edited(&initial, &current), vec![Token::Agent, Token::Account]);
    }

    #[test]
    fn assistant_suggestion_drops_the_effort_the_agent_does_not_have() {
        let CardBody::Task { title, context, cwd, links, machine, model, account, send_to, reasons, .. } = task(None, None) else { unreachable!() };
        let kimi = CardBody::Task { title, context, cwd, links, machine, model, account, send_to, reasons, provider: Some("kimi".into()), effort: Some("high".into()) };
        assert_eq!(launch_from(&kimi, None).effort, None, "o Kimi não tem esforço");
        assert_eq!(launch_from(&task(None, None), None).effort.as_deref(), Some("high"));
    }

    #[test]
    fn assistant_suggestion_quick_body_mirrors_the_dialog() {
        let launch = Launch { machine: Some("casa".into()), cwd: Some("/p".into()), provider: Some("claude".into()), model: Some("opus".into()),
            effort: Some("high".into()), account: None };
        assert_eq!(quick_body("T", &launch, "p", Some("notebook")), json!({ "name": "p", "initial_prompt": "T", "cwd": "/p", "provider": "claude",
            "model": "opus", "effort": "high", "machine": "casa" }), "conta automática não vai; outra máquina vai");
        let own = Launch { machine: Some("notebook".into()), account: Some("/c".into()), provider: Some("codex".into()), ..launch };
        let body = quick_body("x", &own, "p", Some("notebook"));
        assert!(body.get("machine").is_none(), "a própria dona não manda machine");
        assert_eq!(body["codex_account"], "/c");
        assert!(body.get("config_dir").is_none());
        let google = |machine: &str| quick_body("x", &Launch { machine: Some(machine.into()), account: Some("default".into()), provider: Some("antigravity".into()),
            ..Launch::default() }, "p", Some("notebook"));
        assert_eq!(google("casa")["config_dir"], "default", "a padrão escolhida noutra máquina vai escrita");
        assert!(google("notebook").get("config_dir").is_none());
    }

    #[test]
    fn assistant_suggestion_opened_takes_the_real_account_of_the_session() {
        let launch = Launch { cwd: Some("/p".into()), provider: Some("claude".into()), ..Launch::default() };
        let session = SessionInfo { name: "p".into(), cwd: Some("/home/j/p".into()), provider: "claude".into(), conta: Some("claude:/home/j/.claude".into()),
            model: Some("claude-opus".into()), ..SessionInfo::default() };
        assert_eq!(session_account(&session).as_deref(), Some("/home/j/.claude"));
        let opened = opened_of(&launch, Some(&session));
        assert_eq!(opened.account.as_deref(), Some("/home/j/.claude"), "automática vira a conta real");
        assert!(opened.account_auto, "e fica marcada como automática");
        assert_eq!(opened.cwd.as_deref(), Some("/home/j/p"));
        assert_eq!(opened.model.as_deref(), Some("claude-opus"));
        assert_eq!(opened_of(&launch, None).account, None);
        let fixed = Launch { account: Some("/home/j/.claude".into()), ..launch };
        assert!(!opened_of(&fixed, Some(&session)).account_auto);
    }

    #[test]
    fn assistant_suggestion_codex_account_comes_from_the_session() {
        let codex = SessionInfo { name: "c".into(), provider: "codex".into(), codex_account: Some("work".into()), conta: Some("codex:/home/j/.codex-work".into()),
            ..SessionInfo::default() };
        assert_eq!(session_account(&codex).as_deref(), Some("work"));
        let opened = opened_of(&Launch { provider: Some("codex".into()), ..Launch::default() }, Some(&codex));
        assert_eq!(opened.account.as_deref(), Some("work"), "automática no Codex vira o id da conta real");
        assert_eq!(session_account(&SessionInfo { codex_account: None, ..codex }), None, "conta padrão: a resposta não diz");
    }

    #[test]
    fn assistant_suggestion_opened_records_what_the_creation_answer_says_opened() {
        // O corpo da criação como o servidor devolve: conta, modelo e esforço efetivos, também os escolhidos por ele.
        let codex: SessionInfo = serde_json::from_value(json!({ "name": "c", "cwd": "/home/j/c", "provider": "codex", "model": "gpt-5.5",
            "effort": "high", "codex_account": "work", "config_dir": null, "conta": "codex:/home/j/.codex-work", "avisos": [] })).expect("sessão");
        let asked = Launch { provider: Some("codex".into()), model: Some("gpt-5.6-sol".into()), ..Launch::default() };
        let opened = opened_of(&asked, Some(&codex));
        assert_eq!((opened.account.as_deref(), opened.model.as_deref(), opened.effort.as_deref()), (Some("work"), Some("gpt-5.5"), Some("high")),
            "vale o que abriu, não o pedido");
        assert!(opened.account_auto);
        let claude: SessionInfo = serde_json::from_value(json!({ "name": "p", "cwd": "/p", "provider": "claude", "model": null, "effort": null,
            "codex_account": null, "config_dir": "/h/.claude-b", "conta": null })).expect("sessão");
        let asked = Launch { provider: Some("claude".into()), model: Some("opus".into()), effort: Some("max".into()), ..Launch::default() };
        let opened = opened_of(&asked, Some(&claude));
        assert_eq!(opened.account.as_deref(), Some("/h/.claude-b"), "a conta Claude vem do config_dir da criação");
        assert_eq!((opened.model.as_deref(), opened.effort.as_deref()), (Some("opus"), Some("max")), "a resposta sem modelo: vale o pedido");
    }

    #[test]
    fn assistant_suggestion_session_on_another_machine_names_the_machine() {
        assert_eq!(started_session(Some("casa"), Some("notebook"), "pmedico"), "casa::pmedico");
        assert_eq!(started_session(Some("notebook"), Some("notebook"), "pmedico"), "pmedico", "a própria dona fica só com o nome");
        assert_eq!(started_session(None, Some("notebook"), "pmedico"), "pmedico");
        assert_eq!(session_place("casa::pmedico", Some("outra")), (Some("casa"), "pmedico"), "o que está no nome vence");
        assert_eq!(session_place("pmedico", Some("casa")), (Some("casa"), "pmedico"), "cartão antigo: a máquina guardada à parte");
        assert_eq!(session_place("pmedico", None), (None, "pmedico"));
    }

    fn card(id: &str, body: CardBody, state: CardState, error: Option<&str>) -> Card {
        Card { id: id.into(), body, state, error: error.map(str::to_owned), session: None, opened: None, dismissed: None, dismissal: None,
            topic_key: None, expires_at: None, expired_at: None, superseded_by: None }
    }

    #[test]
    fn assistant_suggestion_failed_send_keeps_the_card_open_with_the_error() {
        assert_eq!(card_failure(&card("t", task(None, None), CardState::Open, Some("sessão sumiu"))).as_deref(), Some("sessão sumiu"));
        assert_eq!(card_failure(&card("t", task(None, None), CardState::Failed, Some("x"))).as_deref(), Some("x"));
        assert_eq!(card_failure(&card("t", task(None, None), CardState::Open, Some("  "))), None);
        assert_eq!(card_failure(&card("t", task(None, None), CardState::Sent, Some("velho"))), None, "entregue não mostra erro antigo");
        assert_eq!(card_failure(&card("t", task(None, None), CardState::Uncertain, Some("sem confirmação"))).as_deref(), Some("sem confirmação"),
            "o Mandar sem confirmação mostra o erro");
    }

    #[test]
    fn assistant_suggestion_count_is_only_open_tasks_not_leaving() {
        let action: CardBody = serde_json::from_value(json!({ "type": "action", "integration": "slack", "tool": "send", "arguments": {}, "preview": "p",
            "config_fingerprint": "f" })).expect("cartão de ação");
        let cards = [card("a", task(None, None), CardState::Open, None), card("b", task(None, None), CardState::Open, None),
            card("c", task(None, None), CardState::Started, None), card("d", action, CardState::Open, None)];
        assert_eq!(open_suggestions(cards.iter(), |id| id == "b"), 1, "só a tarefa aberta que não está saindo");
        assert_eq!(open_suggestions(cards.iter(), |_| false), 2);
    }

    #[test]
    fn assistant_suggestion_dismiss_reread_asks_for_the_window_that_holds_the_card() {
        let message = |id: &str, card_id: Option<&str>| hangar_api::assistant::Message { id: id.into(), at: "2026-12-16T12:00:00Z".into(), round: None,
            kind: hangar_api::assistant::MessageKind::Assistant, text: String::new(), card: card_id.map(|c| card(c, task(None, None), CardState::Open, None)),
            summary: false, attachments: Vec::new(), mentions: Vec::new(), pendings: Vec::new(), filtered: Vec::new(), open_pendings: None, done: None, look_undo: None };
        let list = [message("m1", None), message("m2", Some("t")), message("m3", None)];
        assert_eq!(reread_before(&list, "t").as_deref(), Some("m3"), "as anteriores à seguinte trazem o cartão");
        assert_eq!(reread_before(&list[..2], "t"), None, "o último vem na página mais nova");
        assert_eq!(reread_before(&list, "outro"), None);
    }

    #[test]
    fn assistant_suggestion_start_that_was_not_marked_keeps_the_session_for_the_next_start() {
        let created = Created { session: "casa::pmedico-2".into(), opened: Opened { cwd: Some("/p".into()), ..Opened::default() }, owner: "dona".into() };
        let Settle::Unmarked(kept, error) = settle_start(Ok((created.clone(), Err("tempo esgotado".into())))) else { panic!("start com erro") };
        assert_eq!(kept, created, "o próximo Iniciar só marca esta");
        assert!(error.contains("casa::pmedico-2") && error.contains("tempo esgotado"), "o erro diz a sessão que já abriu: {error}");
        let Settle::Unmarked(kept, error) = settle_start(Ok((created.clone(), Ok(json!({ "ilegivel": true }))))) else { panic!("resposta ilegível") };
        assert_eq!(kept, created);
        assert!(error.contains("casa::pmedico-2"), "a resposta ilegível também diz a sessão: {error}");
        let marked = card("t", task(None, None), CardState::Started, None);
        assert_eq!(settle_start(Ok((created, Ok(serde_json::to_value(&marked).expect("cartão"))))), Settle::Marked(marked));
        assert_eq!(settle_start(Err("sem rede".into())), Settle::Failed("sem rede".into()), "nada nasceu: nada guardado");
    }

    fn dismissed(card: &str, reason: DismissReason, dismissal: &str) -> Dismissed { Dismissed { card: card.into(), reason, dismissal: dismissal.into() } }

    #[test]
    fn assistant_suggestion_dismissals_in_the_window_share_one_undo() {
        let first = stack_undo(None, "dona", dismissed("a", DismissReason::Later, "d1"), 1);
        let both = stack_undo(Some(first), "dona", dismissed("b", DismissReason::Never, "d2"), 2);
        assert_eq!(both.cards, vec![dismissed("a", DismissReason::Later, "d1"), dismissed("b", DismissReason::Never, "d2")], "o Desfazer restaura os dois");
        assert_eq!(both.seq, 2, "a janela recomeça no último");
        assert_eq!(stack_undo(None, "dona", dismissed("c", DismissReason::Done, "d3"), 3).cards.len(), 1, "aviso vencido: começa outro");
    }

    #[test]
    fn assistant_suggestion_undo_goes_to_the_server_that_recorded_the_dismissal() {
        let on_a = stack_undo(None, "a", dismissed("x", DismissReason::Later, "d1"), 1);
        let on_b = stack_undo(Some(on_a), "b", dismissed("y", DismissReason::Later, "d2"), 2);
        assert_eq!((on_b.owner.as_str(), on_b.cards.len()), ("b", 1), "descarte de outro dono não entra no lote do primeiro");
    }

    #[test]
    fn assistant_suggestion_failed_restore_stays_in_the_undo() {
        let undo = stack_undo(stack_undo(None, "dona", dismissed("a", DismissReason::Later, "d1"), 1).into(), "dona",
            dismissed("b", DismissReason::Later, "d2"), 2);
        let left = drop_restored(Some(undo), "a", "d1").expect("o segundo segue para repetir");
        assert_eq!(left.cards, vec![dismissed("b", DismissReason::Later, "d2")]);
        assert_eq!(drop_restored(Some(left), "b", "outro").map(|u| u.cards.len()), Some(1), "outro descarte do mesmo cartão não tira este");
        let last = stack_undo(None, "dona", dismissed("b", DismissReason::Later, "d2"), 3);
        assert_eq!(drop_restored(Some(last), "b", "d2"), None, "todos confirmados: o aviso sai");
    }

    #[test]
    fn assistant_suggestion_lost_dismiss_is_found_by_its_id() {
        let id = new_dismissal();
        assert!((1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()), "o servidor aceita: {id}");
        assert_ne!(id, new_dismissal(), "cada descarte tem o seu");
        let mut hidden = card("t", task(None, None), CardState::Hidden, None);
        hidden.dismissal = Some(id.clone());
        assert_eq!(reread_dismissal(Some(&hidden), &id), Reread::Mine, "gravado: o Desfazer aparece");
        assert_eq!(reread_dismissal(Some(&hidden), "outro"), Reread::Elsewhere, "descarte de outra tela não é deste Desfazer");
        assert_eq!(reread_dismissal(Some(&card("t", task(None, None), CardState::Open, None)), &id), Reread::Open, "não gravou: descarta de novo");
        assert_eq!(reread_dismissal(None, &id), Reread::Missing);
        hidden.dismissal = None;
        assert_eq!(reread_dismissal(Some(&hidden), &id), Reread::Mine, "servidor sem o id: escondido por este descarte, não incerto");
    }

    #[test]
    fn assistant_suggestion_folder_stays_only_where_the_new_machine_knows_it() {
        let known = ["/home/j/pmedico/".to_owned(), "/home/j/hangar".to_owned()];
        assert_eq!(folder_on_machine(Some("/home/j/pmedico".into()), &known).as_deref(), Some("/home/j/pmedico"));
        assert_eq!(folder_on_machine(Some("/home/j/outra".into()), &known), None, "pasta que a máquina nova não tem sai");
        assert_eq!(folder_on_machine(None, &known), None);
    }

    #[test]
    fn assistant_suggestion_codex_default_efforts_are_only_for_codex() {
        assert_eq!(menu_efforts("codex", None), ["low", "medium", "high", "xhigh"]);
        assert_eq!(menu_efforts("codex", Some(&["high".to_owned()])), ["high"], "o modelo diz os dele");
        assert!(menu_efforts("kimi", None).is_empty());
        assert!(menu_efforts("opencode", None).is_empty(), "sem o modelo não há nível a oferecer");
        assert_eq!(menu_efforts("opencode", Some(&["high".to_owned()])), ["high"]);
        assert_eq!(menu_efforts("claude", None), ["low", "medium", "high", "xhigh", "max"]);
    }

    #[test]
    fn assistant_suggestion_antigravity_keeps_the_claude_efforts() {
        assert_eq!(menu_efforts("antigravity", None), ["low", "medium", "high", "xhigh", "max"], "o servidor junta o esforço ao modelo");
        let CardBody::Task { title, context, cwd, links, machine, model, account, send_to, reasons, .. } = task(None, None) else { unreachable!() };
        let agy = CardBody::Task { title, context, cwd, links, machine, model, account, send_to, reasons, provider: Some("antigravity".into()),
            effort: Some("high".into()) };
        let launch = launch_from(&agy, None);
        assert_eq!(launch.effort.as_deref(), Some("high"));
        assert_eq!(quick_body("T", &launch, "p", None)["effort"], "high", "e vai no POST");
    }

    #[test]
    fn assistant_suggestion_effort_follows_only_a_model_that_offers_it() {
        let sol = ["low".to_owned(), "high".to_owned(), "ultra".to_owned()];
        assert_eq!(effort_for("codex", Some("ultra".into()), Some(&sol)).as_deref(), Some("ultra"));
        let plain = ["low".to_owned(), "medium".to_owned(), "high".to_owned()];
        assert_eq!(effort_for("codex", Some("ultra".into()), Some(&plain)), None, "o modelo novo não tem: volta ao padrão");
        assert_eq!(effort_for("codex", Some("high".into()), Some(&plain)).as_deref(), Some("high"));
        assert_eq!(effort_for("codex", Some("ultra".into()), None), None, "modelo padrão: os comuns do Codex");
        assert_eq!(effort_for("kimi", Some("high".into()), None), None);
    }

    #[test]
    fn assistant_suggestion_names_fit_the_server_limit() {
        let none = HashSet::new();
        let long = "a".repeat(65);
        assert_eq!(session_name(&long, &none).len(), NAME_MAX);
        let base = "b".repeat(64);
        let taken: HashSet<String> = [base.clone()].into();
        let second = session_name(&base, &taken);
        assert!(second.len() <= NAME_MAX && second.ends_with("-2"), "a base cede espaço ao sufixo: {second}");
        let cut = format!("{}-x", "c".repeat(61));
        assert!(!session_name(&cut, &[cut.clone()].into()).contains("--"), "o corte não deixa hífen sobrando");
        assert_eq!(session_name("Promédico", &none), "Promedico");
        assert_eq!(session_name("", &none), "sessao");
    }

    #[test]
    fn assistant_suggestion_folder_menu_offers_the_card_folder_only_on_its_machine() {
        assert_eq!(suggested_folders(Some("/p"), true, Some("/p")), ["/p"]);
        assert!(suggested_folders(Some("/p"), false, None).is_empty(), "noutra máquina a pasta sugerida não aparece");
        assert_eq!(suggested_folders(Some("/p"), false, Some("/q")), ["/q"], "só a escolhida, que ela conhece");
        assert_eq!(suggested_folders(Some("/p"), true, Some("/q")), ["/q", "/p"]);
    }

    #[test]
    fn assistant_suggestion_model_catalog_is_read_per_account() {
        assert_eq!(models_key("codex", None), "codex", "a automática tem a entrada dela");
        assert_ne!(models_key("codex", Some("work")), models_key("codex", None));
        assert_eq!(models_key("pi", Some("x")), "pi", "agente sem conta não separa");
        assert_eq!(model_query("codex", Some("work")), [("provider", "codex".to_owned()), ("codex_account", "work".to_owned())]);
        assert_eq!(model_query("claude", Some("/h/.claude-b")), [("provider", "claude".to_owned()), ("config_dir", "/h/.claude-b".to_owned())]);
        assert_eq!(model_query("claude", None), [("provider", "claude".to_owned())]);
    }

    #[test]
    fn assistant_suggestion_finished_restore_clears_only_its_own_notice() {
        let of = |card: &str| Some(Notice { text: format!("caiu {card}"), restore: Some(card.to_owned()) });
        let mut errors = HashMap::from([("k1".to_owned(), "caiu k1".to_owned()), ("k2".to_owned(), "caiu k2".to_owned())]);
        assert_eq!(notice_after_restore(of("k1"), &mut errors, "k1"), of("k2"), "o aviso passa ao erro que ainda vale");
        assert_eq!(notice_after_restore(of("k2"), &mut errors, "k2"), None);
        let mut none = HashMap::new();
        assert_eq!(notice_after_restore(Some("outro".to_owned().into()), &mut none, "k1"), Some("outro".to_owned().into()), "aviso de outra origem fica");
        let mut closed = HashMap::from([("k1".to_owned(), "caiu k1".to_owned()), ("k2".to_owned(), "caiu k2".to_owned())]);
        assert_eq!(notice_after_restore(None, &mut closed, "k1"), None, "o aviso fechado não volta");
        assert!(closed.is_empty(), "{closed:?}");
        let mut replaced = HashMap::from([("k1".to_owned(), "caiu k1".to_owned())]);
        forget_unshown_restore_errors(Some(&"outro".to_owned().into()), &mut replaced);
        assert!(replaced.is_empty(), "o aviso trocado por outro leva o erro junto: {replaced:?}");
        // Outra operação pôs o mesmo texto no aviso: a restauração que termina não o apaga.
        let mut same = HashMap::from([("k1".to_owned(), "caiu k1".to_owned())]);
        let other: Option<Notice> = Some("caiu k1".to_owned().into());
        assert_eq!(notice_after_restore(other.clone(), &mut same, "k1"), other, "mesmo texto de outra origem fica");
    }

    #[test]
    fn assistant_suggestion_dialog_choice_is_what_opened_where_the_session_is_silent() {
        // O cartão sugeria Claude com esforço alto; no diálogo a pessoa trocou para o Kimi, que não manda esforço.
        let kimi = sent_launch(&json!({ "name": "repo", "cwd": "/p/repo", "provider": "kimi", "initial_prompt": "x" }));
        let session = SessionInfo { name: "repo".into(), provider: "kimi".into(), ..SessionInfo::default() };
        let opened = opened_of(&kimi, Some(&session));
        assert_eq!((opened.provider.as_deref(), opened.effort, opened.model, opened.cwd.as_deref()), (Some("kimi"), None, None, Some("/p/repo")));
        assert!(opened.account_auto, "sem conta no POST: a automática");
        let claude = sent_launch(&json!({ "provider": "claude", "model": "opus", "effort": "max", "config_dir": "/h/.claude-b", "codex_account": "w" }));
        assert_eq!((claude.model.as_deref(), claude.effort.as_deref(), claude.account.as_deref()), (Some("opus"), Some("max"), Some("/h/.claude-b")));
        let codex = sent_launch(&json!({ "provider": "codex", "config_dir": "/h/.claude-b", "codex_account": "w" }));
        assert_eq!(codex.account.as_deref(), Some("w"), "a conta é a do agente mandado");
    }

    #[test]
    fn assistant_suggestion_restore_errors_leave_with_their_batch() {
        let notice = Some(Notice { text: "caiu k1".into(), restore: Some("k1".into()) });
        let mut errors = HashMap::from([("k1".to_owned(), "caiu k1".to_owned())]);
        let batch = Undo { owner: "casa".into(), cards: vec![Dismissed { card: "k1".into(), reason: DismissReason::Later, dismissal: "d1".into() }], seq: 1 };
        assert_eq!(prune_restore_errors(Some(&batch), notice.clone(), &mut errors), notice, "o lote aberto mantém o erro e o aviso");
        let other = Undo { owner: "note".into(), cards: vec![Dismissed { card: "k2".into(), reason: DismissReason::Later, dismissal: "d2".into() }], seq: 2 };
        assert_eq!(prune_restore_errors(Some(&other), notice.clone(), &mut errors), None, "o lote trocado leva o erro e o aviso dele");
        assert!(errors.is_empty(), "{errors:?}");
        let mut expired = HashMap::from([("k1".to_owned(), "caiu k1".to_owned())]);
        let foreign: Option<Notice> = Some("outro".to_owned().into());
        assert_eq!(prune_restore_errors(None, foreign.clone(), &mut expired), foreign, "o lote vencido não apaga aviso de outra origem");
        assert!(expired.is_empty(), "{expired:?}");
    }

    #[test]
    fn assistant_suggestion_remote_attempt_is_found_by_name_and_folder() {
        let attempt = Attempt { key: "casa".into(), name: "repo".into(), cwd: "/home/j/repo".into() };
        let list = [SessionInfo { name: "repo".into(), cwd: Some("/home/j/outra".into()), ..SessionInfo::default() },
            SessionInfo { name: "repo".into(), cwd: Some("/home/j/repo/".into()), ..SessionInfo::default() }];
        assert_eq!(attempt_landed(&attempt, &list).and_then(|s| s.cwd.as_deref()), Some("/home/j/repo/"), "a de mesmo nome e pasta: o dono confere nela");
        assert!(attempt_landed(&attempt, &list[..1]).is_none(), "mesmo nome noutra pasta não é a tentativa");
    }

    #[test]
    fn assistant_suggestion_start_sends_opened_only_to_a_server_that_takes_it() {
        assert_eq!([Some(51), Some(50), None].map(sends_opened), [true, false, false], "versão não lida: só a sessão");
        let created = Created { session: "casa::repo".into(), opened: Opened { model: Some("opus".into()), ..Opened::default() }, owner: "dona".into() };
        assert_eq!(start_body(&created, false), json!({ "session": "casa::repo" }));
        assert_eq!(start_body(&created, true)["opened"]["model"], "opus");
    }

    #[test]
    fn assistant_suggestion_send_always_names_the_shown_session() {
        let mut body = task(None, None);
        if let CardBody::Task { send_to, .. } = &mut body { *send_to = Some("casa::hangar".into()); }
        let shown = card("t", body, CardState::Open, None);
        assert_eq!(send_target(None, &shown).as_deref(), Some("casa::hangar"), "sem troca, a do cartão vai no corpo");
        assert_eq!(send_target(Some("outra"), &shown).as_deref(), Some("outra"));
    }

    #[test]
    fn assistant_suggestion_highlight_follows_the_option_when_a_list_arrives() {
        let row = |pick: Pick, selected: bool| { let mut item = Item::new(pick, "x", Mark::Logo("claude".into())); item.selected = selected; item };
        let before = vec![("esforço".to_owned(), vec![row(Pick::Effort("low".into()), false), row(Pick::Effort("medium".into()), false)])];
        assert_eq!(highlight_after(None, &before), 0);
        let after = vec![("modelo".to_owned(), vec![row(Pick::Model(None), true), row(Pick::Model(Some("gpt-5.5".into())), false)]), before[0].clone()];
        assert_eq!(highlight_after(Some(&Pick::Effort("medium".into())), &after), 3, "o medium segue realçado");
        assert_eq!(highlight_after(Some(&Pick::Effort("max".into())), &after), 0, "a opção sumiu: volta à escolhida");
    }

    #[test]
    fn assistant_suggestion_count_reads_in_three_forms() {
        let forms = [open_count_text(0), open_count_text(1), open_count_text(3)];
        assert!(forms[2].contains('3'));
        assert!(forms[0] != forms[1] && forms[1] != forms[2]);
    }

    #[test]
    fn assistant_footer_says_suggestions_only_for_tasks_it_counted_itself() {
        assert_eq!(footer_count_text(Some(2), Some(5)), Some(open_count_text(2)), "a conversa carregada vence o evento");
        let from_event = footer_count_text(None, Some(4)).unwrap();
        assert!(from_event.contains('4') && from_event != open_count_text(4), "o número do evento inclui ações: {from_event}");
        assert_eq!(footer_count_text(None, None), None);
    }

    #[test]
    fn assistant_suggestion_card_keys_are_enter_and_command_backspace() {
        let mods = |platform: bool, control: bool| gpui::Modifiers { platform, control, ..Default::default() };
        let command = if cfg!(target_os = "macos") { mods(true, false) } else { mods(false, true) };
        assert_eq!(card_key("enter", &gpui::Modifiers::default()), Some(CardKey::Primary));
        assert_eq!(card_key("backspace", &command), Some(CardKey::Dismiss));
        assert_eq!(card_key("backspace", &gpui::Modifiers::default()), None, "⌫ sozinho apaga texto, não dispensa");
        assert_eq!(card_key("enter", &command), None, "↵ com modificador é de outro atalho");
    }

    #[test]
    fn a_typed_folder_is_a_path_inside_a_released_root() {
        assert_eq!(typed_folder("~/pessoal/hangar/").as_deref(), Some("~/pessoal/hangar/"), "o ~ vai ao servidor, que o abre");
        assert_eq!(typed_folder("~").as_deref(), Some("~"));
        assert_eq!(typed_folder("~outro/x"), None, "só ~ e ~/ são a pasta pessoal");
        assert_eq!(typed_folder("hangar"), None, "palavra solta é busca, não caminho");
        assert_eq!(typed_folder("C:\\proj\\app").as_deref(), Some("C:\\proj\\app"));
        let roots = vec!["/home/j/pessoal".to_owned(), "/home/j".to_owned(), "/srv/dados".to_owned()];
        assert_eq!(root_of("/home/j/pessoal/hangar", &roots).map(String::as_str), Some("/home/j/pessoal"), "a raiz mais funda");
        assert_eq!(root_of("/home/jx", &roots), None, "prefixo de nome não é a mesma pasta");
        assert_eq!(root_of("/etc", &roots), None);
        assert_eq!(root_of("/etc", &["/".to_owned()]).map(String::as_str), Some("/"), "a raiz / contém tudo");
        let windows = vec!["C:\\proj".to_owned()];
        assert_eq!(root_of("c:\\proj\\app", &windows).map(String::as_str), Some("C:\\proj"), "barra e letra do disco do Windows");
        assert_eq!(root_of("\\\\nas\\Dados\\x", &["\\\\NAS\\dados".to_owned()]).map(String::as_str), Some("\\\\NAS\\dados"), "UNC");
        assert_eq!(root_of("/srv/a\\b", &["/srv/a".to_owned()]), None, "no Unix a \\ é parte do nome, não separador");
        let found = |path: &str, typed: &str| typed_reply(Ok(json!({ "entries": [], "error": null, "path": path })), typed);
        assert_eq!(found("/home/j/x", "~/x"), Ok(Typed::Use("/home/j/x".into())), "o ~ aberto pelo servidor");
        assert_eq!(found("/home/j/x", "/home/j/x/"), Ok(Typed::Use("/home/j/x/".into())), "o resto como foi digitado");
        let old = typed_reply(Ok(json!({ "entries": [], "error": null })), "~/x");
        assert!(matches!(old, Ok(Typed::Failed(_))), "servidor antigo não abre o ~: {old:?}");
    }
}
