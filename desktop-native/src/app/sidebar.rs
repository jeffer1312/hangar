//! Barra lateral como a do web (Sidebar.svelte + sessionListModel): filtro, agrupar por projeto, ordem por nome,
//! prévia da última resposta ao parar o mouse e o menu da sessão (Renomear, Silenciar, Copiar cwd, Abrir no editor,
//! Fechar). Toda resposta volta amarrada à sessão capturada no gesto (máquina + nome) e ao número do pedido: resposta
//! velha não mexe no que a pessoa fez depois. Cada gesto vai à máquina da linha, como o `withServer` do web.
use super::*;
use gpui_kit::base::AccordionTrigger;
use gpui_kit::component::{WindowExt, dialog, menu::{DropdownMenu, PopupMenu}, notification::NotificationType};
use super::machines::enter_to_focused;
use super::activity::web;
use crate::appearance::{load_json, save_json};
use super::grouping::Looks;
use crate::row_layout::RowOptions;
use std::{cell::RefCell, rc::Rc};

/// O filtro aparece com mais de 6 sessões, contadas antes de filtrar (`FILTER_FROM` do web).
const FILTER_FROM: usize = 6;
const PRESS: Duration = Duration::from_millis(500);
const NO_CWD: &str = "no-cwd";

/// O cabeçalho da própria máquina já identifica a linha; Conversas sempre mostra a origem.
pub(super) fn row_server_visible(conversations: bool, by_machine: bool, under_own_machine: bool) -> bool {
    conversations || !by_machine || !under_own_machine
}

/// Sessão de uma linha: a máquina (endereço normalizado, `servers::norm`) e o nome, que sozinho se repete entre máquinas.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) struct Target { pub(super) server: String, pub(super) name: String }

/// O que a segunda linha da sessão diz: a última resposta, a pergunta em aberto ou o que o agente está fazendo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sub { Reply, Question, Working }

type LastSubs = HashMap<Target, (Option<String>, (String, Sub))>;

/// ↑↓ numa lista: dão a volta nas pontas; sem item atual, o sentido escolhe a ponta.
pub(super) fn wrap_step(current: Option<usize>, count: usize, step: isize) -> Option<usize> {
    if count == 0 { return None; }
    Some(match current {
        Some(i) => (i as isize + step).rem_euclid(count as isize) as usize,
        None if step > 0 => 0,
        None => count - 1,
    })
}

// A linha só troca quando há texto novo: no vão entre estados (enviou e o turno ainda não pegou, parou e a resposta
// ainda não chegou) ela segura a anterior, e o card nunca encolhe para crescer de novo logo depois. Só a conversa
// trocada (`/clear`, outro transcript) a descarta; transcript ainda desconhecido não troca nada.
fn kept_sub(last: &mut LastSubs, target: &Target, jsonl: Option<&str>, fresh: Option<(String, Sub)>) -> Option<(String, Sub)> {
    if jsonl.is_some() && last.get(target).is_some_and(|(seen, _)| seen.is_some() && seen.as_deref() != jsonl) {
        last.remove(target);
    }
    match fresh {
        Some(sub) => {
            let seen = jsonl.map(str::to_owned).or_else(|| last.get(target).and_then(|(seen, _)| seen.clone()));
            last.insert(target.clone(), (seen, sub.clone()));
            Some(sub)
        }
        None => last.get(target).map(|(_, sub)| sub.clone()),
    }
}

impl Target {
    pub(super) fn new(server: &str, name: &str) -> Self { Self { server: server.to_owned(), name: name.to_owned() } }
    /// Id estável dos elementos da linha: o nome sozinho colidiria entre máquinas.
    pub(super) fn id(&self) -> String { format!("{}::{}", self.server, self.name) }
}

/// Sessão em um dos quatro harnesses suportados, legível e sem troca em curso: o que a transferência e a troca de
/// agente exigem da origem, e a identidade dela (vida e transcript) que vai no pedido.
fn transfer_identity<'a>(session: &'a SessionInfo, phases_ok: &[&str]) -> Option<(&'a str, &'a str)> {
    if !matches!(session.provider.as_str(), "claude" | "antigravity" | "codex" | "kimi")
        || session.engine.as_deref().is_some_and(|e| !e.is_empty())
        || session.uses_engine_account()
        || session.read_only()
        || (session.tracked == Some(false) && !session.waiting_for_first_input())
        || (session.provider == "claude" && !session.conta.as_deref().is_some_and(|c| c.starts_with("claude:")))
        || session.transfer_phase.as_deref().is_some_and(|p| !phases_ok.contains(&p)) { return None; }
    let life = session.lifecycle_id.as_deref().filter(|s| s.len() > 2 && (s.starts_with("k:") || s.starts_with("t:")))?;
    // Sessão nova ainda sem transcript só é aceita quando está aguardando o 1º envio
    // (Antigravity/Kimi de terminal em Opening); Codex/Claude/headless exigem `jsonl` preenchido.
    let jsonl = match session.jsonl.as_deref().filter(|s| !s.is_empty()) {
        Some(path) => path,
        None if session.waiting_for_first_input() => "",
        None => return None,
    };
    Some((life, jsonl))
}

/// Origem da troca de agente pelo seletor de modelos: a mesma da transferência, sem exigir a sessão parada. Com ela
/// trabalhando ou esperando resposta, o servidor segura a fila e troca quando o turno acaba.
pub(super) fn handoff_source(session: &SessionInfo) -> Option<(&str, &str)> {
    if session.state == "dead" || session.handoff.as_ref().is_some_and(|h| h.state == hangar_api::session::HandoffState::Running || super::machine_move::moving(h)) { return None; }
    transfer_identity(session, &["rejected", "rolled_back", "complete"])
}

/// O servidor confere as guardas novamente; a tela só oferece uma origem identificável e parada.
pub(super) fn transfer_source(session: &SessionInfo) -> Option<(&str, &str)> {
    if (session.provider != "claude" && session.state != "idle") || !matches!(session.state.as_str(), "idle" | "dead")
        || session.pending_questions != 0 || session.question.is_some()
        || session.options.as_ref().is_some_and(|o| !o.is_empty()) { return None; }
    transfer_identity(session, &["rejected", "rolled_back"])
}

/// Estado de silenciar da sessão do menu aberto, lido de `GET /api/push/settings`.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Mute { Loading, Known(bool), Failed(String) }

/// Branches do repositório da sessão do menu aberto, lidas de `GET …/branches` ao abrir o menu.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Branches { Loading, Known(BranchList), Failed(String) }

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub(super) struct BranchList { #[serde(default)] branches: Vec<String>, current: Option<String>, #[serde(default)] dirty: bool }

/// Contas Claude para onde a conversa pode ir, sem a da sessão, de `GET …/conta` ao abrir o menu.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Accounts { Loading, Known(Vec<AccountTarget>, Option<String>), Failed(String) }

/// `pct` é a janela de cota mais cheia (None = sem leitura); `full` é conta perto demais do limite para continuar nela.
/// `login: Some(false)` é conta sem login, onde o Claude não sobe; servidor antigo não manda o campo.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct AccountTarget {
    pub(super) path: String,
    pub(super) label: String,
    pub(super) pct: Option<f64>,
    #[serde(default)] pub(super) low: bool,
    #[serde(default)] pub(super) full: bool,
    pub(super) engine_account: Option<String>,
    #[serde(default)] pub(super) login: Option<bool>,
}

impl AccountTarget {
    /// Conta que não aceita a conversa: esgotada ou sem login.
    fn unusable(&self) -> bool { self.full || self.login == Some(false) }
}

struct MenuRead { target: Target, seq: u64, mute: Mute, branches: Option<Branches>, accounts: Option<Accounts> }

#[derive(Clone, Debug)]
/// O renomear leva o número do pedido: resposta de um diálogo cancelado não fecha a tentativa seguinte na mesma sessão.
pub(super) enum Write { Rename(String, u64), Mute(bool), Editor, Delete, Mode(bool), Reload, Account { path: String, label: String, engine_account: Option<String> }, Provider { label: String, request: hangar_api::session::ClaudeProviderSwitch }, DismissRename, DismissAsk(f64), AnotherRename, Hide, Show, Reopen { continue_turn: bool, lifecycle: Option<String> }, AutoContinue(bool), Dismiss(Option<String>), Description(String) }

/// Gravações de git e o remover vínculo: o resultado é a notificação da sessão, já em texto.
enum GitWrite { Pull, Checkout(String), StashCheckout(String), Unlink }

pub(super) enum SidebarReply {
    MuteRead(u64, Result<Value, Failure>),
    BranchRead(u64, Result<Value, Failure>),
    AccountsRead(u64, Result<(Vec<AccountTarget>, Option<String>), Failure>),
    Wrote(Target, Write, Result<Value, Failure>),
    /// Ocultar ou mostrar o grupo inteiro (`true` = ocultar): as sessões que falharam, com o motivo de cada uma.
    GroupVisibility(bool, Vec<(Target, Failure)>),
    /// Resultado de uma gravação de git: nível e texto da notificação daquela sessão.
    Note(Target, NotificationType, String),
    Chained(Target, u64, String, Result<Value, Failure>),
    /// Arquivo local que não gravou: a chave do aviso e o erro.
    NotSaved(&'static str, String),
    /// Resposta de agrupar, sair do grupo ou sugerir a tarefa, amarrada ao número do pedido.
    Group(u64, super::grouping::GroupReply),
    /// Fechar com as filhas: as que não fecharam, com o motivo, e os avisos do grupo das que fecharam.
    ClosedWithChildren(Vec<(Target, Failure)>, Vec<String>),
    /// Resposta de um pedido do painel do grupo.
    Sheet(super::group_sheet::SheetReply),
    /// Identificador de uma máquina, pela chave dela.
    Identity(String, Result<Value, Failure>),
    /// Leitura ou gravação da ocultação automática numa máquina (página Sessões).
    AutoHide(super::auto_hide::AutoHideReply),
}

/// Uma notificação por sessão: o "git pull…" dá lugar ao resultado, como o `flash` único do web.
struct GitNote;

pub(super) fn git_note(name: &str, kind: NotificationType, text: String) -> Notification {
    // O título diz de qual sessão é: o gesto pode ter sido numa linha que não é a aberta.
    Notification::new().title(name.to_owned()).message(text).with_type(kind).id1::<GitNote>(SharedString::from(name.to_owned()))
}

/// As filhas ligadas de `parent`, pela regra do `linkedChildren` do core: o vínculo é um nome local, então só conta a
/// linha da mesma máquina. Em ordem de nome.
pub(super) fn close_children_of(lists: &[(&str, &[SessionInfo])], parent: &Target) -> Vec<Target> {
    let mut kids: Vec<Target> = lists.iter().filter(|(server, _)| *server == parent.server)
        .flat_map(|(server, sessions)| sessions.iter().filter(|s| s.linked_by.as_deref() == Some(parent.name.as_str()))
            .map(move |s| Target::new(server, &s.name)))
        .collect();
    kids.sort_by(|a, b| a.name.cmp(&b.name));
    kids
}

/// O texto do fechar com filhas: o de sempre e a pergunta das filhas. A novidade `filhas-ligadas` desenha o mesmo.
pub(crate) fn close_children_text(body: String, question: String) -> Div {
    div().flex().flex_col().gap(px(10.)).text_size(px(13.)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal()
        .child(body).child(question)
}

/// Os botões do fechar com filhas, sem o clique: Cancelar, Fechar só esta e Fechar com as filhas.
pub(crate) fn close_children_buttons(n: &str) -> [Button; 3] {
    [Button::new("close-cancel").label(tr("cancel")),
        Button::new("close-only-this").danger().label(tr_shared("session_close_only_this", &[])),
        Button::new("close-with-children").danger().label(tr_shared("session_close_with_children", &[("n", n)]))]
}

pub(crate) fn close_children_footer(buttons: [Button; 3]) -> Div { div().flex().justify_end().gap_2().children(buttons) }

/// Git no menu só com pasta num repositório: o backend manda `branch` nulo fora de um (como o web, SCM:162).
pub(super) fn has_git(s: &SessionInfo) -> bool { s.cwd.as_deref().is_some_and(|c| !c.is_empty()) && s.branch.is_some() }

fn account_body(path: &str, engine_account: Option<&str>) -> Value {
    match engine_account { Some(account) => json!({"engine_account": account}), None => json!({"config_dir": path}) }
}

fn merge_account_targets(mut legacy: Vec<AccountTarget>, proxy: Result<Option<Vec<AccountTarget>>, String>, local_proxy: bool)
    -> Result<(Vec<AccountTarget>, Option<String>), Failure> {
    match proxy {
        Ok(Some(mut targets)) => { legacy.append(&mut targets); Ok((legacy, None)) }
        Ok(None) => Ok((Vec::new(), None)),
        Err(error) if local_proxy => Ok((legacy, Some(error))),
        Err(error) => Err(Failure::local(error)),
    }
}

async fn read_account_targets(api: &Api, session: &SessionInfo) -> Result<(Vec<AccountTarget>, Option<String>), Failure> {
    let legacy = api.read(&session.name, &["conta"], &[], 15).await?;
    let targets: Vec<AccountTarget> = serde_json::from_value(legacy).map_err(|_| Failure::local(tr("invalid_response")))?;
    if session.engine.as_deref().is_some_and(|engine| !engine.is_empty()) || session.uses_engine_account() {
        let (credentials, engines) = tokio::join!(api.server_read(&["credenciais"], &[], 30), api.server_read(&["engines"], &[], 15));
        let engines = match engines {
            Ok(engines) => engines,
            Err(error) if session.uses_engine_account() => return Ok((targets, Some(Hangar::fetch_failure(&error)))),
            Err(error) => return Err(error),
        };
        let local_proxy = engines.get("motores").and_then(|m| m.get(session.engine.as_deref().unwrap_or("")))
            .and_then(|m| m.get("cliproxy_accounts")).is_some_and(Value::is_array);
        let proxy = credentials.map_err(|e| Hangar::fetch_failure(&e))
            .and_then(|credentials| super::accounts::session_proxy_targets(session, credentials, engines));
        return merge_account_targets(targets, proxy, local_proxy);
    }
    Ok((targets, None))
}

fn first_line(value: &Value) -> Option<String> {
    value.get("output").and_then(Value::as_str).and_then(|o| o.trim().lines().next()).filter(|l| !l.is_empty()).map(str::to_owned)
}

async fn git_result(api: &Api, name: &str, what: GitWrite) -> (NotificationType, String) {
    let failed = |key: &str, error: &Failure| (NotificationType::Error, tr(key).replace("{n}", &Hangar::fetch_failure(error)));
    let checkout = async |branch: &str, done: String| match api.act(name, &["checkout"], Some(json!({"branch": branch})), false, 60).await {
        Ok(_) => (NotificationType::Success, done),
        Err(error) => failed("sidebar_checkout_failed", &error),
    };
    match what {
        // O backend responde 200 com `ok: false` quando o git recusa: aí é aviso com a saída, não sucesso.
        GitWrite::Pull => match api.act(name, &["git"], Some(json!({"action": "pull"})), false, 120).await {
            Ok(value) if value.get("ok").and_then(Value::as_bool) != Some(true) => (NotificationType::Warning,
                tr("sidebar_pull_failed").replace("{n}", &first_line(&value).unwrap_or_else(|| tr("sidebar_git_refused")))),
            Ok(value) => (NotificationType::Success, first_line(&value).unwrap_or_else(|| tr("sidebar_pull_ok"))),
            Err(error) => failed("sidebar_pull_failed", &error),
        },
        GitWrite::Checkout(branch) => checkout(&branch, tr("sidebar_switched").replace("{n}", &branch)).await,
        // Stash recusado para aqui: trocar de branch sem ter guardado levaria as mudanças junto.
        GitWrite::StashCheckout(branch) => match api.act(name, &["git"], Some(json!({"action": "stash"})), false, 60).await {
            Ok(value) if value.get("ok").and_then(Value::as_bool) != Some(true) => (NotificationType::Error, tr("sidebar_checkout_failed")
                .replace("{n}", &value.get("output").and_then(Value::as_str).map(str::trim).filter(|o| !o.is_empty()).map(str::to_owned)
                    .unwrap_or_else(|| tr("sidebar_stash_failed")))),
            Ok(_) => checkout(&branch, tr("sidebar_switched_stashed").replace("{n}", &branch)).await,
            Err(error) => failed("sidebar_checkout_failed", &error),
        },
        GitWrite::Unlink => match api.act(name, &["then"], None, true, 30).await {
            Ok(_) => (NotificationType::Success, tr("sidebar_unlinked")),
            Err(error) => failed("sidebar_unlink_failed", &error),
        },
    }
}

/// Encadear: o alvo escolhido no submenu (da mesma máquina da origem) e o prompt, num diálogo curto.
pub(super) struct Chain { from: Target, target: String, input: Entity<InputState>, status: Rc<RefCell<Pending>>, _events: Subscription }

/// Leva a resposta de volta à janela, amarrada à conexão do pedido.
pub(super) struct Tell(async_channel::Sender<Envelope>, u64);

impl Tell {
    pub(super) async fn send(&self, reply: SidebarReply) {
        let _ = self.0.send(Envelope { connection: self.1, selection: None, payload: Payload::Sidebar(reply) }).await;
    }
}

/// Nome em edição: na própria linha (barra lateral) ou num diálogo (abas, como o web com a barra recolhida).
pub(super) struct Edit {
    pub(super) target: Target, pub(super) input: Entity<InputState>, inline: bool, status: Rc<RefCell<Pending>>, _events: Subscription,
}

/// Diálogo de renomear: o pedido em voo e a falha dele seguram o resultado junto do campo; só fecha com o renomear confirmado,
/// como o web. Fora do `Hangar` porque o `open_dialog` chama o construtor na hora, com o `Hangar` em atualização.
#[derive(Default)]
struct Pending { sent: Option<u64>, error: Option<String> }

pub(super) struct Sidebar {
    pub(super) filter: Entity<InputState>,
    /// O chip de filtro escolhido (`ListChip::id`); fica na troca de servidor, como o texto da busca.
    pub(super) chip: Option<String>,
    collapsed: HashSet<String>,
    /// Principal do grupo escolhida à mão, pela chave do modelo global (`GlobalGroup::key`): dona + gid entre máquinas,
    /// máquina + gid no grupo de uma só. As duas sobrevivem a reiniciar o app, e a de entre máquinas é a mesma vista de
    /// qualquer uma delas.
    pub(super) group_leads: HashMap<String, Target>,
    leads_gen: u64,
    /// A ordem manual das sessões (`manual_order`), de todas as máquinas.
    pub(super) order: Vec<Target>,
    pub(super) order_gen: u64,
    /// A ordem das máquinas escolhida à mão (`machine_order`): chaves normalizadas, as que faltam vão para o fim.
    pub(super) machine_order: Vec<String>,
    pub(super) machine_order_gen: u64,
    /// Fechadas agora: somem da lista na hora e voltam se o servidor recusar.
    deleting: HashSet<Target>,
    /// Caídas dispensadas: a marca só esconde a linha enquanto ela segue caída, nunca a viva que voltar com o nome.
    dismissing: HashSet<Target>,
    /// Desocultadas por mensagem há pouco: a linha só perde a marca na lista seguinte, e outro envio até lá não repete
    /// o pedido nem a pergunta do grupo.
    revealed: HashMap<Target, std::time::Instant>,
    pub(super) editing: Option<Edit>,
    pub(super) renaming: HashSet<Target>,
    /// Reabrindo a sessão caída: o servidor leva minutos, e o botão não repete o pedido enquanto isso.
    pub(super) reopening: HashSet<Target>,
    /// Aberta e renomeada (nome antigo, nome novo): o nome novo abre assim que aparecer na lista.
    follow: Option<(Target, Target)>,
    /// A aberta sumiu da lista com o renomear em voo: a resposta decide se ela reabre pelo nome novo.
    lost: Option<Target>,
    /// Trocando de conta: a sessão fecha e volta com o mesmo nome, então a aberta fica na tela até a resposta (e até a
    /// lista trazê-la de volta, que pode chegar depois). Instantes do envio e da resposta.
    pub(super) moving: HashMap<Target, (std::time::Instant, Option<std::time::Instant>)>,
    menu: Option<MenuRead>,
    menu_seq: u64,
    rename_seq: u64,
    pub(super) chain: Option<Chain>,
    chain_seq: u64,
    /// Renomeada pelo diálogo antes de a aba nova existir: o foco vai a ela quando a lista trouxer o nome.
    focus_tab: Option<Target>,
    /// Foco das linhas das outras máquinas; as da ativa usam o `tab_focus`, que as abas também usam.
    remote_focus: HashMap<Target, FocusHandle>,
    /// Número do último clique em cabeçalho de grupo: gravação de um clique anterior que termine depois não volta o arquivo.
    collapse_gen: u64,
    /// Linha cujo ⋯ está com o menu aberto: o botão fica na tela enquanto o ponteiro anda pelo menu.
    pub(super) button_menu: Option<Target>,
    pub(super) hover: Option<Target>,
    /// Última segunda linha mostrada de cada sessão, com o transcript dela: vale enquanto a nova vier vazia.
    last_sub: std::cell::RefCell<LastSubs>,
    press_seq: u64,
    long_pressed: bool,
    /// A troca entre a lista e o trilho em andamento: quando começou e se vai para o trilho.
    rail_anim: Option<(Instant, bool)>,
    /// Arrasto da borda em curso: onde o ponteiro desceu e a largura naquele instante.
    resize: Option<(f32, f32)>,
    /// Arrastar sessão sobre sessão e o diálogo de agrupar/sair que ele abre.
    pub(super) grouping: super::grouping::Grouping,
    /// Onde cada linha foi pintada, para deslizar quando a ordem muda no agrupar por máquina.
    pub(super) flip: Rc<RefCell<motion::FlipBook>>,
    /// O mesmo para as abas da barra de baixo, que deslizam de lado quando a ordem muda.
    pub(super) tab_flip: Rc<RefCell<motion::FlipBook>>,
    /// Sobe a cada rolagem que acompanha a aba aberta: a anterior para e não briga com a nova.
    pub(super) tab_follow: std::cell::Cell<u64>,
    /// A linha desenhada agora está trocando de seção: o avatar dela fica parado (`nav_avatar`).
    pub(super) still_avatar: std::cell::Cell<bool>,
    /// Estado virtualizado da lista da barra lateral cheia (`gpui::list`) e as chaves do último quadro para `splice`.
    pub(super) list: ListState,
    pub(super) list_keys: RefCell<Vec<SidebarListKey>>,
    /// Lista para o modo flutuante "Só o conteúdo" (`ListSizingBehavior::Infer`): margem maior impede truncamento ao
    /// expandir a partir de poucos itens (ex.: ao limpar o filtro), mantendo virtualização para listas muito longas.
    pub(super) fit_list: ListState,
    pub(super) fit_list_keys: RefCell<Vec<SidebarListKey>>,
    /// Desde quando cada sessão está no estado de agora (trabalhando ou esperando você), pela primeira vez que este app
    /// a viu nele: a lista não traz o início do turno.
    pub(super) state_since: std::cell::RefCell<HashMap<String, (String, Instant)>>,
    pub(super) row_motion: RefCell<super::row_motion::RowMotion>,
    opened_at: Instant,
    /// Última tecla que age na lista e o último filtro desenhado: o que vem do teclado muda a lista sem animar.
    list_key_at: std::cell::Cell<Option<Instant>>,
    drawn_filter: RefCell<String>,
    /// O filtro aberto pela lupa do modo Conversas.
    pub(super) search_open: bool,
}

/// Identidade e assinatura de altura/foco de cada linha da lista virtualizada da barra lateral.
pub(super) struct SidebarListKey {
    pub(super) key: String,
    pub(super) height_sig: u64,
    pub(super) focus: Option<FocusHandle>,
    /// A linha tem um tab stop interno (ex.: botão de opções visível quando focada).
    pub(super) has_inner_tab_stop: bool,
}

impl Sidebar {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Hangar>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr("sidebar_filter")).clean_on_escape());
        cx.subscribe(&filter, |this, _, _: &InputEvent, cx| this.notify_areas(panes::AreaSet::NAV, cx)).detach();
        Self { filter, chip: None, collapsed: load_json(collapsed_path()), group_leads: load_json(group_leads_path()), leads_gen: 0, order: super::manual_order::load(), order_gen: 0, machine_order: super::machine_order::load(), machine_order_gen: 0, deleting: HashSet::new(), dismissing: HashSet::new(), revealed: HashMap::new(), editing: None, renaming: HashSet::new(), reopening: HashSet::new(), follow: None, lost: None, moving: HashMap::new(),
            menu: None, menu_seq: 0, rename_seq: 0, chain: None, chain_seq: 0, focus_tab: None, remote_focus: HashMap::new(), collapse_gen: 0, button_menu: None, hover: None, last_sub: Default::default(), press_seq: 0,
            long_pressed: false, rail_anim: None, resize: None, grouping: Default::default(), flip: Default::default(), tab_flip: Default::default(), tab_follow: Default::default(), still_avatar: Default::default(),
            list: ListState::new(0, ListAlignment::Top, px(160.)), list_keys: RefCell::new(Vec::new()),
            fit_list: ListState::new(0, ListAlignment::Top, px(2400.)), fit_list_keys: RefCell::new(Vec::new()),
            state_since: Default::default(), row_motion: Default::default(), opened_at: Instant::now(), list_key_at: Default::default(),
            drawn_filter: Default::default(), search_open: false }
    }

    /// O relógio do `row_motion`.
    pub(super) fn motion_clock(&self, now: Instant) -> Duration { now.saturating_duration_since(self.opened_at) }

    /// Uma tecla vai mudar a lista: o próximo desenho não anima.
    pub(super) fn hush_list(&self) { self.list_key_at.set(Some(Instant::now())); }

    /// Este desenho responde a uma tecla: a que agiu na lista agora há pouco ou o filtro sendo digitado.
    pub(super) fn list_hushed(&self, filter: &str, now: Instant) -> bool {
        const FRESH: Duration = Duration::from_millis(200);
        let typed = *self.drawn_filter.borrow() != filter;
        if typed { filter.clone_into(&mut self.drawn_filter.borrow_mut()); }
        typed || self.list_key_at.get().is_some_and(|at| now.saturating_duration_since(at) < FRESH)
    }

    pub(super) fn list_state(&self, fit_content: bool) -> &ListState {
        if fit_content { &self.fit_list } else { &self.list }
    }

    pub(super) fn list_keys(&self, fit_content: bool) -> &RefCell<Vec<SidebarListKey>> {
        if fit_content { &self.fit_list_keys } else { &self.list_keys }
    }

    /// Troca de servidor: o que é da conexão anterior sai; filtro e grupos recolhidos são deste computador e ficam.
    pub(super) fn reset_server(&mut self) {
        self.deleting.clear();
        self.dismissing.clear();
        self.renaming.clear();
        self.reopening.clear();
        (self.editing, self.follow, self.lost, self.menu, self.button_menu, self.hover) = (None, None, None, None, None, None);
        (self.focus_tab, self.chain) = (None, None);
        self.grouping.reset();
        self.chain_seq += 1;
        self.last_sub.borrow_mut().clear();
        self.menu_seq += 1;
        self.press_seq += 1;
    }

    /// A segunda linha da sessão. Vazia, fica a última mostrada da mesma conversa: o rótulo do que o agente faz some e
    /// volta entre uma etapa e outra, e a linha indo junto muda a altura do card a cada vez.
    pub(super) fn keep_sub(&self, target: &Target, jsonl: Option<&str>, fresh: Option<(String, Sub)>) -> Option<(String, Sub)> {
        kept_sub(&mut self.last_sub.borrow_mut(), target, jsonl, fresh)
    }

    fn menu_for(&self, target: &Target) -> Option<Mute> {
        self.menu.as_ref().filter(|m| m.target == *target).map(|m| m.mute.clone())
    }

    fn branches_for(&self, target: &Target) -> Option<Branches> {
        self.menu.as_ref().filter(|m| m.target == *target).and_then(|m| m.branches.clone())
    }

    fn accounts_for(&self, target: &Target) -> Option<Accounts> {
        self.menu.as_ref().filter(|m| m.target == *target).and_then(|m| m.accounts.clone())
    }

    /// Fechada agora na máquina `server`: fora da lista até o servidor responder.
    pub(super) fn is_hidden(&self, server: &str, name: &str) -> bool { self.deleting.iter().any(|t| t.server == server && t.name == name) }

    /// Os nomes escondidos da máquina `server`, no formato que o `layout` lê.
    pub(super) fn hidden_on(&self, server: &str) -> HashSet<String> {
        self.deleting.iter().filter(|t| t.server == server).map(|t| t.name.clone()).collect()
    }

    pub(super) fn is_collapsed(&self, key: &str) -> bool { self.collapsed.contains(key) }
}

