//! Assistente próprio: no lugar do Assistente do Hangar, a página de outro, escolhida em Configurações › Assistente. A aba
//! é a página dele entre as barras do app; a faixa, uma página sem fundo por cima de qualquer tela, chamada pelo atalho
//! (`hangar://assistant/talk`). A página avisa por `window.hangarAssistant` e ouve o evento `hangar-assistant`.
use super::*;
use super::settings::page_kit::{Look, press};
use crate::browser::AssistantSite;
use serde::{Deserialize, Serialize};
#[path = "own_assistant/page.rs"]
mod page;
#[path = "own_assistant/settings.rs"]
mod options;
#[path = "own_assistant/work_folder.rs"]
mod work_folder;
#[path = "own_assistant/access.rs"]
mod access;
#[path = "own_assistant/requests.rs"]
pub(super) mod requests;
pub(crate) use options::mode_option;
use page::{Page, Said, VoiceAsk};

pub(super) const TALK_LINK: &str = "hangar://assistant/talk";
/// Quanto a faixa tem para ficar pronta; depois, o login venceu ou a página está fora, e a aba mostra o que houve.
const READY_WAIT: Duration = Duration::from_secs(8);
/// Depois do pedido de encerrar, quanto a página tem para se despedir antes de a faixa sair assim mesmo.
const LEAVE_WAIT: Duration = Duration::from_millis(1200);
/// A faixa carrega com o app já de pé, para o primeiro atalho não esperar por ela.
const WARM_UP: Duration = Duration::from_secs(5);
/// Quanto a faixa que deu lugar à aba segura o motor: a aba já o pegou bem antes.
const HAND_OVER: Duration = Duration::from_secs(5);
const SESSION_WAIT: Duration = Duration::from_millis(250);
const SESSION_TRIES: usize = 12;
/// A faixa mostra a página ancorada na base; mais alta que isto ela só cobriria a conversa.
const STRIP_HEIGHT: f32 = 560.;

/// O link do atalho, com ou sem barra no fim; o resto do endereço não conta.
pub(super) fn is_talk_link(link: &str) -> bool { link.split(['?', '#']).next().unwrap_or("").trim_end_matches('/') == TALK_LINK }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    on: bool,
    name: String,
    url: String,
    strip_url: String,
    /// Senha do cofre que entra na página: o id e o nome.
    login: Option<(String, String)>,
    /// O Assistente do Hangar estava ligado quando este entrou no lugar dele: voltando, ele religa.
    resume: bool,
    /// Os dois atendem: a página mostra o que o Assistente do Hangar achou.
    together: bool,
}

