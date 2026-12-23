//! Terminal da sessão, shell oculto e terminais dos atalhos, no rodapé da conversa.
use super::*;
use crate::{term_view::TermView, ws};
use std::{cell::Cell, rc::Rc};

actions!(terminal, [CopyTerminal, PasteTerminal]);

/// Piso do painel encaixado quando a coluna aperta: alça, abas e algumas linhas.
pub(super) const TERMINAL_MIN_HEIGHT: f32 = 120.;
/// Piso da conversa com o terminal encaixado: ele não a engole nem empurra o próprio pé para baixo da barra de abas.
pub(super) const CONVERSATION_MIN_HEIGHT: f32 = 120.;

/// Moldura do painel encaixado: a altura guardada é o pedido, e a coluna pode encolhê-lo até o piso.
pub(super) fn docked_terminal_frame(height: f32) -> Div {
    div().h(px(height)).min_h(px(TERMINAL_MIN_HEIGHT)).flex_shrink_1().overflow_hidden()
}

/// A área da conversa entre o cabeçalho e a faixa de baixo; com o terminal encaixado, ela guarda o piso.
pub(super) fn conversation_pane_style(terminal_docked: bool) -> StyleRefinement {
    let style = StyleRefinement::default().w_full().flex_1();
    if terminal_docked { style.min_h(px(CONVERSATION_MIN_HEIGHT)) } else { style.min_h_0() }
}

/// Respostas carregam o `uid` da aba, não a posição: aba de atalho entra e sai no meio da fila.
pub(super) enum Reply {
    Probe(u64, u64, u64, Result<(), Failure>),
    Shell(u64, u64, Result<Value, Failure>),
    Socket(u64, u64, u64, Result<ws::Event, ws::Error>),
    /// Lista de terminais de atalho da sessão `name` (lida ao abrir o painel, ao escolher a sessão e depois de rodar/fechar).
    List(String, Result<Value, Failure>),
    CodeList(SessionKey, String, u8, Result<Value, Failure>),
    Closed(String, Result<Value, Failure>),
    /// Resposta do ✕ de uma aba No Hangar, pelo `id` do painel que a pediu.
    HangarClosed(u64, Result<Value, Failure>),
    /// Ação do popover do chip: a rota, a máquina, o terminal e a resposta.
    Hangar(super::hangar_live::HangarCall, String, String, Result<Value, Failure>),
}

/// Terminal escondido de um atalho shell (`GET /shortcut-terminals`). Fica depois que o comando sai, com a saída na tela.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ShortcutTerm { pub id: String, pub label: String, pub alive: bool, pub exit_code: Option<i64> }