/// `seats`: as sessões com o lugar de quem subiu para "Esperando você", para o bloco do grupo dela não sair de onde está.
pub(super) struct Group<'a> { pub(super) key: String, pub(super) label: String, pub(super) sessions: Vec<&'a SessionInfo>, seats: Vec<&'a SessionInfo> }

/// O que a barra mostra, na ordem: "Esperando você" no topo, com a opção ligada, e depois um grupo só ("Sessões") ou um por
/// projeto. Nenhuma sessão aparece duas vezes.
pub(super) struct Layout<'a> {
    pub(super) waiting: Vec<&'a SessionInfo>,
    pub(super) groups: Vec<Group<'a>>,
    pub(super) by_project: bool,
    /// Ordem manual: sem "Trabalhando" à parte.
    pub(super) manual: bool,
    /// Sessões antes do filtro: é o que decide se o filtro aparece.
    pub(super) total: usize,
    pub(super) filtering: bool,
}

impl Layout<'_> {
    pub(super) fn show_filter(&self) -> bool { self.total > FILTER_FROM }
    pub(super) fn filter_empty(&self) -> bool { self.filtering && self.waiting.is_empty() && self.groups.is_empty() }
    pub(super) fn is_empty(&self) -> bool { self.waiting.is_empty() && self.groups.is_empty() }

    /// Só as sessões que `keep` aceita; grupo de projeto que fica vazio sai.
    pub(super) fn keep(&mut self, keep: impl Fn(&SessionInfo) -> bool) {
        self.waiting.retain(|s| keep(s));
        for group in &mut self.groups { group.sessions.retain(|s| keep(s)); group.seats.retain(|s| keep(s)); }
        self.groups.retain(|g| !g.seats.is_empty());
    }
}

/// `projectKey` do web: o cwd inteiro sem a barra final; sem cwd, uma chave que nunca é um caminho.
pub(super) fn project_key(cwd: Option<&str>) -> String {
    match cwd.filter(|c| !c.is_empty()) {
        Some(cwd) => { let trimmed = cwd.trim_end_matches('/'); if trimmed.is_empty() { "/".into() } else { trimmed.into() } }
        None => NO_CWD.into(),
    }
}

pub(super) fn project_label(cwd: Option<&str>) -> String {
    // `\` também separa: pasta de servidor Windows.
    cwd.map(crate::composer::basename).filter(|b| !b.is_empty() && !b.chars().all(|c| c == '/' || c == '\\'))
        .map(str::to_owned).unwrap_or_else(|| tr("sidebar_no_project"))
}

// ponytail: `localeCompare` sem tabela de colação — minúsculas com os acentos do português dobrados na letra-base, empate pelo
// texto cru. Outras escritas ordenam por ponto de código; uma tabela (icu_collator) resolveria se isso importar.
pub(super) fn text_key(text: &str) -> (String, String) { (sort_key(text), text.to_owned()) }

fn sort_key(text: &str) -> String {
    text.to_lowercase().chars().map(|c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ç' => 'c', 'ñ' => 'n', c => c,
    }).collect()
}

/// O texto do filtro já em minúsculas, vazio com a lista da máquina curta (`total` antes de filtrar): filtro escondido não
/// filtra, e o texto que ficou no campo não esconde ninguém.
pub(super) fn filter_query(total: usize, query: &str) -> String {
    if total > FILTER_FROM { query.trim().to_lowercase() } else { String::new() }
}

/// O filtro casa com nome, pasta e, agrupando por projeto, com o rótulo do projeto.
fn filter_matches(s: &SessionInfo, q: &str, by_project: bool) -> bool {
    q.is_empty() || s.name.to_lowercase().contains(q) || s.cwd.as_deref().unwrap_or("").to_lowercase().contains(q)
        || (by_project && project_label(s.cwd.as_deref()).to_lowercase().contains(q))
}

/// `lift`: quem espera resposta sai do lugar e vai para o topo ("Quem espera sobe para o topo").
pub(super) fn layout<'a>(sessions: &'a [SessionInfo], query: &str, by_project: bool, hidden: &HashSet<String>, rank: Option<&HashMap<String, usize>>, lift: bool) -> Layout<'a> {
    // As ocultas da lista vão para o grupo do fim, que junta as máquinas (`hidden_group`).
    let live: Vec<&SessionInfo> = sessions.iter().filter(|s| !hidden.contains(&s.name) && !s.hidden_from_list).collect();
    let total = live.len();
    let q = filter_query(total, query);
    let mut shown: Vec<&SessionInfo> = live.into_iter().filter(|s| filter_matches(s, &q, by_project)).collect();
    // Chave de ordem montada uma vez por sessão, não duas por comparação.
    // Na ordem manual, quem ainda não tem lugar vai para o fim, por nome.
    match rank {
        Some(rank) => shown.sort_by_cached_key(|s| (rank.get(&s.name).copied().unwrap_or(usize::MAX), text_key(&s.name))),
        None => shown.sort_by_cached_key(|s| text_key(&s.name)),
    }
    let mut groups: Vec<Group> = Vec::new();
    for s in &shown {
        let key = if by_project { project_key(s.cwd.as_deref()) } else { "*".into() };
        match groups.iter_mut().find(|g| g.key == key) {
            Some(g) => g.seats.push(s),
            None => groups.push(Group { label: if by_project { project_label(s.cwd.as_deref()) } else { tr("sessions") }, key, sessions: Vec::new(), seats: vec![s] }),
        }
    }
    for g in &mut groups { g.sessions = g.seats.iter().copied().filter(|s| !(lift && s.shown_state() == "awaiting_input")).collect(); }
    if by_project { groups.sort_by_cached_key(|g| text_key(&g.label)); }
    let waiting: Vec<&SessionInfo> = shown.into_iter().filter(|s| lift && s.shown_state() == "awaiting_input").collect();
    Layout { waiting, groups, by_project, manual: rank.is_some(), total, filtering: !q.is_empty() }
}

/// Chave do grupo "Ocultas" no `sidebar-collapsed.json`, com o sentido invertido: presente = aberto. Recolhido é o padrão.
pub(super) const HIDDEN_GROUP: &str = "sidebar:hidden-open";

/// Chip sob a busca (`listChips` do Expo): etiqueta de grupo (`tag:<rótulo em minúsculas>`) ou máquina (`machine:<chave>`).
#[derive(Clone)]
pub(super) struct ListChip { pub(super) id: String, pub(super) label: String, pub(super) color: Hsla, pub(super) icon: Option<IconName> }

pub(super) fn tag_chip_id(label: &str) -> String { format!("tag:{}", label.trim().to_lowercase()) }

pub(super) fn machine_chip_id(key: &str) -> String { format!("machine:{key}") }

/// As etiquetas dos grupos, uma por rótulo sem diferenciar maiúscula, em ordem de rótulo, com a chave da cor do grupo. O
/// rótulo já vem limpo (`grouping::filled_tag`).
pub(super) fn tag_chips<'a>(looks: impl IntoIterator<Item = &'a super::grouping::GroupLook>) -> Vec<(String, String, &'static str)> {
    let mut tagged: Vec<(String, &'static str)> = looks.into_iter()
        .filter_map(|look| Some((look.label()?.to_owned(), look.color))).collect();
    // As cores vêm de um mapa sem ordem: ordenar antes de juntar faz a grafia e a cor que ficam serem sempre as mesmas.
    tagged.sort_by_cached_key(|(label, color)| (text_key(label), *color));
    let mut out: Vec<(String, String, &'static str)> = Vec::new();
    for (label, color) in tagged {
        let id = tag_chip_id(&label);
        if !out.iter().any(|(known, ..)| *known == id) { out.push((id, label, color)); }
    }
    out
}

/// O chip que filtra, lido uma vez antes de passar pelas linhas: a chave da máquina ou o rótulo da etiqueta já normalizado.
#[derive(Clone, Copy)]
pub(super) enum ChipFilter<'a> { Machine(&'a str), Tag(&'a str), Unknown }

impl<'a> ChipFilter<'a> {
    pub(super) fn parse(chip: &'a str) -> Self {
        match (chip.strip_prefix("machine:"), chip.strip_prefix("tag:")) {
            (Some(key), _) => Self::Machine(key),
            (None, Some(label)) => Self::Tag(label),
            (None, None) => Self::Unknown,
        }
    }

    /// A linha fica com o chip: a máquina dela, ou a etiqueta do grupo dela.
    pub(super) fn keeps(self, server: &str, tag: Option<&str>) -> bool {
        match self {
            Self::Machine(key) => key == server,
            // A etiqueta da linha fora do modelo (máquina de convite) chega crua: normaliza como `tag_chip_id`.
            Self::Tag(label) => tag.is_some_and(|t| t.trim().to_lowercase() == label),
            Self::Unknown => false,
        }
    }
}

/// A linha fica com o chip (`ChipFilter::keeps`); sem chip, todas.
pub(super) fn chip_keeps(chip: Option<&str>, server: &str, tag: Option<&str>) -> bool {
    chip.is_none_or(|chip| ChipFilter::parse(chip).keeps(server, tag))
}

/// A etiqueta do grupo da linha, pelo modelo global; linha fora dele (máquina de convite) usa a própria.
fn row_tag<'a>(looks: &'a super::grouping::Looks, server: &str, s: &'a SessionInfo) -> Option<&'a str> {
    looks.by.get(&Target::new(server, &s.name)).and_then(|l| l.tag.as_ref()?.label.as_deref())
        .or_else(|| s.pair_gid.as_ref().and(s.pair_tag.as_ref())?.label.as_deref())
}

/// As máquinas da barra (`machine_lists`) com o chip aplicado: o de máquina deixa só ela; o de etiqueta, os grupos dela em todas.
pub(super) fn listed_machines<'a>(mut machines: Vec<MachineList<'a>>, chip: Option<&str>, looks: &Looks) -> Vec<MachineList<'a>> {
    let Some(filter) = chip.map(ChipFilter::parse) else { return machines };
    if let ChipFilter::Machine(key) = filter { machines.retain(|m| m.key == key); }
    for m in &mut machines {
        let key = m.key.clone();
        m.layout.keep(|s| filter.keeps(&key, row_tag(looks, &key, s)));
    }
    machines
}

/// A lista da barra com o chip aplicado (`Hangar::sidebar_lists`).
pub(super) struct SidebarLists<'a> {
    pub(super) frame: super::grouping::ListFrame,
    pub(super) chips: Vec<ListChip>,
    pub(super) chip: Option<String>,
    pub(super) machines: Vec<MachineList<'a>>,
    pub(super) hidden: Vec<(String, &'a SessionInfo)>,
}

/// O que o "Recolher todos" mexe: os blocos de grupo e, agrupando por projeto, os grupos de projeto. "Ocultas", as máquinas
/// e o trilho ficam como estão.
pub(super) fn collapse_all_keys(parts: &[Section], clustered: &[Vec<super::grouping::ListRow>], by_project: bool) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    let mut add = |key: &str| if !keys.iter().any(|k| k == key) { keys.push(key.to_owned()); };
    for (part, rows) in parts.iter().zip(clustered) {
        if let (true, false, Head::Group(_, group)) = (by_project, rows.is_empty(), &part.head) { add(&group.key); }
        for row in rows { if let super::grouping::ListRow::Header { key, .. } = row { add(key); } }
    }
    keys
}

/// O "Recolher todos" recolhe quando algum bloco à vista está aberto; com todos fechados, abre. Bloco que mora em máquina ou
/// projeto recolhido não está à vista e não conta.
pub(super) fn collapse_all_collapses(machines: &[MachineList], parts: &[Section], clustered: &[Vec<super::grouping::ListRow>], by_project: bool,
    collapsed: impl Fn(&str) -> bool) -> bool {
    // A mesma passada da barra: máquina recolhida esconde as seções seguintes até a próxima máquina ou o topo.
    let mut hidden = false;
    for (part, rows) in parts.iter().zip(clustered) {
        match &part.head {
            Head::Top(_) => hidden = false,
            Head::Machine(i) => hidden = collapsed(&format!("server:{}", machines[*i].key)),
            Head::Group(_, group) if by_project && !hidden && !rows.is_empty() => {
                if !collapsed(&group.key) { return true; }
                continue;
            }
            _ => {}
        }
        if !hidden && rows.iter().any(|row| matches!(row, super::grouping::ListRow::Header { key, .. } if !collapsed(key))) { return true; }
    }
    false
}

/// O menu da sessão leva "Etiqueta do grupo…" para membro de grupo que a pessoa edita: nem `orq`, nem de convite, nem só
/// leitura ou de fora.
pub(super) fn group_tag_offered(session: &SessionInfo, invite: bool, orq_group: bool) -> bool {
    session.pair_gid.as_deref().is_some_and(|gid| !gid.is_empty()) && !invite && !orq_group && !session.orq() && !session.read_only()
        && session.outside.is_none()
}

/// Recolhe (`collapse`) ou abre todas as `keys`; as outras chaves do arquivo ficam como estão.
pub(super) fn set_all_collapsed(collapsed: &mut HashSet<String>, keys: &[String], collapse: bool) {
    for key in keys { if collapse { collapsed.insert(key.clone()); } else { collapsed.remove(key); } }
}

const REVEAL_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

/// As ocultas de todas as máquinas, por nome; sendo fechadas (`closing`) ficam de fora como no resto da barra. Cada lista leva
/// o filtro da máquina dela (`filter_query`), o mesmo que `layout` aplica às visíveis.
pub(super) fn hidden_group<'k, 'a>(lists: &[(&'k str, &'a [SessionInfo], &str)], closing: &HashSet<Target>, by_project: bool) -> Vec<(&'k str, &'a SessionInfo)> {
    let mut out: Vec<(&str, &SessionInfo)> = lists.iter().flat_map(|&(key, sessions, q)| sessions.iter()
        .filter(move |s| s.hidden_from_list && !closing.contains(&Target::new(key, &s.name)) && filter_matches(s, q, by_project))
        .map(move |s| (key, s))).collect();
    out.sort_by_cached_key(|(_, s)| text_key(&s.name));
    out
}

/// Abas e bandeja: a oculta só fica enquanto é a aberta, e sai quando a pessoa troca de sessão.
pub(super) fn listed_on(session: &SessionInfo, target: &Target, open: Option<&Target>) -> bool {
    !session.hidden_from_list || open == Some(target)
}

/// Uma máquina da barra no agrupar por máquina: a entrada da conexão (ausente num servidor só sem lista salva), a chave, a
/// chave da lista de fora (`None` na ativa) e a lista dela já filtrada.
pub(super) struct MachineList<'a> {
    pub(super) entry: Option<&'a servers::ServerEntry>,
    pub(super) key: String,
    pub(super) remote: Option<String>,
    pub(super) layout: Layout<'a>,
}

/// A lista de uma máquina repartida como no app do celular: "Aguardando você", "Trabalhando" e o resto, que fica no bloco
/// da máquina. Trabalhando é o mesmo da linha: no limite de uso a sessão não está trabalhando.
pub(super) struct MachineSplit<'a> {
    pub(super) waiting: Vec<&'a SessionInfo>,
    pub(super) working: Vec<&'a SessionInfo>,
    pub(super) rest: Vec<&'a SessionInfo>,
}

impl<'a> MachineSplit<'a> {
    /// Um pedaço como `Layout` de um grupo só, para reaproveitar quem anda e desenha as linhas.
    pub(super) fn only(&self, list: &[&'a SessionInfo]) -> Layout<'a> {
        let groups = if list.is_empty() { Vec::new() } else { vec![Group { key: "*".into(), label: String::new(), sessions: list.to_vec(), seats: list.to_vec() }] };
        Layout { waiting: Vec::new(), groups, by_project: false, manual: false, total: list.len(), filtering: false }
    }
}

pub(super) fn working(s: &SessionInfo) -> bool { s.state == "working" && s.limited != Some(true) }

pub(super) fn machine_split<'a>(layout: &Layout<'a>) -> MachineSplit<'a> {
    let (working, rest) = layout.groups.iter().flat_map(|g| g.sessions.iter().copied()).partition(|s| !layout.manual && working(s));
    MachineSplit { waiting: layout.waiting.clone(), working, rest }
}

/// O que encabeça uma seção da barra; o número é o índice em `machines`. Agrupando por projeto, cada seção é da última
/// `Machine` antes dela (ou da única máquina); sem agrupar, com mais de uma máquina, as seções juntam todas.
pub(super) enum Head<'b> {
    /// "Aguardando você" ou "Trabalhando" de todas as máquinas (agrupar por máquina).
    Top(&'static str),
    /// O bloco da máquina: no agrupar por máquina, com as linhas dela; nos outros modos vazio, e as seções seguintes são dela.
    Machine(usize),
    /// "Esperando você" de todas as máquinas.
    Waiting,
    /// Grupo de projeto, ou "Sessões", de uma máquina.
    Group(usize, &'b Group<'b>),
    /// "Sessões" de todas as máquinas, sem agrupar.
    Sessions,
}

/// `seats`: `rows` mais o lugar de quem subiu (`Group::seats`).
pub(super) struct Section<'b> { pub(super) head: Head<'b>, pub(super) rows: Vec<super::grouping::Row<'b>>, seats: Vec<super::grouping::Row<'b>> }

impl<'b> Section<'b> {
    fn new(head: Head<'b>, rows: Vec<super::grouping::Row<'b>>) -> Self { Self { head, seats: rows.clone(), rows } }
}

/// As seções com os grupos juntados; `lift` como em `layout`.
pub(super) fn clustered<'b>(parts: &[Section<'b>], ids: &HashMap<String, String>, lift: bool) -> Vec<Vec<super::grouping::ListRow<'b>>> {
    super::grouping::cluster_lifted(&parts.iter().map(|p| p.seats.clone()).collect::<Vec<_>>(), ids, lift)
}

/// O que o cabeçalho de uma máquina mostra dela: o id da cor, o nome e se é de convite. Sem entrada salva (servidor só), o
/// nome da conexão (`host`).
pub(super) fn machine_head(m: &MachineList, host: &str) -> (String, String, bool) {
    m.entry.map_or_else(|| (m.key.clone(), host.to_owned(), false), |e| (e.id.clone(), e.label.clone(), e.invite))
}

/// Sem agrupar não há cabeçalho de máquina: a falha que ele mostraria (`error_of`) vira uma linha no topo da lista, uma por
/// máquina com falha, na ordem das máquinas, com o id da cor, o nome e o texto.
pub(super) fn machine_error_rows(machines: &[MachineList], host: &str, error_of: impl Fn(&MachineList) -> Option<String>) -> Vec<(String, String, String)> {
    machines.iter().filter_map(|m| { let error = error_of(m)?; let (id, label, _) = machine_head(m, host); Some((id, label, error)) }).collect()
}

