//! Hangar em outros apps (Muse, ChatGPT, Claude…): o que o servidor diz deles, a leitura enquanto a tela está aberta e as
//! ações. A regra é de `api::outside_apps`; o palco de conectar fica em `connector`, e a página em `page`.
use super::*;
use super::main_machine::{parts, stage};
use super::settings::{Page, PageHeader, SettingsPage};
use crate::{api::{main_machine::MainHost, outside_apps as rules}, motion::{MAIN_MACHINE_GLIDE as GLIDE, MAIN_MACHINE_RISE as RISE, MAIN_MACHINE_SHOW as SHOW}};
use rules::{Ask, ConnectedApp, Entry, Handoff, Kind, OpenedSession, OutsideView, Phase, SessionState};
use std::{rc::Rc, sync::LazyLock};

mod connector;
mod history;
pub(crate) mod news;
mod page;
#[cfg(any(test, debug_assertions))]
mod preview;
mod route;
mod scene;

/// Depois de uma falha de rede, quanto esperar para ler de novo.
const RETRY: Duration = Duration::from_secs(3);

/// O logo do app num quadrado de `side`; "Outro app" não tem um e fica com o mais.
fn logo(kind: Kind, side: f32, radius: f32, ink: Hsla) -> AnyElement {
    static LOGOS: LazyLock<[Arc<Image>; 4]> = LazyLock::new(|| [
        include_bytes!("../../assets/outside-apps/muse.png").as_slice(), include_bytes!("../../assets/outside-apps/chatgpt.png").as_slice(),
        include_bytes!("../../assets/outside-apps/claude.png").as_slice(), include_bytes!("../../assets/outside-apps/grokbot.png").as_slice(),
    ].map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))));
    let index = match kind { Kind::Muse => 0, Kind::Chatgpt => 1, Kind::Claude => 2, Kind::Grok => 3,
        Kind::Other => return chrome::small_icon(IconName::Plus, side * 0.48, ink).into_any_element() };
    img(Arc::clone(&LOGOS[index])).size(px(side)).flex_shrink_0().rounded(px(radius)).into_any_element()
}

/// O que está indo ao servidor pelo palco. Fica até a leitura seguinte: antes dela, a da tela ainda é a de antes do pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending { Opening, Answering(bool) }

/// O que fazer depois de uma leitura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next { Since(u64), Later, Stop }

/// Um app que ainda entra por outra máquina da pessoa, de quando a principal era ela.
struct Stray { machine: String, server: String, api: Option<Api>, app: ConnectedApp }

impl Stray {
    fn key(&self) -> String { format!("{}::{}", self.server, self.app.id) }
}

pub(super) struct OutsidePage {
    /// `None` na prévia e nos testes: nada fala com servidor.
    api: Option<Api>,
    /// A máquina principal: o nome, a chave (`servers::norm`) e se a pessoa tem outra além dela.
    machine: String,
    server: String,
    several: bool,
    strays: Vec<Stray>,
    /// As outras máquinas ainda não foram lidas desde que a página abriu.
    strays_due: bool,
    runtime: Arc<Runtime>,
    hangar: WeakEntity<Hangar>,
    view: Option<Rc<OutsideView>>,
    /// A última leitura falhou; o que já se leu continua na tela.
    unread: bool,
    /// Servidor de antes desta tela.
    outdated: bool,
    visible: bool,
    /// O palco está aberto: a leitura segue mesmo que a página saia.
    connecting: bool,
    poll: Option<Task<()>>,
    sending: Option<Task<()>>,
    pending: Option<Pending>,
    failed: Option<Pending>,
    /// O app do cartão. Sem escolha, o usado por último.
    selected: Option<String>,
    leaving: Option<String>,
    action_failed: bool,
    /// O recado que está sendo escrito para cada app.
    drafts: HashMap<String, Entity<TextareaState>>,
    /// O que cada app fez, pelo id dele.
    histories: HashMap<String, history::History>,
    noting: Option<String>,
    /// O app e a frase de por que o recado não ficou.
    note_failed: Option<(String, String)>,
    removing: Option<String>,
    /// O exemplo que acabou de ser copiado.
    copied: Option<usize>,
    copied_end: Option<Task<()>>,
    opened: Instant,
    _active: Subscription,
}