impl Config {
    fn site(&self) -> Option<AssistantSite> { AssistantSite::new(&self.url, false, theme::is_dark()) }
    fn strip(&self) -> Option<AssistantSite> { AssistantSite::new(&self.strip_url, true, theme::is_dark()) }
    fn active(&self) -> bool { self.on && self.site().is_some() }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Strip {
    #[default]
    Down,
    /// Pedida, esperando a página ficar pronta.
    Opening,
    Up,
    /// Encerrada pela pessoa: a página se despede.
    Leaving,
}

/// O que o atalho faz.
#[derive(Debug, PartialEq)]
enum Talk { Tab, OpenTab, OpenStrip, CloseStrip, Nothing }

fn talk(tab_open: bool, can_strip: bool, strip: Strip) -> Talk {
    match strip {
        Strip::Opening | Strip::Up => Talk::CloseStrip,
        // A conversa anterior ainda se despede: o `closed` dela fecharia a nova.
        Strip::Leaving => Talk::Nothing,
        _ if tab_open => Talk::Tab,
        _ if can_strip => Talk::OpenStrip,
        _ => Talk::OpenTab,
    }
}

#[derive(Default)]
pub(super) struct OwnAssistant {
    config: Config,
    icon: Option<Arc<RenderImage>>,
    /// O PNG de onde ele veio: a página o manda a cada carga.
    icon_png: Vec<u8>,
    /// O arquivo do ícone já foi lido, ou é de outro endereço e está saindo do disco.
    icon_read: bool,
    pub(super) open: bool,
    /// A conversa aberta quando a aba entrou: outra no lugar a fecha.
    selected: Option<SessionKey>,
    tab: Option<(Entity<Page>, Subscription)>,
    strip_page: Option<(Entity<Page>, Subscription)>,
    strip: Strip,
    /// Quem tinha o teclado antes da faixa.
    back: Option<FocusHandle>,
    wait: Option<Task<()>>,
    /// Sessão pedida pela página que ainda não chegou à lista; outro pedido toma o lugar.
    session: Option<Task<()>>,
    warm: Option<Task<()>>,
    form: options::Form,
    /// O arquivo com o PID está no disco.
    published: bool,
    /// A pessoa acabou de marcar que os dois ficam ligados, e o do Hangar ainda não ligou.
    asked: bool,
    /// Troca com o Assistente do Hangar esperando a anterior terminar.
    handover: Option<Task<()>>,
    /// Conta as gravações do arquivo: a mais velha que chegar depois não vale.
    saves: u64,
    /// A chave da página, fora do `assistant.json`.
    keys: access::Keys,
    key_saves: u64,
    /// A última gravação da chave falhou: ela só vale até o app fechar.
    keys_unsaved: bool,
    /// Em que pé está a retirada de cada chave que já saiu daqui.
    keys_taking: HashMap<access::Ending, access::Taking>,
    /// Pedidos das sessões para ligar um assistente.
    cards: requests::Cards,
    _quit: Option<Subscription>,
}

fn file(name: &str) -> Option<std::path::PathBuf> { Some(appearance::dir()?.join(name)) }

/// O PID do app em `assistant.pid`, só enquanto ele atende o atalho: quem o aperta decide por aqui se chama o app.
/// Diz se o disco ficou de acordo.
fn publish(on: bool) -> bool {
    let Some(path) = file("assistant.pid") else { return false };
    let own = std::process::id().to_string();
    let result = if on { std::fs::write(&path, format!("{own}\n")) }
        else if std::fs::read_to_string(&path).is_ok_and(|pid| pid.trim() == own) { std::fs::remove_file(&path) } else { Ok(()) };
    if let Err(error) = &result { crate::log_line(&format!("assistant: {}: {error}", path.display())); }
    result.is_ok()
}

/// O ícone no disco (`None` o apaga), na ordem em que as trocas foram pedidas: a gravação que se atrasou não repõe o velho.
fn store_icon(runtime: &tokio::runtime::Runtime, png: Option<Vec<u8>>) {
    static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use std::sync::atomic::Ordering;
    let Some(path) = file("assistant-icon.png") else { return };
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    runtime.spawn_blocking(move || {
        let _writing = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if TURN.load(Ordering::SeqCst) != turn { return; }
        let result = match png { Some(png) => std::fs::write(&path, png), None if path.exists() => std::fs::remove_file(&path), None => Ok(()) };
        if let Err(error) = result { crate::log_line(&format!("assistant: icon not saved: {error}")); }
    });
}

/// O botão do assistente próprio na barra de cima, com o que o do Hangar achou e ainda não foi visto, sem o clique; a novidade desenha o mesmo.
pub(crate) fn topbar_button(on: bool, name: String, icon: Option<Arc<RenderImage>>, unseen: usize, ping: Option<(u64, Instant)>, cx: &App) -> Button {
    let label = super::assistant::unseen_label(name.clone(), unseen);
    let ink = if on { theme::accent_text() } else { theme::muted() };
    let icon = match icon {
        Some(icon) => img(icon).size(px(16.)).rounded(px(4.)).into_any_element(),
        None => chrome::small_icon(IconName::Bot, 15., ink).into_any_element(),
    };
    Button::new("topbar-own-assistant")
        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() }).foreground(ink).hover(theme::hover()).active(theme::hover()))
        .h(px(26.)).px(px(8.)).rounded(px(6.)).selected(on)
        .when(on, |el| el.bg(theme::accent_dim()).border_1().border_color(theme::accent().opacity(0.35)))
        .accessibility_label(label.clone()).tooltip(label)
        .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).child(icon).child(div().max_w(px(160.)).truncate().child(name))
            .children(super::assistant::unseen_badge(unseen, ping, cx)))
}