/// As seções da barra na ordem da tela, com as linhas antes de juntar os grupos (`grouping::cluster`). `ranks`: as
/// posições da ordem manual (`order_ranks`), que só a lista sem agrupar de várias máquinas lê para juntar as máquinas.
pub(super) fn sections<'b>(machines: &'b [MachineList<'_>], by_machine: bool, multi: bool, ranks: Option<&HashMap<Target, usize>>) -> Vec<Section<'b>> {
    let rows = |i: usize, list: &[&'b SessionInfo]| -> Vec<super::grouping::Row<'b>> {
        let m = &machines[i];
        list.iter().map(|session| super::grouping::Row { server: &m.key, session, invite: m.entry.is_some_and(|e| e.invite) }).collect()
    };
    let mut out = Vec::new();
    if by_machine {
        let split: Vec<MachineSplit> = machines.iter().map(|m| machine_split(&m.layout)).collect();
        out.push(Section::new(Head::Top("waiting"), split.iter().enumerate().flat_map(|(i, p)| rows(i, &p.waiting)).collect()));
        out.push(Section::new(Head::Top("working"), split.iter().enumerate().flat_map(|(i, p)| rows(i, &p.working)).collect()));
        out.extend(split.iter().enumerate().map(|(i, p)| {
            let seats: Vec<&SessionInfo> = machines[i].layout.groups.iter().flat_map(|g| g.seats.iter().copied())
                .filter(|s| !p.working.iter().any(|w| std::ptr::eq(*w, *s))).collect();
            Section { head: Head::Machine(i), rows: rows(i, &p.rest), seats: rows(i, &seats) }
        }));
        return out;
    }
    if multi && !machines.iter().any(|m| m.layout.by_project) {
        // Sem agrupar, as máquinas viram uma lista só, na ordem que uma máquina sozinha teria; o empate de nome fica na
        // ordem das máquinas.
        let row = |(i, session): (usize, &'b SessionInfo)| super::grouping::Row { server: &machines[i].key, session, invite: machines[i].entry.is_some_and(|e| e.invite) };
        let mut waiting: Vec<(usize, &'b SessionInfo)> = machines.iter().enumerate().flat_map(|(i, m)| m.layout.waiting.iter().map(move |s| (i, *s))).collect();
        let mut seats: Vec<(usize, &'b SessionInfo)> = machines.iter().enumerate()
            .flat_map(|(i, m)| m.layout.groups.iter().flat_map(|g| &g.seats).map(move |s| (i, *s))).collect();
        seats.sort_by_cached_key(|(i, s)| (ranks.map_or(0, |r| r.get(&Target::new(&machines[*i].key, &s.name)).copied().unwrap_or(usize::MAX)), text_key(&s.name)));
        let up = |s: &SessionInfo| waiting.iter().any(|(_, w)| std::ptr::eq(*w, s));
        let rows = seats.iter().copied().filter(|(_, s)| !up(s)).map(row).collect();
        waiting.sort_by_cached_key(|(_, s)| text_key(&s.name));
        out.push(Section::new(Head::Waiting, waiting.into_iter().map(row).collect()));
        out.push(Section { head: Head::Sessions, rows, seats: seats.into_iter().map(row).collect() });
        return out;
    }
    // Acima das máquinas: quem espera aparece mesmo com o bloco da máquina recolhido.
    out.push(Section::new(Head::Waiting, machines.iter().enumerate().flat_map(|(i, m)| rows(i, &m.layout.waiting)).collect()));
    for (i, m) in machines.iter().enumerate() {
        if multi { out.push(Section::new(Head::Machine(i), Vec::new())); }
        out.extend(m.layout.groups.iter().map(|g| Section { head: Head::Group(i, g), rows: rows(i, &g.sessions), seats: rows(i, &g.seats) }));
    }
    out
}

/// Quantas sessões cada seção mostra depois de juntar os grupos; a da máquina soma as seções dela até a próxima máquina.
pub(super) fn section_counts(parts: &[Section], clustered: &[Vec<super::grouping::ListRow>]) -> Vec<usize> {
    let own: Vec<usize> = clustered.iter().map(|rows| rows.iter().filter(|r| matches!(r, super::grouping::ListRow::Session { .. })).count()).collect();
    parts.iter().enumerate().map(|(i, part)| match part.head {
        Head::Machine(_) => own[i] + (i + 1..parts.len()).take_while(|&j| !matches!(parts[j].head, Head::Machine(_) | Head::Top(_))).map(|j| own[j]).sum::<usize>(),
        _ => own[i],
    }).collect()
}

fn collapsed_path() -> Option<PathBuf> {
    Some(crate::appearance::dir()?.join("sidebar-collapsed.json"))
}

fn group_leads_path() -> Option<PathBuf> {
    Some(crate::appearance::dir()?.join("group-leads.json"))
}

static COLLAPSED_WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
static LEADS_WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

impl Hangar {
    pub(super) fn sidebar_tell(&self) -> Tell { Tell(self.tx.clone(), self.connection) }

    pub(super) fn by_project() -> bool { appearance::get().sidebar_group == appearance::SidebarGroup::Project }

    pub(super) fn by_machine() -> bool { appearance::get().sidebar_group == appearance::SidebarGroup::Machine }

    /// Cada máquina com uma seção na barra e a lista dela como a barra a mostra, na ordem escolhida (`ordered_servers`); com
    /// um servidor só, a ativa.
    pub(super) fn machine_lists(&self, cx: &App) -> Vec<MachineList<'_>> {
        let active = self.active_key();
        let entry_of = |key: &str| self.servers.iter().find(|s| servers::norm(&s.address) == key);
        if !self.multi_server() {
            return vec![MachineList { entry: entry_of(&active), key: active, remote: None, layout: self.sidebar_layout(cx) }];
        }
        self.ordered_servers().into_iter().filter(|s| servers::has_section(s)).filter_map(|entry| {
            let key = servers::norm(&entry.address);
            if key == active { return Some(MachineList { entry: Some(entry), key, remote: None, layout: self.sidebar_layout(cx) }); }
            let list = self.remote.get(&key)?;
            Some(MachineList { entry: Some(entry), layout: self.remote_layout(&key, &list.sessions, cx), remote: Some(key.clone()), key })
        }).collect()
    }

    /// "Quem espera sobe para o topo" na navegação ativa.
    pub(super) fn lifts_waiting() -> bool {
        super::grouping::list_options(appearance::get().navigation, &crate::row_layout::shared()).1.waiting_on_top
    }

    /// A falha que o cabeçalho da máquina mostra: a da lista dela, se é de fora; na ativa, o convite encerrado ou a falha da
    /// lista, e só com várias máquinas (num servidor só ela já aparece embaixo da lista).
    pub(super) fn machine_head_error(&self, m: &MachineList, multi: bool) -> Option<String> {
        match &m.remote {
            Some(key) => self.remote.get(key).and_then(|l| l.error.clone()),
            None if multi => self.invite_ended.contains(&m.key).then(|| tr_shared("convite_encerrado", &[])).or(self.list_error.clone()),
            None => None,
        }
    }

    /// Os chips da barra com "Chips de filtro" (`options`, já as da navegação): as etiquetas dos grupos e, com mais de uma
    /// máquina com sessões, as máquinas. `machines` é a lista da barra sem chip, a deste desenho.
    pub(super) fn list_chips(&self, options: RowOptions, looks: &Looks, machines: &[MachineList]) -> Vec<ListChip> {
        if !options.filter_chips { return Vec::new(); }
        let mut chips: Vec<ListChip> = looks.tag_chips.iter()
            .map(|(id, label, color)| ListChip { id: id.clone(), label: label.clone(), color: theme::tag_color(color).unwrap_or_else(theme::accent), icon: None })
            .collect();
        let keys: Vec<&str> = machines.iter().filter(|m| m.layout.total > 0).map(|m| m.key.as_str()).collect();
        if keys.len() > 1 {
            chips.extend(keys.into_iter().map(|key| {
                let tag = self.machine_tag_of(key);
                ListChip { id: machine_chip_id(key), label: tag.name, color: tag.color.unwrap_or_else(theme::muted), icon: Some(tag.icon) }
            }));
        }
        chips
    }

    /// O que a barra cheia e o Ctrl+↓/↑ leem da lista, uma vez por desenho: o visual dos grupos e as opções (`frame`), as
    /// chips, a que filtra, as máquinas e as ocultas com ela aplicada.
    pub(super) fn sidebar_lists(&self, cx: &App) -> SidebarLists<'_> {
        let frame = self.nav_list_frame(cx);
        let options = frame.options;
        let all = self.machine_lists(cx);
        let chips = self.list_chips(options, &frame.looks, &all);
        let chip = self.active_chip(&chips);
        let machines = listed_machines(all, chip.as_deref(), &frame.looks);
        let hidden = self.listed_hidden(chip.as_deref(), &frame.looks, cx);
        SidebarLists { frame, chips, chip, machines, hidden }
    }

    /// O chip que filtra agora: o escolhido, enquanto ele ainda está entre os chips. O trilho não mostra chips e não filtra.
    pub(super) fn active_chip(&self, chips: &[ListChip]) -> Option<String> {
        if self.rail() { return None; }
        self.sidebar.chip.clone().filter(|id| chips.iter().any(|c| c.id == *id))
    }

    /// O grupo "Ocultas" com o chip aplicado.
    pub(super) fn listed_hidden(&self, chip: Option<&str>, looks: &Looks, cx: &App) -> Vec<(String, &SessionInfo)> {
        let mut rows = self.hidden_sessions(cx);
        if let Some(filter) = chip.map(ChipFilter::parse) { rows.retain(|(key, s)| filter.keeps(key, row_tag(looks, key, s))); }
        rows
    }

    pub(super) fn toggle_chip(&mut self, id: String, cx: &mut Context<Self>) {
        self.sidebar.chip = if self.sidebar.chip.as_deref() == Some(id.as_str()) { None } else { Some(id) };
        self.notify_areas(panes::AreaSet::NAV, cx);
    }

    /// "Recolher todos" (`collapse`) ou "Abrir todos": só as `keys` de `collapse_all_keys`.
    pub(super) fn collapse_all(&mut self, keys: Vec<String>, collapse: bool, cx: &mut Context<Self>) {
        set_all_collapsed(&mut self.sidebar.collapsed, &keys, collapse);
        self.sidebar.collapse_gen += 1;
        self.persist(collapsed_path(), self.sidebar.collapse_gen, &COLLAPSED_WRITTEN, self.sidebar.collapsed.clone(), "sidebar_collapse_not_saved");
        self.notify_areas(panes::AreaSet::NAV, cx);
    }

    pub(super) fn sidebar_layout(&self, cx: &App) -> Layout<'_> {
        let key = self.active_key();
        layout(&self.sessions, &self.sidebar.filter.read(cx).value(), Self::by_project(), &self.sidebar.hidden_on(&key), self.machine_ranks(&key).as_ref(), Self::lifts_waiting())
    }

    /// A lista de outra máquina como a barra a mostra: grupos de projeto com a chave dela, para recolher um não recolher o
    /// de mesmo caminho na outra.
    pub(super) fn remote_layout<'a>(&self, key: &str, sessions: &'a [SessionInfo], cx: &App) -> Layout<'a> {
        // A sessão de fora já aparece dentro do grupo; na seção do convite da mesma máquina ela sairia duas vezes.
        let mut hidden = self.sidebar.hidden_on(key);
        hidden.extend(self.outside_names_on(key).into_iter().flatten().cloned());
        let mut l = layout(sessions, &self.sidebar.filter.read(cx).value(), Self::by_project(), &hidden, self.machine_ranks(key).as_ref(), Self::lifts_waiting());
        for group in &mut l.groups { group.key = format!("{key}::{}", group.key); }
        l
    }

    /// O grupo "Ocultas" do fim da barra: as máquinas com seção, como `machine_lists`, com o filtro que a lista de cada uma usa.
    pub(super) fn hidden_sessions(&self, cx: &App) -> Vec<(String, &SessionInfo)> {
        let keys: Vec<String> = if self.multi_server() {
            self.ordered_servers().into_iter().filter(|s| servers::has_section(s)).map(|s| servers::norm(&s.address)).collect()
        } else { vec![self.active_key()] };
        let query = self.sidebar.filter.read(cx).value();
        let queries: Vec<String> = keys.iter().map(|key| {
            let total = if self.is_active_key(key) { self.sidebar_layout(cx).total } else { self.remote_layout(key, self.sessions_of(key), cx).total };
            filter_query(total, &query)
        }).collect();
        let lists: Vec<(&str, &[SessionInfo], &str)> = keys.iter().zip(&queries).map(|(key, q)| (key.as_str(), self.sessions_of(key), q.as_str())).collect();
        hidden_group(&lists, &self.sidebar.deleting, Self::by_project()).into_iter().map(|(key, s)| (key.to_owned(), s)).collect()
    }

    /// A lupa do modo Conversas: abre o filtro com o foco nele; fechar limpa o que foi digitado.
    pub(super) fn toggle_list_search(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.search_open = open;
        self.sidebar.filter.update(cx, |input, cx| if open { input.focus(window, cx) } else { input.set_value("", window, cx) });
        self.notify_areas(panes::AreaSet::NAV, cx);
    }

    pub(super) fn hidden_open(&self) -> bool { self.sidebar.is_collapsed(HIDDEN_GROUP) }

    /// O "N" do "Ver sessões ocultas": o que o grupo "Ocultas" mostra onde o botão leva (a barra, ou a bandeja com abas).
    pub(super) fn hidden_count(&self, cx: &App) -> usize {
        if appearance::get().navigation.tabs() { self.tray_counts().1 } else { self.hidden_sessions(cx).len() }
    }

    /// "Ver sessões ocultas": fecha as Configurações e mostra a barra cheia com o grupo aberto.
    pub(super) fn show_hidden_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        // Custos, worktrees e o arquivo expandido tomam o lugar da barra e escondem a bandeja.
        self.close_costs(window, cx);
        self.close_worktrees(window, cx);
        self.close_reviews(window, cx);
        self.close_night(window, cx);
        self.close_mission(window, cx);
        self.restore_files();
        // Com abas não há barra; as ocultas moram no fim de cada coluna da bandeja das máquinas.
        if appearance::get().navigation.tabs() { self.open_machines_tray(window, cx); }
        else if self.rail() { self.toggle_rail(cx); }
        if !self.hidden_open() { self.toggle_group(HIDDEN_GROUP.into(), cx); }
    }

    /// A sessão da linha, lida da lista viva da máquina dela.
    pub(super) fn target_session(&self, target: &Target) -> Option<&SessionInfo> {
        self.sessions_of(&target.server).iter().find(|s| s.name == target.name)
    }

    /// A aberta, com a máquina dela.
    pub(super) fn selected_target(&self) -> Option<Target> {
        self.selected.as_ref().map(|s| Target::new(&self.open_server(), &s.name))
    }

    /// Linha de um convite: parar de acompanhar no lugar de fechar, e só o que é da própria sessão.
    pub(super) fn invite_target(&self, target: &Target) -> bool { self.server_entry(&target.server).is_some_and(|s| s.invite) }

    /// Foco da linha: da ativa é o da aba; das outras máquinas, o da própria linha.
    pub(super) fn row_focus(&self, target: &Target) -> Option<&FocusHandle> {
        if self.is_active_key(&target.server) { self.tab_focus.get(&target.name) } else { self.sidebar.remote_focus.get(target) }
    }

    /// Abre a sessão da linha na máquina dela, sem trocar o servidor ativo. `None`: fora da lista ou sem conexão (já avisada).
    pub(super) fn select_target(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) -> Option<SessionInfo> {
        let session = self.target_session(target)?.clone();
        self.select_on(&target.server, session.clone(), window, cx).then_some(session)
    }

    /// O clique na linha: abre e leva o foco ao compositor.
    pub(super) fn open_target(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_hover();
        if let Some(session) = self.select_target(target, window, cx) { self.focus_composer_for(&session, window, cx); }
    }

    /// Ordem em que o Ctrl+↓/↑ anda: a das linhas à vista na barra (pula filtrada e recolhida), ou a das abas.
    pub(super) fn visible_order(&self, cx: &App) -> Vec<Target> {
        let active = self.active_key();
        if appearance::get().navigation.tabs() {
            return self.tab_targets();
        }
        // Na ordem da barra e dos blocos de grupo, sem máquina, projeto ou bloco recolhido.
        use super::grouping::ListRow;
        self.group_key_stale();
        let SidebarLists { machines, hidden: hidden_rows, .. } = self.sidebar_lists(cx);
        let parts = sections(&machines, Self::by_machine(), self.multi_server(), self.order_ranks().as_ref());
        let clustered = clustered(&parts, &self.identities(), Self::lifts_waiting());
        let mut order = Vec::new();
        let mut hidden = false;
        for (part, list) in parts.iter().zip(&clustered) {
            match part.head {
                Head::Top(_) => hidden = false,
                Head::Machine(m) => hidden = self.sidebar.is_collapsed(&format!("server:{}", machines[m].key)),
                Head::Group(m, g) if machines[m].layout.by_project && self.sidebar.is_collapsed(&g.key) => continue,
                _ => {}
            }
            if hidden { continue; }
            for row in list {
                match row {
                    ListRow::Session { block: Some(b), .. } | ListRow::External { block: b, .. } if self.sidebar.is_collapsed(b) => {}
                    ListRow::Session { row, .. } => order.push(Target::new(row.server, &row.session.name)),
                    ListRow::External { gid, own, pair, .. } => order.extend(self.outside_row(gid, pair, (*own != active).then_some(*own))
                        .map(|(s, at)| Target::new(&at.unwrap_or_else(|| active.clone()), &s.name))),
                    ListRow::Header { .. } => {}
                }
            }
        }
        // O trilho não desenha o grupo "Ocultas": o teclado não anda por linha invisível.
        if self.hidden_open() && !self.rail() { order.extend(hidden_rows.into_iter().map(|(key, s)| Target::new(&key, &s.name))); }
        order
    }

    /// Atalhos que agem na sessão aberta ficam parados com diálogo, Configurações ou nome em edição. Com o nome em edição a
    /// tecla é do campo: trocar ou fechar a sessão deixaria o campo aberto numa linha que não é a aberta.
    pub(super) fn session_keys_blocked(&self, window: &mut Window, cx: &mut App) -> bool {
        window.has_active_dialog(cx) || self.connection_dialog || (self.settings.is_some() && !self.settings_live())
            || self.sidebar.editing.is_some()
    }

    pub(super) fn step_session(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_keys_blocked(window, cx) { return; }
        let tabs = appearance::get().navigation.tabs();
        let order = if tabs { self.tab_stops() } else { self.visible_order(cx) };
        if order.is_empty() { return; }
        let current = self.selected_target().map(|t| if tabs { self.tab_stop_of(&t) } else { t })
            .and_then(|t| order.iter().position(|o| *o == t));
        let Some(next) = wrap_step(current, order.len(), step) else { return };
        self.select_target(&order[next], window, cx);
    }

    /// O "Fechar" do menu da linha: no convite, parar de acompanhar (nunca o servidor ativo); senão, a confirmação.
    fn close_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.invite_target(&target) { self.stop_following(&target.server, window, cx) } else { self.confirm_delete(target, window, cx) }
    }

    /// Ctrl+W: o "Fechar" do menu para a sessão aberta.
    pub(super) fn close_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_keys_blocked(window, cx) { return; }
        let Some(target) = self.selected_target() else { return };
        // Orquestrador e sessão de fora não têm "Fechar" no menu.
        if self.outside_of(&target).is_some() || self.target_session(&target).is_none_or(|s| s.orq() || s.read_only()) { return; }
        self.close_target(target, window, cx);
    }

    /// F2: o mesmo Renomear do menu da linha, na sessão aberta.
    pub(super) fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_keys_blocked(window, cx) { return; }
        let Some(target) = self.selected_target() else { return };
        self.start_session_rename(target, window, cx);
    }

    pub(super) fn set_group(&mut self, group: appearance::SidebarGroup, cx: &mut Context<Self>) {
        self.apply_appearance(appearance::Appearance { sidebar_group: group, ..appearance::get() }, true, cx);
    }

    pub(super) fn toggle_group(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.sidebar.collapsed.remove(&key) { self.sidebar.collapsed.insert(key); }
        self.sidebar.collapse_gen += 1;
        self.persist(collapsed_path(), self.sidebar.collapse_gen, &COLLAPSED_WRITTEN, self.sidebar.collapsed.clone(), "sidebar_collapse_not_saved");
        self.notify_areas(panes::AreaSet::NAV, cx);
    }

    /// `Some` torna `lead` a principal do grupo `key`; `None` volta à escolha automática.
    pub(super) fn set_group_lead(&mut self, key: String, lead: Option<Target>, cx: &mut Context<Self>) {
        match lead { Some(lead) => { self.sidebar.group_leads.insert(key, lead); } None => { self.sidebar.group_leads.remove(&key); } }
        self.sidebar.leads_gen += 1;
        self.persist(group_leads_path(), self.sidebar.leads_gen, &LEADS_WRITTEN, self.sidebar.group_leads.clone(), "sidebar_group_lead_not_saved");
        self.notify_areas(panes::AreaSet::NAV, cx);
    }

    /// Disco fora da thread da janela; a falha aparece (na próxima abertura a escolha voltaria sem explicação).
    pub(super) fn persist<T: serde::Serialize + Send + 'static>(&self, path: Option<PathBuf>, generation: u64, written: &'static std::sync::Mutex<u64>, saved: T,
        failure: &'static str) {
        let tell = self.sidebar_tell();
        self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || save_json(path, generation, written, &saved))
                .await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
            if let Err(error) = result { tell.send(SidebarReply::NotSaved(failure, error)).await; }
        });
    }

    /// Uma lista nova chegou (a ativa ou a de outra máquina): fechadas que saíram dela deixam de ser escondidas; renomeada
    /// aberta é reaberta pelo nome novo.
    pub(super) fn sidebar_sessions_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let alive = |this: &Self, t: &Target| this.target_session(t)
            .is_some_and(|s| !this.sidebar.dismissing.contains(t) || fallen(s));
        let deleting = std::mem::take(&mut self.sidebar.deleting);
        self.sidebar.deleting = deleting.into_iter().filter(|t| alive(self, t)).collect();
        let deleting = &self.sidebar.deleting;
        self.sidebar.dismissing.retain(|t| deleting.contains(t));
        // Cada linha das outras máquinas guarda o próprio foco pela vida da sessão, como as da ativa.
        let rows: HashSet<Target> = self.remote.iter()
            .flat_map(|(key, list)| list.sessions.iter().map(move |s| Target::new(key, &s.name))).collect();
        let removed_focus = self.sidebar.remote_focus.iter().any(|(target, focus)| !rows.contains(target) && focus.is_focused(window));
        self.sidebar.remote_focus.retain(|t, _| rows.contains(t));
        for t in rows { self.sidebar.remote_focus.entry(t).or_insert_with(|| cx.focus_handle().tab_stop(true)); }
        if removed_focus && appearance::get().navigation.tabs() {
            let targets = self.tab_stops();
            let next = self.selected_target().and_then(|selected| { let stop = self.tab_stop_of(&selected); targets.iter().position(|t| t == &stop) })
                .or_else(|| (!targets.is_empty()).then_some(0));
            if let Some(index) = next && let Some(focus) = self.row_focus(&targets[index]) {
                focus.focus(window, cx);
                self.scroll_target_tab(&targets[index]);
            } else { self.root_focus.focus(window, cx); }
        }
        self.ensure_identities();
        self.refresh_group_ask();
        self.refresh_group_sheet(window, cx);
        self.external_pairs_changed(window, cx);
        if self.sidebar.hover.as_ref().is_some_and(|t| !alive(self, t)) { self.clear_hover(); }
        // Só se o foco ainda está onde o renomear o deixou: gesto novo nesse meio-tempo vence.
        if let Some(new) = self.sidebar.focus_tab.clone().filter(|t| alive(self, t)) {
            self.sidebar.focus_tab = None;
            if self.root_focus.is_focused(window) && let Some(focus) = self.row_focus(&new).cloned() { focus.focus(window, cx); }
        }
        // Só deixa de seguir depois de abrir: sem conexão, a próxima lista tenta de novo. A aberta ainda com o nome antigo
        // não é outra escolha da pessoa: esta lista pode chegar antes da que fecha a conversa pelo sumiço do nome antigo.
        if let Some((old, new)) = self.sidebar.follow.clone().filter(|(_, new)| alive(self, new)) {
            match self.selected_target() {
                Some(open) if open != old => self.sidebar.follow = None,
                // O nome antigo ainda na lista junto do novo é outra sessão com aquele nome, ou a que a pessoa está fechando.
                _ if self.target_session(&old).is_some() => self.sidebar.follow = None,
                _ => {
                    if self.select_target(&new, window, cx).is_some() {
                        self.sidebar.follow = None;
                        self.error = None;
                    }
                }
            }
        }
    }

    /// A sessão aberta sumiu da lista: se está sendo renomeada, a resposta do renomear decide; não é "sessão encerrada".
    pub(super) fn lost_while_renaming(&mut self, target: &Target) -> bool {
        let renaming = self.sidebar.renaming.contains(target);
        if renaming { self.sidebar.lost = Some(target.clone()); }
        renaming
    }

    pub(super) fn row_hover(&mut self, target: Target, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.sidebar.hover.as_ref() == Some(&target) { self.clear_hover(); self.redraw(panes::Area::Nav, cx); }
            self.sidebar.press_seq += 1;
            return;
        }
        self.maybe_prefetch_hover(&target);
        self.sidebar.hover = Some(target);
        // Só as linhas da lista leem `hover`: basta a área dela.
        self.redraw(panes::Area::Nav, cx);
    }

    pub(super) fn clear_hover(&mut self) { self.sidebar.hover = None; }

    // ── Pressionar para renomear ──

    pub(super) fn row_press(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.press_seq += 1;
        self.sidebar.long_pressed = false;
        let seq = self.sidebar.press_seq;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PRESS).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.sidebar.press_seq != seq { return; }
                this.sidebar.long_pressed = true;
                this.start_session_rename(target, window, cx);
            });
        }).detach();
    }

    pub(super) fn row_release(&mut self) { self.sidebar.press_seq += 1; }

    /// O clique que termina um pressionar longo não abre a sessão.
    pub(super) fn take_long_press(&mut self) -> bool { std::mem::take(&mut self.sidebar.long_pressed) }

    // ── Menu ──

    /// Abrir o menu lê o silenciar daquela sessão; resposta de um menu anterior é descartada pelo número.
    pub(super) fn start_menu(&mut self, target: Target, cx: &mut Context<Self>) {
        self.tour_event(crate::tour::TourEvent::MenuOpened, cx);
        self.clear_hover();
        self.sidebar.press_seq += 1;
        self.sidebar.menu_seq += 1;
        let seq = self.sidebar.menu_seq;
        // Branches só onde o menu mostra o git (pasta num repositório); como o silenciar, lidas a cada abertura do menu.
        // A sessão da outra pessoa num par não tem esses itens: o servidor dela recusaria as leituras.
        let read_only = self.target_session(&target).is_some_and(SessionInfo::read_only);
        let git = !read_only && self.target_session(&target).is_some_and(has_git);
        // Convite não tem Silenciar: as preferências de aviso são do servidor inteiro, fora do convite (web: `if (invite) return`).
        let mute = !read_only && !self.invite_target(&target);
        let session = self.target_session(&target).cloned();
        let moves = mute && session.as_ref().is_some_and(|s| s.provider == "claude"
            && (s.conta.as_deref().is_some_and(|c| c.starts_with("claude:")) || s.uses_engine_account()
                || s.engine.as_deref().is_some_and(|engine| !engine.is_empty())));
        let Some(api) = self.machine_api(&target.server) else {
            let failed = self.machine_error(&target.server);
            self.sidebar.menu = Some(MenuRead { target, seq, mute: Mute::Failed(failed.clone()), branches: git.then_some(Branches::Failed(failed.clone())),
                accounts: moves.then_some(Accounts::Failed(failed)) });
            return;
        };
        self.sidebar.menu = Some(MenuRead { target: target.clone(), seq, mute: Mute::Loading, branches: git.then_some(Branches::Loading),
            accounts: moves.then_some(Accounts::Loading) });
        if moves && let Some(session) = session {
            let (api, tell) = (api.clone(), self.sidebar_tell());
            self.runtime.spawn(async move { tell.send(SidebarReply::AccountsRead(seq, read_account_targets(&api, &session).await)).await; });
        }
        if git {
            let (api, tell, name) = (api.clone(), self.sidebar_tell(), target.name.clone());
            self.runtime.spawn(async move { tell.send(SidebarReply::BranchRead(seq, api.read(&name, &["branches"], &[], 30).await)).await; });
        }
        if mute {
            let tell = self.sidebar_tell();
            self.runtime.spawn(async move { tell.send(SidebarReply::MuteRead(seq, api.server_read(&["push", "settings"], &[], 15).await)).await; });
        }
        cx.notify();
    }

    pub(super) fn button_menu(&mut self, target: Target, open: bool, cx: &mut Context<Self>) {
        if open { self.start_menu(target.clone(), cx); self.sidebar.button_menu = Some(target); }
        else if self.sidebar.button_menu.as_ref() == Some(&target) { self.sidebar.button_menu = None; cx.notify(); }
    }

    pub(super) fn start_session_rename(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.start_session_rename_with(target, None, window, cx);
    }

    /// Renomear começando de `value` (a sugestão de nome que a pessoa quer mudar), sempre no diálogo.
    pub(super) fn start_session_rename_with(&mut self, target: Target, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.target_session(&target).is_some_and(|s| !s.orq()) { return; }
        // No trilho a linha não tem onde mostrar o campo: vai ao diálogo, como o web com a barra recolhida.
        let inline = value.is_none() && appearance::get().navigation == appearance::Navigation::Sidebar && !self.rail();
        let name = value.unwrap_or_else(|| target.name.clone());
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.clone()));
        let old = target.clone();
        let events = cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_session_rename(window, cx),
            // Sair do campo salva, como o blur do web; no diálogo quem decide são os botões.
            InputEvent::Blur if this.sidebar.editing.as_ref().is_some_and(|e| e.inline && e.target == old) => this.commit_session_rename(window, cx),
            // O diálogo é desenhado com a janela: refazê-la liga e desliga o Renomear enquanto se digita.
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        // Foco e seleção no quadro seguinte: o campo ainda não está na tela, e o diálogo toma o foco ao abrir.
        let field = input.clone();
        cx.defer_in(window, move |_, window, cx| field.update(cx, |state, cx| { state.focus(window, cx); state.select_all(window, cx); }));
        self.clear_hover();
        let status = Rc::new(RefCell::new(Pending::default()));
        self.sidebar.editing = Some(Edit { target: target.clone(), input: input.clone(), inline, status: status.clone(), _events: events });
        if !inline {
            // O diálogo devolve ao fechar o foco de quando abriu: o do menu morre com ele, então a aba de origem vem antes.
            self.focus_origin(&target, window, cx);
            let weak = cx.entity().downgrade();
            let owner = target;
            window.open_dialog(cx, move |dialog, window, cx| {
                let value = input.read(cx).value().trim().to_owned();
                let (busy, error) = { let s = status.borrow(); (s.sent.is_some(), s.error.clone()) };
                // Outra troca de nome da mesma sessão em voo (a da sugestão, por exemplo) também segura o Renomear.
                let busy = busy || weak.upgrade().is_some_and(|this| this.read(cx).sidebar.renaming.contains(&owner));
                let (commit, cancel, close, owner) = (weak.clone(), weak.clone(), weak.clone(), owner.clone());
                // Vazio ou igual ao atual não renomeia, e gravando não manda de novo: o botão fica desligado, como o do web.
                let rename = Button::new("rename-ok").primary().label(tr("sidebar_rename")).disabled(busy || value.is_empty() || value == owner.name)
                    .on_click(move |_, window, cx| {
                    let _ = commit.update(cx, |this, cx| this.commit_session_rename(window, cx));
                });
                let forget = move |weak: &WeakEntity<Hangar>, owner: &Target, cx: &mut App| { let _ = weak.update(cx, |this, cx| {
                    if this.sidebar.editing.as_ref().is_some_and(|e| e.target == *owner) { this.sidebar.editing = None; cx.notify(); }
                }); };
                let cancel_owner = owner.clone();
                // Borda vermelha liga o erro ao campo, como o `aria-invalid` do web; o anel de foco do kit a cobriria, então sai
                // enquanto o erro está à vista (o cursor segue mostrando o foco).
                let field = Input::new(&input).aria_label(tr("sidebar_new_name"))
                    .when(error.is_some(), |el| el.focus_bordered(false).border_color(theme::danger()));
                // Curto como as confirmações: no meio da janela, pela altura de título, campo e botões.
                popup::dialog(dialog).w(px(420.)).margin_top(popup::centered_top(window.viewport_size().height, px(170.)))
                    .title(tr("sidebar_rename_title")).child(field)
                    .when_some(error, |dialog, error| dialog.child(div().id("rename-error").role(Role::Alert).mt(px(6.)).text_sm().text_color(theme::danger()).child(error)))
                    .footer(div().flex().justify_end().gap_2()
                        .child(Button::new("rename-cancel").label(tr("cancel")).on_click(move |_, window, cx| {
                            forget(&cancel, &cancel_owner, cx);
                            window.close_dialog(cx);
                        }))
                        .child(rename))
                    .on_ok(enter_to_focused)
                    .on_close(move |_, _, cx| forget(&close, &owner, cx))
            });
        }
        cx.notify();
    }

    pub(super) fn cancel_session_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.editing.take().is_some() { self.root_focus.focus(window, cx); cx.notify(); }
    }

    fn commit_session_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.sidebar.editing.as_ref() else { return };
        // A mesma regra do `rename_session_to`: com uma troca de nome em voo, outra sairia com o nome antigo. O diálogo fica
        // aberto com o botão desligado; o campo da linha fecha sem enviar e avisa, para o nome digitado não sumir calado.
        if self.sidebar.renaming.contains(&edit.target) {
            if edit.inline {
                let typed = edit.input.read(cx).value().trim().to_owned();
                let unchanged = typed.is_empty() || typed == edit.target.name;
                self.sidebar.editing = None;
                self.root_focus.focus(window, cx);
                cx.notify();
                if !unchanged { window.push_notification(Notification::warning(tr("sidebar_rename_failed").replace("{n}", &tr("sidebar_rename_busy"))), cx); }
            }
            return;
        }
        let new = edit.input.read(cx).value().trim().to_owned();
        let unchanged = new.is_empty() || new == edit.target.name;
        let old = edit.target.clone();
        let offline = self.machine_api(&old.server).is_none().then(|| self.machine_error(&old.server));
        let Some(edit) = self.sidebar.editing.as_mut() else { return };
        if edit.inline {
            // Na linha o campo fecha na hora e a falha vai à notificação, como o `saveEdit` do web.
            self.sidebar.editing = None;
            self.root_focus.focus(window, cx);
            cx.notify();
            if unchanged { return; }
            if let Some(reason) = offline { window.push_notification(Notification::error(tr("sidebar_rename_failed").replace("{n}", &reason)), cx); return; }
        } else {
            // No diálogo, vazio ou igual não faz nada (o web só envia válido), e gravando não manda de novo. Ele fica aberto
            // com o botão ocupado até a resposta, que fecha ou mostra o motivo junto do campo.
            let mut status = edit.status.borrow_mut();
            if unchanged || status.sent.is_some() { return; }
            if let Some(reason) = offline {
                *status = Pending { sent: None, error: Some(tr("sidebar_rename_failed").replace("{n}", &reason)) };
                drop(status);
                cx.notify();
                return;
            }
            *status = Pending { sent: Some(self.sidebar.rename_seq + 1), error: None };
        }
        self.sidebar.rename_seq += 1;
        self.sidebar.renaming.insert(old.clone());
        self.write(old, Write::Rename(new, self.sidebar.rename_seq), cx);
    }

    /// Renomear sem diálogo (faixa de sugestão): mesma gravação e mesma resposta do renomear da linha.
    pub(super) fn rename_session_to(&mut self, target: Target, new: String, cx: &mut Context<Self>) {
        if self.sidebar.renaming.contains(&target) { return; }
        self.sidebar.rename_seq += 1;
        self.sidebar.renaming.insert(target.clone());
        self.write(target, Write::Rename(new, self.sidebar.rename_seq), cx);
    }

    pub(super) fn is_renaming(&self, target: &Target) -> bool { self.sidebar.renaming.contains(target) }

    /// "Agora não" da sugestão de nome: some na hora; se o servidor não guardar a recusa, volta com o motivo.
    pub(super) fn dismiss_rename_suggestion(&mut self, target: Target, cx: &mut Context<Self>) {
        let life = self.rename_life(&target);
        self.rename_suggest.dismissed.insert(life);
        self.write(target, Write::DismissRename, cx);
    }

    /// "Outra": o servidor gera um nome novo agora; ele chega pela linha da lista.
    pub(super) fn another_rename_suggestion(&mut self, target: Target, cx: &mut Context<Self>) {
        self.rename_suggest.again.insert(target.clone());
        self.write(target, Write::AnotherRename, cx);
    }

    /// Grava na máquina da linha; sem a conexão dela a falha volta pelo mesmo caminho da resposta, nunca calada.
    /// Fechar: a linha some na hora e volta se o servidor recusar (`Wrote`).
    pub(super) fn delete_target(&mut self, target: Target, cx: &mut Context<Self>) {
        self.sidebar.deleting.insert(target.clone());
        self.write(target, Write::Delete, cx);
    }

    /// Fechar com as filhas: uma a uma pelo DELETE de sempre (vale em servidor antigo), as filhas antes do pai. As linhas
    /// somem na hora; as que falharem voltam e entram num aviso só, no fim.
    pub(super) fn delete_with_children(&mut self, parent: Target, kids: Vec<Target>, cx: &mut Context<Self>) {
        let api = self.machine_api(&parent.server).ok_or_else(|| self.machine_error(&parent.server));
        let order: Vec<Target> = kids.into_iter().chain(std::iter::once(parent)).collect();
        for target in &order { self.sidebar.deleting.insert(target.clone()); }
        let tell = self.sidebar_tell();
        self.runtime.spawn(async move {
            let (mut failed, mut warnings) = (Vec::new(), Vec::new());
            for target in order {
                let result = match &api { Ok(api) => api.act(&target.name, &[], None, true, 30).await, Err(reason) => Err(Failure::local(reason.clone())) };
                match result {
                    Ok(value) => warnings.extend(value.get("warning").filter(|w| !w.is_null()).map(crate::api::warning_text)),
                    Err(error) => failed.push((target, error)),
                }
            }
            tell.send(SidebarReply::ClosedWithChildren(failed, warnings)).await;
        });
        cx.notify();
    }

    /// Reabre a sessão que o sistema derrubou, com o mesmo nome e a mesma conversa; a linha volta viva pela lista.
    /// `continue_turn`: o "Reabrir e continuar", que manda o turno cortado seguir, uma vez por queda (o servidor confere).
    /// `lifecycle`: a vida que a linha mostrava; o servidor recusa outra.
    pub(super) fn reopen_with(&mut self, target: Target, continue_turn: bool, lifecycle: Option<String>, cx: &mut Context<Self>) {
        if !self.sidebar.reopening.insert(target.clone()) { return; }
        self.write(target, Write::Reopen { continue_turn, lifecycle }, cx);
    }

    /// A rota própria não dispensa uma vida diferente da que a linha mostrava.
    pub(super) fn dismiss_target(&mut self, target: Target, lifecycle: Option<String>, cx: &mut Context<Self>) {
        if self.sidebar.reopening.contains(&target) { return; }
        if lifecycle.is_none() {
            self.sidebar.deleting.insert(target.clone());
            self.sidebar.dismissing.insert(target.clone());
        }
        self.write(target, Write::Dismiss(lifecycle), cx);
    }

    pub(super) fn write(&mut self, target: Target, what: Write, cx: &mut Context<Self>) {
        let api = self.machine_api(&target.server).ok_or_else(|| self.machine_error(&target.server));
        let tell = self.sidebar_tell();
        let editor = matches!(what, Write::Editor).then(|| self.local_editor(api.clone().ok(), &target.name)).flatten();
        self.runtime.spawn(async move {
            let api = match api {
                Ok(api) => api,
                Err(reason) => { tell.send(SidebarReply::Wrote(target, what, Err(Failure::local(reason)))).await; return; }
            };
            let name = &target.name;
            let result = match &what {
                Write::Mute(muted) => api.server_send(reqwest::Method::POST, &["push", "mute"], Some(json!({"session": name, "muted": muted})), 15).await,
                Write::Editor => match editor { Some(open) => open.await, None => api.act(name, &["open-editor"], None, false, 15).await },
                Write::Delete => api.act(name, &[], None, true, 30).await,
                Write::Rename(new, _) => api.act(name, &["rename"], Some(json!({"new": new})), false, 30).await,
                // 204 sem corpo: o `act` tentaria ler JSON.
                Write::DismissRename => api.server_send(reqwest::Method::DELETE, &["sessions", name.as_str(), "rename-suggestion"], None, 15).await,
                Write::DismissAsk(at) => api.server_send_query(reqwest::Method::DELETE, &["sessions", name.as_str(), "notify-owner"],
                    &[("at", at.to_string().as_str())], None, 15).await,
                // O executor do ditado gera o nome; o prazo cobre a fila dele.
                Write::AnotherRename => api.server_send_query(reqwest::Method::POST, &["sessions", name.as_str(), "rename-suggestion"],
                    &[("again", "1")], None, 120).await,
                // A linha só muda quando a lista seguinte trouxer a marca: nada some antes do servidor gravar.
                Write::Hide => api.server_send(reqwest::Method::PUT, &["sessions", name.as_str(), "hidden"], None, 15).await,
                Write::Show => api.server_send(reqwest::Method::DELETE, &["sessions", name.as_str(), "hidden"], None, 15).await,
                Write::Mode(terminal) => api.act(name, &["modo-execucao"], Some(json!({"terminal": terminal})), false, crate::api::REOPEN_SECONDS).await,
                Write::Reload => api.act(name, &["recarregar"], None, false, crate::api::REOPEN_SECONDS).await,
                Write::Reopen { continue_turn, lifecycle } => {
                    let mut query: Vec<(&str, &str)> = Vec::new();
                    if let Some(id) = lifecycle.as_deref() { query.push(("lifecycle_id", id)); }
                    if *continue_turn { query.push(("continue", "1")); }
                    api.request_query(name, reqwest::Method::POST, &["reopen"], &query, None, crate::api::REOPEN_SECONDS).await
                }
                // A linha muda quando a lista seguinte trouxer o `auto_continue_off` novo.
                Write::AutoContinue(enabled) => api.server_send(reqwest::Method::PUT, &["sessions", name.as_str(), "auto-continue"],
                    Some(json!({"enabled": enabled})), 15).await,
                Write::Dismiss(life) => api.request(name, reqwest::Method::POST, &["dismiss"], life.as_deref().map(|id| ("lifecycle_id", id)), None, 15).await,
                // Vazio apaga; o servidor apara e junta os espaços.
                Write::Description(text) => api.server_send(reqwest::Method::PUT, &["sessions", name.as_str(), "description"],
                    Some(json!({"text": text})), 15).await,
                Write::Account { path, engine_account, .. } => api.act(name, &["conta"], Some(account_body(path, engine_account.as_deref())), false, crate::api::REOPEN_SECONDS).await,
                Write::Provider { request, .. } => api.act(name, &["engine", "provider"], Some(json!(request)), false, crate::api::REOPEN_SECONDS).await,
            };
            tell.send(SidebarReply::Wrote(target, what, result)).await;
        });
        cx.notify();
    }

    /// "Ocultar da lista": num grupo com mais alguém a ocultar, pergunta antes se vai só esta ou o grupo inteiro.
    pub(super) fn hide_session(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        use super::grouping::{Row, group_hide_targets};
        let machines = self.group_machines();
        let targets = match self.target_session(&target).filter(|_| machines.contains(&target.server)) {
            Some(session) => {
                let rows: Vec<Row> = machines.iter().flat_map(|key| self.sessions_of(key).iter()
                    .filter(|s| !self.sidebar.is_hidden(key, &s.name)).map(move |s| Row { server: key, session: s, invite: false })).collect();
                group_hide_targets(Row { server: &target.server, session, invite: false }, &rows)
            }
            None => Vec::new(),
        };
        if targets.len() < 2 { self.write(target, Write::Hide, cx); return; }
        let names: Vec<String> = targets.iter().map(|t| if t.server == target.server { t.name.clone() }
            else { format!("{} · {}", t.name, self.machine_label(&t.server, cx)) }).collect();
        self.focus_origin(&target, window, cx);
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let run = |id: &'static str, label: String, all: bool| {
                let (weak, targets) = (weak.clone(), targets.clone());
                Button::new(id).label(label).when(all, |b| b.primary()).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    let _ = weak.update(cx, |this, cx| if all { this.set_group_hidden(targets.clone(), true) } else { this.write(targets[0].clone(), Write::Hide, cx) });
                })
            };
            popup::dialog(dialog).w(px(420.)).title(tr("sidebar_hide_group_title"))
                .child(div().flex().flex_col().gap(px(2.)).text_sm()
                    .children(names.iter().map(|name| div().min_w_0().truncate().font_family(theme::MONO).child(name.clone()))))
                .footer(div().flex().justify_end().gap_2()
                    .child(Button::new("hide-group-cancel").label(tr("cancel")).on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(run("hide-group-one", tr("sidebar_hide_only_this"), false))
                    .child(run("hide-group-all", tr("sidebar_hide_whole_group").replace("{n}", &names.len().to_string()), true)))
                .on_ok(enter_to_focused)
        });
    }

    /// Mensagem minha numa oculta a traz de volta; com outras ocultas no grupo dela, pergunta se voltam junto. O grupo
    /// não muda: só a marca de oculta sai.
    pub(super) fn reveal_on_send(&mut self, server: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        use super::grouping::{Row, group_show_targets};
        let target = Target::new(&servers::norm(server), name);
        if self.invite_target(&target) || !self.target_session(&target).is_some_and(|s| s.hidden_from_list) { return; }
        // ponytail: janela fixa no lugar de acompanhar a lista; cobre o tique de 1,5 s com folga.
        let now = std::time::Instant::now();
        self.sidebar.revealed.retain(|_, at| now.duration_since(*at) < REVEAL_WINDOW);
        if self.sidebar.revealed.insert(target.clone(), now).is_some() { return; }
        let Some(session) = self.target_session(&target) else { return };
        let machines = self.group_machines();
        let others = if machines.contains(&target.server) {
            let rows: Vec<Row> = machines.iter().flat_map(|key| self.sessions_of(key).iter()
                .filter(|s| !self.sidebar.is_hidden(key, &s.name)).map(move |s| Row { server: key, session: s, invite: false })).collect();
            group_show_targets(Row { server: &target.server, session, invite: false }, &rows)
        } else { Vec::new() };
        self.write(target.clone(), Write::Show, cx);
        if others.is_empty() { return; }
        let names: Vec<String> = others.iter().map(|t| if t.server == target.server { t.name.clone() }
            else { format!("{} · {}", t.name, self.machine_label(&t.server, cx)) }).collect();
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let (weak, others) = (weak.clone(), others.clone());
            popup::dialog(dialog).w(px(420.)).title(tr("sidebar_show_group_title"))
                .child(div().flex().flex_col().gap(px(2.)).text_sm().child(tr("sidebar_show_group_body"))
                    .children(names.iter().map(|name| div().min_w_0().truncate().font_family(theme::MONO).child(name.clone()))))
                .footer(div().flex().justify_end().gap_2()
                    .child(Button::new("show-group-one").label(tr("sidebar_show_only_this")).on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("show-group-all").label(tr("sidebar_show_others").replace("{n}", &names.len().to_string())).primary()
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = weak.update(cx, |this, _| this.set_group_hidden(others.clone(), false));
                        })))
                .on_ok(enter_to_focused)
        });
    }

    /// Cada membro na máquina dele, todos juntos; os que falham voltam numa notificação só, com o motivo de cada um.
    fn set_group_hidden(&mut self, targets: Vec<Target>, hide: bool) {
        let calls: Vec<(Target, Result<Api, String>)> = targets.into_iter()
            .map(|t| { let api = self.machine_api(&t.server).ok_or_else(|| self.machine_error(&t.server)); (t, api) }).collect();
        let method = if hide { reqwest::Method::PUT } else { reqwest::Method::DELETE };
        let tell = self.sidebar_tell();
        self.runtime.spawn(async move {
            let results = futures::future::join_all(calls.into_iter().map(|(target, api)| { let method = method.clone(); async move {
                let result = match api {
                    Ok(api) => api.server_send(method, &["sessions", target.name.as_str(), "hidden"], None, 15).await.map(|_| ()),
                    Err(reason) => Err(Failure::local(reason)),
                };
                result.err().map(|error| (target, error))
            }})).await;
            tell.send(SidebarReply::GroupVisibility(hide, results.into_iter().flatten().collect())).await;
        });
    }

    // ── Git e encadear ──

    /// "Git": a aba Git do painel da direita (o diálogo quando o painel não cabe), o mesmo caminho da faixa do compositor.
    fn open_git(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_target().as_ref() != Some(&target) && self.select_target(&target, window, cx).is_none() { return; }
        self.open_git_panel(window, cx);
    }

    /// Terminal ⇄ sem terminal na mesma conversa: reinicia o processo da sessão, então pergunta antes, como o web.
    pub(super) fn confirm_mode(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.target_session(&target) else { return };
        let terminal = session.headless;
        let label = web(if terminal { "modo_abrir_no_terminal" } else { "modo_continuar_sem_terminal" });
        let message = web(if terminal { "modo_confirmar_terminal_msg" } else { "modo_confirmar_sem_terminal_msg" });
        self.focus_origin(&target, window, cx);
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, label.clone(), message, label, ButtonVariant::Primary,
            move |_, cx| { let _ = this.update(cx, |this, cx| this.write(target.clone(), Write::Mode(terminal), cx)); true });
    }

    pub(super) fn confirm_reload(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_origin(&target, window, cx);
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("reload"), tr("reload_confirm"), tr("reload"), ButtonVariant::Primary,
            move |_, cx| { let _ = this.update(cx, |this, cx| this.write(target.clone(), Write::Reload, cx)); true });
    }

    /// A mesma conversa noutra conta: reinicia o processo da sessão, então pergunta antes, como o modo.
    /// `warn`: % da conta que está acabando; a confirmação diz isso antes de quem escolhe aceitar.
    pub(super) fn confirm_account(&mut self, target: Target, path: String, label: String, warn: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_account_choice(target, path, None, label, warn, window, cx);
    }

    pub(super) fn confirm_engine_account(&mut self, target: Target, account: String, label: String, warn: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_account_choice(target, String::new(), Some(account), label, warn, window, cx);
    }

    pub(super) fn switch_claude_provider(&mut self, target: Target, label: String, request: hangar_api::session::ClaudeProviderSwitch, cx: &mut Context<Self>) -> bool {
        let source = &request.source;
        if self.sidebar.moving.contains_key(&target) || self.selected_target().as_ref() != Some(&target)
            || !self.target_session(&target).is_some_and(|s| s.provider == "claude" && !s.read_only() && s.state == "idle"
                && s.lifecycle_id.as_deref() == Some(source.lifecycle_id.as_str()) && s.jsonl.as_deref() == Some(source.jsonl.as_str()) && s.headless == source.headless
                && s.engine == source.engine && s.engine_account == source.engine_account && s.engine_binding == source.engine_binding) {
            return false;
        }
        self.sidebar.moving.insert(target.clone(), (std::time::Instant::now(), None));
        self.write(target, Write::Provider { label, request }, cx);
        true
    }

    fn confirm_account_choice(&mut self, target: Target, path: String, engine_account: Option<String>, label: String,
        warn: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.target_session(&target).filter(|s| s.provider == "claude" && !s.read_only() && s.state == "idle") else { return; };
        if self.sidebar.moving.contains_key(&target) { return; }
        let returning = engine_account.is_none() && session.engine.as_deref().is_some_and(|e| !e.is_empty());
        let life = session.lifecycle_id.clone();
        let jsonl = session.jsonl.clone();
        self.focus_origin(&target, window, cx);
        let this = cx.entity().downgrade();
        let title = tr(if returning { "sidebar_return_claude_title" } else if engine_account.is_some() { "sidebar_proxy_title" } else { "sidebar_same_title" }).replace("{n}", &label);
        let message = tr(if returning { "sidebar_return_claude_msg" } else if engine_account.is_some() { "sidebar_proxy_msg" } else { "sidebar_same_msg" }).replace("{n}", &label);
        let message = match warn {
            Some(pct) => format!("{}\n\n{message}", tr("sidebar_same_low").replace("{n}", &label).replace("{pct}", &format!("{pct:.0}"))),
            None => message,
        };
        chrome::confirm_alert(window, cx, title, message, tr("sidebar_same_ok"), ButtonVariant::Primary,
            move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if !this.target_session(&target).is_some_and(|s| s.provider == "claude" && !s.read_only() && s.state == "idle"
                        && s.lifecycle_id == life && s.jsonl == jsonl) || this.sidebar.moving.contains_key(&target) {
                        window.push_notification(Notification::warning(tr("sidebar_account_changed")), cx);
                        return;
                    }
                    window.push_notification(Notification::info(tr("sidebar_same_moving").replace("{n}", &label)), cx);
                    this.sidebar.moving.insert(target.clone(), (std::time::Instant::now(), None));
                    this.write(target.clone(), Write::Account { path: path.clone(), label: label.clone(), engine_account: engine_account.clone() }, cx)
                });
                true
            });
    }

    fn git_write(&mut self, target: Target, what: GitWrite, window: &mut Window, cx: &mut Context<Self>) {
        let name = target.name.clone();
        let Some(api) = self.machine_api(&target.server) else {
            window.push_notification(git_note(&name, NotificationType::Error, self.machine_error(&target.server)), cx);
            return;
        };
        let waiting = match &what {
            GitWrite::Pull => Some(tr("sidebar_pulling")),
            GitWrite::Checkout(branch) => Some(tr("sidebar_checking_out").replace("{n}", branch)),
            GitWrite::StashCheckout(_) => Some(tr("sidebar_stashing")),
            GitWrite::Unlink => None,
        };
        if let Some(text) = waiting { window.push_notification(git_note(&name, NotificationType::Info, text), cx); }
        let tell = self.sidebar_tell();
        self.runtime.spawn(async move {
            let (kind, text) = git_result(&api, &name, what).await;
            tell.send(SidebarReply::Note(target, kind, text)).await;
        });
    }

    /// Branch com a árvore suja pergunta antes, como o web; limpa troca direto.
    fn pick_branch(&mut self, target: Target, branch: String, dirty: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !dirty { self.git_write(target, GitWrite::Checkout(branch), window, cx); return; }
        self.focus_origin(&target, window, cx);
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let run = |id: &'static str, label: String, stash: bool| {
                let (weak, target, branch) = (weak.clone(), target.clone(), branch.clone());
                Button::new(id).label(label).when(stash, |b| b.primary()).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    let what = if stash { GitWrite::StashCheckout(branch.clone()) } else { GitWrite::Checkout(branch.clone()) };
                    let _ = weak.update(cx, |this, cx| this.git_write(target.clone(), what, window, cx));
                })
            };
            let line = |label: String, text: String| div().child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                .child(div().text_color(theme::muted()).child(text));
            popup::dialog(dialog).w(px(460.)).title(tr("sidebar_dirty_title"))
                .child(div().flex().flex_col().gap(px(10.)).text_sm()
                    .child(div().font_family(theme::MONO).child(format!("→ {branch}")))
                    .child(div().child(tr("sidebar_dirty_body")))
                    .child(line(tr("sidebar_stash_and_switch"), tr("sidebar_stash_help")))
                    .child(line(tr("sidebar_switch_anyway"), tr("sidebar_carry_help"))))
                .footer(div().flex().justify_end().gap_2()
                    .child(Button::new("dirty-cancel").label(tr("cancel")).on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(run("dirty-anyway", tr("sidebar_switch_anyway"), false))
                    .child(run("dirty-stash", tr("sidebar_stash_and_switch"), true)))
                .on_ok(enter_to_focused)
        });
    }

    fn start_chain(&mut self, from: Target, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("sidebar_chain_prompt")));
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_chain(window, cx),
            // O diálogo é desenhado com a janela: refazê-la liga e desliga o Salvar enquanto se digita.
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let field = input.clone();
        cx.defer_in(window, move |_, window, cx| field.update(cx, |state, cx| state.focus(window, cx)));
        let status = Rc::new(RefCell::new(Pending::default()));
        self.sidebar.chain = Some(Chain { from: from.clone(), target: target.clone(), input: input.clone(), status: status.clone(), _events: events });
        self.focus_origin(&from, window, cx);
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let empty = input.read(cx).value().trim().is_empty();
            let (busy, error) = { let s = status.borrow(); (s.sent.is_some(), s.error.clone()) };
            let (save, close, owner) = (weak.clone(), weak.clone(), status.clone());
            let field = Input::new(&input).aria_label(tr("sidebar_chain_prompt_aria"))
                .when(error.is_some(), |el| el.focus_bordered(false).border_color(theme::danger()));
            popup::dialog(dialog).w(px(460.)).title(tr("sidebar_chain_title").replace("{n}", &target)).child(field)
                .when_some(error, |dialog, error| dialog.child(div().id("chain-error").role(Role::Alert).mt(px(6.)).text_sm().text_color(theme::danger()).child(error)))
                .footer(div().flex().justify_end().gap_2()
                    .child(Button::new("chain-cancel").label(tr("cancel")).on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("chain-save").primary().label(tr("sidebar_save")).loading(busy).disabled(busy || empty)
                        .on_click(move |_, window, cx| { let _ = save.update(cx, |this, cx| this.commit_chain(window, cx)); })))
                .on_ok(enter_to_focused)
                // Fechar sem esperar a resposta a esquece: ela vai à notificação e não mexe num diálogo aberto depois.
                .on_close(move |_, _, cx| { let _ = close.update(cx, |this, _| {
                    if this.sidebar.chain.as_ref().is_some_and(|c| Rc::ptr_eq(&c.status, &owner)) { this.sidebar.chain = None; }
                }); })
        });
        cx.notify();
    }

    fn commit_chain(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(chain) = self.sidebar.chain.as_ref() else { return };
        let text = chain.input.read(cx).value().trim().to_owned();
        if text.is_empty() || chain.status.borrow().sent.is_some() { return; }
        let Some(api) = self.machine_api(&chain.from.server) else {
            *chain.status.borrow_mut() = Pending { sent: None, error: Some(tr("sidebar_chain_failed").replace("{n}", &self.machine_error(&chain.from.server))) };
            cx.notify();
            return;
        };
        self.sidebar.chain_seq += 1;
        let seq = self.sidebar.chain_seq;
        *chain.status.borrow_mut() = Pending { sent: Some(seq), error: None };
        let (from, target, tell) = (chain.from.clone(), chain.target.clone(), self.sidebar_tell());
        self.runtime.spawn(async move {
            let result = api.server_send(reqwest::Method::PUT, &["sessions", &from.name, "then"], Some(json!({"target": target, "text": text})), 30).await;
            tell.send(SidebarReply::Chained(from, seq, target, result)).await;
        });
        cx.notify();
    }

    /// Falha de ocultar/mostrar e da ocultação automática: 404 sem código é rota que o servidor ainda não tem.
    pub(super) fn visibility_failure(error: &Failure) -> String {
        if error.status == Some(404) && error.code.is_none() { tr("sessions_server_outdated") } else { Self::fetch_failure(error) }
    }

    /// Foco na linha/aba de onde o menu saiu (o `menuOrigem` do web), para o diálogo devolvê-lo ao fechar.
    pub(super) fn focus_origin(&self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        self.row_focus(target).unwrap_or(&self.root_focus).focus(window, cx);
    }

    fn confirm_delete(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_origin(&target, window, cx);
        let this = cx.entity().downgrade();
        // Fechar a ponta de um par externo desfaz o par para o grupo inteiro: a confirmação diz.
        let body = std::iter::once(target.name.clone())
            .chain(self.anchored_owners(&target).iter().map(|dono| tr_shared("pair_undo_anchor_body", &[("dono", dono)]))).collect::<Vec<_>>().join("\n\n");
        let kids: Vec<Target> = close_children_of(&[(target.server.as_str(), self.sessions_of(&target.server))], &target)
            .into_iter().filter(|kid| !self.sidebar.deleting.contains(kid)).collect();
        if !kids.is_empty() { self.confirm_delete_with_children(target, kids, body, window, cx); return; }
        chrome::confirm_alert(window, cx, tr("sidebar_close_title"), body, tr("sidebar_close"), ButtonVariant::Danger,
            move |window, cx| { let _ = this.update(cx, |this, cx| this.close_confirmed(target.clone(), Vec::new(), window, cx)); true });
    }

    /// Pai com filhas ligadas abertas: fechar só ele (elas param e ficam, sem pai) ou junto com elas.
    fn confirm_delete_with_children(&mut self, target: Target, kids: Vec<Target>, body: String, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let n = kids.len().to_string();
        let question = tr_shared("session_close_children_question", &[("name", &target.name), ("n", &n)]);
        window.open_dialog(cx, move |dialog, _, _| {
            let run = |button: Button, with: bool| {
                let (weak, target, kids) = (weak.clone(), target.clone(), kids.clone());
                button.on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    let kids = if with { kids.clone() } else { Vec::new() };
                    let _ = weak.update(cx, |this, cx| this.close_confirmed(target.clone(), kids, window, cx));
                })
            };
            let [cancel, only_this, with_children] = close_children_buttons(&n);
            popup::dialog(dialog).w(px(420.)).title(tr("sidebar_close_title"))
                .child(close_children_text(body.clone(), question.clone()))
                .footer(close_children_footer([cancel.on_click(|_, window, cx| window.close_dialog(cx)), run(only_this, false), run(with_children, true)]))
                .on_ok(enter_to_focused)
        });
    }

    /// O fechar já confirmado, com as filhas escolhidas (vazio = só a linha).
    fn close_confirmed(&mut self, target: Target, kids: Vec<Target>, window: &mut Window, cx: &mut Context<Self>) {
        // A linha some na hora e volta se o servidor recusar; sem conexão nada sai, ela não some e o motivo aparece.
        if self.machine_api(&target.server).is_none() {
            window.push_notification(Notification::error(tr("sidebar_close_failed").replace("{n}", &self.machine_error(&target.server))), cx);
            return;
        }
        if kids.is_empty() { self.delete_target(target.clone(), cx); } else { self.delete_with_children(target.clone(), kids, cx); }
        // O Confirm fecha com animação e só então devolve o foco à linha, que já sumiu: passado esse prazo, a raiz
        // o recebe (`fallbackFocus` do web). Se a linha voltou (o servidor recusou), o foco fica nela.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(*dialog::ANIMATION_DURATION + Duration::from_millis(50)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let gone = this.sidebar.deleting.contains(&target) || this.target_session(&target).is_none();
                let on_row = this.row_focus(&target).is_some_and(|f| f.is_focused(window));
                if gone && (on_row || window.focused(cx).is_none()) { this.root_focus.focus(window, cx); }
            });
        }).detach();
    }

    pub(super) fn receive_sidebar(&mut self, reply: SidebarReply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            SidebarReply::NotSaved(key, error) => {
                eprintln!("{key}: {error}");
                window.push_notification(Notification::warning(tr(key).replace("{n}", &error)), cx);
            }
            SidebarReply::MuteRead(seq, result) => {
                let Some(menu) = self.sidebar.menu.as_mut().filter(|m| m.seq == seq) else { return };
                menu.mute = match result {
                    Ok(value) => match value.get("muted").and_then(Value::as_array) {
                        Some(list) => Mute::Known(list.iter().any(|v| v.as_str() == Some(menu.target.name.as_str()))),
                        None => Mute::Failed(tr("invalid_response")),
                    },
                    Err(error) => Mute::Failed(Self::fetch_failure(&error)),
                };
                cx.notify();
            }
            SidebarReply::BranchRead(seq, result) => {
                let Some(menu) = self.sidebar.menu.as_mut().filter(|m| m.seq == seq) else { return };
                menu.branches = Some(match result {
                    Ok(value) => serde_json::from_value::<BranchList>(value).map(Branches::Known)
                        .unwrap_or_else(|_| Branches::Failed(tr("invalid_response"))),
                    Err(error) => Branches::Failed(Self::fetch_failure(&error)),
                });
                cx.notify();
            }
            SidebarReply::AccountsRead(seq, result) => {
                let Some(menu) = self.sidebar.menu.as_mut().filter(|m| m.seq == seq) else { return };
                menu.accounts = Some(match result {
                    Ok((list, notice)) => Accounts::Known(list, notice),
                    Err(error) => Accounts::Failed(Self::fetch_failure(&error)),
                });
                cx.notify();
            }
            SidebarReply::Note(target, kind, text) => window.push_notification(git_note(&target.name, kind, text), cx),
            SidebarReply::GroupVisibility(hide, skipped) => {
                if skipped.is_empty() { return; }
                let names: Vec<String> = skipped.iter().map(|(t, error)| format!("{} ({})", t.name, Self::visibility_failure(error))).collect();
                let key = if hide { "sidebar_hide_group_skipped" } else { "sidebar_show_group_skipped" };
                window.push_notification(Notification::error(tr(key).replace("{names}", &names.join(", "))), cx);
            }
            SidebarReply::Group(seq, reply) => self.receive_group(seq, reply, window, cx),
            SidebarReply::ClosedWithChildren(failed, warnings) => {
                for (target, _) in &failed { self.sidebar.deleting.remove(target); }
                if !failed.is_empty() {
                    let names: Vec<String> = failed.iter().map(|(t, error)| format!("{} ({})", t.name, Self::fetch_failure(error))).collect();
                    window.push_notification(Notification::error(tr_shared("session_close_children_failed", &[("names", &names.join(", "))])), cx);
                }
                if !warnings.is_empty() { window.push_notification(Notification::warning(warnings.join("\n")), cx); }
                cx.notify();
            }
            SidebarReply::Sheet(reply) => self.receive_sheet(reply, window, cx),
            SidebarReply::Identity(key, result) => self.receive_identity(key, result, window, cx),
            SidebarReply::AutoHide(reply) => self.receive_auto_hide(reply, window, cx),
            SidebarReply::Chained(from, seq, target, result) => {
                // Só o diálogo que mandou este pedido recebe a resposta; fechado, ela vai à notificação.
                let open = self.sidebar.chain.as_ref().filter(|c| c.status.borrow().sent == Some(seq));
                match (result, open) {
                    (Ok(_), open) => {
                        if open.is_some() { self.sidebar.chain = None; window.close_dialog(cx); }
                        window.push_notification(git_note(&from.name, NotificationType::Success, tr("sidebar_chained").replace("{n}", &target)), cx);
                    }
                    (Err(error), Some(chain)) => *chain.status.borrow_mut() = Pending { sent: None,
                        error: Some(tr("sidebar_chain_failed").replace("{n}", &Self::fetch_failure(&error))) },
                    (Err(error), None) => window.push_notification(git_note(&from.name, NotificationType::Error,
                        tr("sidebar_chain_failed").replace("{n}", &Self::fetch_failure(&error))), cx),
                }
                cx.notify();
            }
            SidebarReply::Wrote(target, what, result) => {
                // Com status, o motivo do servidor; sem resposta, "falha na conexão". Nunca o texto de entrega de conversa, que o
                // `failure` dá a um 5xx de POST.
                let failed = |key: &str, error: &Failure| tr(key).replace("{n}", &Self::fetch_failure(error));
                if matches!(what, Write::Account { .. } | Write::Provider { .. }) {
                    if self.selected_target().as_ref() == Some(&target) {
                        // A lista que chegou durante a troca ficou de lado: agora ela decide (transcript novo ou sumiço).
                        if let Some(entry) = self.sidebar.moving.get_mut(&target) { entry.1 = Some(std::time::Instant::now()); }
                        let list = self.sessions_of(&target.server).to_vec();
                        self.follow_open(&list, window, cx);
                        // A lista pode não mudar mais: passado o prazo, confere de novo para não deixar a conversa congelada.
                        let again = target.clone();
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(16)).await;
                            let _ = this.update_in(cx, |this, window, cx| {
                                if this.sidebar.moving.contains_key(&again) && this.selected_target().as_ref() == Some(&again) {
                                    let list = this.sessions_of(&again.server).to_vec();
                                    this.follow_open(&list, window, cx);
                                }
                            });
                        }).detach();
                    } else {
                        self.sidebar.moving.remove(&target);
                    }
                }
                // Diálogo desta sessão ainda aberto (não cancelado): o resultado aparece nele, não em notificação solta.
                let in_dialog = match what {
                    Write::Rename(_, seq) => self.sidebar.editing.as_ref().is_some_and(|e| !e.inline && e.status.borrow().sent == Some(seq) && e.target == target),
                    _ => false,
                };
                let warnings = match (&what, &result) {
                    (Write::Mode(_) | Write::Reload | Write::Account { .. } | Write::Provider { .. }, Ok(value)) => super::controls::reopen_warnings(value),
                    _ => None,
                };
                let note = match (&what, result) {
                    (Write::Rename(new, _), Ok(value)) => {
                        self.sidebar.renaming.remove(&target);
                        let new = Target::new(&target.server, value.get("name").and_then(Value::as_str).unwrap_or(new));
                        if let Some(history) = self.input_history.remove(&target) {
                            self.input_history.insert(new.clone(), history);
                        }
                        // A principal escolhida à mão segue o nome novo; o servidor já trocou o `lead` do grupo.
                        if self.sidebar.group_leads.values().any(|lead| *lead == target) {
                            for lead in self.sidebar.group_leads.values_mut().filter(|lead| **lead == target) { *lead = new.clone(); }
                            self.sidebar.leads_gen += 1;
                            self.persist(group_leads_path(), self.sidebar.leads_gen, &LEADS_WRITTEN, self.sidebar.group_leads.clone(), "sidebar_group_lead_not_saved");
                        }
                        self.order_renamed(&target, &new);
                        self.visual.rename_dismissed(&target.server, &target.name, &new.name);
                        self.describe_after_rename(&target, &new, cx);
                        if in_dialog {
                            self.sidebar.editing = None;
                            window.close_dialog(cx);
                            // Foco na linha/aba do nome novo; ainda fora da lista, ela o recebe quando aparecer.
                            match self.row_focus(&new).cloned() {
                                Some(focus) => focus.focus(window, cx),
                                None => { self.root_focus.focus(window, cx); self.sidebar.focus_tab = Some(new.clone()); }
                            }
                        } else if let Some(inline) = self.sidebar.editing.as_ref().filter(|e| e.target == target).map(|e| e.inline) {
                            // Outra troca (a da sugestão) mudou o nome com a edição aberta: ela renomearia um nome que não existe mais.
                            self.sidebar.editing = None;
                            if inline { self.root_focus.focus(window, cx); } else { window.close_dialog(cx); }
                        }
                        let lost = self.sidebar.lost.as_ref() == Some(&target);
                        if lost { self.sidebar.lost = None; }
                        // Só a aberta nesta máquina segue o nome novo: a de mesmo nome em outra fica onde está.
                        let open_here = self.selected_target().as_ref() == Some(&target);
                        if (open_here || (lost && self.selected.is_none())) && self.select_target(&new, window, cx).is_none() {
                            self.sidebar.follow = Some((target.clone(), new));
                        }
                        None
                    }
                    (Write::Rename(..), Err(error)) => {
                        self.sidebar.renaming.remove(&target);
                        self.session_description.after_rename.remove(&target);
                        // Sumiu da lista e o renomear falhou: aí sim ela foi encerrada.
                        if self.sidebar.lost.as_ref() == Some(&target) {
                            self.sidebar.lost = None;
                            if self.selected.is_none() { self.error = Some(tr("session_gone")); }
                        }
                        match self.sidebar.editing.as_ref().filter(|_| in_dialog) {
                            Some(edit) => { *edit.status.borrow_mut() = Pending { sent: None, error: Some(failed("sidebar_rename_failed", &error)) }; None }
                            None => Some(Notification::error(failed("sidebar_rename_failed", &error))),
                        }
                    }
                    (Write::Mute(muted), Ok(_)) => Some(Notification::success(tr(if *muted { "sidebar_muted" } else { "sidebar_unmuted" }))),
                    (Write::Mute(_), Err(error)) => Some(Notification::error(failed("sidebar_mute_failed", &error))),
                    (Write::Editor, Ok(_)) => None,
                    (Write::Editor, Err(error)) => Some(Notification::error(failed("sidebar_editor_failed", &error))),
                    (Write::Mode(_), Ok(_)) => None,
                    (Write::Mode(_), Err(error)) => Some(Notification::error(failed("sidebar_mode_failed", &error))),
                    (Write::Reload, Ok(_)) => Some(Notification::success(tr("reload_sent"))),
                    (Write::Reload, Err(error)) => Some(Notification::error(failed("sidebar_reload_failed", &error))),
                    (Write::Account { label, .. }, Ok(_)) => {
                        self.tour_event(crate::tour::TourEvent::AccountMoved, cx);
                        Some(Notification::success(tr("sidebar_same_moved").replace("{n}", label)))
                    }
                    (Write::Account { .. } | Write::Provider { .. }, Err(error)) => Some(Notification::error(failed("sidebar_same_failed", &error))),
                    (Write::Provider { label, .. }, Ok(_)) => Some(Notification::success(tr("sidebar_same_moved").replace("{n}", label))),
                    (Write::AnotherRename, result) => {
                        self.rename_suggest.again.remove(&target);
                        result.err().map(|error| Notification::error(Self::fetch_failure(&error)))
                    }
                    (Write::Hide | Write::Show, Ok(_)) => None,
                    (Write::Hide, Err(error)) => Some(Notification::error(tr("sidebar_hide_failed").replace("{n}", &Self::visibility_failure(&error)))),
                    (Write::Show, Err(error)) => Some(Notification::error(tr("sidebar_show_failed").replace("{n}", &Self::visibility_failure(&error)))),
                    (Write::DismissRename | Write::DismissAsk(_), Ok(_)) => None,
                    (Write::DismissAsk(_), Err(error)) => Some(Notification::error(tr_shared("owner_ask_dismiss_failed", &[("n", &Self::fetch_failure(&error))]))),
                    (Write::DismissRename, Err(error)) => {
                        self.rename_suggest.dismissed.retain(|(dismissed, _)| *dismissed != target);
                        Some(Notification::error(Self::fetch_failure(&error)))
                    }
                    (Write::Delete, Ok(value)) => {
                        // Fechou, mas um par do grupo não foi avisado: o motivo aparece em vez de fechar mudo.
                        value.get("warning").filter(|w| !w.is_null()).map(|w| Notification::warning(crate::api::warning_text(w)))
                    }
                    (Write::Delete, Err(error)) => {
                        self.sidebar.deleting.remove(&target);
                        Some(Notification::error(failed("sidebar_close_failed", &error)))
                    }
                    (Write::Reopen { continue_turn, .. }, result) => {
                        self.sidebar.reopening.remove(&target);
                        let label = if *continue_turn { tr_shared("session_reopen_continue", &[]) } else { tr("session_reopen") };
                        match result {
                            // Reabriu, mas o continue não saiu: o motivo aparece, a sessão já está de pé.
                            Ok(value) => reopen_continue_refused(&value).map(Notification::warning),
                            Err(error) => Some(Notification::error(format!("{label}: {}", Self::fetch_failure(&error)))),
                        }
                    }
                    (Write::AutoContinue(_), Ok(_)) => None,
                    (Write::AutoContinue(_), Err(error)) =>
                        Some(Notification::error(tr_shared("auto_continue_toggle_failed", &[("why", &Self::fetch_failure(&error))]))),
                    (Write::Description(_), Ok(value)) => { self.description_saved(&target, &value, window, cx); None }
                    (Write::Description(_), Err(error)) => Some(Notification::error(self.description_failed(&target, &error))),
                    (Write::Dismiss(_), Ok(_)) => None,
                    (Write::Dismiss(_), Err(error)) => {
                        self.sidebar.deleting.remove(&target);
                        self.sidebar.dismissing.remove(&target);
                        Some(Notification::error(format!("{}: {}", tr("session_dismiss"), Self::fetch_failure(&error))))
                    }
                };
                if let Some(note) = note { window.push_notification(note, cx); }
                if let Some(warnings) = warnings { window.push_notification(Notification::warning(warnings), cx); }
                cx.notify();
            }
        }
    }

    // ── Desenho ──

    /// Cabeçalho do grupo de projeto: ▾, rótulo, contagem e quantos aguardam; clicar recolhe. O `AccordionTrigger` anuncia
    /// aberto/fechado e entra no Tab com Enter e Espaço, como os disparadores das configurações.
    /// `count`: as sessões que a seção mostra, com os grupos juntados.
    pub(super) fn render_group_header(&self, key: &str, label: String, count: usize, awaiting: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = !self.sidebar.collapsed.contains(key);
        self.group_trigger(key, key, label, open, Some(count), awaiting, window, cx)
    }

    /// "Ocultas (N)": o mesmo cabeçalho, aberto quando a chave está no arquivo. `place` separa o id de foco
    /// de cada lugar (barra, cada coluna da bandeja); abrir e fechar segue um interruptor só.
    pub(super) fn render_hidden_header(&self, place: &str, count: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let label = tr("sidebar_hidden_group").replace("{n}", &count.to_string());
        self.group_trigger(HIDDEN_GROUP, &format!("{HIDDEN_GROUP}/{place}"), label, self.hidden_open(), None, 0, window, cx)
    }

    /// Alça de foco compartilhada entre o gatilho do grupo e o `splice_focusable` da lista virtualizada.
    pub(super) fn group_focus_handle(id_key: &str, window: &mut Window, cx: &mut App) -> FocusHandle {
        window.use_keyed_state(SharedString::from(format!("group-{id_key}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone()
    }

    /// `count` ausente: o rótulo já leva a contagem. `id_key` é o id do elemento; `key`, o interruptor.
    #[allow(clippy::too_many_arguments)]
    fn group_trigger(&self, key: &str, id_key: &str, label: String, open: bool, count: Option<usize>, awaiting: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!("group-{id_key}"));
        let focus = Self::group_focus_handle(id_key, window, cx);
        let (key, weak) = (key.to_owned(), cx.entity().downgrade());
        let trigger = AccordionTrigger::new(id).open(open).track_focus(&focus).aria_label(count.map_or_else(|| label.clone(), |n| format!("{label} · {n}")));
        group_header_look(trigger, label, open, count, awaiting)
            .cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
            .on_change(move |_, _, _, cx| { let _ = weak.update(cx, |this, cx| this.toggle_group(key.clone(), cx)); })
            .into_any_element()
    }

    /// A faixa de chips sob a busca: clicar filtra por aquele grupo ou máquina; clicar de novo limpa.
    pub(super) fn render_list_chips(&self, chips: &[ListChip], active: Option<&str>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if chips.is_empty() { return None; }
        let row = div().flex_shrink_0().px(px(8.)).pb(px(6.)).flex().flex_wrap().gap(px(4.)).children(chips.iter().map(|chip| {
            let on = active == Some(chip.id.as_str());
            let id = chip.id.clone();
            let spoken = tr_shared("chips_filter_by", &[("name", chip.label.as_str())]);
            let mark = match chip.icon {
                Some(icon) => chrome::small_icon(icon, 12., chip.color).into_any_element(),
                None => div().size(px(7.)).flex_shrink_0().rounded_full().bg(chip.color).into_any_element(),
            };
            Button::new(SharedString::from(format!("list-chip-{}", chip.id))).xsmall().h(px(22.)).px(px(8.)).rounded(px(11.))
                .custom(ButtonCustomVariant::new(cx).color(if on { chip.color.opacity(0.2) } else { theme::inset() })
                    .foreground(if on { chip.color } else { theme::muted() }).hover(chip.color.opacity(0.12)).active(chip.color.opacity(0.2)))
                .border_1().border_color(if on { chip.color } else { transparent_black() })
                .selected(on).accessibility_label(spoken.clone()).tooltip(spoken)
                .child(div().max_w(px(150.)).flex().items_center().gap(px(5.)).child(mark)
                    .child(div().min_w_0().truncate().text_size(px(11.5)).child(chip.label.clone())))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_chip(id.clone(), cx)))
        }));
        Some(popup::anchor(row, crate::tour::anchors::FILTER_CHIPS).into_any_element())
    }

    /// Escopo "Todas as sessões" com o seletor Agrupar (no web mora no popover do ⋯ do topo, que o nativo não tem).
    pub(super) fn render_group_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = appearance::get().sidebar_group;
        let weak = cx.entity().downgrade();
        Button::new("sidebar-group").ghost().xsmall().icon(IconName::Layers)
            .tooltip(tr("sidebar_group_by")).accessibility_label(tr("sidebar_group_by"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let pick = |label: &str, value: appearance::SidebarGroup| {
                    let weak = weak.clone();
                    PopupMenuItem::new(tr(label)).checked(current == value).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_group(value, cx));
                    })
                };
                menu_style(menu).label(tr("sidebar_group_by")).item(pick("sidebar_group_none", appearance::SidebarGroup::None))
                    .item(pick("sidebar_group_project", appearance::SidebarGroup::Project))
                    .item(pick("sidebar_group_machine", appearance::SidebarGroup::Machine))
            })
    }

}