impl OutsidePage {
    fn new(api: Option<Api>, runtime: Arc<Runtime>, hangar: WeakEntity<Hangar>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            api, machine: String::new(), server: String::new(), several: false, strays: Vec::new(), strays_due: true, runtime, hangar, view: None, unread: false, outdated: false, visible: true, connecting: false, poll: None, sending: None, pending: None, failed: None,
            selected: None, leaving: None, action_failed: false, drafts: HashMap::new(), histories: HashMap::new(), noting: None, note_failed: None, removing: None,
            copied: None, copied_end: None, opened: Instant::now(),
            // O palco da página para com a janela sem foco; na volta é preciso pedir o primeiro quadro.
            _active: cx.observe_window_activation(window, |_, _, cx| cx.notify()),
        };
        page.watch(cx);
        page
    }

    /// Volta à página: o palco entra de novo, e a leitura recomeça por baixo do que já está na tela.
    pub(super) fn entered(&mut self, cx: &mut Context<Self>) {
        (self.visible, self.outdated, self.strays_due, self.opened) = (true, false, true, Instant::now());
        for history in self.histories.values_mut() { history.read_again(); }
        self.watch(cx);
    }

    pub(super) fn left(&mut self) {
        self.visible = false;
        if !self.connecting { self.poll = None; }
    }

    /// Lê agora e fica esperando mudança enquanto alguém olha.
    fn watch(&mut self, cx: &mut Context<Self>) {
        self.poll = None;
        let Some(api) = self.api.clone().filter(|_| (self.visible || self.connecting) && !self.outdated) else { return };
        let runtime = self.runtime.clone();
        self.poll = Some(cx.spawn(async move |this, cx| {
            let mut since = None;
            loop {
                let api = api.clone();
                let read = spawn_request(&runtime, async move { api.outside_apps(since).await }).await;
                match this.update(cx, |this, cx| this.receive(read, cx)) {
                    Ok(Next::Since(rev)) => since = Some(rev),
                    Ok(Next::Later) => { since = None; cx.background_executor().timer(RETRY).await; }
                    Ok(Next::Stop) | Err(_) => return,
                }
            }
        }));
    }

    fn receive(&mut self, read: Result<OutsideView, Failure>, cx: &mut Context<Self>) -> Next {
        cx.notify();
        match read {
            Ok(view) => {
                let rev = view.rev;
                (self.pending, self.unread) = (None, false);
                self.histories.retain(|id, _| view.apps.iter().any(|app| app.id == *id));
                self.view = Some(Rc::new(view));
                self.follow_history(cx);
                Next::Since(rev)
            }
            Err(error) if api::route_missing(&error) => { self.outdated = true; Next::Stop }
            Err(error) => {
                if !self.unread { crate::log_line(&format!("outside_apps: leitura falhou: {}", Hangar::fetch_failure(&error))); }
                self.unread = true;
                Next::Later
            }
        }
    }

    // ---- O palco ----

    /// Uma ação do palco: a leitura só volta depois da resposta.
    fn send<F>(&mut self, pending: Pending, request: impl FnOnce(Api) -> F, cx: &mut Context<Self>)
    where F: Future<Output = Result<(), Failure>> + Send + 'static {
        self.failed = None;
        let Some(api) = self.api.clone() else { return };
        (self.pending, self.poll) = (Some(pending), None);
        let result = spawn_request(&self.runtime, request(api));
        self.sending = Some(cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    crate::log_line(&format!("outside_apps: {pending:?} falhou: {}", Hangar::fetch_failure(&error)));
                    (this.pending, this.failed) = (None, Some(pending));
                }
                this.watch(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_window(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.send(Pending::Opening, move |api| async move { api.open_outside_window(kind).await }, cx);
    }

    fn answer(&mut self, ids: Vec<String>, allow: bool, cx: &mut Context<Self>) {
        self.send(Pending::Answering(allow), move |api| async move {
            for id in ids { api.answer_outside_request(&id, allow).await?; }
            Ok::<_, Failure>(())
        }, cx);
    }

    fn stage_opened(&mut self, cx: &mut Context<Self>) {
        (self.connecting, self.failed) = (true, None);
        if self.poll.is_none() && self.pending.is_none() { self.watch(cx); }
    }

    /// O palco fechou. `abandoned`: sem terminar, a espera do servidor fecha junto, e ninguém entra sem a tela à vista.
    fn stage_closed(&mut self, abandoned: bool, connected: Option<String>, cx: &mut Context<Self>) {
        (self.connecting, self.pending, self.failed, self.sending) = (false, None, None, None);
        if connected.is_some() { self.selected = connected; }
        if let Some(api) = self.api.clone().filter(|_| abandoned) {
            self.poll = None;
            run_no_window(&self.runtime, async move { api.close_outside_window().await }, cx, |this, result, cx| {
                if let Err(error) = result { crate::log_line(&format!("outside_apps: a espera não fechou: {}", Hangar::fetch_failure(&error))); }
                // O palco pode ter aberto de novo nesse meio-tempo, com um pedido que traz a própria leitura.
                if this.pending.is_none() { this.watch(cx); }
            });
        } else if !self.visible { self.poll = None; }
        self.follow_history(cx);
        cx.notify();
    }

    // ---- A página ----

    /// O app do cartão: o escolhido, enquanto existir; senão, o usado por último.
    fn shown(&self) -> Option<&ConnectedApp> {
        let apps = &self.view.as_ref()?.apps;
        self.selected.as_ref().and_then(|id| apps.iter().find(|app| app.id == *id)).or_else(|| apps.iter().rev().max_by_key(|app| app.last_seen))
    }

    /// Dá para conectar um app agora.
    fn ready(&self) -> bool { !self.outdated && self.view.as_ref().is_some_and(|view| view.address.is_some() && !view.fault) }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        (self.selected, self.copied, self.action_failed) = (Some(id), None, false);
        self.follow_history(cx);
        cx.notify();
    }

    fn disconnect(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| self.leaving.is_none()) else { return };
        (self.leaving, self.action_failed) = (Some(id.clone()), false);
        run_no_window(&self.runtime, async move { api.disconnect_outside_app(&id).await }, cx, |this, result, cx| this.acted(result, cx));
        cx.notify();
    }

    fn remove_note(&mut self, app: String, note: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| self.removing.is_none()) else { return };
        (self.removing, self.action_failed) = (Some(note.clone()), false);
        run_no_window(&self.runtime, async move { api.remove_outside_note(&app, &note).await }, cx, |this, result, cx| this.acted(result, cx));
        cx.notify();
    }

    fn acted(&mut self, result: Result<(), Failure>, cx: &mut Context<Self>) {
        (self.leaving, self.removing) = (None, None);
        if let Err(error) = result {
            crate::log_line(&format!("outside_apps: ação falhou: {}", Hangar::fetch_failure(&error)));
            self.action_failed = true;
        }
        if self.pending.is_none() { self.watch(cx); }
    }

    /// Lê uma vez os apps de cada uma das outras máquinas. A que falha não muda a tela: só os apps da principal dependem dela.
    fn look_for_strays(&mut self, others: Vec<ServerEntry>, cx: &mut Context<Self>) {
        self.strays_due = false;
        self.strays.retain(|stray| others.iter().any(|entry| entry.id == stray.server));
        for entry in others {
            let api = match Api::new(&entry.address, &entry.token) {
                Ok(api) => api,
                Err(error) => { crate::log_line(&format!("outside_apps: {} não foi lida: {}", entry.id, Hangar::fetch_failure(&error))); continue; }
            };
            let reader = api.clone();
            run_no_window(&self.runtime, async move { reader.outside_apps(None).await }, cx, move |this, read, _| match read {
                Ok(view) => {
                    this.strays.retain(|stray| stray.server != entry.id);
                    this.strays.extend(view.apps.into_iter().map(|app| Stray { machine: entry.label.clone(), server: entry.id.clone(), api: Some(api.clone()), app }));
                }
                Err(error) => crate::log_line(&format!("outside_apps: {} não foi lida: {}", entry.id, Hangar::fetch_failure(&error))),
            });
        }
    }

    fn disconnect_stray(&mut self, key: String, cx: &mut Context<Self>) {
        if self.leaving.is_some() { return; }
        let Some((api, id)) = self.strays.iter().find(|stray| stray.key() == key).and_then(|stray| Some((stray.api.clone()?, stray.app.id.clone()))) else { return };
        (self.leaving, self.action_failed) = (Some(key.clone()), false);
        run_no_window(&self.runtime, async move { api.disconnect_outside_app(&id).await }, cx, move |this, result, cx| {
            if result.is_ok() { this.strays.retain(|stray| stray.key() != key); }
            this.acted(result, cx);
        });
        cx.notify();
    }

    /// O campo do recado deste app, com o que a pessoa já escreveu.
    fn draft(&mut self, app: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        if let Some(draft) = self.drafts.get(app) { return draft.clone(); }
        let draft = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6).placeholder(tr_shared("outside_apps_notes_placeholder", &[])));
        // O botão liga e desliga com o texto.
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        self.drafts.insert(app.to_owned(), draft.clone());
        draft
    }

    fn leave_note(&mut self, app: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.drafts.get(&app).cloned() else { return };
        let text = input.read(cx).value().trim().to_owned();
        let Some(api) = self.api.clone().filter(|_| self.noting.is_none() && !text.is_empty()) else { return };
        (self.noting, self.note_failed) = (Some(app.clone()), None);
        let sent = text.clone();
        let to = app.clone();
        run(&self.runtime, async move { api.leave_outside_note(&to, &text).await }, window, cx, move |this, result, window, cx| {
            this.noting = None;
            match result {
                // O que foi escrito depois de mandar fica.
                Ok(()) => if input.read(cx).value().trim() == sent { input.update(cx, |input, cx| input.set_value("", window, cx)); },
                Err(error) => {
                    crate::log_line(&format!("outside_apps: recado não guardado: {}", Hangar::fetch_failure(&error)));
                    // Recado recusado pelo servidor não passa tentando de novo: vale a frase dele.
                    let text = if error.status == Some(422) { Hangar::fetch_failure(&error) } else { tr_shared("outside_apps_notes_failed", &[]) };
                    this.note_failed = Some((app, text));
                }
            }
            if this.pending.is_none() { this.watch(cx); }
        });
        cx.notify();
    }

    fn copy_example(&mut self, index: usize, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(index);
        self.copied_end = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| { this.copied = None; cx.notify(); });
        }));
        cx.notify();
    }
}