pub(super) fn parse_shortcut_terms(value: &Value) -> Vec<ShortcutTerm> {
    value.get("terminals").and_then(Value::as_array).map(|list| list.iter().filter_map(|t| Some(ShortcutTerm {
        id: t.get("id")?.as_str()?.to_owned(),
        label: t.get("label").and_then(Value::as_str).unwrap_or("").to_owned(),
        alive: t.get("alive").and_then(Value::as_bool).unwrap_or(true),
        exit_code: t.get("exit_code").and_then(Value::as_i64),
    })).collect()).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TermQuestion { pub text: String, pub default: String, pub screen: Vec<String> }

/// Linha do evento `shortcut_terminals`: dono vazio + `key` = No Hangar.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LiveTerm { pub term: ShortcutTerm, pub owner: String, pub key: String, pub origin: String, pub created: i64, pub question: Option<TermQuestion> }

pub(super) fn parse_live_terms(value: &Value) -> Vec<LiveTerm> {
    value.as_array().map(|list| list.iter().filter_map(|t| Some(LiveTerm {
        term: ShortcutTerm {
            id: t.get("id")?.as_str()?.to_owned(),
            label: t.get("label").and_then(Value::as_str).unwrap_or("").to_owned(),
            alive: t.get("alive").and_then(Value::as_bool).unwrap_or(true),
            exit_code: t.get("exit_code").and_then(Value::as_i64),
        },
        owner: t.get("owner").and_then(Value::as_str).unwrap_or("").to_owned(),
        key: t.get("key").and_then(Value::as_str).unwrap_or("").to_owned(),
        origin: t.get("origin").and_then(Value::as_str).unwrap_or("").to_owned(),
        created: t.get("created").and_then(Value::as_i64).unwrap_or(0),
        question: t.get("question").and_then(|q| Some(TermQuestion {
            text: q.get("text")?.as_str()?.to_owned(),
            default: q.get("default").and_then(Value::as_str).unwrap_or("").to_owned(),
            screen: q.get("screen").and_then(Value::as_array)
                .map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
        })),
    })).collect()).unwrap_or_default()
}

enum Status { Connecting, Connected, Failed(String) }

#[derive(Clone, PartialEq)]
enum Kind { Session, Shell, Shortcut(ShortcutTerm), Hangar(ShortcutTerm) }

struct Slot {
    uid: u64,
    kind: Kind,
    name: String,
    view: TermView,
    socket: Option<ws::Terminal>,
    status: Status,
    generation: u64,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    selecting: bool,
    fixture_loaded: bool,
    fixture_error: bool,
    /// O que o terminal produziu e a fila do socket ainda não aceitou.
    unsent: std::collections::VecDeque<Vec<u8>>,
    retry_armed: bool,
}

impl Slot {
    fn new(uid: u64, kind: Kind, name: String, fixture: bool) -> Self {
        let result = fixture.then(|| TermView::from_fixture_env(80, 24)).transpose();
        let (view, status, fixture_loaded, fixture_error) = match result {
            Ok(Some(Some(view))) => (view, Status::Connecting, true, false),
            Ok(_) => (TermView::new(80, 24), Status::Connecting, false, false),
            Err(_) => (TermView::new(80, 24), Status::Failed(tr("term_fixture_error")), false, true),
        };
        Self { uid, kind, name, view, socket: None, status, generation: 0, bounds: Rc::new(Cell::new(Bounds::default())),
            selecting: false, fixture_loaded, fixture_error, unsent: Default::default(), retry_armed: false }
    }

    fn shortcut(&self) -> Option<&ShortcutTerm> { if let Kind::Shortcut(term) = &self.kind { Some(term) } else { None } }

    fn hangar(&self) -> Option<&ShortcutTerm> { if let Kind::Hangar(term) = &self.kind { Some(term) } else { None } }

    /// O terminal da aba quando ela é de atalho (`hangar` falso) ou No Hangar (`hangar` verdadeiro).
    fn term(&self, hangar: bool) -> Option<&ShortcutTerm> { if hangar { self.hangar() } else { self.shortcut() } }

    fn accepts_input(&self) -> bool {
        matches!(self.status, Status::Connected) && self.socket.is_some()
            || self.fixture_loaded && self.socket.is_none() && matches!(self.status, Status::Connected | Status::Failed(_))
    }
}

pub(super) struct Panel {
    id: u64,
    session: String,
    /// Máquina do painel (endereço normalizado): a da sessão, ou a dos terminais No Hangar quando não há sessão dela à vista.
    server: String,
    /// Falha do ✕ de uma aba No Hangar, no cabeçalho como no web.
    error: Option<String>,
    /// Sessão sem pane nasce sem aba da sessão nem Shell: só os terminais dos atalhos.
    tabs: Vec<Slot>,
    next_uid: u64,
    active: usize,
    focus: FocusHandle,
    height: f32,
    drag: Option<(f32, f32)>,
    maximized: bool,
    shell_pending: bool,
    shell_request: u64,
    shell_error: Option<String>,
    /// Quando abriu: o painel sobe do pé da janela nos primeiros 200 ms.
    opened: Instant,
    /// Fila de abas rolável: ao trocar a aba ativa, rola até ela (uma vez por troca, para não brigar com a roda do mouse).
    tab_scroll: ScrollHandle,
    scrolled_to: std::cell::Cell<Option<u64>>,
    /// A altura que a coluna deixou aparecer no último desenho; a guardada pode ser maior.
    shown: Rc<Cell<f32>>,
}

impl Panel {
    fn new(id: u64, session: String, server: String, headless: bool, cx: &mut Context<Hangar>) -> Self {
        let tabs = if headless { Vec::new() }
            else { vec![Slot::new(0, Kind::Session, session.clone(), true), Slot::new(1, Kind::Shell, String::new(), false)] };
        Self { id, tabs, next_uid: 2, session, server, error: None,
            active: 0, focus: cx.focus_handle().tab_stop(true), height: appearance::get().terminal_height, drag: None, maximized: false,
            shell_pending: false, shell_request: 0, shell_error: None, opened: Instant::now(),
            tab_scroll: ScrollHandle::new(), scrolled_to: std::cell::Cell::new(None), shown: Rc::new(Cell::new(0.)) }
    }

    fn index(&self, uid: u64) -> Option<usize> { self.tabs.iter().position(|slot| slot.uid == uid) }

    /// O painel é da máquina `server` (endereço normalizado)?
    pub(super) fn server_is(&self, server: &str) -> bool { self.server == server }

    fn shell_index(&self) -> Option<usize> { self.tabs.iter().position(|slot| slot.kind == Kind::Shell) }

    /// Pane conectado: com o socket caindo ou em erro o menu não está à vista, e o cartão continua sendo o caminho.
    pub(super) fn shows_pane_of(&self, server: &str, session: &str) -> bool {
        self.server == server && self.session == session
            && self.tabs.get(self.active).is_some_and(|slot| slot.kind == Kind::Session && matches!(slot.status, Status::Connected))
    }

    /// Acerta as abas de atalho (ou, com `hangar`, as No Hangar) com a lista do servidor: novas entram no fim, as que
    /// sumiram saem. Devolve os `uid` das novas, para conectar.
    fn sync_terms(&mut self, terms: &[ShortcutTerm], hangar: bool) -> Vec<u64> {
        let kind = |term: &ShortcutTerm| if hangar { Kind::Hangar(term.clone()) } else { Kind::Shortcut(term.clone()) };
        let active_uid = self.tabs.get(self.active).map(|slot| slot.uid);
        self.tabs.retain_mut(|slot| {
            if slot.term(hangar).is_some_and(|term| !terms.iter().any(|t| t.id == term.id)) {
                if let Some(socket) = slot.socket.as_mut() { socket.close(); }
                return false;
            }
            true
        });
        let mut added = Vec::new();
        for term in terms {
            if let Some(slot) = self.tabs.iter_mut().find(|slot| slot.term(hangar).is_some_and(|t| t.id == term.id)) {
                slot.kind = kind(term);
                continue;
            }
            let uid = self.next_uid;
            self.next_uid += 1;
            self.tabs.push(Slot::new(uid, kind(term), self.session.clone(), false));
            added.push(uid);
        }
        self.active = active_uid.and_then(|uid| self.index(uid)).unwrap_or(0).min(self.tabs.len().saturating_sub(1));
        added
    }

    fn select_shortcut(&mut self, id: &str) -> bool {
        match self.tabs.iter().position(|slot| slot.shortcut().is_some_and(|t| t.id == id)) {
            Some(index) => { self.active = index; true }
            None => false,
        }
    }

    fn select_hangar(&mut self, id: &str) -> bool {
        match self.tabs.iter().position(|slot| slot.hangar().is_some_and(|t| t.id == id)) {
            Some(index) => { self.active = index; true }
            None => false,
        }
    }
}

/// Manda o que espera, na ordem. Fila cheia guarda o resto para a próxima vez; outra falha volta como erro, e
/// também a espera acima do teto: servidor que não lê mais tem de aparecer como desconectado.
fn send_in_order(unsent: &mut std::collections::VecDeque<Vec<u8>>, mut send: impl FnMut(&[u8]) -> Result<(), ws::Error>) -> Result<(), ws::Error> {
    while let Some(bytes) = unsent.front() {
        match send(bytes) {
            Ok(()) => { unsent.pop_front(); }
            Err(ws::Error::QueueFull) if unsent.len() <= MAX_UNSENT => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Com teclas esperando a fila do socket, a próxima tentativa sai sozinha neste intervalo.
const SEND_RETRY: std::time::Duration = std::time::Duration::from_millis(30);
const MAX_UNSENT: usize = 1024;

fn socket_error(error: ws::Error) -> String {
    match error {
        ws::Error::Http(404, _) => tr("term_missing"),
        ws::Error::Http(401 | 403, _) => tr("term_denied"),
        _ => tr("term_disconnected"),
    }
}

fn failure_message(error: Failure) -> String {
    if error.status == Some(404) { tr("term_missing") } else { Hangar::failure(&error) }
}

/// Falha de uma ação No Hangar: a resposta do servidor (um 500 vem marcado como incerto, mas ele respondeu e diz o motivo);
/// sem resposta, o texto de rede.
pub(super) fn hangar_failure(error: &Failure) -> String {
    match error.status {
        Some(401 | 403) => tr("auth_error"),
        Some(_) => crate::i18n::tr_web(&error.detail, &HashMap::new()).unwrap_or_else(|| error.detail.clone()),
        None => Hangar::setting_failure(error),
    }
}

/// O botão de terminal do cabeçalho: sessão sem pane só tem terminal quando um atalho abriu um; o orquestrador não tem nenhum.
pub(super) fn terminal_offered(session: &SessionInfo, shortcut_terms: bool) -> bool {
    !session.orq() && !session.read_only() && (!session.headless || shortcut_terms)
}

impl Hangar {
    /// Painel aberto no rodapé, não maximizado: divide a coluna com a conversa.
    pub(super) fn terminal_docked(&self) -> bool { self.terminal.as_ref().is_some_and(|panel| !panel.maximized) }

    /// Do painel encaixado, a altura que `render_terminal` pede: a escolhida, cortada pela janela.
    pub(super) fn docked_terminal_height(&self, window: &Window) -> Option<f32> {
        let limit = (f32::from(window.viewport_size().height) - 120.).max(120.);
        self.terminal.as_ref().filter(|panel| !panel.maximized).map(|panel| panel.height.min(limit).max(TERMINAL_MIN_HEIGHT))
    }

    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.is_some() { self.close_terminal(true, window, cx); return; }
        if self.selected.as_ref().is_some_and(|s| s.orq() || s.read_only()) { return; }
        let Some((session, headless)) = self.selected.as_ref().map(|s| (s.name.clone(), s.headless)) else { return; };
        self.terminal_serial += 1;
        self.terminal = Some(Panel::new(self.terminal_serial, session.clone(), self.open_server(), headless, cx));
        self.terminal.as_ref().unwrap().focus.focus(window, cx);
        if !headless { self.connect_terminal(0); }
        self.sync_shortcut_tabs();
        self.sync_hangar_tabs();
        self.refresh_shortcut_terms(&session);
        cx.notify();
    }

    /// Painel só com os terminais No Hangar de `server`: para quando não há sessão dessa máquina à vista.
    fn open_hangar_panel(&mut self, server: String, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_serial += 1;
        self.terminal = Some(Panel::new(self.terminal_serial, String::new(), server, true, cx));
        self.terminal.as_ref().unwrap().focus.focus(window, cx);
        self.sync_hangar_tabs();
        cx.notify();
    }

    /// Abre o painel de terminal na aba No Hangar `id` da máquina `server` (chip, tile e cartão da pergunta).
    pub(super) fn open_hangar_terminal(&mut self, server: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let server = servers::norm(server);
        if self.terminal.as_ref().is_some_and(|panel| panel.server != server) { self.close_terminal(false, window, cx); }
        if self.terminal.is_none() {
            let here = self.selected.as_ref().is_some_and(|s| !s.orq()) && self.open_server() == server;
            if here { self.toggle_terminal(window, cx); } else { self.open_hangar_panel(server, window, cx); }
        }
        if let Some(panel) = self.terminal.as_mut() {
            if panel.select_hangar(id) { panel.focus.focus(window, cx); }
        }
        self.refresh_hangar_sockets();
        cx.notify();
    }

    /// Abre o painel de terminal da sessão `owner` na aba do atalho `id`, levando a sessão à tela se preciso.
    pub(super) fn open_session_terminal(&mut self, server: &str, owner: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let server = servers::norm(server);
        let open_here = self.open_server() == server && self.selected.as_ref().is_some_and(|s| s.name == owner);
        if !open_here {
            let Some(session) = self.sessions_of(&server).iter().chain(self.linked.of(&server)).find(|s| s.name == owner).cloned() else {
                window.push_notification(Notification::warning(tr("search_session_gone").replace("{name}", owner)), cx);
                return;
            };
            if !self.select_on(&server, session, window, cx) { return; }
        }
        // O foco é lido quando a aba existir na lista; a aba que ainda não chegou entra assim que chegar.
        self.side.shortcut_focus.insert(owner.to_owned(), id.to_owned());
        if self.terminal.is_none() { self.toggle_terminal(window, cx); } else { self.sync_shortcut_tabs(); }
        if let Some(panel) = self.terminal.as_ref() { panel.focus.focus(window, cx); }
        cx.notify();
    }

    /// O backend aceita um cliente por terminal No Hangar: só a aba à vista fica conectada, e as outras soltam o socket.
    pub(super) fn refresh_hangar_sockets(&mut self) {
        let Some(panel) = self.terminal.as_mut() else { return; };
        let active = panel.active;
        let mut connect = None;
        for (index, slot) in panel.tabs.iter_mut().enumerate() {
            if slot.hangar().is_none() { continue; }
            if index == active {
                if slot.socket.is_none() && matches!(slot.status, Status::Connecting) { connect = Some(index); }
            } else if slot.socket.is_some() || !matches!(slot.status, Status::Connecting) {
                if let Some(socket) = slot.socket.as_mut() { socket.close(); }
                slot.socket = None;
                slot.unsent.clear();
                slot.generation += 1;
                slot.status = Status::Connecting;
            }
        }
        if let Some(index) = connect { self.connect_terminal(index); }
    }

    /// Acerta as abas No Hangar do painel aberto com a lista viva da máquina dele.
    pub(super) fn sync_hangar_tabs(&mut self) {
        let Some(server) = self.terminal.as_ref().map(|panel| panel.server.clone()) else { return; };
        let terms = self.hangar_terms_of(&server);
        if let Some(panel) = self.terminal.as_mut() { panel.sync_terms(&terms, true); }
        self.refresh_hangar_sockets();
    }

    /// Conexão da máquina do painel aberto.
    fn panel_api(&self) -> Option<Api> {
        let server = &self.terminal.as_ref()?.server;
        self.machine_api(server)
    }

    fn close_hangar(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.panel_api() else { return; };
        let Some(panel) = self.terminal.as_mut() else { return; };
        panel.error = None;
        let (connection, tx, panel_id) = (self.connection, self.tx.clone(), panel.id);
        self.runtime.spawn(async move {
            let result = api.server_send(reqwest::Method::POST, &["hangar-terminals", &id, "close"], None, 15).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Terminal(Reply::HangarClosed(panel_id, result)) }).await;
        });
        cx.notify();
    }

    /// Abre o terminal da sessão; já aberto, só leva o foco para ele em vez de fechar.
    pub(super) fn show_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.terminal.as_ref() else { return self.toggle_terminal(window, cx); };
        panel.focus.focus(window, cx);
        cx.notify();
    }

    /// Terminais de atalho da sessão `name`, lidos do backend. A resposta atualiza a lista e as abas do painel.
    pub(super) fn refresh_shortcut_terms(&mut self, name: &str) {
        if self.open_read_only() { return; }
        let Some(api) = self.session_api() else { return; };
        let (connection, tx, name) = (self.connection, self.tx.clone(), name.to_owned());
        self.runtime.spawn(async move {
            let result = api.read(&name, &["shortcut-terminals"], &[], 10).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Terminal(Reply::List(name, result)) }).await;
        });
    }

    /// Releitura adiada da lista, no máximo uma a cada 5 s por sessão.
    fn recheck_shortcut_terms(&mut self, name: &str) {
        let now = std::time::Instant::now();
        if self.side.shortcut_recheck.get(name).is_some_and(|at| now.duration_since(*at) < std::time::Duration::from_secs(5)) { return; }
        self.side.shortcut_recheck.insert(name.to_owned(), now);
        if self.open_read_only() { return; }
        let Some(api) = self.session_api() else { return; };
        let (connection, tx, name) = (self.connection, self.tx.clone(), name.to_owned());
        self.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let result = api.read(&name, &["shortcut-terminals"], &[], 10).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Terminal(Reply::List(name, result)) }).await;
        });
    }

    pub(super) fn read_run_code_terms(&mut self, key: SessionKey, request_key: String, attempt: u8) {
        let Some(api) = self.api_for(&key.server) else {
            self.action_feedback.insert(key, (tr("code_run_not_found"), true));
            return;
        };
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            if attempt > 0 { tokio::time::sleep(std::time::Duration::from_secs(1)).await; }
            let result = api.read(&key.name, &["shortcut-terminals"], &[], 10).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Terminal(Reply::CodeList(key, request_key, attempt, result)) }).await;
        });
    }

    /// Sessão aberta tem terminal de atalho, ou a máquina dela tem um No Hangar? É o que mostra o botão de terminal numa
    /// sessão sem pane.
    pub(super) fn has_shortcut_terms(&self) -> bool {
        self.selected.as_ref().and_then(|s| self.side.shortcut_terms.get(&s.name)).is_some_and(|list| !list.is_empty())
            || !self.hangar_terms_of(&self.open_server()).is_empty()
    }

    fn sync_shortcut_tabs(&mut self) {
        let Some(panel) = self.terminal.as_mut() else { return; };
        let terms = self.side.shortcut_terms.get(&panel.session).cloned().unwrap_or_default();
        let added = panel.sync_terms(&terms, false);
        // Id vazio = o atalho falhou antes de devolver o terminal: a aba dele é a mais nova.
        if let Some(id) = self.side.shortcut_focus.get(&panel.session).cloned() {
            let id = if id.is_empty() { terms.last().map(|t| t.id.clone()) } else { Some(id) };
            if id.is_some_and(|id| panel.select_shortcut(&id)) { self.side.shortcut_focus.remove(&panel.session); }
        }
        for uid in added {
            if let Some(tab) = self.terminal.as_ref().and_then(|panel| panel.index(uid)) { self.connect_terminal(tab); }
        }
        self.refresh_hangar_sockets();
    }

    fn close_shortcut(&mut self, id: String, cx: &mut Context<Self>) {
        let (Some(api), Some(panel)) = (self.session_api(), self.terminal.as_ref()) else { return; };
        let (connection, tx, name) = (self.connection, self.tx.clone(), panel.session.clone());
        self.runtime.spawn(async move {
            let result = api.act(&name, &["shortcut-terminals", &id, "close"], None, false, 15).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Terminal(Reply::Closed(name, result)) }).await;
        });
        cx.notify();
    }

    pub(super) fn close_terminal(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut panel) = self.terminal.take() {
            let inside = panel.focus.contains_focused(window, cx);
            for slot in &mut panel.tabs { if let Some(socket) = slot.socket.as_mut() { socket.close(); } }
            if refocus || inside { self.root_focus.focus(window, cx); }
            cx.notify();
        }
    }

    fn connect_terminal(&mut self, tab: usize) {
        let api = self.panel_api();
        let Some(panel) = self.terminal.as_mut() else { return; };
        let Some(slot) = panel.tabs.get_mut(tab) else { return; };
        if slot.fixture_error { return; }
        if let Some(socket) = slot.socket.as_mut() { socket.close(); }
        slot.socket = None;
        slot.unsent.clear();
        slot.generation += 1;
        slot.status = Status::Connecting;
        let (id, uid, generation, name) = (panel.id, slot.uid, slot.generation, slot.name.clone());
        let Some(api) = api else {
            slot.status = if slot.fixture_loaded { Status::Connected } else { Status::Failed(tr("term_disconnected")) };
            return;
        };
        // Shell e atalhos são ocultos da lista de sessões: o POST que criou o Shell já validou o alvo, e o dono do
        // terminal de atalho o backend confere no próprio socket.
        if slot.kind != Kind::Session { self.open_terminal_socket(uid, id, generation); return; }
        let (connection, tx) = (self.connection, self.tx.clone());
        // Reqwest roda no Tokio; a resposta da leitura e o socket têm a mesma geração.
        self.runtime.spawn(async move {
            let result = api.sessions().await.and_then(|sessions| sessions.iter().any(|session| session.name == name)
                .then_some(()).ok_or_else(|| Failure { status: Some(404), ..Failure::local("session_missing") }));
            let _ = tx.send(Envelope { connection, selection: None,
                payload: Payload::Terminal(Reply::Probe(id, uid, generation, result)) }).await;
        });
    }

    fn open_terminal_socket(&mut self, uid: u64, id: u64, generation: u64) {
        // O token vai na URL do socket: é o da máquina do painel, não o do servidor ativo.
        let Some(server) = self.terminal.as_ref().map(|panel| panel.server.clone()) else { return; };
        let token = if self.is_active_key(&server) { self.active_token.clone() }
            else { self.server_entry(&server).map(|s| s.token.clone()).unwrap_or_default() };
        let (Some(api), Some(panel)) = (self.panel_api(), self.terminal.as_mut()) else { return; };
        let api = &api;
        let Some(tab) = panel.index(uid) else { return; };
        if panel.id != id || panel.tabs[tab].generation != generation { return; }
        let slot = &mut panel.tabs[tab];
        let (cols, rows) = slot.view.dimensions();
        let (hangar, shortcut) = (slot.hangar().is_some(), slot.shortcut().or(slot.hangar()).map(|t| t.id.clone()));
        let socket = ws::Terminal::open(self.runtime.handle(), api, &slot.name, shortcut.as_deref(), hangar, token, cols, rows);
        let events = socket.events();
        slot.socket = Some(socket);
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            while let Ok(event) = events.recv().await {
                if tx.send(Envelope { connection, selection: None,
                    payload: Payload::Terminal(Reply::Socket(id, uid, generation, event)) }).await.is_err() { break; }
            }
        });
    }

    fn show_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.session_api();
        let Some(panel) = self.terminal.as_mut() else { return; };
        let Some(shell) = panel.shell_index() else { return; };
        (panel.active, panel.error) = (shell, None);
        panel.focus.focus(window, cx);
        if panel.tabs[shell].name.is_empty() && !panel.shell_pending {
            panel.shell_pending = true;
            panel.shell_error = None;
            panel.shell_request += 1;
            let (id, request, name) = (panel.id, panel.shell_request, panel.session.clone());
            if let Some(api) = api {
                let (connection, tx) = (self.connection, self.tx.clone());
                self.runtime.spawn(async move {
                    let result = api.act(&name, &["shell"], None, false, 15).await;
                    let _ = tx.send(Envelope { connection, selection: None,
                        payload: Payload::Terminal(Reply::Shell(id, request, result)) }).await;
                });
            } else {
                panel.shell_pending = false;
                panel.shell_error = Some(tr("term_disconnected"));
            }
        }
        self.refresh_hangar_sockets();
        cx.notify();
    }

    pub(super) fn receive_terminal(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Hangar(call, server, id, result) => { self.receive_hangar_call(call, server, id, result, window, cx); return; }
            Reply::Probe(id, uid, generation, result) => {
                let Some(panel) = self.terminal.as_mut().filter(|panel| panel.id == id) else { return; };
                let Some(tab) = panel.index(uid).filter(|&tab| panel.tabs[tab].generation == generation) else { return; };
                match result {
                    Ok(()) => self.open_terminal_socket(uid, id, generation),
                    Err(error) => panel.tabs[tab].status = Status::Failed(failure_message(error)),
                }
            }
            Reply::Shell(id, request, result) => {
                let Some(panel) = self.terminal.as_mut().filter(|panel| panel.id == id && panel.shell_request == request) else { return; };
                panel.shell_pending = false;
                match result {
                    Ok(value) => match (value.get("shell").and_then(Value::as_str).filter(|name| !name.is_empty()), panel.shell_index()) {
                        (Some(name), Some(shell)) => { panel.tabs[shell].name = name.to_owned(); self.connect_terminal(shell); }
                        _ => panel.shell_error = Some(tr("term_shell_error")),
                    },
                    Err(error) => panel.shell_error = Some(failure_message(error)),
                }
            }
            Reply::Socket(id, uid, generation, event) => {
                let Some(panel) = self.terminal.as_mut().filter(|panel| panel.id == id) else { return; };
                let shown = panel.tabs.get(panel.active).is_some_and(|slot| slot.uid == uid);
                let Some(slot) = panel.tabs.iter_mut().find(|slot| slot.uid == uid && slot.generation == generation) else { return; };
                match event {
                    Ok(ws::Event::Connected) => {
                        let (cols, rows) = slot.view.dimensions();
                        slot.view = TermView::new(cols as usize, rows as usize);
                        slot.bounds.set(Bounds::default());
                        slot.fixture_loaded = false;
                        // Teclas de antes da conexão nova foram para um programa que já não as espera.
                        slot.unsent.clear();
                        slot.status = Status::Connected;
                    }
                    Ok(ws::Event::Data(bytes)) => {
                        let changed = slot.view.feed(&bytes);
                        let waiting = Self::flush_terminal(slot);
                        let failed = matches!(slot.status, Status::Failed(_));
                        if waiting { self.keep_sending(uid, cx); }
                        // Saída do programa chega o tempo todo: repinta só a raiz, onde o terminal é desenhado, e só da
                        // aba à vista. O `notify` do `Hangar` acordaria todas as áreas guardadas.
                        if !failed {
                            if changed && shown && !motion::tick_root(cx) { self.notify_areas(panes::AreaSet::NONE, cx); }
                            return;
                        }
                    }
                    Ok(ws::Event::Closed) => {
                        crate::log_line(&format!("terminal {}: o servidor fechou o socket", slot.name));
                        slot.socket = None; slot.unsent.clear(); slot.status = Status::Failed(tr("term_disconnected"));
                    }
                    Err(error) => {
                        crate::log_line(&format!("terminal {}: socket caiu: {error:?}", slot.name));
                        slot.socket = None; slot.unsent.clear(); slot.status = Status::Failed(socket_error(error));
                    }
                }
            }
            Reply::CodeList(key, request_key, attempt, result) => {
                if self.selected_key().as_ref() != Some(&key) { return; }
                let id = result.as_ref().ok().and_then(|value| value.get("terminals")).and_then(Value::as_array)
                    .and_then(|terms| terms.iter().find(|term| term.get("key").and_then(Value::as_str) == Some(request_key.as_str())))
                    .and_then(|term| term.get("id")).and_then(Value::as_str).map(str::to_owned);
                self.receive_terminal(Reply::List(key.name.clone(), result), window, cx);
                if let Some(id) = id {
                    self.open_session_terminal(&key.server, &key.name, &id, window, cx);
                } else if attempt == 0 {
                    self.read_run_code_terms(key, request_key, 1);
                } else {
                    self.action_feedback.insert(key, (tr("code_run_not_found"), true));
                }
            }
            Reply::List(name, result) => {
                // Falha de leitura mantém a lista anterior: o botão não some por um GET perdido.
                let Ok(value) = result else {
                    // Sem isto a releitura para, e o aviso "rodando" fica na tela para sempre.
                    if self.side.shortcut_running.contains_key(&name) { self.recheck_shortcut_terms(&name); }
                    return;
                };
                let terms = parse_shortcut_terms(&value);
                // Terminal do atalho fechado ou morto: o aviso "rodando" dele deixa de ser verdade.
                if let Some((id, text)) = self.side.shortcut_running.get(&name).cloned() {
                    if !terms.iter().any(|t| t.id == id && t.alive) {
                        self.side.shortcut_running.remove(&name);
                        self.action_feedback.retain(|key, note| !(key.name == name && note.0 == text));
                    } else {
                        // O programa pode fechar sozinho (a janela do RDP): relê a lista enquanto o aviso estiver na tela.
                        self.recheck_shortcut_terms(&name);
                    }
                }
                self.side.shortcut_terms.insert(name.clone(), terms);
                if self.terminal.as_ref().is_some_and(|panel| panel.session == name) { self.sync_shortcut_tabs(); }
            }
            Reply::Closed(name, result) => {
                if let (Err(error), Some(key)) = (result, self.selected_key().filter(|key| key.name == name)) {
                    self.action_feedback.insert(key, (tr("term_shortcut_close_error").replace("{error}", &Hangar::failure(&error)), true));
                }
                self.refresh_shortcut_terms(&name);
            }
            // A aba sai pela lista viva; só a falha precisa aparecer.
            Reply::HangarClosed(id, result) => {
                let Some(panel) = self.terminal.as_mut().filter(|panel| panel.id == id) else { return; };
                if let Err(error) = result {
                    panel.error = Some(tr("term_shortcut_close_error").replace("{error}", &hangar_failure(&error)));
                }
            }
        }
    }

    /// Devolve se ficou algo esperando a fila do socket: quem chama arma o reenvio (`keep_sending`).
    fn flush_terminal(slot: &mut Slot) -> bool {
        let Some(socket) = &slot.socket else { return false };
        slot.unsent.extend(slot.view.take_output());
        if let Err(error) = send_in_order(&mut slot.unsent, |bytes| socket.send(bytes)) {
            crate::log_line(&format!("terminal {}: envio falhou ({} quadros pendentes): {error:?}", slot.name, slot.unsent.len()));
            slot.status = Status::Failed(socket_error(error));
            // O resto não pode chegar ao programa com um buraco no meio.
            slot.unsent.clear();
        }
        !slot.unsent.is_empty()
    }

    /// Tecla repetida (Backspace segurado) enche a fila do socket mais rápido que o servidor lê: o resto sai sozinho
    /// quando houver lugar, sem esperar outra tecla nem dar o terminal como desconectado.
    fn keep_sending(&mut self, uid: u64, cx: &mut Context<Self>) {
        let Some(panel) = self.terminal.as_mut() else { return };
        let panel_id = panel.id;
        let Some(slot) = panel.tabs.iter_mut().find(|slot| slot.uid == uid) else { return };
        if slot.retry_armed || slot.unsent.is_empty() { return; }
        slot.retry_armed = true;
        let generation = slot.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEND_RETRY).await;
            let _ = this.update(cx, |this, cx| {
                let Some(slot) = this.terminal.as_mut().filter(|panel| panel.id == panel_id)
                    .and_then(|panel| panel.tabs.iter_mut().find(|slot| slot.uid == uid)) else { return };
                slot.retry_armed = false;
                // Socket trocado: as teclas eram do programa de antes.
                if slot.generation != generation { this.keep_sending(uid, cx); return; }
                Self::flush_terminal(slot);
                let failed = matches!(slot.status, Status::Failed(_));
                this.keep_sending(uid, cx);
                if failed { cx.notify(); }
            });
        }).detach();
    }

    /// A roda num quadro só (a fila do socket tem 8 lugares) e, com a fila cheia, perdida em vez de dar o
    /// terminal como desconectado. Só os bytes da roda: o pendente sai antes pelo `flush_terminal`.
    fn flush_wheel(slot: &mut Slot) {
        let Some(socket) = &slot.socket else { return };
        let bytes = slot.view.take_output().concat();
        if bytes.is_empty() { return; }
        // Teclas esperando a fila: a roda não passa na frente delas.
        if !slot.unsent.is_empty() { return; }
        match socket.send(&bytes) {
            Ok(_) => {}
            Err(crate::ws::Error::QueueFull) => crate::log_line(&format!("terminal {}: fila cheia, rolagem descartada", slot.name)),
            Err(error) => {
                crate::log_line(&format!("terminal {}: envio da roda falhou: {error:?}", slot.name));
                slot.status = Status::Failed(socket_error(error));
            }
        }
    }

    fn terminal_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.terminal.as_mut() else { return; };
        if !panel.focus.is_focused(window) { return; }
        let mods = event.keystroke.modifiers;
        if mods.control && mods.shift && matches!(event.keystroke.key.as_str(), "c" | "v") {
            cx.stop_propagation();
            return;
        }
        let Some(slot) = panel.tabs.get_mut(panel.active) else { return; };
        if !slot.accepts_input() {
            if event.keystroke.key == "tab" {
                if mods.shift { window.focus_prev(cx); } else { window.focus_next(cx); }
                cx.stop_propagation();
                return;
            }
            if !matches!(event.keystroke.key.as_str(), "escape" | "tab") { cx.stop_propagation(); }
            return;
        }
        let result = slot.view.key_down(event);
        let uid = slot.uid;
        if result.handled {
            if Self::flush_terminal(slot) { self.keep_sending(uid, cx); }
            cx.stop_propagation();
        }
        if result.redraw { cx.notify(); }
    }

    fn resize_terminal(&mut self, uid: u64, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.terminal.as_mut() else { return; };
        let Some(slot) = panel.tabs.iter_mut().find(|slot| slot.uid == uid) else { return; };
        if slot.bounds.get() == bounds && !slot.view.typography_changed() { return; }
        slot.bounds.set(bounds);
        if slot.view.resize_to_bounds(bounds, window) {
            let (cols, rows) = slot.view.dimensions();
            if let Some(socket) = &slot.socket { if let Err(error) = socket.resize(cols, rows) {
                crate::log_line(&format!("terminal {}: redimensionar falhou: {error:?}", slot.name));
                slot.status = Status::Failed(socket_error(error));
            } }
            cx.notify();
        }
    }

    pub(super) fn terminal_dragging(&self) -> bool { self.terminal.as_ref().is_some_and(|panel| panel.drag.is_some()) }

    pub(super) fn drag_terminal(&mut self, y: f32, pressed: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(panel) = self.terminal.as_mut() else { return; };
        let Some((start, height)) = panel.drag else { return; };
        if !pressed {
            panel.drag = None;
            // Coluna apertada: grava o que aparece, não o pedido que ela cortou.
            let shown = panel.shown.get();
            if shown > 0. { panel.height = panel.height.min(shown); }
            // Grava só ao soltar, e vale para o próximo terminal aberto.
            let mut next = appearance::get();
            next.terminal_height = panel.height;
            return self.apply_appearance(next, true, cx);
        }
        panel.height = (height + start - y).clamp(120., (f32::from(window.viewport_size().height) - 120.).min(800.).max(120.));
        cx.notify();
    }

    pub(super) fn render_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.terminal.as_ref()?;
        // Janela menor que a altura guardada: corta ao desenhar, sem mexer no guardado.
        let height = panel.height.min((f32::from(window.viewport_size().height) - 120.).max(120.));
        // Abrindo, sobe do pé com a altura final: a conversa encolhe uma vez só, não a cada quadro.
        let rising = !panel.maximized && !cx.reduce_motion() && panel.opened.elapsed() < motion::RESIZE.total();
        if rising { motion::request_frame(window, cx); }
        let below = if rising { height * (1. - motion::RESIZE.ease(motion::RESIZE.raw(panel.opened))) } else { 0. };
        let tab = panel.active;
        let body = match panel.tabs.get(tab) {
            Some(slot) => self.terminal_body(panel, slot, cx),
            // Sessão sem pane e sem atalho aberto: nada a anexar.
            None => div().id("terminal-grid").track_focus(&panel.focus).key_context("Terminal").relative().flex_1().min_h_0()
                .flex().items_center().justify_center().text_color(theme::muted()).bg(theme::background())
                .child(div().id("terminal-status").role(Role::Status).child(tr("term_shortcut_empty"))).into_any_element(),
        };
        let failed = panel.tabs.get(tab).is_some_and(|slot| slot.kind == Kind::Shell && panel.shell_error.is_some()
            || matches!(slot.status, Status::Failed(_)));
        // Aba nunca encolhe: com muitas, a fila rola na horizontal em vez de esmagar o rótulo.
        let mut tabs = div().id("terminal-tabs").flex().items_center().gap_1().min_w_0().flex_1().overflow_x_scroll().track_scroll(&panel.tab_scroll);
        let (mut plain, mut grouped, mut active_plain, mut active_grouped) = (0usize, 0usize, None, None);
        let live = self.live_for(&panel.server);
        let mut hangar_tabs = Vec::new();
        for (index, slot) in panel.tabs.iter().enumerate() {
            let selected = index == tab;
            let element = match &slot.kind {
                Kind::Session => Button::new("term-session").ghost().small().flex_shrink_0().selected(selected).label(panel.session.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(panel) = this.terminal.as_mut() { (panel.active, panel.error) = (index, None); panel.focus.focus(window, cx); }
                        this.refresh_hangar_sockets();
                        cx.notify();
                    })).into_any_element(),
                Kind::Shell => Button::new("term-shell").ghost().small().flex_shrink_0().selected(selected).label(tr("term_shell"))
                    .on_click(cx.listener(|this, _, window, cx| this.show_shell(window, cx))).into_any_element(),
                Kind::Shortcut(term) => {
                    let label = shortcut_tab_label(term);
                    let (id, close_id) = (term.id.clone(), term.id.clone());
                    div().flex().items_center().flex_shrink_0()
                        .child(Button::new(SharedString::from(format!("term-sc-{}", term.id))).ghost().small().selected(selected)
                            .label(label).tooltip(term.label.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(panel) = this.terminal.as_mut() {
                                    panel.error = None;
                                    if panel.select_shortcut(&id) { panel.focus.focus(window, cx); }
                                }
                                this.refresh_hangar_sockets();
                                cx.notify();
                            })))
                        .child(Button::new(SharedString::from(format!("term-sc-close-{}", term.id))).ghost().xsmall().label("×")
                            .accessibility_label(tr("term_shortcut_close").replace("{label}", &term.label))
                            .tooltip(tr("term_shortcut_close").replace("{label}", &term.label))
                            .on_click(cx.listener(move |this, _, _, cx| { this.close_shortcut(close_id.clone(), cx); cx.stop_propagation(); })))
                        .into_any_element()
                }
                Kind::Hangar(term) => {
                    let asking = live.iter().any(|t| t.term.id == term.id && t.term.alive && t.question.is_some());
                    let dot = div().size(px(7.)).flex_shrink_0().rounded_full()
                        .when(!term.alive, |el| el.border_1().border_color(theme::faint()))
                        .when(term.alive, |el| el.bg(if asking { theme::warning() } else { theme::success() }));
                    if selected { active_grouped = Some(grouped); }
                    grouped += 1;
                    let (id, close_id) = (term.id.clone(), term.id.clone());
                    let stop = tr_shared("term_hangar_parar", &[("label", term.label.as_str())]);
                    hangar_tabs.push(div().flex().items_center().flex_shrink_0()
                        .child(Button::new(SharedString::from(format!("term-hg-{}", term.id))).ghost().small().selected(selected)
                            .tooltip(term.label.clone())
                            .child(div().flex().items_center().gap(px(6.)).child(dot).child(shortcut_tab_label(term)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(panel) = this.terminal.as_mut() {
                                    panel.error = None;
                                    if panel.select_hangar(&id) { panel.focus.focus(window, cx); }
                                }
                                this.refresh_hangar_sockets();
                                cx.notify();
                            })))
                        .child(Button::new(SharedString::from(format!("term-hg-close-{}", term.id))).ghost().xsmall().label("×")
                            .accessibility_label(stop.clone()).tooltip(stop)
                            .on_click(cx.listener(move |this, _, _, cx| { this.close_hangar(close_id.clone(), cx); cx.stop_propagation(); })))
                        .into_any_element());
                    continue;
                }
            };
            if selected { active_plain = Some(plain); }
            plain += 1;
            tabs = tabs.child(element);
        }
        // Filhos da fila: as abas comuns, a marca do grupo HANGAR e as abas dele.
        let active_slot = panel.tabs.get(tab).map(|slot| slot.uid);
        if panel.scrolled_to.get() != active_slot {
            if let Some(child) = active_plain.or(active_grouped.map(|n| plain + 1 + n)) { panel.tab_scroll.scroll_to_item(child); }
            panel.scrolled_to.set(active_slot);
        }
        if !hangar_tabs.is_empty() {
            tabs = tabs.child(div().flex_shrink_0().flex().items_center().gap(px(8.)).ml(px(6.))
                .child(div().w(px(1.)).h(px(18.)).bg(theme::border_strong()))
                .child(div().text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(tr_shared("term_grupo_hangar", &[])))).children(hangar_tabs);
        }
        let header = div().h(px(38.)).flex_shrink_0().flex().items_center().gap_1().px_2()
            .bg(theme::raised()).border_b_1().border_color(theme::border())
            .child(tabs)
            .when_some(panel.error.clone(), |el, error| el.child(div().id("term-hangar-error").role(Role::Alert).flex_shrink_0().max_w(px(320.)).truncate()
                .text_xs().text_color(theme::warning()).child(error)))
            .when(failed, |el| el.child(Button::new("term-reconnect").ghost().small().icon(IconName::RefreshCw)
                .label(tr("term_reconnect")).on_click(cx.listener(|this, _, window, cx| {
                    if let Some(panel) = this.terminal.as_ref() {
                        let shell_unnamed = panel.tabs.get(panel.active).is_some_and(|slot| slot.kind == Kind::Shell && slot.name.is_empty());
                        if shell_unnamed { this.show_shell(window, cx); }
                        else { let tab = panel.active; this.connect_terminal(tab); cx.notify(); }
                    }
                }))))
            .child(chrome::icon_button("term-max", IconName::Maximize,
                tr(if panel.maximized { "term_restore" } else { "term_maximize" }), cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(panel) = this.terminal.as_mut() { panel.maximized = !panel.maximized; panel.focus.focus(window, cx); cx.notify(); }
                    cx.stop_propagation();
                })))
            .child(Button::new("term-close").ghost().small().label("✕").accessibility_label(tr("term_close"))
                .on_click(cx.listener(|this, _, window, cx| this.close_terminal(true, window, cx))));
        let terminal = div().id("terminal-panel")
            .when(panel.maximized, |el| el.absolute().inset_0().occlude())
            .when(!panel.maximized, |el| el.size_full())
            .flex().flex_col().min_h_0().border_t_1().border_color(theme::border()).bg(theme::background())
            .when(!panel.maximized, |el| el.child(div().id("term-resize").h(px(6.)).flex_shrink_0().cursor_row_resize()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    // Parte do que aparece: com a guardada cortada pela coluna, a alça seguiria parada até descer a diferença.
                    if let Some(panel) = this.terminal.as_mut() {
                        let shown = panel.shown.get();
                        panel.drag = Some((f32::from(event.position.y), if shown > 0. { shown } else { height }));
                        cx.notify();
                    }
                }))))
            .child(header).child(body);
        if panel.maximized { return Some(terminal.into_any_element()); }
        let shown = panel.shown.clone();
        Some(docked_terminal_frame(height)
            .child(canvas(move |bounds, _, _| shown.set(f32::from(bounds.size.height)), |_, _, _, _| {}).absolute().inset_0())
            .child(if rising { terminal.relative().top(px(below)) } else { terminal })
            .into_any_element())
    }

    fn terminal_body(&self, panel: &Panel, slot: &Slot, cx: &mut Context<Self>) -> AnyElement {
        let fixture_loaded = slot.fixture_loaded;
        let bounds = slot.bounds.clone();
        let typography_changed = slot.view.typography_changed();
        let entity = cx.entity();
        let uid = slot.uid;
        let shell_unnamed = slot.kind == Kind::Shell && slot.name.is_empty();
        let message = if shell_unnamed {
            panel.shell_error.clone().or_else(|| Some(tr("term_opening_shell")))
        } else { match &slot.status { Status::Connecting => Some(tr("term_connecting")),
            Status::Connected => None, Status::Failed(message) => Some(message.clone()) } };
        let failed = slot.kind == Kind::Shell && panel.shell_error.is_some() || matches!(slot.status, Status::Failed(_));
        div().id("terminal-grid").role(Role::Terminal).aria_label(tr("term_toggle"))
            .track_focus(&panel.focus).key_context("Terminal").relative().flex_1().min_h_0().overflow_hidden()
            .bg(theme::background()).child(slot.view.element())
            .child(canvas(move |area, window, cx| {
                if bounds.get() != area || typography_changed {
                    let entity = entity.clone();
                    window.defer(cx, move |window, cx| entity.update(cx, |this, cx| this.resize_terminal(uid, area, window, cx)));
                }
            }, |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                let Some(panel) = this.terminal.as_mut() else { return; };
                panel.focus.focus(window, cx);
                let Some(slot) = panel.tabs.get_mut(panel.active) else { return; };
                let at = event.position - slot.bounds.get().origin;
                slot.selecting = true;
                if slot.view.mouse_down(f32::from(at.x), f32::from(at.y), event.click_count) { cx.notify(); }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(slot) = this.terminal.as_mut().and_then(|panel| panel.tabs.get_mut(panel.active)) else { return; };
                if !slot.selecting { return; }
                if event.pressed_button != Some(MouseButton::Left) { slot.selecting = false; slot.view.mouse_up(); return; }
                let at = event.position - slot.bounds.get().origin;
                if slot.view.mouse_drag(f32::from(at.x), f32::from(at.y)) { cx.notify(); }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| {
                if let Some(slot) = this.terminal.as_mut().and_then(|panel| panel.tabs.get_mut(panel.active)) { slot.selecting = false; slot.view.mouse_up(); }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if let Some(slot) = this.terminal.as_mut().and_then(|panel| panel.tabs.get_mut(panel.active)) {
                    let at = event.position - slot.bounds.get().origin;
                    Self::flush_terminal(slot);
                    let can_send = slot.accepts_input();
                    if slot.view.scroll_wheel(event, f32::from(at.x), f32::from(at.y), can_send) { cx.notify(); }
                    Self::flush_wheel(slot);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyTerminal, _, cx| {
                if let Some(slot) = this.terminal.as_ref().and_then(|panel| panel.tabs.get(panel.active)) {
                    if let Some(text) = slot.view.selected_text() { cx.write_to_clipboard(ClipboardItem::new_string(text)); }
                }
            }))
            .on_action(cx.listener(|this, _: &PasteTerminal, _, cx| {
                if let Some(slot) = this.terminal.as_mut().and_then(|panel| panel.tabs.get_mut(panel.active)) {
                    if !slot.accepts_input() { return; }
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        if slot.view.paste(&text) { cx.notify(); }
                        let uid = slot.uid;
                        if Self::flush_terminal(slot) { this.keep_sending(uid, cx); }
                    }
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.terminal_key(event, window, cx)))
            .when_some(message, |el, message| {
                let notice = div().id("terminal-status").role(if failed { Role::Alert } else { Role::Status })
                    .absolute().text_color(if failed { theme::warning() } else { theme::muted() }).child(message);
                el.child(if fixture_loaded && failed { notice.top_0().right_0().p_2().bg(theme::raised()) }
                    else { notice.inset_0().flex().items_center().justify_center().bg(theme::background()) })
            }).into_any_element()
    }
}

/// Rótulo da aba do atalho: o nome e, depois que o comando saiu, o código (o pane continua com a saída na tela).
fn shortcut_tab_label(term: &ShortcutTerm) -> String {
    let label = conversation::one_line(&term.label, 60);
    if term.alive { return label; }
    let status = term.exit_code.map_or_else(|| tr("term_shortcut_ended"), |code| tr("term_shortcut_exit").replace("{code}", &code.to_string()));
    format!("{label} · {status}")
}

#[cfg(test)]
mod live_tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{parse_live_terms, TermQuestion};
    use serde_json::json;

    #[test]
    fn parses_hangar_and_question_and_skips_rows_without_id() {
        let list = parse_live_terms(&json!([
            {"id": "abc123", "label": "PMW", "alive": true, "exit_code": null, "created": 10, "owner": "", "key": "a-1",
             "origin": "sessao-a", "question": {"text": "Porta", "default": "3000", "screen": ["Porta [3000]:"]}},
            {"label": "sem id"}
        ]));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].key, "a-1");
        assert_eq!(list[0].question, Some(TermQuestion { text: "Porta".into(), default: "3000".into(), screen: vec!["Porta [3000]:".into()] }));
        assert!(parse_live_terms(&json!({"not": "a list"})).is_empty());
    }
}