/// Apresentação da T37; teclado, foco e submenus continuam pertencendo ao kit.
pub(super) fn menu_style(menu: PopupMenu) -> PopupMenu {
    use gpui_kit::component::menu::PopupMenuAppearance;
    menu.appearance(PopupMenuAppearance::default()
        .surface_style(menu_surface_look())
        .list_style(menu_list_look())
        .item_height(menu_item_height())
        .fit_window()
        .item_style(menu_item_look())
        .separator_style(StyleRefinement::default().flex_shrink_0().border_b_0().h(px(1.)).mx(px(-popup::INSET)).my(px(2.)).bg(theme::border()))
        .label_renderer(|label, _, _| menu_label(label.to_string()))
        .key_renderer(|key, _, _| popup::key_hint("").child(key.appearance(false))))
}

// As partes do `menu_style` em separado: a miniatura da novidade "ocultar da lista" monta o menu com as mesmas.
pub(crate) fn menu_surface_look() -> StyleRefinement {
    StyleRefinement::default().rounded(px(12.)).border_1().border_color(theme::glass_border())
        .bg(theme::raised()).text_color(theme::text()).shadow(theme::popover_shadow())
}

pub(crate) fn menu_list_look() -> StyleRefinement { StyleRefinement::default().p(px(popup::INSET)).gap(px(2.)) }