impl Hangar {
    /// A página é da máquina principal, e não da ativa: nasce na primeira abertura e só é refeita quando a principal muda.
    pub(super) fn render_outside_apps(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let header = PageHeader::new(Page::OutsideApps.title());
        // A amostra da galeria não tem máquina por trás.
        #[cfg(debug_assertions)]
        if let Some(page) = Self::kept_page(&self.outside_apps_page, &Default::default()) { return Self::outside_apps_settings(header, page, cx); }
        #[cfg(debug_assertions)]
        if let Some(notice) = preview::host_notice(cx.entity().downgrade()) { return SettingsPage::new(header, notice); }
        let machines = self.main_machine_count();
        let host = match self.main_machine_host() {
            MainHost::Ready(entry) => entry.clone(),
            MainHost::Off(entry) => return SettingsPage::new(header, page::host_off(&entry.label)),
            MainHost::Reading => return SettingsPage::new(header, page::loading()),
            MainHost::Choose if machines > 0 => return SettingsPage::new(header, page::choose_host(cx.entity().downgrade())),
            MainHost::Choose | MainHost::Missing => return SettingsPage::new(header, page::host_missing()),
        };
        let key = (host.address.clone(), host.token.clone());
        let page = match Self::kept_page(&self.outside_apps_page, &key) {
            Some(page) => page,
            None => {
                let api = match Api::new(&host.address, &host.token) {
                    Ok(api) => api,
                    Err(error) => return SettingsPage::new(header, vault::muted(Self::fetch_failure(&error))),
                };
                let (runtime, hangar) = (self.runtime.clone(), cx.entity().downgrade());
                let page = cx.new(|cx| OutsidePage::new(Some(api), runtime, hangar, window, cx));
                self.outside_apps_page = Some((key, page.clone()));
                page
            }
        };
        let others = page.read(cx).strays_due.then(|| self.main_machine_others(&host)).flatten();
        page.update(cx, |page, cx| {
            (page.machine, page.server, page.several) = (host.label, servers::norm(&host.address), machines > 1);
            if let Some(others) = others { page.look_for_strays(others, cx); }
        });
        Self::outside_apps_settings(header, page, cx)
    }