#[cfg(test)]
mod layout_tests;

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{ShortcutTerm, parse_shortcut_terms, shortcut_tab_label};
    use serde_json::Value;

    #[test]
    fn orq_row_never_offers_the_terminal() {
        use super::{SessionInfo, terminal_offered};
        let orq = SessionInfo { provider: "orq".into(), ..Default::default() };
        assert!(!terminal_offered(&orq, false) && !terminal_offered(&orq, true), "nem com terminal de atalho");
        let pane = SessionInfo { provider: "claude".into(), ..Default::default() };
        assert!(terminal_offered(&pane, false));
        let paired = SessionInfo { guest_kind: Some("pair".into()), ..pane.clone() };
        assert!(!terminal_offered(&paired, true), "a sessão da outra pessoa não tem terminal");
        let headless = SessionInfo { headless: true, ..pane };
        assert!(!terminal_offered(&headless, false) && terminal_offered(&headless, true));
    }

    fn term(id: &str, alive: bool, exit_code: Option<i64>) -> ShortcutTerm {
        ShortcutTerm { id: id.into(), label: format!("L{id}"), alive, exit_code }
    }

    #[test]
    fn parses_the_shortcut_terminal_list() {
        let value: Value = serde_json::from_str(r#"{"terminals": [
            {"id": "a1b2c3", "label": "RDP", "alive": true, "exit_code": null, "created": 1},
            {"id": "d4e5f6", "label": "Build", "alive": false, "exit_code": 2},
            {"label": "sem id"}
        ]}"#).unwrap();
        assert_eq!(parse_shortcut_terms(&value), vec![
            ShortcutTerm { id: "a1b2c3".into(), label: "RDP".into(), alive: true, exit_code: None },
            ShortcutTerm { id: "d4e5f6".into(), label: "Build".into(), alive: false, exit_code: Some(2) },
        ]);
        assert!(parse_shortcut_terms(&Value::Null).is_empty());
    }

    /// Fila do socket cheia (tecla repetida mais rápido que o servidor lê): as teclas esperam na ordem; só a falha
    /// de verdade as descarta.
    #[test]
    fn a_full_queue_keeps_the_keys_in_order_and_only_a_real_failure_drops_them() {
        use std::collections::VecDeque;
        use crate::ws::Error;
        let frames = |list: &[&[u8]]| list.iter().map(|bytes| bytes.to_vec()).collect::<VecDeque<_>>();
        let mut unsent = frames(&[b"a", b"b", b"c"]);
        let (sent, room) = (std::cell::RefCell::new(Vec::new()), std::cell::Cell::new(1));
        let send = |bytes: &[u8]| if room.get() == 0 { Err(Error::QueueFull) } else { room.set(room.get() - 1); sent.borrow_mut().push(bytes.to_vec()); Ok(()) };
        assert!(super::send_in_order(&mut unsent, send).is_ok());
        assert_eq!(unsent, frames(&[b"b", b"c"]), "o que não coube espera, na ordem");
        room.set(5);
        assert!(super::send_in_order(&mut unsent, send).is_ok());
        assert!(unsent.is_empty());
        assert_eq!(sent.into_inner(), frames(&[b"a", b"b", b"c"]).into_iter().collect::<Vec<_>>());
        let mut unsent = frames(&[b"d"]);
        assert!(matches!(super::send_in_order(&mut unsent, |_| Err(Error::Closed)), Err(Error::Closed)));
        let mut unsent: std::collections::VecDeque<Vec<u8>> = (0..=super::MAX_UNSENT).map(|_| b"x".to_vec()).collect();
        assert!(matches!(super::send_in_order(&mut unsent, |_| Err(Error::QueueFull)), Err(Error::QueueFull)), "servidor que não lê mais vira erro");
    }

    #[test]
    fn dead_tab_label_carries_the_exit_status() {
        assert_eq!(shortcut_tab_label(&term("1", true, None)), "L1");
        assert!(shortcut_tab_label(&term("1", false, Some(3))).contains('3'));
    }
}