pub(crate) fn menu_item_look() -> StyleRefinement {
    // Num menu que rola, o item não encolhe para caber: a rolagem leva ao resto.
    StyleRefinement::default().flex_shrink_0().px(px(8.)).rounded(px(7.)).text_size(px(13.)).line_height(relative(1.25))
}

pub(crate) fn menu_item_height() -> Pixels { px(28.25) }

pub(crate) fn menu_label(label: String) -> Div { popup::title(label, Some("esc")).w_full() }

/// O cabeçalho de grupo da barra sem foco nem clique: ▾, rótulo, contagem e quantos aguardam. A tela o veste num
/// `AccordionTrigger`; a miniatura da novidade, num `div`.
pub(crate) fn group_header_look<E: Styled + ParentElement + IntoElement>(el: E, label: String, open: bool, count: Option<usize>, awaiting: usize) -> E {
    el.flex_shrink_0().mt(px(8.)).h(px(28.)).px(px(8.)).rounded(px(8.)).border_1().border_color(transparent_black())
        .flex().items_center().gap(px(6.))
        .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint()))
        .child(div().min_w_0().truncate().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(label))
        .when_some(count, |el, n| el.child(div().flex_shrink_0().font_family(theme::MONO).text_size(px(11.)).text_color(theme::faint()).child(n.to_string())))
        .when(awaiting > 0, |el| el.child(div().flex_shrink_0().font_family(theme::MONO).text_size(px(11.)).text_color(theme::warning())
            .child(format!("{awaiting} {}", tr("sidebar_awaiting_short")))))
}

/// O mesmo menu no clique direito da linha, no ⋯ e na aba, para a sessão de qualquer máquina (`server` é a chave dela).
pub(super) fn session_menu(hangar: WeakEntity<Hangar>, server: String, session: SessionInfo) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let target = Target::new(&server, &session.name);
    move |menu, window, cx| {
        let Some(entity) = hangar.upgrade() else { return menu };
        // Sem nome, processo nem turno próprios para renomear, fechar ou interromper: o menu do orquestrador só leva ao árbitro.
        if session.orq() {
            let missing = entity.read(cx).arbiter_of(&target).is_none();
            let (hangar, target) = (hangar.clone(), target.clone());
            return menu_style(menu).min_w(px(240.)).label(session.name.clone())
                .item(PopupMenuItem::new(tr_shared("orq_talk_to_arbiter", &[])).disabled(missing)
                    .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| this.open_arbiter(&target, window, cx)); }));
        }
        // As outras sessões da mesma máquina, na ordem da barra sem o filtro, são as candidatas do encadear (web:
        // `chainCandidates`, que lê os grupos inteiros daquele servidor): o vínculo é resolvido pelo backend dela. As ocultas
        // da lista também servem, depois das outras, na ordem do grupo "Ocultas".
        let others = |hangar: &Hangar, target: &Target| -> Vec<String> {
            let sessions = hangar.sessions_of(&target.server);
            let l = layout(sessions, "", Hangar::by_project(), &hangar.sidebar.hidden_on(&target.server), hangar.machine_ranks(&target.server).as_ref(), false);
            let hidden = hidden_group(&[(target.server.as_str(), sessions, "")], &hangar.sidebar.deleting, false);
            l.waiting.iter().copied().chain(l.groups.iter().flat_map(|g| g.sessions.iter().copied())).chain(hidden.into_iter().map(|(_, s)| s))
                .filter(|s| s.name != target.name).map(|s| s.name.clone()).collect()
        };
        let invite = entity.read(cx).invite_target(&target);
        // Convite não tem Silenciar, então nada a atualizar na posição dele.
        if !invite {
            let seen = RefCell::new(entity.read(cx).sidebar.menu_for(&target));
            let (weak, again) = (hangar.clone(), target.clone());
            cx.observe_in(&entity, window, move |menu, entity, _, cx| {
                let now = entity.read(cx).sidebar.menu_for(&again);
                if *seen.borrow() == now { return; }
                *seen.borrow_mut() = now.clone();
                // Atualiza só Silenciar: o submenu aberto mantém entidade, seleção e foco.
                menu.replace_item(2, mute_item(&weak, &again, now), cx);
            }).detach();
        }
        let view = entity.read(cx).sidebar.menu_for(&target);
        let list = others(entity.read(cx), &target);
        let group = entity.read(cx).group_candidates(&target, cx);
        let active = entity.read(cx).is_active_key(&target.server);
        let lead = entity.read(cx).lead_choice(&target);
        // O grupo `orq` vive numa máquina só: a linha do orquestrador está entre as dela.
        let orq_group = entity.read(cx).sessions_of(&target.server).iter().any(|s| s.orq() && s.pair_gid.is_some() && s.pair_gid == session.pair_gid);
        let group_tag = group_tag_offered(&session, invite, orq_group);
        let machine_move = (!invite).then(|| entity.read(cx).machine_move_item(&hangar, &target, &session)).flatten();
        fill_menu(menu, &hangar, &target, &session, Access { invite, active, group_tag, machine_move }, view, list, group, lead, window, cx)
    }
}

/// O que o menu de uma linha pode oferecer: convite só o que é da própria sessão; `active` diz se a máquina é a ativa;
/// `group_tag`, se leva "Etiqueta do grupo…" (`group_tag_offered`); `machine_move`, o item de continuar em outra máquina.
struct Access { invite: bool, active: bool, group_tag: bool, machine_move: Option<PopupMenuItem> }

/// A aba de grupo (2+ membros) onde a sessão está: a chave dele, se ela já é a principal e se há escolha à mão.
struct LeadChoice { key: String, front: bool, chosen: bool }

impl Hangar {
    fn lead_choice(&self, target: &Target) -> Option<LeadChoice> {
        let groups = self.tab_groups();
        let group = groups.iter().find(|g| g.members.len() > 1 && g.members.contains(target))?;
        let key = group.key.clone()?;
        Some(LeadChoice { front: group.members[0] == *target, chosen: self.sidebar.group_leads.contains_key(&key), key })
    }
}