    fn outside_apps_settings(header: PageHeader, page: Entity<OutsidePage>, cx: &App) -> SettingsPage {
        if !page.read(cx).ready() { return SettingsPage::new(header, page); }
        let stage = page.clone();
        let connect = Button::new("outside-apps-connect").primary().small().icon(IconName::Plus).label(tr_shared("outside_apps_connect", &[]))
            .on_click(move |_, window, cx| connector::open(&stage, None, window, cx));
        SettingsPage::new(header.action(connect), page)
    }

    /// O Hangar Connect é ligado em cada máquina, e a página dele é a da ativa: a principal passa a ser ela.
    fn open_connect_of(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_key(server) && let Some(entry) = self.servers.iter().find(|entry| servers::norm(&entry.address) == server).cloned() {
            self.activate_server(entry, window, cx);
        }
        self.open_settings(Page::Connect, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::TestAppContext;

    fn page(cx: &mut TestAppContext) -> Entity<OutsidePage> {
        cx.update(|cx| gpui_kit::init(cx));
        cx.add_window_view(|window, cx| OutsidePage::new(None, Arc::new(Runtime::new().unwrap()), WeakEntity::new_invalid(), window, cx)).0
    }

    fn app(id: &str, last_seen: Option<u64>) -> ConnectedApp { ConnectedApp { id: id.into(), last_seen, ..Default::default() } }

    fn failure(status: u16) -> Failure { Failure { status: Some(status), ..Failure::local("network_error") } }

    #[::gpui::test]
    fn the_card_opens_on_the_last_used_app_and_a_lost_choice_gives_way(cx: &mut TestAppContext) {
        let page = page(cx);
        page.update(cx, |page, cx| {
            page.view = Some(Rc::new(OutsideView { apps: vec![app("a", None), app("b", Some(20)), app("c", Some(10))], ..Default::default() }));
            let shown = |page: &OutsidePage| page.shown().map(|app| app.id.clone());
            assert_eq!(shown(page).as_deref(), Some("b"));
            page.select("c".into(), cx);
            assert_eq!(shown(page).as_deref(), Some("c"));
            page.select("sumiu".into(), cx);
            assert_eq!(shown(page).as_deref(), Some("b"));
        });
    }

    #[::gpui::test]
    fn an_old_server_stops_the_reading_and_a_failure_keeps_what_is_on_the_screen(cx: &mut TestAppContext) {
        let page = page(cx);
        page.update(cx, |page, cx| {
            assert_eq!(page.receive(Ok(OutsideView { rev: 7, ..Default::default() }), cx), Next::Since(7));
            assert_eq!(page.receive(Err(Failure::local("network_error")), cx), Next::Later);
            assert!(page.unread && page.view.is_some());
            assert_eq!(page.receive(Err(failure(404)), cx), Next::Stop);
            assert!(page.outdated);
        });
    }

    #[::gpui::test]
    fn what_was_sent_stays_busy_until_the_next_reading(cx: &mut TestAppContext) {
        let page = page(cx);
        page.update(cx, |page, cx| {
            page.pending = Some(Pending::Opening);
            page.receive(Err(Failure::local("network_error")), cx);
            assert_eq!(page.pending, Some(Pending::Opening));
            page.receive(Ok(OutsideView::default()), cx);
            assert_eq!(page.pending, None);
        });
    }
}