/// O aviso de que a faixa vem.
pub(crate) fn opening_pill(name: &str) -> Stateful<Div> {
    div().id("own-assistant-opening").role(Role::Status).flex().items_center().gap(px(8.)).px(px(14.)).py(px(8.)).rounded_full()
        .bg(theme::surface()).border_1().border_color(theme::border_strong()).shadow(theme::card_shadow()).text_size(px(13.)).text_color(theme::text())
        .child(chrome::Spinner::new("own-assistant-opening-spin", IconName::LoaderCircle, px(14.), theme::muted()))
        .child(tr("own_assistant_opening").replace("{name}", name))
}

impl Hangar {
    pub(super) fn own_assistant_active(&self) -> bool { self.own_assistant.config.active() }

    pub(super) fn start_own_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut unread = false;
        match file("assistant.json").map(|path| appearance::read_json::<Config>(&path)) {
            Some(Ok(Some(config))) => self.own_assistant.config = config,
            Some(Err(error)) => {
                unread = true;
                crate::log_line(&format!("assistant: {error}"));
            }
            _ => {}
        }
        self.load_own_keys();
        // A retirada que não chegou ao disco se refaz; sem ler a configuração, não dá para dizer que a chave sobrou.
        if !unread { self.check_own_access(cx); }
        self.own_assistant._quit = Some(cx.on_app_quit(|_, _| { publish(false); async {} }));
        self.own_assistant_changed(window, cx);
    }

    /// O modo ligou, desligou ou mudou de endereço: publica quem atende o atalho e deixa a faixa a caminho.
    fn own_assistant_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.own_assistant_active();
        if self.own_assistant.published != active && publish(active) { self.own_assistant.published = active; }
        if active && !std::mem::replace(&mut self.own_assistant.icon_read, true) && let Some(png) = file("assistant-icon.png").and_then(|path| std::fs::read(path).ok()) {
            (self.own_assistant.icon, self.own_assistant.icon_png) = (crate::media::decode(&png, 64, 64, None), png);
        }
        self.redraw(panes::Area::Top, cx);
        #[cfg(target_os = "linux")]
        if active { self.runtime.spawn(crate::browser::install_fluid()); }
        self.own_assistant.warm = (active && self.own_assistant.strip_page.is_none() && self.own_assistant.config.strip().is_some()).then(|| cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(WARM_UP).await;
            let _ = this.update_in(cx, |this, window, cx| if !this.own_tab_signing_in(cx) { this.own_strip_page(window, cx); });
        }));
    }

    fn save_own_assistant(&mut self) {
        static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        self.own_assistant.saves += 1;
        let (config, generation) = (self.own_assistant.config.clone(), self.own_assistant.saves);
        self.runtime.spawn_blocking(move || if let Err(error) = appearance::save_json(file("assistant.json"), generation, &WRITTEN, &config) {
            crate::log_line(&format!("assistant: config not saved: {error}"));
        });
    }

    fn own_page(&mut self, site: AssistantSite, window: &mut Window, cx: &mut Context<Self>) -> (Entity<Page>, Subscription) {
        let strip = site.transparent;
        let page = Page::new(site, window, cx);
        let heard = cx.subscribe_in(&page, window, move |this, page, said: &Said, window, cx| this.own_page_said(strip, page, said, window, cx));
        (page, heard)
    }

    fn own_tab_signing_in(&self, cx: &App) -> bool { self.own_assistant.tab.as_ref().is_some_and(|(page, _)| page.read(cx).signing_in()) }

    fn own_strip_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Page>> {
        if self.own_assistant.strip_page.is_none() {
            let site = self.own_assistant.config.strip()?;
            self.own_assistant.strip_page = Some(self.own_page(site, window, cx));
        }
        self.own_assistant.strip_page.as_ref().map(|(page, _)| page.clone())
    }

    fn own_page_said(&mut self, strip: bool, page: &Entity<Page>, said: &Said, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(said, Said::Ready) { self.voice_page_forgot(cx); }
        match said {
            Said::Ready if strip => if self.own_assistant.strip == Strip::Opening { self.raise_strip(page, window, cx); },
            // Entrou pela aba: o login vale para a faixa, que tinha parado nele.
            Said::Ready => {
                if let Some(strip) = self.own_strip_page(window, cx) { strip.update(cx, |strip, cx| strip.revive(window, cx)); }
                self.mark_assistant_seen(cx);
            }
            Said::Closed | Said::Escape if !strip => {}
            Said::Closed => if matches!(self.own_assistant.strip, Strip::Up | Strip::Leaving) { self.drop_strip(window, cx); },
            Said::Escape => self.leave_strip(window, cx),
            Said::Icon(png) => self.keep_own_icon(png.clone(), cx),
            Said::Session(session) => self.own_page_session(strip, session, window, cx),
            Said::Access => self.give_own_access(page, cx),
            Said::Voice(VoiceAsk::Start) => self.voice_page_asked(true, cx),
            Said::Voice(VoiceAsk::Stop) => self.voice_page_asked(false, cx),
            Said::Voice(VoiceAsk::Resolve(run)) => self.voice_page_answered(*run, cx),
            Said::Voice(VoiceAsk::Card) => self.voice_page_card(window, cx),
            Said::Voice(ask @ (VoiceAsk::Mute | VoiceAsk::Unmute)) => if self.voice.call.is_some() { self.mute_voice(*ask == VoiceAsk::Mute, cx) },
            Said::Orb => if !crate::motion::tick_root(cx) { cx.notify(); },
            Said::Waiting => self.own_sign_in(page, cx),
            Said::Failed if strip => match self.own_assistant.strip {
                Strip::Opening | Strip::Up => self.strip_gave_up(window, cx),
                // Já estava saindo a pedido da pessoa: a aba não abre no lugar.
                Strip::Leaving => { self.drop_strip(window, cx); self.own_assistant.strip_page = None; }
                Strip::Down => {}
            },
            Said::Failed => {}
        }
    }

    /// A página pediu uma sessão. A que ela acabou de criar ainda não está na lista: espera um pouco antes de avisar que sumiu.
    fn own_page_session(&mut self, strip: bool, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        let session = session.to_owned();
        if self.show_own_session(strip, &session, window, cx) { return; }
        let from = (self.selected_key(), self.page_open());
        self.own_assistant.session = Some(cx.spawn_in(window, async move |this, cx| {
            for _ in 0..SESSION_TRIES {
                cx.background_executor().timer(SESSION_WAIT).await;
                // A pessoa foi para outra conversa ou página no meio: a tela não troca de novo. A faixa pode ter se despedido sozinha.
                let done = this.update_in(cx, |this, window, cx| {
                    let left = (this.selected_key(), this.page_open()) != from || !strip && !this.own_assistant.open;
                    left || this.show_own_session(strip, &session, window, cx)
                });
                if done.unwrap_or(true) { return; }
            }
            let _ = this.update_in(cx, |this, window, cx| this.open_pending_session(&session, window, cx));
        }));
    }

    /// Mostra a sessão, se já está na lista ou se a lista da máquina dela ainda vem. A faixa cobriria o campo de mensagem
    /// dela, e a página aberta por baixo, a conversa.
    fn show_own_session(&mut self, strip: bool, session: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((server, name)) = self.assistant_session_home(session).filter(|(server, name)| {
            self.target_session(&super::sidebar::Target::new(server, name)).is_some()
                || !self.is_active_key(server) && self.remote.get(server).is_some_and(|list| !list.loaded && list.error.is_none())
        }) else { return false };
        self.own_assistant.session = None;
        if strip {
            if matches!(self.own_assistant.strip, Strip::Opening | Strip::Up) { self.leave_strip(window, cx); }
            self.close_pages(window, cx);
            self.work_review.close_full();
            self.assistant.open = false;
        }
        self.open_assistant_session_on(server, name, window, cx);
        true
    }

    fn keep_own_icon(&mut self, png: Vec<u8>, cx: &mut Context<Self>) {
        if self.own_assistant.icon_png == png { return; }
        let Some(icon) = crate::media::decode(&png, 64, 64, None) else { return };
        self.own_assistant.icon_png = png.clone();
        if let Some(old) = self.own_assistant.icon.replace(icon) { cx.drop_image(old, None); }
        store_icon(&self.runtime, Some(png));
        self.redraw(panes::Area::Top, cx);
        cx.notify();
    }

    /// O atalho: na aba à vista a página decide; fora dela a faixa entra e sai por cima da tela em que a pessoa está.
    pub(super) fn assistant_talk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Estas telas ocupam a janela inteira: a conversa abriria o microfone sem ninguém ver.
        if self.setup.is_some() || self.welcome_shown() { return crate::log_line("assistant: talk refused, first-run screen open"); }
        // Com a aba no login, a faixa pediria outro, que invalida o dela; a que já entrou não pede nada.
        let entered = self.own_assistant.strip_page.as_ref().is_some_and(|(page, _)| page.read(cx).ready());
        let can_strip = self.own_assistant.config.strip().is_some() && (entered || !self.own_tab_signing_in(cx));
        match talk(self.own_assistant.open, can_strip, self.own_assistant.strip) {
            Talk::CloseStrip => self.leave_strip(window, cx),
            Talk::OpenStrip => self.open_strip(window, cx),
            Talk::Nothing => {}
            action => {
                if action == Talk::OpenTab { self.open_own_assistant(window, cx); }
                // Com o cartão de conexão na frente, a aba não abre.
                if self.own_assistant.open && let Some((page, _)) = &self.own_assistant.tab {
                    page.update(cx, |page, cx| { page.revive_failed(window, cx); page.talk(); });
                }
            }
        }
    }

    fn open_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.own_strip_page(window, cx) else { return };
        self.own_assistant.back = window.focused(cx);
        page.update(cx, |page, cx| { page.revive(window, cx); page.talk(); });
        if page.read(cx).ready() { return self.raise_strip(&page, window, cx); }
        self.own_assistant.strip = Strip::Opening;
        self.own_assistant.wait = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(READY_WAIT).await;
            let _ = this.update_in(cx, |this, window, cx| if this.own_assistant.strip == Strip::Opening { this.strip_gave_up(window, cx) });
        }));
        cx.notify();
    }

    fn raise_strip(&mut self, page: &Entity<Page>, window: &mut Window, cx: &mut Context<Self>) {
        (self.own_assistant.strip, self.own_assistant.wait) = (Strip::Up, None);
        window.focus(&page.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn leave_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.own_assistant.session = None;
        let Some((page, _)) = &self.own_assistant.strip_page else { return };
        page.update(cx, |page, _| page.stop());
        if self.own_assistant.strip != Strip::Up { return self.drop_strip(window, cx); }
        self.own_assistant.strip = Strip::Leaving;
        self.own_assistant.wait = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LEAVE_WAIT).await;
            let _ = this.update_in(cx, |this, window, cx| if this.own_assistant.strip == Strip::Leaving {
                this.drop_strip(window, cx);
                // Sem o `closed` a tempo, a página sai também: o atrasado fecharia a conversa seguinte.
                this.own_assistant.strip_page = None;
            });
        }));
    }

    /// A faixa sai da tela e o teclado volta a quem o tinha; a página segue carregada para a próxima.
    fn drop_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.own_assistant.strip, self.own_assistant.wait) = (Strip::Down, None);
        let back = self.own_assistant.back.take();
        if let Some((page, _)) = &self.own_assistant.strip_page {
            let page = page.read(cx);
            page.hide();
            // Quem clicou fora da faixa já levou o teclado para lá.
            if page.focus.contains_focused(window, cx) { back.unwrap_or_else(|| self.root_focus.clone()).focus(window, cx); }
        }
        cx.notify();
    }

    /// A página da faixa não abriu a tempo: a aba mostra o que houve, e é nela que se entra. A próxima vez recarrega.
    fn strip_gave_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::log_line("assistant: strip not ready, opening the tab");
        self.drop_strip(window, cx);
        self.own_assistant.strip_page = None;
        self.open_own_assistant(window, cx);
    }

    pub(super) fn toggle_own_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.own_assistant.open { self.close_own_assistant(window, cx) } else { self.open_own_assistant(window, cx) }
    }

    pub(super) fn open_own_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog || self.own_assistant.open { return; }
        let Some(site) = self.own_assistant.config.site() else { return };
        // A aba toma o lugar da faixa, inclusive da que ainda vinha: pronta depois, ela subiria por cima com o microfone.
        if matches!(self.own_assistant.strip, Strip::Opening | Strip::Up) { self.leave_strip(window, cx); }
        // Duas páginas no login ao mesmo tempo trocam o segredo uma da outra: a que ainda não entrou sai, e volta quando a aba
        // ficar pronta.
        if self.own_assistant.strip_page.as_ref().is_some_and(|(page, _)| !page.read(cx).ready())
            && let Some((page, _)) = self.own_assistant.strip_page.take() && page.update(cx, |page, _| page.retire()) {
            // A última página leva o processo junto, e a aba esperaria um novo subir.
            cx.spawn(async move |_, cx| { cx.background_executor().timer(HAND_OVER).await; drop(page); }).detach();
        }
        self.close_pages(window, cx);
        self.work_review.close_full();
        self.close_popups();
        self.command_panel = false;
        if self.own_assistant.tab.is_none() { self.own_assistant.tab = Some(self.own_page(site, window, cx)); }
        (self.own_assistant.open, self.own_assistant.selected) = (true, self.selected_key());
        self.own_assistant_seen();
        if let Some((page, _)) = &self.own_assistant.tab { page.update(cx, |page, cx| { page.revive_failed(window, cx); window.focus(&page.focus, cx); }); }
        // Como na página dele: pergunta de novo às máquinas, que pode ser o que faltava para marcar como visto.
        if !self.own_assistant_alone() { self.discover_assistant(cx); }
        self.mark_assistant_seen(cx);
        self.redraw(panes::Area::Top, cx);
        cx.notify();
    }

    pub(super) fn close_own_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.own_assistant.open { return; }
        self.own_assistant_leave(cx);
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn own_assistant_leave(&mut self, cx: &mut Context<Self>) {
        if !self.own_assistant.open { return; }
        self.own_assistant.open = false;
        if let Some((page, _)) = &self.own_assistant.tab { page.update(cx, |page, _| page.leave()); }
        self.redraw(panes::Area::Top, cx);
    }

    /// Outra página ou outra conversa tomou o lugar da aba.
    pub(super) fn own_assistant_yield(&mut self, cx: &mut Context<Self>) {
        if !self.own_assistant.open { return; }
        let other = self.settings.is_some() && !self.settings_live() || self.other_work_page_open() || self.mission.open || self.assistant.open;
        if other || self.selected_key() != self.own_assistant.selected { self.own_assistant_leave(cx); }
    }

    /// Janela na bandeja: ninguém vê os quadros, e o pedido que ainda esperava a página não abre o microfone escondido.
    pub(super) fn hide_own_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.own_assistant.strip == Strip::Opening { self.leave_strip(window, cx); }
        for (page, _) in self.own_assistant.tab.iter().chain(&self.own_assistant.strip_page) { page.update(cx, |page, _| page.leave()); }
    }

    pub(super) fn render_own_assistant(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.own_assistant.tab.as_ref().and_then(|(page, _)| self.own_page_uncovered(page, window, cx));
        div().flex_1().w_full().min_h_0().min_w_0().children(tab).into_any_element()
    }

    /// No macOS a página é janela filha e cobriria a busca, os diálogos e os avisos: com um deles na tela, ela sai.
    fn own_page_uncovered(&self, page: &Entity<Page>, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Page>> {
        if cfg!(target_os = "macos") && self.layer_on_top(window, cx) { page.read(cx).hide(); return None; }
        Some(page.clone())
    }

    /// A faixa por cima da tela; enquanto a página não fica pronta, só o aviso de que ela vem.
    pub(super) fn render_own_strip(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let own = &self.own_assistant;
        let (page, _) = own.strip_page.as_ref()?;
        let base = || div().absolute().left_0().right_0().bottom_0();
        Some(match own.strip {
            Strip::Down => return None,
            Strip::Opening => base().pb(px(24.)).flex().justify_center()
                .child(opening_pill(&self.own_assistant_name())).into_any_element(),
            Strip::Up | Strip::Leaving => {
                let room = f32::from(window.viewport_size().height) - topbar::height();
                base().h(px(STRIP_HEIGHT.min(room))).occlude().children(self.own_page_uncovered(page, window, cx)).into_any_element()
            }
        })
    }

    /// A faixa cobre a base da janela, de ponta a ponta.
    pub(super) fn own_strip_up(&self) -> bool { matches!(self.own_assistant.strip, Strip::Up | Strip::Leaving) }

    /// A página à vista: a faixa de pé vence a aba.
    fn own_page_in_sight(&self, cx: &App) -> Option<&Entity<Page>> {
        let own = &self.own_assistant;
        let strip = own.strip_page.as_ref().filter(|_| own.strip == Strip::Up);
        strip.or_else(|| own.tab.as_ref().filter(|_| own.open)).map(|(page, _)| page).filter(|page| page.read(cx).on_screen())
    }

    /// A página que acompanha a conversa por voz agora.
    pub(super) fn own_page_listening(&self, cx: &App) -> Option<EntityId> { self.own_page_in_sight(cx).map(|page| page.entity_id()) }

    /// Onde a página à vista desenha a orbe da voz.
    pub(super) fn own_orb_rect(&self, cx: &App) -> Option<Bounds<Pixels>> { self.own_page_in_sight(cx)?.read(cx).orb() }

    pub(super) fn own_page_voice(&self, detail: &Value, cx: &App) {
        if let Some(page) = self.own_page_in_sight(cx) { page.read(cx).tell_voice(detail); }
    }

    /// A aba, carregada e à vista, mostra o que o Assistente do Hangar achou.
    pub(super) fn own_assistant_shows_hangar(&self, cx: &App) -> bool {
        self.own_assistant.open && !self.own_assistant_alone() && self.own_assistant.tab.as_ref().is_some_and(|(page, _)| page.read(cx).ready())
    }

    /// Só com os dois ligados: sozinho, o próprio avisa do jeito dele.
    fn own_assistant_unseen(&self) -> usize { if self.own_assistant_alone() { 0 } else { self.assistant_unseen_cards() } }

    /// A largura do botão dele, por alto, para a conta do que cabe na barra.
    pub(super) fn own_assistant_button_width(&self) -> f32 {
        38. + topbar::text_width(&self.own_assistant_name()).min(160.) + if self.own_assistant_unseen() > 0 { 22. } else { 0. }
    }

    fn own_assistant_name(&self) -> String {
        let name = self.own_assistant.config.name.trim();
        if name.is_empty() { tr("assistant_title") } else { name.to_owned() }
    }

    /// O botão da barra de cima, com o nome escolhido e o ícone da página.
    pub(super) fn render_own_assistant_button(&self, cx: &mut Context<Self>) -> AnyElement {
        topbar_button(self.own_assistant.open, self.own_assistant_name(), self.own_assistant.icon.clone(),
            self.own_assistant_unseen(), self.assistant.ping, cx)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_own_assistant(window, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, Strip, Talk, is_talk_link, talk};

    #[test]
    fn the_shortcut_goes_to_the_tab_in_sight_and_to_the_strip_elsewhere() {
        assert_eq!(talk(true, true, Strip::Down), Talk::Tab, "a aba à vista recebe o pedido, com ou sem faixa");
        assert_eq!(talk(false, true, Strip::Down), Talk::OpenStrip);
        assert_eq!(talk(false, false, Strip::Down), Talk::OpenTab, "sem faixa que possa abrir, a aba");
        for up in [Strip::Opening, Strip::Up] { assert_eq!(talk(false, true, up), Talk::CloseStrip); }
        assert_eq!(talk(false, true, Strip::Leaving), Talk::Nothing);
    }

    #[test]
    fn only_the_talk_link_talks() {
        for link in ["hangar://assistant/talk", "hangar://assistant/talk/", "hangar://assistant/talk?from=key"] { assert!(is_talk_link(link), "{link}"); }
        for link in ["hangar://assistant", "hangar://assistant/talking", "hangar://convite/h:8443/AB", ""] { assert!(!is_talk_link(link), "{link}"); }
    }

    #[test]
    fn the_mode_only_counts_with_an_address() {
        let config = |on, url: &str| Config { on, url: url.into(), ..Default::default() };
        assert!(config(true, "https://assistant.test").active());
        assert!(!config(true, "").active(), "escolhido e ainda sem endereço");
        assert!(!config(false, "https://assistant.test").active());
        let old: Config = serde_json::from_str(r#"{"on":true,"url":"https://assistant.test"}"#).unwrap();
        assert!(old.active() && old.strip().is_none(), "campo que falta no arquivo vale o padrão");
    }
}