fn mute_item(hangar: &WeakEntity<Hangar>, target: &Target, mute: Option<Mute>) -> PopupMenuItem {
    match mute {
        Some(Mute::Known(muted)) => {
            let (hangar, target) = (hangar.clone(), target.clone());
            PopupMenuItem::new(tr(if muted { "sidebar_unmute" } else { "sidebar_mute" }))
                .on_click(move |_, _, cx| { let _ = hangar.update(cx, |this, cx| this.write(target.clone(), Write::Mute(!muted), cx)); })
        }
        // Sem leitura confirmada o item não grava: carregando mostra "…", falha mostra o motivo.
        Some(Mute::Failed(reason)) => PopupMenuItem::new(tr("sidebar_mute_unread").replace("{n}", &reason)).disabled(true),
        Some(Mute::Loading) | None => PopupMenuItem::new(format!("{}…", tr("sidebar_mute"))).disabled(true),
    }
}

/// "Ocultar da lista" / "Mostrar na lista". Esperando você não oculta: o servidor tiraria a marca na rodada seguinte.
fn hide_item(hangar: &WeakEntity<Hangar>, target: &Target, session: &SessionInfo) -> PopupMenuItem {
    let hidden = session.hidden_from_list;
    let waiting = !hidden && (session.state == "awaiting_input" || session.pending_questions > 0);
    let label = tr(if hidden { "sidebar_show" } else { "sidebar_hide" });
    let label = if waiting { format!("{label} · {}", tr("sidebar_hide_waiting")) } else { label };
    let (hangar, target) = (hangar.clone(), target.clone());
    PopupMenuItem::new(label).disabled(waiting).on_click(move |_, window, cx| {
        let _ = hangar.update(cx, |this, cx| if hidden { this.write(target.clone(), Write::Show, cx) } else { this.hide_session(target.clone(), window, cx) });
    })
}

/// Como a linha sai da lista pelo menu: a sessão de fora nunca se fecha daqui (é da outra pessoa), só se sai do par.
#[derive(Debug, PartialEq)]
enum MenuExit { Close, LeavePair(api::dto::OutsideMark), Nothing }

fn menu_exit(session: &SessionInfo) -> MenuExit {
    match &session.outside {
        Some(mark) => MenuExit::LeavePair(mark.clone()),
        None if session.read_only() => MenuExit::Nothing,
        None => MenuExit::Close,
    }
}

/// "Desfazer par com <dono>" da sessão própria, um por par.
fn undo_items(hangar: &WeakEntity<Hangar>, target: &Target, pairs: &[api::dto::PairExternalEntry]) -> Vec<PopupMenuItem> {
    pairs.iter().map(|p| {
        let (hangar, target, p) = (hangar.clone(), target.clone(), p.clone());
        let label = tr_shared("pair_undo_own", &[("dono", p.shown_name())]);
        PopupMenuItem::element(move |_, _| div().text_color(theme::danger()).child(label.clone())).on_click(move |_, window, cx| {
            let mark = api::dto::OutsideMark { own: target.server.clone(), alias: p.alias.clone(), owner: p.shown_name().to_owned() };
            let _ = hangar.update(cx, |this, cx| this.confirm_leave_pair(mark, p.session.clone(), false, window, cx));
        })
    }).collect()
}

/// "Liberar para <dono>": o par tem acesso completo e esta sessão ainda espera o clique.
fn release_items(hangar: &WeakEntity<Hangar>, target: &Target, pairs: &[api::dto::PairExternalEntry]) -> Vec<PopupMenuItem> {
    pairs.iter().filter(|p| p.pending).map(|p| {
        let (hangar, target, alias) = (hangar.clone(), target.clone(), p.alias.clone());
        PopupMenuItem::new(tr_shared("pair_release", &[("dono", p.shown_name())]))
            .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| this.release_pair(target.clone(), alias.clone(), window, cx)); })
    }).collect()
}

#[allow(clippy::too_many_arguments)]
fn fill_menu(menu: PopupMenu, hangar: &WeakEntity<Hangar>, target: &Target, session: &SessionInfo, access: Access, mute: Option<Mute>,
    others: Vec<String>, group: Vec<(Target, String)>, lead: Option<LeadChoice>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let item = |label: String, act: fn(&mut Hangar, Target, &mut Window, &mut Context<Hangar>)| {
        let (hangar, target) = (hangar.clone(), target.clone());
        PopupMenuItem::new(label).on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| act(this, target.clone(), window, cx)); })
    };
    let invite = access.invite;
    let cwd = session.cwd.clone().filter(|c| !c.is_empty());
    // A sessão da outra pessoa (de fora no grupo, ou só leitura): copiar a pasta e, de fora, sair do par; o resto é dela.
    let leave = match menu_exit(session) {
        MenuExit::Close => None,
        MenuExit::Nothing => Some(None),
        MenuExit::LeavePair(mark) => {
            let label = tr_shared("pair_leave_outside", &[("dono", &mark.owner)]);
            let (hangar, name) = (hangar.clone(), session.name.clone());
            Some(Some(PopupMenuItem::element(move |_, _| div().text_color(theme::danger()).child(label.clone()))
                .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| this.confirm_leave_pair(mark.clone(), name.clone(), true, window, cx)); })))
        }
    };
    if let Some(leave) = leave {
        return menu_style(menu).min_w(px(240.)).label(session.name.clone())
            .when_some(cwd, |menu, cwd| menu.item(PopupMenuItem::new(tr("sidebar_copy_cwd"))
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(cwd.clone())))))
            .when_some(leave, |menu, leave| menu.separator().item(leave));
    }
    // No convite o item de fechar vira "Parar de acompanhar": sai só deste aparelho, nunca fecha a sessão do dono. Com o convite
    // como servidor ativo ele não sai daqui (a troca de ativo é das configurações).
    let label = exit_label(session, invite);
    let fell = !invite && fallen(session);
    let busy = fell && hangar.upgrade().is_some_and(|e| e.read(cx).sidebar.reopening.contains(target));
    let close = {
        let (hangar, target, life) = (hangar.clone(), target.clone(), session.lifecycle_id.clone());
        PopupMenuItem::element(move |_, _| div().text_color(theme::danger()).child(label.clone())).disabled((invite && access.active) || busy)
            .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| if fell { this.dismiss_target(target.clone(), life.clone(), cx) } else { this.close_target(target.clone(), window, cx) }); })
    };
    let reopens: Vec<PopupMenuItem> = if invite { &[][..] } else { reopen_choices(session) }.iter().map(|choice| {
        let label = if busy { format!("{}…", choice.label()) } else { choice.label() };
        let (hangar, target, continue_turn, life) = (hangar.clone(), target.clone(), choice.continues(), session.lifecycle_id.clone());
        PopupMenuItem::new(label).disabled(busy)
            .on_click(move |_, _, cx| { let _ = hangar.update(cx, |this, cx| this.reopen_with(target.clone(), continue_turn, life.clone(), cx)); })
    }).collect();
    // O ✓ é o que vale na sessão; o clique grava o contrário e a linha seguinte da lista traz a marca nova.
    let auto_continue = (!fell && auto_continue_offered(session)).then(|| {
        let (hangar, target, on) = (hangar.clone(), target.clone(), !session.auto_continue_off);
        PopupMenuItem::new(tr_shared("auto_continue_toggle", &[])).checked(on)
            .on_click(move |_, _, cx| { let _ = hangar.update(cx, |this, cx| this.write(target.clone(), Write::AutoContinue(!on), cx)); })
    });
    let pairs = session.outside_pairs().into_owned();
    let (undo_weak, undo_target) = (hangar.clone(), target.clone());
    let git = has_git(session);
    let chain_label = match &session.then_target {
        Some(target) => tr("sidebar_chained_to").replace("{n}", target),
        None => tr("sidebar_chain"),
    };
    let (weak, chain_from, current) = (hangar.clone(), target.clone(), session.then_target.clone());
    let (group_weak, group_origin, leave) = (hangar.clone(), target.clone(), super::grouping::can_leave(session));
    // "Com resumo" abre o criar, travado na máquina dela; "A mesma conversa" leva esta conversa para a conta escolhida.
    let (baton_weak, baton_target, baton_cwd) = (hangar.clone(), target.clone(), session.cwd.clone());
    let (same_weak, same_target, idle) = (hangar.clone(), target.clone(), session.state == "idle");
    // Só quem tem as duas superfícies troca de modo, e só parado (o backend responde 409 fora disso); o rótulo é o destino.
    let mode = super::create::has_surfaces(&session.provider).then(|| {
        let label = web(if session.headless { "modo_abrir_no_terminal" } else { "modo_continuar_sem_terminal" });
        let idle = session.state == "idle";
        let label = if idle { label } else { format!("{label} · {}", web("modo_so_ociosa")) };
        item(label, |this, target, window, cx| this.confirm_mode(target, window, cx)).disabled(!idle)
    });
    // Relança na mesma conversa com o comando de hoje (plugin, nome, conta); só parada, como a troca de modo. O Codex só
    // sem terminal: com terminal o servidor recusa.
    let reload = (session.provider == "claude" || session.provider == "codex" && session.headless).then(|| {
        let label = if idle { tr("reload") } else { format!("{} · {}", tr("reload"), web("modo_so_ociosa")) };
        item(label, |this, target, window, cx| this.confirm_reload(target, window, cx)).disabled(!idle)
    });
    // O convite só alcança as rotas da própria sessão, como o menu do web: silenciar, editor, encadear, agrupar, modo e bastão
    // são do servidor inteiro ou mexem no processo do dono.
    menu_style(menu).min_w(px(240.)).label(session.name.clone())
        .item(item(tr("sidebar_rename"), |this, target, window, cx| this.start_session_rename(target, window, cx)))
        // Depois do Silenciar, para o `replace_item(2, …)` continuar achando ele.
        .when(!invite, |menu| menu.item(mute_item(hangar, target, mute))
            .item(hide_item(hangar, target, session))
            .item(item(tr_shared("compartilhar_menu", &[]), |this, target, window, cx| this.open_share_dialog(target, window, cx)))
            .item(item(tr("par_menu"), |this, target, window, cx| this.open_pair_accept_dialog(Some(target), None, window, cx))))
        .when_some(cwd, |menu, cwd| menu
            .item(PopupMenuItem::new(tr("sidebar_copy_cwd")).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(cwd.clone()))))
            .when(!invite, |menu| menu.item(item(tr("sidebar_open_editor"), |this, target, _, cx| this.write(target, Write::Editor, cx)))))
        .when(!invite && session.scheduled.is_some(), |menu| menu.item(item(tr_shared("scheduled_open_task", &[]),
            |this, target, window, cx| this.open_scheduled_on(&target.server, window, cx))))
        .when(git, |menu| {
            let (weak, target) = (hangar.clone(), target.clone());
            menu.separator()
                .item(item(tr("sidebar_git"), |this, target, window, cx| this.open_git(target, window, cx)))
                .item(item(tr("sidebar_git_pull"), |this, target, window, cx| this.git_write(target, GitWrite::Pull, window, cx)))
                .submenu(tr("sidebar_switch_branch"), window, cx, move |menu, window, cx| branch_menu(menu, &weak, &target, window, cx))
        })
        .when(!invite, |menu| menu.separator()
            .submenu(chain_label, window, cx, move |menu, _, _| fill_chain(menu, &weak, &chain_from, current.clone(), &others))
            // Mesmo diálogo do arrastar, para quem não arrasta (e o teclado).
            .submenu(tr("group_with"), window, cx, move |menu, _, _| super::grouping::fill_group(menu, &group_weak, &group_origin, &group))
            .when(leave, |menu| menu.item(item(tr("group_leave"), |this, target, window, cx| this.request_leave(target, window, cx))))
            // O mesmo editor do ⋯ e do clique direito no cabeçalho do bloco, para quem usa o teclado.
            .when(access.group_tag, |menu| menu.item(item(format!("{}…", tr_shared("group_tag_menu", &[])),
                |this, target, window, cx| this.open_group_tag_editor(target, window, cx))))
            .when_some(lead, |menu, LeadChoice { key, front, chosen }| {
                let (weak, again, auto, auto_key) = (hangar.clone(), target.clone(), hangar.clone(), key.clone());
                menu.when(!front, |menu| menu.item(PopupMenuItem::new(tr("group_make_lead")).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_group_lead(key.clone(), Some(again.clone()), cx));
                    })))
                    .when(chosen, |menu| menu.item(PopupMenuItem::new(tr("group_auto_lead")).on_click(move |_, _, cx| {
                        let _ = auto.update(cx, |this, cx| this.set_group_lead(auto_key.clone(), None, cx));
                    })))
            })
            .map(|menu| release_items(hangar, target, &pairs).into_iter().fold(menu, |menu, item| menu.item(item)))
            // Com vários pares, o desfazer vira submenu, um por dono.
            .map(|menu| if pairs.len() > 1 {
                menu.submenu(tr_shared("pair_undo_own", &[("dono", "…")]), window, cx, move |menu, _, _|
                    undo_items(&undo_weak, &undo_target, &pairs).into_iter().fold(menu_style(menu), |m, i| m.item(i)))
            } else { undo_items(hangar, target, &pairs).into_iter().fold(menu, |menu, item| menu.item(item)) })
            .separator()
            .when_some(mode, |menu, mode| menu.item(mode))
            .when_some(reload, |menu, reload| menu.item(reload))
            .when_some(auto_continue, |menu, auto_continue| menu.item(auto_continue))
            .submenu(tr("sidebar_baton"), window, cx, move |menu, window, cx| {
                let (hangar, target, cwd) = (baton_weak.clone(), baton_target.clone(), baton_cwd.clone());
                let menu = menu_style(menu).min_w(px(200.)).item(PopupMenuItem::new(tr("sidebar_baton_summary")).on_click(move |_, window, cx| {
                    let baton = super::create::Baton { name: target.name.clone(), cwd: cwd.clone(), server: target.server.clone() };
                    let _ = hangar.update(cx, |this, cx| {
                        this.focus_origin(&target, window, cx);
                        this.open_new_session(Some(baton), window, cx);
                    });
                }));
                // Sem leitura de contas a sessão não muda de conta (motor, Codex, outro agente): fica só o resumo.
                let shows = same_weak.upgrade().is_some_and(|e| e.read(cx).sidebar.accounts_for(&same_target).is_some());
                let (weak, target) = (same_weak.clone(), same_target.clone());
                menu.when(shows, |menu| menu.submenu(tr("sidebar_same"), window, cx, move |menu, window, cx| accounts_menu(menu, &weak, &target, idle, window, cx)))
            }))
        .when_some(access.machine_move, |menu, item| menu.item(item))
        .separator()
        .map(|menu| reopens.into_iter().fold(menu, |menu, reopen| menu.item(reopen)))
        .item(close)
}

/// Sessão de terminal que o sistema derrubou (falta de memória ou queda): a linha fica para reabrir ou dispensar.
pub(super) fn fallen(session: &SessionInfo) -> bool {
    session.state == "dead" && matches!(session.problema.as_deref(), Some("terminal_out_of_memory" | "terminal_died"))
}

/// O continuar sozinho depois de queda passageira vale para Claude e Codex.
fn auto_continue_offered(session: &SessionInfo) -> bool { matches!(session.provider.as_str(), "claude" | "codex") }

/// Os jeitos de reabrir a caída: o Reabrir e o "Reabrir e continuar", que manda o turno cortado seguir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReopenChoice { Reopen, ReopenAndContinue }

impl ReopenChoice {
    pub(super) fn label(self) -> String {
        match self { Self::Reopen => tr("session_reopen"), Self::ReopenAndContinue => tr_shared("session_reopen_continue", &[]) }
    }

    pub(super) fn continues(self) -> bool { self == Self::ReopenAndContinue }
}

pub(super) fn reopen_choices(session: &SessionInfo) -> &'static [ReopenChoice] {
    if fallen(session) { &[ReopenChoice::Reopen, ReopenChoice::ReopenAndContinue] } else { &[] }
}

/// O "Reabrir e continuar" reabriu, mas o continue não saiu (`continued: false` com `code`): o motivo, com a frase do teto.
fn reopen_continue_refused(value: &Value) -> Option<String> {
    if value.get("continued").and_then(Value::as_bool) != Some(false) { return None; }
    let code = value.get("code").and_then(Value::as_str).unwrap_or_default();
    Some(super::auto_continue_capped_text(code).unwrap_or_else(|| tr_shared("session_reopen_continue_failed", &[("code", code)])))
}

/// O item que tira a linha da lista: o convite para de acompanhar; a caída é só dispensada.
fn exit_label(session: &SessionInfo, invite: bool) -> String {
    if invite { tr_shared("convite_parar", &[]) } else if fallen(session) { tr("session_dismiss") } else { tr("sidebar_close") }
}

/// O submenu de branches se refaz sozinho quando a leitura chega: refazer o menu de cima fecharia o submenu aberto.
fn branch_menu(menu: PopupMenu, hangar: &WeakEntity<Hangar>, target: &Target, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(entity) = hangar.upgrade() else { return menu };
    let seen = RefCell::new(entity.read(cx).sidebar.branches_for(target));
    let now = seen.borrow().clone();
    let (weak, owner) = (hangar.clone(), target.clone());
    cx.observe_in(&entity, window, move |menu, entity, window, cx| {
        let now = entity.read(cx).sidebar.branches_for(&owner);
        if *seen.borrow() == now { return; }
        *seen.borrow_mut() = now.clone();
        let (weak, owner) = (weak.clone(), owner.clone());
        menu.rebuild(window, cx, move |menu, _, _| fill_branches(menu, &weak, &owner, now));
    }).detach();
    fill_branches(menu, hangar, target, now)
}

/// Submenu "Trocar branch": o estado da leitura feita ao abrir o menu; a atual com ✓ e sem ação.
fn fill_branches(menu: PopupMenu, hangar: &WeakEntity<Hangar>, target: &Target, branches: Option<Branches>) -> PopupMenu {
    let menu = menu_style(menu).min_w(px(240.)).label(tr("sidebar_switch_branch"));
    let list = match branches {
        Some(Branches::Known(list)) => list,
        // Falha em vermelho, não no cinza do "carregando…": é um estado, não uma espera.
        Some(Branches::Failed(reason)) => {
            let text = tr("sidebar_branches_failed").replace("{n}", &reason);
            return menu.item(PopupMenuItem::element(move |_, _| div().text_color(theme::danger()).child(text.clone())).disabled(true));
        }
        Some(Branches::Loading) | None => return menu.item(PopupMenuItem::new(tr("sidebar_loading")).disabled(true)),
    };
    if list.branches.is_empty() { return menu.item(PopupMenuItem::new(tr("sidebar_no_branches")).disabled(true)); }
    list.branches.iter().fold(menu.max_h(px(260.)).scrollable(true), |menu, branch| {
        let current = list.current.as_deref() == Some(branch.as_str());
        let (hangar, target, branch, dirty) = (hangar.clone(), target.clone(), branch.clone(), list.dirty);
        menu.item(mono_item(branch.clone(), current).on_click(move |_, window, cx| {
            if current { return; }
            let _ = hangar.update(cx, |this, cx| this.pick_branch(target.clone(), branch.clone(), dirty, window, cx));
        }))
    })
}

/// Submenu "A mesma conversa": refeito quando a leitura das contas chega, como o de branches.
fn accounts_menu(menu: PopupMenu, hangar: &WeakEntity<Hangar>, target: &Target, idle: bool, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(entity) = hangar.upgrade() else { return menu };
    let seen = RefCell::new(entity.read(cx).sidebar.accounts_for(target));
    let now = seen.borrow().clone();
    let (weak, owner) = (hangar.clone(), target.clone());
    cx.observe_in(&entity, window, move |menu, entity, window, cx| {
        let now = entity.read(cx).sidebar.accounts_for(&owner);
        if *seen.borrow() == now { return; }
        *seen.borrow_mut() = now.clone();
        let (weak, owner) = (weak.clone(), owner.clone());
        menu.rebuild(window, cx, move |menu, _, cx| fill_accounts(menu, &weak, &owner, idle, now, cx));
    }).detach();
    fill_accounts(menu, hangar, target, idle, now, cx)
}

fn fill_accounts(menu: PopupMenu, hangar: &WeakEntity<Hangar>, target: &Target, idle: bool, accounts: Option<Accounts>, cx: &App) -> PopupMenu {
    let menu = menu_style(menu).min_w(px(200.)).label(tr("sidebar_same"));
    // Trocar reinicia o processo: com a sessão trabalhando ou perguntando, só o motivo.
    if !idle { return menu.item(PopupMenuItem::new(web("modo_so_ociosa")).disabled(true)); }
    let (list, notice) = match accounts {
        Some(Accounts::Known(list, notice)) => (list, notice),
        Some(Accounts::Failed(reason)) => {
            let text = tr("sidebar_accounts_failed").replace("{n}", &reason);
            return menu.item(PopupMenuItem::element(move |_, _| div().text_color(theme::danger()).child(text.clone())).disabled(true));
        }
        Some(Accounts::Loading) | None => return menu.item(PopupMenuItem::new(tr("sidebar_loading")).disabled(true)),
    };
    let menu = menu.when_some(notice, |menu, text| menu
        .item(PopupMenuItem::element(move |_, _| div().text_color(theme::danger()).whitespace_normal().child(text.clone())).disabled(true))
        .separator());
    if list.is_empty() { return menu.item(PopupMenuItem::new(tr("sidebar_no_accounts")).disabled(true)); }
    let returning = hangar.upgrade().is_some_and(|entity| entity.read(cx).target_session(target)
        .is_some_and(|s| s.engine.as_deref().is_some_and(|e| !e.is_empty())));
    list.into_iter().fold(menu.max_h(px(260.)).scrollable(true), |menu, target_row| {
        let disabled = target_row.unusable();
        let AccountTarget { path, label, pct, low, full, engine_account, login } = target_row;
        let (hangar, target) = (hangar.clone(), target.clone());
        // O % da janela mais cheia ao lado do nome; esgotada não aceita a conversa, acabando aceita com aviso na confirmação.
        let name = if returning && engine_account.is_none() { tr("sidebar_return_claude_account").replace("{n}", &label) }
            else if engine_account.is_some() { format!("ChatGPT · {label}") } else { label.clone() };
        let text = match pct { Some(pct) => format!("{name} · {pct:.0}%"), None => name };
        let text = if login == Some(false) { format!("{text} · {}", web("conta_sem_login_rotulo")) }
            else if full { format!("{text} · {}", tr("sidebar_account_full")) } else if low { format!("{text} · {}", tr("sidebar_account_low")) } else { text };
        let warn = pct.filter(|_| low);
        menu.item(PopupMenuItem::new(text).disabled(disabled).on_click(move |_, window, cx| {
            let _ = hangar.update(cx, |this, cx| match &engine_account {
                Some(account) => this.confirm_engine_account(target.clone(), account.clone(), label.clone(), warn, window, cx),
                None => this.confirm_account(target.clone(), path.clone(), label.clone(), warn, window, cx),
            });
        }))
    })
}

/// Nome de branch ou de sessão em fonte mono, como o web; o atual com ✓ e na cor de destaque.
pub(super) fn mono_item(text: String, current: bool) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| div().font_family(theme::MONO).text_size(px(13.)).when(current, |el| el.text_color(theme::accent_text())).child(text.clone()))
        .checked(current)
}

/// Submenu do encadear: as outras sessões (✓ no alvo atual) e, com alvo, o Remover vínculo.
fn fill_chain(menu: PopupMenu, hangar: &WeakEntity<Hangar>, from: &Target, current: Option<String>, others: &[String]) -> PopupMenu {
    let menu = menu_style(menu).label(tr("sidebar_chain"));
    let menu = if others.is_empty() { menu.item(PopupMenuItem::new(tr("sidebar_no_other")).disabled(true)) } else {
        others.iter().fold(menu.min_w(px(220.)).max_h(px(260.)).scrollable(true), |menu, target| {
            let (hangar, from, target) = (hangar.clone(), from.clone(), target.clone());
            menu.item(mono_item(target.clone(), current.as_deref() == Some(target.as_str())).on_click(move |_, window, cx| {
                let _ = hangar.update(cx, |this, cx| this.start_chain(from.clone(), target.clone(), window, cx));
            }))
        })
    };
    let (hangar, from) = (hangar.clone(), from.clone());
    menu.when(current.is_some(), |menu| menu.separator().item(PopupMenuItem::element(|_, _| div().text_color(theme::danger()).child(tr("sidebar_unlink")))
        .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| this.git_write(from.clone(), GitWrite::Unlink, window, cx)); })))
}

/// A barra recolhida mora no mesmo arquivo dos grupos recolhidos: é mais uma coisa recolhida.
const RAIL_KEY: &str = "sidebar:rail";
pub(super) const RAIL_WIDTH: f32 = 56.;
/// Caracteres de cada linha do nome no trilho, como o `RAIL_MAX` do web.
const RAIL_MAX: usize = 8;

/// O `railLabel` do web: o nome partido nos separadores, a primeira palavra em cima e o resto embaixo, oito caracteres cada.
fn rail_label(name: &str) -> (String, String) {
    let parts: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).collect();
    let cut = |s: &str| s.chars().take(RAIL_MAX).collect::<String>();
    match parts.split_first() {
        None => (if name.is_empty() { "?".into() } else { cut(name) }, String::new()),
        Some((first, rest)) => (cut(first), cut(&rest.join("-"))),
    }
}

/// O que o avatar mostra de uma sessão: o orquestrador não roda agente, fica com a marca do Hangar.
pub(super) fn session_look(session: &SessionInfo) -> chrome::AvatarLook {
    session_look_as(session, session.shown_state(), session.limited == Some(true))
}

/// O mesmo, com o estado de outra fonte (o chat ao vivo no cabeçalho).
pub(super) fn session_look_as(session: &SessionInfo, state: &str, limited: bool) -> chrome::AvatarLook {
    let provider = if session.orq() { "orq" } else { session.provider.as_str() };
    chrome::AvatarLook::new(provider, session.engine.as_deref(), state, limited)
}

impl Hangar {
    /// A lista recolhida no trilho, como o Ctrl+B do web. Com abas não há barra para recolher.
    pub(super) fn rail(&self) -> bool {
        !appearance::get().navigation.tabs() && self.sidebar.is_collapsed(RAIL_KEY)
    }

    pub(super) fn nav_width(&self) -> f32 {
        let full = appearance::get().full_sidebar_width();
        match self.rail_progress() {
            Some(p) => full + (RAIL_WIDTH - full) * p,
            None if self.rail() => RAIL_WIDTH,
            None => full,
        }
    }

    /// Alça na borda direita da barra cheia, como a do web: a largura segue o ponteiro e fica gravada ao soltar.
    pub(super) fn nav_resize_handle(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        div().id("nav-resize").role(Role::Splitter).aria_label(tr("sidebar_resize"))
            .absolute().right_0().top_0().bottom_0().w(px(6.)).cursor_col_resize()
            .hover(|el| el.bg(theme::accent_dim()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.sidebar.resize = Some((f32::from(event.position.x), width));
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn nav_resizing(&self) -> bool { self.sidebar.resize.is_some() }

    pub(super) fn drag_nav(&mut self, x: f32, pressed: bool, cx: &mut Context<Self>) {
        let Some((start_x, start_width)) = self.sidebar.resize else { return };
        let mut next = appearance::get();
        next.sidebar_width = Some((start_width + x - start_x).clamp(appearance::SIDEBAR_MIN, appearance::SIDEBAR_MAX));
        if !pressed { self.sidebar.resize = None; }
        self.apply_appearance(next, !pressed, cx);
    }

    /// O avatar de uma linha da barra; durante a troca com o trilho fica parado, a animada é pintada fora da lista e não acompanharia a camada que some.
    pub(super) fn nav_avatar(&self, key: String, look: chrome::AvatarLook, size: f32) -> AnyElement {
        // Parada no primeiro quadro: sem quadro nenhum, a marca calma viraria o anel inteiro do movimento reduzido.
        if self.rail_progress().is_some() || self.sidebar.still_avatar.get() {
            return chrome::session_avatar(&look, size, look.is_calm().then_some((0., 0.))).into_any_element();
        }
        self.avatar_slot(panes::Area::Nav, key, look, size)
    }

    /// Quanto a troca andou rumo ao trilho, de 0 (lista cheia) a 1 (trilho); `None` parada.
    pub(super) fn rail_progress(&self) -> Option<f32> {
        let (start, to_rail) = self.sidebar.rail_anim?;
        if start.elapsed() >= motion::NAV_FOLD.total() { return None; }
        let t = motion::NAV_FOLD.ease(motion::NAV_FOLD.raw(start));
        Some(if to_rail { t } else { 1. - t })
    }

    /// Chamado no desenho da raiz: enquanto a troca anda, pede o quadro seguinte para a própria raiz, que dá a largura à
    /// área da barra e acorda as áreas; terminada, solta o relógio e não pede mais nada.
    pub(super) fn rail_frame(&mut self, window: &mut Window) {
        if self.sidebar.rail_anim.is_none() { return; }
        if self.rail_progress().is_none() { self.sidebar.rail_anim = None; return; }
        window.request_animation_frame();
    }

    pub(super) fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        if appearance::get().navigation.tabs() { return; }
        self.clear_hover();
        // Movimento reduzido troca direto; senão a largura anda de onde estiver agora.
        self.sidebar.rail_anim = (!cx.reduce_motion()).then(|| (Instant::now(), !self.rail()));
        self.toggle_group(RAIL_KEY.into(), cx);
    }

    /// Recolher/expandir, a última peça do rodapé nas duas formas da barra.
    /// `id` próprio de cada forma: na animação de recolher as duas aparecem juntas.
    pub(super) fn fold_button(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let rail = self.rail();
        Button::new(id).ghost().icon(chrome::small_icon(IconName::PanelLeft, 18., theme::muted()))
            .h(px(36.)).w(px(if rail { 40. } else { 36. })).flex_shrink_0().rounded(px(8.))
            .accessibility_label(web(if rail { "sessao_expandir_barra" } else { "sessao_recolher_barra" }))
            .tooltip(web(if rail { "sessao_expandir_atalho" } else { "sessao_recolher_atalho" }))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_rail(cx)))
    }

    /// O trilho de 56 px do web: a marca em cima, cada sessão como estado em cima e o nome em duas linhas mono embaixo,
    /// e no rodapé a nova sessão, o recolher e a conexão. Os cabeçalhos somem e nenhum grupo fica recolhido.
    pub(super) fn render_nav_rail(&self, selected_name: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let a = appearance::get();
        let fit_content = a.panels == appearance::Panels::Floating && a.sidebar_height == appearance::SidebarHeight::Content;
        // As opções da vista aberta, lidas uma vez por desenho.
        let (_, options) = super::grouping::list_options(a.navigation, &crate::row_layout::shared());
        let open = self.open_key();
        let rows: Vec<AnyElement> = self.rail_rows(cx).into_iter().map(|(remote, session)| {
            let selected = selected_name == Some(session.name.as_str()) && open == remote;
            self.render_rail_row(session, selected, remote, options, cx)
        }).collect();
        let host = self.server_label(cx);
        let (on, enabled) = (self.new_chat_screen() && self.reopen.is_none(), self.api.is_some());
        let mut vault_chips = self.render_vault_chips(true, cx);
        vault_chips.extend(self.render_integration_chips(true, cx));
        vault_chips.extend(self.render_whatsapp_chips(true, cx));
        vault_chips.extend(self.render_login_expiring_rail(cx));
        div().w_full().min_h_0().flex().flex_col().items_center().when(!fit_content, |el| el.h_full())
            // O ponto do chip "N no Hangar" fica no canto da marca.
            .child(div().relative().h(px(44.)).w_full().flex_shrink_0().flex().items_center().justify_center()
                .child(self.render_health_icon(34., self.rail_progress().is_none_or(|p| p >= 0.5), cx))
                .children(self.render_hangar_chip(hangar_live::Chip::Dot, cx).map(|dot| div().absolute().top(px(6.)).right(px(8.)).child(dot))))
            // A tela sem sessão da barra aberta, só com o ícone.
            .child(div().id("rail-new-chat").flex_shrink_0().size(px(36.)).mb(px(4.)).flex().items_center().justify_center().rounded(px(8.))
                .role(Role::Button).aria_selected(on).aria_label(tr("new_chat_title"))
                .when(on, |el| el.bg(theme::selected_row()))
                .when(!enabled, |el| el.opacity(0.5))
                .when(enabled && !on, |el| el.cursor_pointer().hover(|el| el.bg(theme::hover())))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("new_chat_title")).build(window, cx))
                .child(chrome::small_icon(IconName::SquarePen, 16., theme::muted()))
                .when(enabled, |el| el.on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx)))))
            // A barra recolhida não mostra os cartões, e o agente fica esperando a resposta: fica à vista, fora
            // da rolagem da lista, com teto para várias máquinas em janela curta não tomarem a altura das sessões.
            .when(!vault_chips.is_empty(), |el| el.child(div().id("rail-vault").flex_shrink_0().w_full().max_h(px(84.)).mb(px(4.))
                .overflow_y_scroll().flex().flex_col().items_center().gap(px(4.)).children(vault_chips)))
            .child(div().id("session-list").min_h_0().w_full().overflow_y_scroll().track_scroll(&self.rows_scroll).px(px(3.)).flex().flex_col().gap(px(4.))
                .when(!fit_content, |el| el.flex_1())
                .children(rows))
            .child(div().w_full().flex_shrink_0().pt(px(8.)).pb(px(8.)).mt(px(4.)).border_t_1().border_color(theme::border())
                .flex().flex_col().items_center().gap(px(4.))
                // O CTA do web no trilho: o botão cheio de destaque, só com o +. Com a barra recolhida, o primeiro passo do
                // tour aponta para ele. Na troca de forma só a camada que está à vista marca a âncora (o corte de
                // `render_sidebar`): a do trilho, desenhada por último, tomaria a posição do botão da lista cheia.
                .child(div().flex_shrink_0().map(|el| if self.rail_progress().is_none_or(|p| p >= 0.5) { popup::anchor(el, crate::tour::anchors::NEW_SESSION) } else { el })
                    .child(Button::new("rail-new-session")
                        .custom(ButtonCustomVariant::new(cx).color(theme::accent()).foreground(theme::on_accent())
                        .hover(theme::accent().opacity(0.85)).active(theme::accent().opacity(0.75)))
                    .icon(chrome::small_icon(IconName::Plus, 16., theme::on_accent())).w(px(44.)).h(px(36.)).rounded(px(8.))
                    .tooltip(tr("create_title")).accessibility_label(tr("create_title")).disabled(self.api.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_session(None, window, cx)))))
                .child(self.fold_button("rail-fold", cx))
                .child(Button::new("rail-connection").ghost().size(px(36.)).rounded(px(8.)).tooltip(host).accessibility_label(tr("connection"))
                    .child(div().size(px(7.)).rounded_full().bg(if self.list_online { theme::success() } else { theme::warning() }))
                    .on_click(cx.listener(|this, _, window, cx| this.open_connection(window, cx)))))
            .into_any_element()
    }

    /// As sessões do trilho na ordem em que ele as desenha, com a máquina de cada uma (`None` a ativa); o número das
    /// sessões com o trilho à vista segue a mesma ordem.
    pub(super) fn rail_rows(&self, cx: &App) -> Vec<(Option<String>, SessionInfo)> {
        let mut out: Vec<(Option<String>, SessionInfo)> = Vec::new();
        let rows_of = |layout: &Layout, remote: Option<&str>| layout.waiting.iter().chain(layout.groups.iter().flat_map(|g| g.sessions.iter()))
            .map(|s| (remote.map(str::to_owned), (*s).clone())).collect::<Vec<_>>();
        let multi = self.multi_server();
        if Self::by_machine() {
            let machines = self.machine_lists(cx);
            let split: Vec<MachineSplit> = machines.iter().map(|m| machine_split(&m.layout)).collect();
            for pick in [0, 1, 2] {
                for (m, p) in machines.iter().zip(&split) {
                    let part = match pick { 0 => &p.waiting, 1 => &p.working, _ => &p.rest };
                    out.extend(rows_of(&p.only(part), m.remote.as_deref()));
                }
            }
        } else if multi && !Self::by_project() {
            // Sem agrupar, a mesma lista corrida da barra, de todas as máquinas.
            let machines = self.machine_lists(cx);
            let active = self.active_key();
            for part in sections(&machines, false, true, self.order_ranks().as_ref()) {
                out.extend(part.rows.into_iter().map(|row| ((row.server != active).then(|| row.server.to_owned()), row.session.clone())));
            }
        } else if multi {
            let active = self.active_key();
            for entry in self.ordered_servers().into_iter().filter(|s| !s.disabled) {
                let key = servers::norm(&entry.address);
                if key == active { out.extend(rows_of(&self.sidebar_layout(cx), None)); }
                else if let Some(list) = self.remote.get(&key) { out.extend(rows_of(&self.remote_layout(&key, &list.sessions, cx), Some(&key))); }
            }
        } else {
            out.extend(rows_of(&self.sidebar_layout(cx), None));
        }
        out
    }

    fn render_rail_row(&self, session: SessionInfo, selected: bool, remote: Option<String>, options: RowOptions, cx: &mut Context<Self>) -> AnyElement {
        let state = session.shown_state();
        let limited = session.limited == Some(true);
        let awaiting = state == "awaiting_input";
        let (top, bottom) = rail_label(&session.name);
        let target = Target::new(&remote.clone().unwrap_or_else(|| self.active_key()), &session.name);
        let row_key = match &remote { Some(_) => target.id(), None => session.name.clone() };
        let host = self.machine_tag_of(&target.server).name;
        let questions = session.pending_questions;
        let mut tip = format!("{} · {host} · {}", session.name, tr(&format!("chip_{}", if limited { "limited" } else { state })));
        if questions > 0 { tip.push_str(&format!(" · ? {questions}")); }
        // O trilho não tem largura para o selo: a marca vai na dica e no que o leitor de tela diz.
        if session.asleep { tip.push_str(&format!(" · {}", tr_shared("session_asleep_badge", &[]))); }
        if self.night_outside(&target.server, &session.name) { tip.push_str(&format!(" · {}", tr_shared("night_outside_short", &[]))); }
        if let Some(mark) = &session.scheduled { tip.push_str(&format!(" · {}", super::row_pieces::scheduled_text(mark))); }
        if let Some(parent) = &session.orphaned_from { tip.push_str(&format!(" · {}", tr_shared("session_orphaned_from", &[("name", parent)]))); }
        if session.orq() { tip.push_str(&format!(" · {}", tr_shared("orq_row_badge", &[]))); }
        if let Some((text, _)) = self.work_review_badge(&target.server, &session.name) { tip.push_str(&format!(" · {text}")); }
        // O trilho não tem largura para a fase da mudança de máquina: ela vai na dica.
        if let Some(phase) = self.move_phase(&session) { tip.push_str(&format!(" · {}", phase.text)); }
        let (subagents, _) = self.subagents_of(&target, &session);
        if subagents > 0 { tip.push_str(&format!(" · {}", chrome::subagents_label(subagents))); }
        let status = self.nav_avatar(format!("rail-mark-{row_key}"), session_look(&session).subagents(subagents > 0), 24.);
        let tip_text = tip.clone();
        let el = div().id(SharedString::from(format!("rail-{row_key}"))).relative().flex_shrink_0().w_full().min_h(px(44.)).pt(px(3.))
            .flex().flex_col().items_center().gap(px(2.)).rounded(px(8.)).cursor_pointer()
            .when(selected, |el| el.bg(theme::accent_dim()).child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(theme::accent())))
            .when(!selected, |el| el.hover(|el| el.bg(theme::hover())))
            .when_some(row_pieces::ask_fill(options.row_ask_fill, &session, selected), |el, fill| el.bg(fill))
            .role(Role::Button).aria_selected(selected).aria_label(self.session_number_label(&target, tip))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip_text.clone()).build(window, cx))
            .children(self.session_number_badge(&target).map(|badge| div().absolute().top_0().right_0().child(badge)))
            .child(status)
            .child(div().flex().flex_col().items_center().font_family(theme::MONO).text_size(px(9.)).line_height(px(10.)).whitespace_nowrap()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(if awaiting { theme::warning() } else { theme::text() }).child(top))
                .child(div().min_h(px(10.)).text_color(theme::faint()).child(bottom)))
            .when(questions > 0, |el| el.child(div().text_size(px(9.)).text_color(theme::warning()).child(format!("? {questions}"))));
        // Linha de qualquer máquina: o mesmo menu e o mesmo clique, cada um na máquina dela.
        let (weak, menu_target, hover_target, open) = (cx.entity().downgrade(), target.clone(), target.clone(), target.clone());
        el.on_hover(cx.listener(move |this, &entered, _, _| if entered { this.maybe_prefetch_hover(&hover_target); }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.start_menu(menu_target.clone(), cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.open_target(&open, window, cx)))
            .map(|el| popup::anchor(el, crate::tour::anchors::session_row(&target.server, &target.name)))
            .context_menu(session_menu(weak, target.server, session))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` do gpui_kit, que o `super::*` traz, esconderia o `#[test]` da linguagem.
    use super::{BranchList, HashSet, SessionInfo, first_line, has_git, layout, machine_split, rail_label, row_server_visible, save_json};
    use super::{HIDDEN_GROUP, MachineList, RAIL_KEY, chip_keeps, collapse_all_collapses, collapse_all_keys, group_tag_offered, sections, set_all_collapsed, tag_chips};

    #[test]
    fn layout_moves_hidden_sessions_to_the_final_group_and_keeps_the_open_one_in_tabs() {
        use super::{Target, hidden_group, listed_on};
        let hidden = |name: &str| SessionInfo { name: name.into(), hidden_from_list: true, ..Default::default() };
        let nb = vec![SessionInfo { name: "api".into(), ..Default::default() }, hidden("zeta")];
        let dp = vec![hidden("beta"), hidden("closing")];
        let l = layout(&nb, "", false, &HashSet::new(), None, true);
        let names: Vec<&str> = l.groups.iter().flat_map(|g| g.sessions.iter().map(|s| s.name.as_str())).collect();
        assert_eq!((names, l.total), (vec!["api"], 1), "a oculta sai do layout da máquina");
        let closing = HashSet::from([Target::new("dp", "closing")]);
        let group: Vec<(&str, &str)> = hidden_group(&[("nb", nb.as_slice(), ""), ("dp", dp.as_slice(), "")], &closing, false).into_iter().map(|(k, s)| (k, s.name.as_str())).collect();
        assert_eq!(group, [("dp", "beta"), ("nb", "zeta")], "junta as máquinas por nome, sem a que está sendo fechada");
        let filtered: Vec<&str> = hidden_group(&[("nb", nb.as_slice(), "zet"), ("dp", dp.as_slice(), "zet")], &closing, false).into_iter().map(|(_, s)| s.name.as_str()).collect();
        assert_eq!(filtered, ["zeta"], "o filtro da barra vale também para as ocultas");
        assert_eq!(super::filter_query(6, "Zet "), "", "lista curta: filtro escondido não filtra");
        assert_eq!(super::filter_query(7, "Zet "), "zet");
        let (zeta, open) = (Target::new("nb", "zeta"), Target::new("nb", "zeta"));
        assert!(listed_on(&nb[1], &zeta, Some(&open)), "a aberta fica nas abas");
        assert!(!listed_on(&nb[1], &zeta, Some(&Target::new("nb", "api"))), "trocou de sessão, a oculta sai");
        assert!(listed_on(&nb[0], &Target::new("nb", "api"), None));
    }

    #[test]
    fn close_children_of_counts_only_linked_children_of_the_same_server() {
        use super::{Target, close_children_of};
        let row = |name: &str, parent: Option<&str>| SessionInfo { name: name.into(), linked_by: parent.map(str::to_owned), ..Default::default() };
        let nb = vec![row("pai", None), row("filha-b", Some("pai")), row("filha-a", Some("pai")), row("neta", Some("filha-a")), row("outra", None)];
        let dp = vec![row("pai", None), row("filha-de-la", Some("pai"))];
        let lists = [("nb", nb.as_slice()), ("dp", dp.as_slice())];
        assert_eq!(close_children_of(&lists, &Target::new("nb", "pai")), vec![Target::new("nb", "filha-a"), Target::new("nb", "filha-b")],
            "só as filhas diretas, da mesma máquina, por nome");
        assert_eq!(close_children_of(&lists, &Target::new("dp", "pai")), vec![Target::new("dp", "filha-de-la")]);
        assert!(close_children_of(&lists, &Target::new("nb", "outra")).is_empty(), "sem filhas, nada");
    }

    #[test]
    fn outside_session_menu_leaves_the_pair_and_never_closes() {
        use super::{MenuExit, menu_exit};
        use crate::api::dto::OutsideMark;
        let mark = OutsideMark { own: "k".into(), alias: "ana".into(), owner: "Ana".into() };
        // Com acesso completo a linha nem é só leitura: quem decide é a marca de fora.
        let full = SessionInfo { name: "Y".into(), guest_kind: Some("share".into()), outside: Some(mark.clone()), ..Default::default() };
        assert_eq!(menu_exit(&full), MenuExit::LeavePair(mark.clone()));
        assert_eq!(menu_exit(&SessionInfo { guest_kind: Some("pair".into()), ..full }), MenuExit::LeavePair(mark));
        assert_eq!(menu_exit(&SessionInfo { guest_kind: Some("pair".into()), ..Default::default() }), MenuExit::Nothing);
        assert_eq!(menu_exit(&SessionInfo::default()), MenuExit::Close);
    }

    #[test]
    fn fallen_terminal_row_offers_reopen_and_dismiss_and_other_dead_rows_do_not() {
        use super::{exit_label, fallen};
        crate::i18n::english_in_this_thread(false);
        let row = |state: &str, problema: Option<&str>| SessionInfo { name: "s".into(), state: state.into(), problema: problema.map(Into::into), ..Default::default() };
        for code in ["terminal_out_of_memory", "terminal_died"] {
            let fell = row("dead", Some(code));
            assert!(fallen(&fell), "{code}: o menu ganha Reabrir");
            assert_eq!(exit_label(&fell, false), "Dispensar");
        }
        // Processo sem terminal que caiu, morta sem motivo e problema em sessão viva: o Fechar de sempre, sem Reabrir.
        for other in [row("dead", Some("headless_processo_caiu")), row("dead", None), row("idle", Some("terminal_died"))] {
            assert!(!fallen(&other));
            assert_eq!(exit_label(&other, false), "Fechar");
        }
        // No convite a sessão é do dono: segue "Parar de acompanhar".
        assert_eq!(exit_label(&row("dead", Some("terminal_died")), true), crate::i18n::tr_shared("convite_parar", &[]));
    }

    #[test]
    fn auto_continue_oom_row_offers_reopen_and_continue() {
        use super::{ReopenChoice, auto_continue_offered, reopen_choices, reopen_continue_refused};
        crate::i18n::english_in_this_thread(false);
        let row = |state: &str, problema: Option<&str>| SessionInfo { name: "s".into(), provider: "claude".into(), state: state.into(),
            problema: problema.map(Into::into), ..Default::default() };
        for code in ["terminal_out_of_memory", "terminal_died"] {
            assert_eq!(reopen_choices(&row("dead", Some(code))), [ReopenChoice::Reopen, ReopenChoice::ReopenAndContinue], "{code}");
        }
        assert_eq!(ReopenChoice::ReopenAndContinue.label(), "Reabrir e continuar");
        assert!(ReopenChoice::ReopenAndContinue.continues() && !ReopenChoice::Reopen.continues());
        for other in [row("dead", Some("headless_processo_caiu")), row("dead", None), row("idle", Some("terminal_died"))] {
            assert!(reopen_choices(&other).is_empty(), "sem queda do sistema não há o que reabrir");
        }
        // O interruptor do continuar sozinho vale para Claude e Codex.
        assert!(auto_continue_offered(&row("idle", None)));
        assert!(auto_continue_offered(&SessionInfo { provider: "codex".into(), ..row("idle", None) }));
        assert!(!auto_continue_offered(&SessionInfo { provider: "pi".into(), ..row("idle", None) }));
        // Reabriu, mas o continue não saiu: o teto tem a frase dele; outro motivo leva o código.
        assert_eq!(reopen_continue_refused(&serde_json::json!({"ok": true, "continued": true})), None);
        assert_eq!(reopen_continue_refused(&serde_json::json!({"ok": true})), None, "Reabrir sem continuar");
        assert_eq!(reopen_continue_refused(&serde_json::json!({"ok": true, "continued": false, "code": "auto_continue_capped:once"})).as_deref(),
            Some("Já continuei sozinho depois deste mesmo aviso e parei para não virar laço. Mande uma mensagem para seguir."));
        assert_eq!(reopen_continue_refused(&serde_json::json!({"ok": true, "continued": false, "code": "erro_envio_falhou"})).as_deref(),
            Some("A sessão reabriu, mas o turno não continuou (erro_envio_falhou)."));
    }

    #[test]
    fn empty_second_line_keeps_the_last_one_of_the_same_conversation() {
        use super::{Sub, Target, kept_sub};
        let (mut last, row) = (super::LastSubs::new(), Target::new("m", "s"));
        let working = || Some(("Puttering…".to_owned(), Sub::Working));
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), None), None);
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), working()), working());
        // O rótulo some entre uma etapa e outra: a linha fica.
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), None), working());
        // A linha nova, quando vem, vale e passa a ser a guardada.
        let reply = Some(("Pronto.".to_owned(), Sub::Reply));
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), reply.clone()), reply);
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), None), reply);
        // `/clear` troca o transcript: a linha da conversa anterior não volta. A de outra sessão também não.
        assert_eq!(kept_sub(&mut last, &row, Some("b.jsonl"), None), None);
        assert_eq!(kept_sub(&mut last, &Target::new("m", "outra"), Some("a.jsonl"), None), None);
    }

    #[test]
    fn list_step_wraps_and_enters_from_the_end_it_points_to() {
        use super::wrap_step;
        assert_eq!((wrap_step(Some(2), 3, 1), wrap_step(Some(0), 3, -1)), (Some(0), Some(2)));
        assert_eq!((wrap_step(None, 3, 1), wrap_step(None, 3, -1)), (Some(0), Some(2)));
        assert_eq!(wrap_step(None, 0, 1), None);
    }

    #[test]
    fn second_line_holds_across_state_changes_until_new_text() {
        use super::{Sub, Target, kept_sub};
        let (mut last, row) = (super::LastSubs::new(), Target::new("m", "s"));
        let reply = Some(("Pronto.".to_owned(), Sub::Reply));
        kept_sub(&mut last, &row, Some("a.jsonl"), reply.clone());
        // Mandou mensagem: trabalhando ainda sem rótulo, a resposta anterior fica no card.
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), None), reply);
        // O rótulo chega e troca; o turno acaba e a resposta nova ainda não veio: o rótulo fica.
        let working = Some(("Precipitating…".to_owned(), Sub::Working));
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), working.clone()), working);
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), None), working);
    }

    #[test]
    fn unknown_transcript_neither_drops_nor_swaps_the_second_line() {
        use super::{Sub, Target, kept_sub};
        let (mut last, row) = (super::LastSubs::new(), Target::new("m", "s"));
        let reply = Some(("Pronto.".to_owned(), Sub::Reply));
        kept_sub(&mut last, &row, Some("a.jsonl"), reply.clone());
        // Transcript sumiu da lista por um instante: a linha fica.
        assert_eq!(kept_sub(&mut last, &row, None, None), reply);
        // Texto novo sem transcript conhecido ainda vale, e a conversa guardada continua sendo a mesma.
        let working = Some(("Puttering…".to_owned(), Sub::Working));
        assert_eq!(kept_sub(&mut last, &row, None, working.clone()), working);
        assert_eq!(kept_sub(&mut last, &row, Some("a.jsonl"), None), working);
        assert_eq!(kept_sub(&mut last, &row, Some("b.jsonl"), None), None);
    }

    #[test]
    fn failed_local_proxy_discovery_keeps_claude_return_and_its_error() {
        let legacy: Vec<super::AccountTarget> = serde_json::from_value(serde_json::json!([
            {"path":"/claude-storage", "label":"Claude storage"}])).unwrap();
        let (targets, notice) = super::merge_account_targets(legacy.clone(), Err("duplicate proxy accounts".into()), true).unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].path, "/claude-storage");
        assert!(targets[0].engine_account.is_none());
        assert_eq!(notice.as_deref(), Some("duplicate proxy accounts"));
        let (generic, notice) = super::merge_account_targets(legacy.clone(), Ok(None), false).unwrap();
        assert!(generic.is_empty() && notice.is_none());
        assert!(super::merge_account_targets(legacy, Err("invalid engine response".into()), false).is_err());
    }

    /// Conta sem login fica no menu, mas não aceita a conversa; servidor antigo, sem o campo, vale como logada.
    #[test]
    fn account_without_login_is_disabled_and_missing_field_is_logged_in() {
        let targets: Vec<super::AccountTarget> = serde_json::from_value(serde_json::json!([
            {"path":"/a", "label":"a", "pct":10.0, "login":false}, {"path":"/b", "label":"b", "pct":10.0},
            {"path":"/c", "label":"c", "pct":99.5, "full":true, "login":true}])).unwrap();
        assert_eq!(targets.iter().map(super::AccountTarget::unusable).collect::<Vec<_>>(), [true, false, true]);
    }

    #[test]
    fn account_requests_distinguish_proxy_identity_from_claude_storage() {
        assert_eq!(super::account_body("/claude-storage", Some("other")), serde_json::json!({"engine_account":"other"}));
        assert_eq!(super::account_body("/claude-storage", None), serde_json::json!({"config_dir":"/claude-storage"}));
    }

    #[test]
    fn transfer_requires_captured_life_and_original_history_without_pending_actions() {
        let mut source = SessionInfo { provider: "claude".into(), name: "session".into(), state: "idle".into(),
            conta: Some("claude:/registered".into()), lifecycle_id: Some("k:original".into()), jsonl: Some("/original.jsonl".into()),
            ..Default::default() };
        assert_eq!(super::transfer_source(&source), Some(("k:original", "/original.jsonl")));
        source.state = "dead".into();
        assert!(super::transfer_source(&source).is_some());
        for state in ["working", "awaiting_input", "loading", ""] {
            source.state = state.into();
            assert!(super::transfer_source(&source).is_none());
        }
        source.state = "idle".into();
        source.pending_questions = 1;
        assert!(super::transfer_source(&source).is_none());
        source.pending_questions = 0;
        source.question = Some("question".into());
        assert!(super::transfer_source(&source).is_none());
        source.question = None;
        for phase in ["preparing", "source_stopped", "imported", "publishing", "restoring", "restore_failed", "complete"] {
            source.transfer_phase = Some(phase.into());
            assert!(super::transfer_source(&source).is_none());
        }
        for phase in ["rejected", "rolled_back"] {
            source.transfer_phase = Some(phase.into());
            assert!(super::transfer_source(&source).is_some());
        }
        source.transfer_phase = None;
        source.guest_kind = Some("pair".into());
        assert!(super::transfer_source(&source).is_none());
        source.guest_kind = None;
        source.tracked = Some(false);
        assert!(super::transfer_source(&source).is_none());
        source.tracked = Some(true);
        source.conta = Some("engine:key".into());
        assert!(super::transfer_source(&source).is_none());
        source.conta = Some("claude:/registered".into());
        source.engine = Some("proxy".into());
        assert!(super::transfer_source(&source).is_none());
        source.engine = None;
        source.engine_account = Some("default".into());
        assert!(super::transfer_source(&source).is_none());
        source.engine_account = None;
        source.lifecycle_id = None;
        assert!(super::transfer_source(&source).is_none());
        source.lifecycle_id = Some("t:original".into());
        source.jsonl = None;
        assert!(super::transfer_source(&source).is_none(), "Claude sem jsonl não entra em transferência");

        // Codex ou Antigravity headless ainda abrindo (tracked=true, jsonl=None) ficam bloqueados.
        for (provider, headless) in [("codex", false), ("codex", true), ("antigravity", true)] {
            let opening_other = SessionInfo {
                provider: provider.into(),
                name: format!("abrindo-{provider}"),
                state: "working".into(),
                tracked: Some(true),
                jsonl: None,
                headless,
                lifecycle_id: Some("k:open".into()),
                ..Default::default()
            };
            assert!(super::handoff_source(&opening_other).is_none(), "{provider}/headless={headless} sem jsonl deve bloquear");
        }

        // Sessão nova de Antigravity/Kimi com terminal sai da lista com tracked=false e jsonl=None.
        for provider in ["antigravity", "kimi"] {
            let mut waiting = SessionInfo {
                provider: provider.into(),
                name: format!("nova-{provider}"),
                state: "idle".into(),
                tracked: Some(false),
                jsonl: None,
                headless: false,
                lifecycle_id: Some("k:abc:g:1".into()),
                ..Default::default()
            };
            assert!(waiting.waiting_for_first_input(), "{provider} deve estar aguardando 1º envio");
            assert_eq!(super::handoff_source(&waiting), Some(("k:abc:g:1", "")));
            assert_eq!(super::transfer_source(&waiting), Some(("k:abc:g:1", "")));
            // Com jsonl preenchido mas tracked=false continua bloqueado (não é waiting_for_first_input).
            waiting.jsonl = Some("/tmp/untracked.jsonl".into());
            assert!(super::handoff_source(&waiting).is_none());
            assert!(super::transfer_source(&waiting).is_none());
        }
    }

    #[test]
    fn handoff_source_accepts_all_four_harnesses_and_keeps_guards() {
        for (provider, conta) in [
            ("claude", Some("claude:/home/u/.claude")),
            ("antigravity", Some("antigravity:/home/u/.gemini")),
            ("codex", Some("codex:/home/u/.codex")),
            ("kimi", Some("kimi:managed:kimi-code")),
        ] {
            let mut session = SessionInfo {
                provider: provider.into(),
                name: format!("sess-{provider}"),
                state: "working".into(),
                conta: conta.map(str::to_owned),
                lifecycle_id: Some("k:life".into()),
                jsonl: Some("/tmp/session.jsonl".into()),
                ..Default::default()
            };
            assert_eq!(super::handoff_source(&session), Some(("k:life", "/tmp/session.jsonl")), "{provider} trabalhando deve aceitar handoff");
            session.state = "awaiting_input".into();
            assert!(super::handoff_source(&session).is_some(), "{provider} aguardando entrada deve aceitar handoff");
            session.state = "dead".into();
            assert!(super::handoff_source(&session).is_none(), "{provider} morta não pode fazer handoff");
            session.state = "idle".into();
            session.handoff = Some(hangar_api::session::Handoff {
                provider: "codex".into(),
                account: String::new(),
                model: Some("gpt-5.4".into()),
                effort: None,
                state: hangar_api::session::HandoffState::Running,
                code: None,
                ..Default::default()
            });
            assert!(super::handoff_source(&session).is_none(), "{provider} com handoff Running não pode iniciar outro");
            session.handoff = None;
            session.engine = Some("proxy".into());
            assert!(super::handoff_source(&session).is_none(), "{provider} com motor externo fica fora");
            session.engine = None;
            session.guest_kind = Some("pair".into());
            assert!(super::handoff_source(&session).is_none(), "{provider} read_only fica fora");
            session.guest_kind = None;
            session.tracked = Some(false);
            assert!(super::handoff_source(&session).is_none(), "{provider} não rastreada fica fora");
        }
        let pi = SessionInfo {
            provider: "pi".into(),
            name: "sess-pi".into(),
            state: "idle".into(),
            lifecycle_id: Some("k:life".into()),
            jsonl: Some("/tmp/pi.jsonl".into()),
            ..Default::default()
        };
        assert!(super::handoff_source(&pi).is_none(), "pi não participa do handoff multi-harness");
    }

    #[test]
    fn rail_label_splits_like_the_web() {
        assert_eq!(rail_label("hangar-2"), ("hangar".into(), "2".into()));
        assert_eq!(rail_label("análise-app"), ("análise".into(), "app".into()), "acento é letra, não separador");
        assert_eq!(rail_label("storefront-web-admin"), ("storefro".into(), "web-admi".into()));
        assert_eq!(rail_label("---"), ("---".into(), String::new()));
    }

    #[test]
    fn git_items_need_a_repository_and_the_first_output_line_is_the_result() {
        let mut repo = s("r", "idle", Some("/p/r"));
        repo.branch = Some("main".into());
        assert!(has_git(&repo));
        assert!(!has_git(&s("r", "idle", Some("/p/r"))), "branch nula: pasta fora de um repositório");
        assert!(!has_git(&super::SessionInfo { branch: Some("main".into()), ..s("r", "idle", None) }), "sem pasta não há git");
        assert_eq!(first_line(&serde_json::json!({"output": "\nUpdating 0..1\nFast-forward"})).as_deref(), Some("Updating 0..1"));
        assert_eq!(first_line(&serde_json::json!({"output": "  "})), None);
        let list: BranchList = serde_json::from_value(serde_json::json!({"current": "main", "branches": ["main", "b"], "remotes": ["x"]})).unwrap();
        assert!(!list.dirty && list.branches.len() == 2, "dirty ausente é árvore limpa; remotes não entram no menu, como no web");
    }

    fn s(name: &str, state: &str, cwd: Option<&str>) -> SessionInfo {
        SessionInfo { name: name.into(), state: state.into(), cwd: cwd.map(str::to_owned), ..Default::default() }
    }

    fn names(list: &[&SessionInfo]) -> Vec<String> { list.iter().map(|s| s.name.clone()).collect() }

    #[test]
    fn a_lettered_reply_goes_to_awaiting_you_while_its_state_stays_idle() {
        let replied = SessionInfo { awaiting_reply: true, ..s("opcoes", "idle", None) };
        let stale = SessionInfo { awaiting_reply: true, ..s("voltou", "working", None) };
        let all = [s("parada", "idle", None), replied, stale, s("pergunta", "awaiting_input", None)];
        let l = layout(&all, "", false, &HashSet::new(), None, true);
        assert_eq!(names(&l.waiting), ["opcoes", "pergunta"], "opções em letras esperam a pessoa, como a pergunta");
        assert_eq!(names(&l.groups[0].sessions), ["parada", "voltou"]);
        assert_eq!(l.waiting[0].state, "idle", "a lista não muda o estado de verdade");
        let split = machine_split(&l);
        assert!(names(&split.working).contains(&"voltou".to_owned()) && !names(&split.working).contains(&"opcoes".to_owned()));
    }

    #[test]
    fn machine_split_lifts_working_and_leaves_the_rest_on_the_machine() {
        let mut limited = s("cota", "working", None);
        limited.limited = Some(true);
        let all = [s("zeta", "idle", None), s("beta", "awaiting_input", None), s("alfa", "working", None), limited, s("gama", "working", None)];
        let l = layout(&all, "", false, &HashSet::new(), None, true);
        let split = machine_split(&l);
        assert_eq!((names(&split.waiting), names(&split.working), names(&split.rest)),
            (vec!["beta".to_owned()], vec!["alfa".to_owned(), "gama".to_owned()], vec!["cota".to_owned(), "zeta".to_owned()]),
            "no limite de uso não está trabalhando; cada uma aparece uma vez, por nome");
        assert!(split.only(&split.rest).groups[0].sessions.len() == 2 && split.only(&[]).groups.is_empty());
    }

    #[test]
    fn waiting_on_top_then_by_name_and_never_twice() {
        let all = [s("zeta", "idle", Some("/p/a")), s("Beta", "awaiting_input", Some("/p/b")), s("alfa", "working", Some("/p/a/")),
            s("api", "idle", None), s("ação", "idle", None)];
        let l = layout(&all, "", false, &HashSet::new(), None, true);
        assert_eq!(names(&l.waiting), ["Beta"]);
        assert_eq!(names(&l.groups[0].sessions), ["ação", "alfa", "api", "zeta"], "ç ordena como c, como o localeCompare");
        let p = layout(&all, "", true, &HashSet::new(), None, true);
        // Sem pasta é o grupo "sem projeto", não some.
        let groups: Vec<(&str, Vec<String>)> = p.groups.iter().map(|g| (g.key.as_str(), names(&g.sessions))).collect();
        assert_eq!(groups, [("/p/a", vec!["alfa".to_owned(), "zeta".into()]), (super::NO_CWD, vec!["ação".into(), "api".into()])],
            "/p/a e /p/a/ são o mesmo projeto; Beta fica só em Aguardando");
        assert_eq!(p.groups[0].label, "a");
    }

    #[test]
    fn filter_shows_from_seven_ignores_case_and_keeps_accents() {
        let mut all: Vec<SessionInfo> = (0..6).map(|i| s(&format!("s{i}"), "idle", Some("/x"))).collect();
        all.push(s("Ação", "idle", Some("/proj/Área")));
        assert!(layout(&all, "", false, &HashSet::new(), None, true).show_filter());
        assert_eq!(names(&layout(&all, "AÇÃO", false, &HashSet::new(), None, true).groups[0].sessions), ["Ação"]);
        assert!(layout(&all, "acao", false, &HashSet::new(), None, true).filter_empty());
        assert_eq!(names(&layout(&all, "área", false, &HashSet::new(), None, true).groups[0].sessions), ["Ação"], "casa na pasta");
        let hidden: HashSet<String> = ["s0".to_owned()].into();
        let short = layout(&all, "AÇÃO", false, &hidden, None, true);
        assert!(!short.show_filter() && short.groups[0].sessions.len() == 6, "fechada não conta e filtro escondido não filtra");
    }

    #[test]
    fn older_collapse_write_never_overwrites_newer() {
        let dir = std::env::temp_dir().join(format!("hangar-collapsed-{}", std::process::id()));
        let path = dir.join("sidebar-collapsed.json");
        let (both, one): (HashSet<String>, HashSet<String>) = (["/a".to_owned(), "/b".to_owned()].into(), ["/a".to_owned()].into());
        let written = std::sync::Mutex::new(0);
        save_json(Some(path.clone()), 2, &written, &both).unwrap();
        save_json(Some(path.clone()), 1, &written, &one).unwrap();
        let read: HashSet<String> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(read, both, "a gravação do 1º clique terminou por último e não voltou o arquivo");
        assert!(!path.with_extension("tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Um tmp largo que sobrou de antes não passa o modo dele ao arquivo.
            std::fs::write(path.with_extension("tmp"), b"").unwrap();
            std::fs::set_permissions(path.with_extension("tmp"), std::fs::Permissions::from_mode(0o644)).unwrap();
            save_json(Some(path.clone()), 3, &written, &one).unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn row_server_is_hidden_only_under_its_own_machine_header() {
        assert!(!row_server_visible(false, true, true));
        assert!(row_server_visible(false, true, false), "trabalhando, aguardando e membro de outra máquina");
        for under_machine in [false, true] {
            assert!(row_server_visible(false, false, under_machine), "sem agrupamento ou por projeto");
            for by_machine in [false, true] {
                assert!(row_server_visible(true, by_machine, under_machine), "Conversas conserva a origem");
            }
        }
    }


    #[test]
    fn tag_chips_are_one_per_label_in_label_order_with_the_group_color() {
        use super::super::grouping::GroupLook;
        use crate::api::dto::GroupTag;
        // O rótulo passa pela mesma limpeza do modelo antes de virar chip.
        let look = |label: Option<&str>, color: &'static str| GroupLook { color, code: None,
            tag: super::super::grouping::filled_tag(label.map(|l| GroupTag { label: Some(l.into()), color: None }).as_ref()) };
        let looks = [look(Some("tela"), "blue"), look(None, "green"), look(Some(" API "), "pink"), look(Some("Tela"), "blue"), look(Some("  "), "lime")];
        assert_eq!(tag_chips(&looks), vec![("tag:api".to_owned(), "API".to_owned(), "pink"), ("tag:tela".to_owned(), "Tela".to_owned(), "blue")],
            "sem etiqueta ou só espaço não vira chip; o mesmo rótulo em outra grafia é um chip só");
    }

    #[test]
    fn a_chip_keeps_its_machine_or_its_tag_and_no_chip_keeps_everything() {
        assert!(chip_keeps(None, "nb", None));
        assert!(chip_keeps(Some("machine:nb"), "nb", None));
        assert!(!chip_keeps(Some("machine:nb"), "dp", Some("nb")), "a etiqueta não se confunde com a máquina");
        assert!(chip_keeps(Some("tag:tela"), "dp", Some(" Tela ")), "a etiqueta vale em qualquer máquina, sem diferenciar maiúscula");
        assert!(!chip_keeps(Some("tag:tela"), "nb", Some("api")));
        assert!(!chip_keeps(Some("tag:tela"), "nb", None));
    }

    #[test]
    fn manual_order_also_lifts_who_waits_and_keeps_the_rest_in_place() {
        let all = [s("a", "idle", None), s("b", "awaiting_input", None), s("c", "idle", None)];
        let ranks = std::collections::HashMap::from([("c".to_owned(), 0), ("b".to_owned(), 1), ("a".to_owned(), 2)]);
        let l = layout(&all, "", false, &HashSet::new(), Some(&ranks), true);
        assert_eq!((names(&l.waiting), names(&l.groups[0].sessions), names(&l.groups[0].seats)), (strings(&["b"]), strings(&["c", "a"]), strings(&["c", "b", "a"])));
        let off = layout(&all, "", false, &HashSet::new(), None, false);
        assert_eq!((names(&off.waiting), names(&off.groups[0].sessions)), (Vec::new(), strings(&["a", "b", "c"])), "desligada, ninguém sai do lugar");
    }

    #[test]
    fn keeping_by_chip_drops_the_project_group_left_empty_and_says_when_nothing_is_left() {
        let all = [s("a", "idle", Some("/x")), s("b", "awaiting_input", Some("/y")), s("c", "idle", Some("/y"))];
        let mut l = layout(&all, "", true, &HashSet::new(), None, true);
        l.keep(|s| s.name == "c");
        assert_eq!((names(&l.waiting), l.groups.iter().map(|g| g.key.clone()).collect::<Vec<_>>()), (Vec::<String>::new(), vec!["/y".to_owned()]));
        assert!(!l.is_empty());
        l.keep(|_| false);
        assert!(l.is_empty());
    }

    fn paired(name: &str, cwd: &str, peer: &str) -> SessionInfo {
        SessionInfo { pair_gid: Some("g".into()), pair_peers: Some(vec![peer.into()]), ..s(name, "idle", Some(cwd)) }
    }

    #[test]
    fn collapse_all_touches_only_the_group_blocks_and_project_groups() {
        let all = [paired("a", "/x", "b"), paired("b", "/x", "a"), s("c", "idle", Some("/y"))];
        let machines = vec![MachineList { entry: None, key: "nb".into(), remote: None, layout: layout(&all, "", true, &HashSet::new(), None, true) }];
        let parts = sections(&machines, false, false, None);
        let clustered = super::super::grouping::cluster(&parts.iter().map(|p| p.rows.clone()).collect::<Vec<_>>(), &std::collections::HashMap::new());
        let keys = collapse_all_keys(&parts, &clustered, true);
        assert_eq!(keys.iter().filter(|k| k.starts_with("pair:")).count(), 1, "um bloco de grupo: {keys:?}");
        assert!(keys.contains(&"/x".to_owned()) && keys.contains(&"/y".to_owned()), "os grupos de projeto: {keys:?}");
        assert!(collapse_all_keys(&parts, &clustered, false).iter().all(|k| k.starts_with("pair:")), "sem agrupar por projeto, só os blocos");
        let kept = [HIDDEN_GROUP, "server:dp", RAIL_KEY];
        let start: HashSet<String> = kept.iter().map(|k| (*k).to_owned()).collect();
        let mut collapsed = start.clone();
        set_all_collapsed(&mut collapsed, &keys, true);
        assert!(keys.iter().all(|k| collapsed.contains(k)) && kept.iter().all(|k| collapsed.contains(*k)));
        set_all_collapsed(&mut collapsed, &keys, false);
        assert_eq!(collapsed, start, "abrir todos não mexe em Ocultas, máquina nem trilho");
    }

    #[test]
    fn collapse_all_decides_by_the_blocks_in_view() {
        let all = [paired("a", "/x", "b"), paired("b", "/x", "a"), s("c", "idle", Some("/y"))];
        let machines = vec![MachineList { entry: None, key: "nb".into(), remote: None, layout: layout(&all, "", true, &HashSet::new(), None, true) }];
        let parts = sections(&machines, false, false, None);
        let clustered = super::super::grouping::cluster(&parts.iter().map(|p| p.rows.clone()).collect::<Vec<_>>(), &std::collections::HashMap::new());
        let decide = |shut: &[&str]| collapse_all_collapses(&machines, &parts, &clustered, true, |k| shut.contains(&k));
        assert!(decide(&[]), "tudo aberto: recolhe");
        assert!(!decide(&["/x", "/y"]), "o bloco aberto dentro do projeto recolhido não está à vista: abre todos");
        assert!(decide(&["/y"]), "o projeto aberto conta");
        let by_machine = sections(&machines, true, false, None);
        let clustered_m = super::super::grouping::cluster(&by_machine.iter().map(|p| p.rows.clone()).collect::<Vec<_>>(), &std::collections::HashMap::new());
        assert!(!collapse_all_collapses(&machines, &by_machine, &clustered_m, false, |k| k == "server:nb"),
            "a máquina recolhida esconde os blocos dela: {:?}", collapse_all_keys(&by_machine, &clustered_m, false));
    }

    #[test]
    fn group_tag_menu_item_only_for_an_editable_group_member() {
        let member = SessionInfo { name: "a".into(), pair_gid: Some("g".into()), ..Default::default() };
        assert!(group_tag_offered(&member, false, false));
        assert!(!group_tag_offered(&SessionInfo { pair_gid: None, ..member.clone() }, false, false), "sem grupo");
        assert!(!group_tag_offered(&SessionInfo { pair_gid: Some(String::new()), ..member.clone() }, false, false), "gid vazio");
        assert!(!group_tag_offered(&member, true, false), "convite");
        assert!(!group_tag_offered(&member, false, true), "grupo orq");
        assert!(!group_tag_offered(&SessionInfo { provider: "orq".into(), ..member.clone() }, false, false), "a linha orq");
        assert!(!group_tag_offered(&SessionInfo { guest_kind: Some("pair".into()), ..member.clone() }, false, false), "só leitura");
        let outside = crate::api::dto::OutsideMark { own: "nb".into(), alias: "x".into(), owner: "Ana".into() };
        assert!(!group_tag_offered(&SessionInfo { outside: Some(outside), ..member.clone() }, false, false), "sessão de fora");
    }

    /// Cada seção como o cabeçalho e as linhas em `máquina:nome`.
    fn shown(parts: &[super::Section]) -> Vec<(String, Vec<String>)> {
        use super::Head;
        parts.iter().map(|p| (match p.head {
            Head::Top(which) => format!("top:{which}"), Head::Machine(i) => format!("machine:{i}"), Head::Waiting => "waiting".to_owned(),
            Head::Group(i, g) => format!("group:{i}:{}", g.key), Head::Sessions => "sessions".to_owned(),
        }, p.rows.iter().map(|r| format!("{}:{}", r.server, r.session.name)).collect())).collect()
    }

    fn heads(parts: &[super::Section]) -> Vec<String> { shown(parts).into_iter().map(|(head, _)| head).collect() }

    fn strings(list: &[&str]) -> Vec<String> { list.iter().map(|s| (*s).to_owned()).collect() }

    fn two_machines() -> (Vec<SessionInfo>, Vec<SessionInfo>) {
        (vec![s("zeta", "idle", None), s("beta", "awaiting_input", None), s("api", "working", None)],
            vec![s("gama", "awaiting_input", None), s("api", "idle", None), s("delta", "idle", None)])
    }

    #[test]
    fn no_grouping_with_several_machines_is_one_list_without_machine_headers() {
        let (nb, dp) = two_machines();
        let none = HashSet::new();
        let machines = [MachineList { entry: None, key: "nb".into(), remote: None, layout: layout(&nb, "", false, &none, None, true) },
            MachineList { entry: None, key: "dp".into(), remote: Some("dp".into()), layout: layout(&dp, "", false, &none, None, true) }];
        assert_eq!(shown(&sections(&machines, false, true, None)), vec![
            ("waiting".to_owned(), strings(&["nb:beta", "dp:gama"])),
            ("sessions".to_owned(), strings(&["nb:api", "dp:api", "dp:delta", "nb:zeta"])),
        ], "um Aguardando e uma lista só, por nome; o mesmo nome segue a ordem das máquinas");
        assert_eq!(heads(&sections(&machines[..1], false, false, None)), strings(&["waiting", "group:0:*"]), "uma máquina só fica como era");
    }

    #[test]
    fn no_grouping_with_several_machines_follows_the_manual_order_across_them() {
        use super::Target;
        use std::collections::HashMap;
        let (nb, dp) = two_machines();
        let order = [Target::new("dp", "delta"), Target::new("nb", "zeta"), Target::new("nb", "api")];
        let ranks: HashMap<Target, usize> = order.iter().cloned().enumerate().map(|(at, t)| (t, at)).collect();
        // A posição de cada máquina é a da ordem inteira, como `machine_ranks`.
        let of = |key: &str| -> HashMap<String, usize> { order.iter().enumerate().filter(|(_, t)| t.server == key).map(|(at, t)| (t.name.clone(), at)).collect() };
        let (on_nb, on_dp, none) = (of("nb"), of("dp"), HashSet::new());
        let machines = [MachineList { entry: None, key: "nb".into(), remote: None, layout: layout(&nb, "", false, &none, Some(&on_nb), false) },
            MachineList { entry: None, key: "dp".into(), remote: Some("dp".into()), layout: layout(&dp, "", false, &none, Some(&on_dp), false) }];
        assert_eq!(shown(&sections(&machines, false, true, Some(&ranks))), vec![
            ("waiting".to_owned(), Vec::new()),
            ("sessions".to_owned(), strings(&["dp:delta", "nb:zeta", "nb:api", "dp:api", "nb:beta", "dp:gama"])),
        ], "a ordem guardada entre as máquinas; quem não tem lugar vai para o fim, por nome");
    }

    #[test]
    fn grouping_by_project_or_machine_keeps_the_machine_blocks() {
        let (nb, dp) = two_machines();
        let none = HashSet::new();
        let lists = |by_project: bool| [MachineList { entry: None, key: "nb".into(), remote: None, layout: layout(&nb, "", by_project, &none, None, true) },
            MachineList { entry: None, key: "dp".into(), remote: Some("dp".into()), layout: layout(&dp, "", by_project, &none, None, true) }];
        assert_eq!(heads(&sections(&lists(true), false, true, None)),
            strings(&["waiting", "machine:0", "group:0:no-cwd", "machine:1", "group:1:no-cwd"]), "quem espera fica acima das máquinas");
        assert_eq!(heads(&sections(&lists(false), true, true, None)), strings(&["top:waiting", "top:working", "machine:0", "machine:1"]));
    }

    #[test]
    fn without_grouping_each_failing_machine_gets_one_error_row_in_machine_order() {
        use super::machine_error_rows;
        use super::super::servers::ServerEntry;
        let (nb, dp) = two_machines();
        let none = HashSet::new();
        let vm: Vec<SessionInfo> = Vec::new();
        let entry = |id: &str, label: &str| ServerEntry { id: id.into(), label: label.into(), ..Default::default() };
        let (e_nb, e_dp, e_vm) = (entry("id-nb", "Notebook"), entry("id-dp", "Desktop"), entry("id-vm", "VM"));
        let machines = [MachineList { entry: Some(&e_vm), key: "vm".into(), remote: Some("vm".into()), layout: layout(&vm, "", false, &none, None, true) },
            MachineList { entry: Some(&e_nb), key: "nb".into(), remote: None, layout: layout(&nb, "", false, &none, None, true) },
            MachineList { entry: Some(&e_dp), key: "dp".into(), remote: Some("dp".into()), layout: layout(&dp, "", false, &none, None, true) }];
        let rows = machine_error_rows(&machines, "host", |m| match m.key.as_str() { "vm" => Some("fora do ar".into()), "dp" => Some("convite encerrado".into()), _ => None });
        assert_eq!(rows, vec![("id-vm".to_owned(), "VM".to_owned(), "fora do ar".to_owned()), ("id-dp".to_owned(), "Desktop".to_owned(), "convite encerrado".to_owned())],
            "só as máquinas com falha, na ordem delas, com o nome e o texto do cabeçalho");
        assert!(machine_error_rows(&machines, "host", |_| None).is_empty(), "sem falha, nenhuma linha");
        let bare = [MachineList { entry: None, key: "nb".into(), remote: None, layout: layout(&nb, "", false, &none, None, true) }];
        assert_eq!(machine_error_rows(&bare, "host", |_| Some("x".into())), vec![("nb".to_owned(), "host".to_owned(), "x".to_owned())], "sem entrada salva, o nome da conexão");
    }


    #[gpui::test]
    fn styled_long_menu_opens_whole_when_it_fits_the_window(cx: &mut gpui::TestAppContext) {
        use gpui::{AppContext as _, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, div, px, size};
        use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
        struct Host(Entity<PopupMenu>);
        impl Render for Host {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().flex().items_start().child(div().debug_selector(|| "menu".into()).child(self.0.clone()))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            Host(PopupMenu::build(window, cx, |menu, _, _| {
                (0..22).fold(super::menu_style(menu), |menu, i| menu.item(PopupMenuItem::new(format!("Item {i}"))))
            }))
        });
        cx.simulate_resize(size(px(600.), px(800.)));
        cx.update(|window, cx| { let _ = window.draw(cx); });
        let height = cx.debug_bounds("menu").unwrap().size.height;
        // Acima de 20 itens o kit rola o menu; com a janela alta ele abre inteiro, sem encolher as linhas.
        assert!(height >= px(22. * 28.25), "altura do menu: {height:?}");
    }
}
