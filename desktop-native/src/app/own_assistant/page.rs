//! Uma página do assistente próprio na tela: a aba ou a faixa. O motor fica de pé com ela fora da tela, para a conversa
//! seguir e o atalho responder na hora; escondida, ela só deixa de mandar quadros.
use super::*;
use crate::browser::{Engine, Event as Heard, Pointer};
use crate::app::page_card::GESTURE;
#[cfg(not(target_os = "macos"))]
use crate::app::{browser::{cursor_at, cursor_style}, page_card::{Running, dialog_box, forward_key}};
use std::{cell::Cell, rc::Rc, time::Instant};

/// O que a página conta ao app.
pub(super) enum Said {
    Ready,
    Closed,
    /// O ícone dela, em PNG.
    Icon(Vec<u8>),
    /// A sessão que ela pede para abrir, como `nome` ou `máquina::nome`.
    Session(String),
    /// Pede a chave dela.
    Access,
    /// Pede algo da conversa por voz, que é do app.
    Voice(VoiceAsk),
    /// Passou a desenhar a orbe, mudou-a de lugar ou deixou de desenhar.
    Orb,
    /// Esc na faixa.
    Escape,
    /// Carregou sem dar sinal de pronta: pode ser a tela de login.
    Waiting,
    /// Não abriu, ou caiu.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum VoiceAsk {
    Start,
    Stop,
    Mute,
    Unmute,
    /// Responde ao aviso do que a voz disse e não fez: fazer agora ou deixar.
    Resolve(bool),
    /// Do app, no lugar de um pedido cujo gesto ele não vê: o cartão da voz, para a pessoa clicar.
    Card,
}

/// O que vale do pedido. Abrir o microfone e responder ao aviso são da pessoa: só logo depois de um clique ou tecla dela na
/// página. `seen`: neste sistema o app vê esse gesto.
fn weigh(ask: VoiceAsk, gesture: bool, seen: bool) -> Option<VoiceAsk> {
    match ask {
        VoiceAsk::Stop | VoiceAsk::Mute => Some(ask),
        _ if gesture => Some(ask),
        _ => (!seen).then_some(VoiceAsk::Card),
    }
}

/// Mensagem de `window.hangarAssistant`. Entrada de página: o que não é conhecido não vale nada.
#[derive(Debug, PartialEq)]
enum Message {
    Ready,
    Closed,
    Icon(Vec<u8>),
    Session(String),
    Access,
    Voice(VoiceAsk),
    /// Onde a página desenha a orbe (x, y, largura e altura, em px dela); `None`: não desenha.
    Orb(Option<[f32; 4]>),
    /// Do script do app: um documento novo começou, e o pronto do anterior não vale para ele.
    Document,
    /// Do script do app: o servidor respondeu 5xx.
    Down,
}

/// O ícone é um PNG de 64 px: bem abaixo disto.
const ICON_MAX: usize = 128 * 1024;
const SESSION_MAX: usize = 256;
/// Limites do retângulo da orbe: tamanho em px e distância do canto da página.
const ORB_SIZE: std::ops::RangeInclusive<f32> = 8. ..=1024.;
const ORB_FAR: f32 = 16_384.;

/// `None`: não é um retângulo que sirva; `Some(None)`: a página não desenha a orbe.
fn orb_rect(rect: &Value) -> Option<Option<[f32; 4]>> {
    if rect.is_null() { return Some(None); }
    let sides = rect.as_array().filter(|sides| sides.len() == 4)?;
    let number = |at: usize| sides[at].as_f64().map(|n| n as f32).filter(|n| n.is_finite() && n.abs() <= ORB_FAR);
    let rect = [number(0)?, number(1)?, number(2)?, number(3)?];
    (ORB_SIZE.contains(&rect[2]) && ORB_SIZE.contains(&rect[3])).then_some(Some(rect))
}

fn parse(raw: &str) -> Option<Message> {
    if raw.len() > ICON_MAX { return None; }
    let message: Value = serde_json::from_str(raw).ok()?;
    match message["type"].as_str()? {
        "ready" => Some(Message::Ready),
        "closed" => Some(Message::Closed),
        "document" => Some(Message::Document),
        "down" => Some(Message::Down),
        "access" => Some(Message::Access),
        "voice" => Some(match message["action"].as_str()? {
            "start" => Message::Voice(VoiceAsk::Start),
            "stop" => Message::Voice(VoiceAsk::Stop),
            "mute" => Message::Voice(VoiceAsk::Mute),
            "unmute" => Message::Voice(VoiceAsk::Unmute),
            "resolve" => Message::Voice(VoiceAsk::Resolve(message["run"].as_bool()?)),
            "orb" => Message::Orb(orb_rect(&message["rect"])?),
            _ => return None,
        }),
        "session" => {
            let target = message["session"].as_str()?.trim();
            (target.len() <= SESSION_MAX && !target.contains(char::is_control) && target.split("::").all(|part| !part.is_empty())).then(|| Message::Session(target.to_owned()))
        }
        "icon" => {
            use base64::Engine as _;
            let png = message["data"].as_str()?.strip_prefix("data:image/png;base64,")?;
            base64::engine::general_purpose::STANDARD.decode(png).ok().map(Message::Icon)
        }
        _ => None,
    }
}

/// Onde a página parou, se não foi no endereço configurado (o login, ou o erro dele, que pode ser na mesma origem): o host,
/// para a barra que oferece voltar.
fn away(url: Option<&str>, home: &str) -> Option<String> {
    let (url, home) = (url::Url::parse(url?).ok()?, url::Url::parse(home).ok()?);
    if !matches!(url.scheme(), "http" | "https") || url.origin() == home.origin() && url.path() == home.path() { return None; }
    url.host_str().map(str::to_owned)
}

/// O motor vivo: aqui a página é janela filha, sem quadro nem caixa de diálogo desenhados pelo app.
#[cfg(target_os = "macos")]
struct Running { engine: Rc<Engine>, _drain: Task<()>, framed: bool }

pub(super) struct Page {
    site: AssistantSite,
    #[cfg(not(target_os = "macos"))]
    window: AnyWindowHandle,
    running: Option<Running>,
    pub(super) focus: FocusHandle,
    origin: Rc<Cell<Point<Pixels>>>,
    /// O tamanho dela no último quadro.
    area: Rc<Cell<gpui_kit::Size<Pixels>>>,
    /// Onde ela disse que desenha a orbe da voz.
    orb: Option<[f32; 4]>,
    pressed: bool,
    /// O último clique ou tecla da pessoa, ou o atalho da conversa: só logo depois dele o que a página copia vai ao sistema e
    /// ela liga a voz. No macOS o clique cai na janela filha e o app não o vê.
    gesture: Option<Instant>,
    loading: bool,
    /// A página à vista é da origem configurada: só dela as mensagens valem.
    home: bool,
    /// O host em que a última carga parou fora do endereço configurado.
    away: Option<String>,
    ready: bool,
    /// Pedido de conversa feito antes de ela estar pronta.
    wanted: bool,
    /// Este documento pediu a chave: a que chegar ou sair depois também vai a ele.
    asked_access: bool,
    error: Option<String>,
    /// O servidor respondeu 5xx: o motor não conta isso como erro de carga.
    down: bool,
    /// Algum documento já chegou nesta vida do motor, ainda que não tenha terminado de carregar.
    #[cfg(target_os = "macos")]
    arrived: bool,
    /// Está na tela; o `place` acontece na pintura.
    shown: Rc<Cell<bool>>,
    /// Quando a página abriu um app da máquina pela última vez.
    external: Option<Duration>,
    #[cfg(not(target_os = "macos"))]
    cursor: CursorStyle,
    /// Pergunta do cursor em curso, e o último ponto do mouse.
    #[cfg(not(target_os = "macos"))]
    probe: (bool, Option<Point<Pixels>>),
    /// O login do cofre já foi enviado nesta vida: senha recusada não é tentada de novo.
    #[cfg(not(target_os = "macos"))]
    signed: bool,
    seq: u64,
    _start: Task<()>,
}

impl EventEmitter<Said> for Page {}

impl Page {
    pub(super) fn new(mut site: AssistantSite, window: &mut Window, cx: &mut App) -> Entity<Self> {
        site.token = crate::video::proxy::random_id().unwrap_or_default();
        #[cfg(not(target_os = "macos"))]
        let handle = window.window_handle();
        let page = cx.new(|cx| Self {
            site, #[cfg(not(target_os = "macos"))] window: handle, running: None, focus: cx.focus_handle().tab_index(0).tab_stop(true), origin: Rc::default(), area: Rc::default(), orb: None, pressed: false,
            loading: false, home: false, away: None, ready: false, wanted: false, asked_access: false, error: None, down: false, #[cfg(target_os = "macos")] arrived: false, shown: Rc::default(), external: None,
            #[cfg(not(target_os = "macos"))] cursor: CursorStyle::Arrow,
            #[cfg(not(target_os = "macos"))] probe: (false, None),
            #[cfg(not(target_os = "macos"))] signed: false,
            gesture: None, seq: 0, _start: Task::ready(()),
        });
        page.update(cx, |page, cx| page.start(window, cx));
        page
    }

    pub(super) fn ready(&self) -> bool { self.ready }

    pub(super) fn origin(&self) -> &str { &self.site.origin }

    pub(super) fn asked_access(&self) -> bool { self.asked_access }

    /// O endereço do Hangar e a chave, ou nada, para a página que os pediu.
    pub(super) fn give_access(&self, key: Option<(&str, &str)>) {
        if let Some(engine) = self.engine().filter(|_| self.home) { engine.assistant_access(&self.site.origin, key); }
    }

    /// À vista e carregada na origem configurada: só assim ela mexe na conversa por voz e recebe o que se fala.
    pub(super) fn on_screen(&self) -> bool { self.shown.get() && self.home && self.ready }

    /// Onde ela desenha a orbe, na janela; rolada para fora da página, é como se não desenhasse.
    pub(super) fn orb(&self) -> Option<Bounds<Pixels>> {
        let [x, y, w, h] = self.orb.filter(|_| self.on_screen())?;
        let at = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        Bounds::new(Point::default(), self.area.get()).contains(&at.center()).then(|| Bounds::new(self.origin.get() + at.origin, at.size))
    }

    pub(super) fn tell_voice(&self, detail: &Value) {
        if let Some(engine) = self.engine().filter(|_| self.home) { engine.assistant_voice(&self.site.origin, detail); }
    }

    /// Carregando ou parada no login: o login de outra página no mesmo perfil invalidaria o desta.
    pub(super) fn signing_in(&self) -> bool { !self.ready && self.error.is_none() }

    /// Sai de cena para outra página entrar no login. Diz se há motor de pé, que a outra aproveita.
    pub(super) fn retire(&mut self) -> bool {
        self.seq += 1;
        let Some(engine) = self.engine() else { return false };
        engine.stop();
        engine.hide();
        true
    }

    fn engine(&self) -> Option<&Rc<Engine>> { self.running.as_ref().map(|r| &r.engine) }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.seq += 1;
        (self.running, self.error, self.away, self.down, self.ready, self.loading) = (None, None, None, false, false, true);
        self.orb = None;
        #[cfg(not(target_os = "macos"))]
        { self.signed = false; }
        cx.notify();
        // Sem o segredo, qualquer quadro da página falaria com o app.
        if self.site.token.is_empty() { return self.fail("no randomness".into(), cx); }
        #[cfg(target_os = "macos")]
        { self.arrived = false; self.watch_load(cx); }
        let starter = match Engine::prepare(window, cx) { Ok(starter) => starter, Err(error) => return self.fail(error, cx) };
        // Sem limite: o motor manda com `try_send` e quadro perdido não volta.
        let (events, received) = async_channel::unbounded();
        let (site, seq) = (self.site.clone(), self.seq);
        // Fora de qualquer empréstimo da App: no Windows o motor roda um laço de mensagens aninhado ao nascer.
        self._start = cx.spawn(async move |this, cx| {
            let engine = starter.start_assistant(site, events).await;
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq { return; }
                match engine {
                    Ok(engine) => {
                        let drain = cx.spawn(async move |this, cx| {
                            while let Ok(event) = received.recv().await {
                                if this.update(cx, |this, cx| this.heard(event, cx)).is_err() { break; }
                            }
                        });
                        #[cfg(not(target_os = "macos"))]
                        let running = Running { engine: Rc::new(engine), _drain: drain, framed: false, theme_sent: None, at: None, dialog: None, _tally: None };
                        #[cfg(target_os = "macos")]
                        let running = Running { engine: Rc::new(engine), _drain: drain, framed: true };
                        this.running = Some(running);
                        cx.notify();
                    }
                    Err(error) => this.fail(error, cx),
                }
            });
        });
    }

    /// O wry não avisa a carga que falhou: passado o prazo sem documento, a tela diz e oferece tentar de novo.
    #[cfg(target_os = "macos")]
    fn watch_load(&self, cx: &mut Context<Self>) {
        let seq = self.seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(20)).await;
            let _ = this.update(cx, |this, cx| if this.seq == seq && !this.arrived && !this.ready {
                (this.loading, this.down) = (false, true);
                this.failed_with(None, cx);
                cx.notify();
            });
        }).detach();
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        crate::log_line(&format!("assistant: page did not open: {error}"));
        (self.error, self.loading, self.ready) = (Some(error), false, false);
        cx.emit(Said::Failed);
        cx.notify();
    }

    /// Começa ou encerra a conversa (a página alterna). Ainda não pronta, o pedido espera por ela.
    pub(super) fn talk(&mut self) {
        match self.engine().filter(|_| self.ready) {
            Some(engine) => {
                engine.assistant_action("talk");
                self.gesture = Some(Instant::now());
            }
            None => self.wanted = true,
        }
    }

    pub(super) fn stop(&mut self) {
        self.wanted = false;
        if let Some(engine) = self.engine() { engine.assistant_action("stop"); }
    }

    /// Carrega de novo a que não ficou pronta e não está a caminho disso (login vencido, servidor que estava fora).
    pub(super) fn revive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready && !self.loading { self.reload(window, cx); }
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A que nunca abriu não tem o que recarregar no WKWebView, e só o começo tem prazo para a carga que falha calada.
        if cfg!(target_os = "macos") && !self.ready { return self.start(window, cx); }
        match self.engine().filter(|engine| engine.alive()) {
            // Parada no login, recarregar repetiria o erro dele: volta ao endereço configurado.
            Some(engine) if !self.ready => engine.load(&self.site.url),
            Some(engine) => engine.reload(),
            None => return self.start(window, cx),
        }
        (self.error, self.away, self.down, self.ready, self.loading) = (None, None, false, false, true);
        cx.notify();
    }

    /// A aba reaberta tenta de novo só o que caiu ou não abriu: parada no login, ela fica como a pessoa a deixou.
    pub(super) fn revive_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.error.is_some() || self.engine().is_some_and(|engine| !engine.alive()) { self.reload(window, cx); }
    }

    /// Saiu da tela: o pedido que ainda esperava a página não começa uma conversa que ninguém vê.
    pub(super) fn leave(&mut self) { self.wanted = false; self.hide(); }

    pub(super) fn hide(&self) { self.shown.set(false); if let Some(engine) = self.engine() { engine.hide(); } }

    fn heard(&mut self, event: Heard, cx: &mut Context<Self>) {
        // A aba volta sozinha, no outro navegador. A faixa segue o caminho de toda falha dela, que abre a aba: as duas
        // recomeçando juntas disputariam o login.
        #[cfg(target_os = "linux")]
        if !self.site.transparent && self.engine().is_some_and(|engine| engine.fell_back() && (matches!(event, Heard::Closed) || !engine.alive())) {
            let window = self.window;
            self.running = None;
            return cx.spawn(async move |this, cx| {
                let _ = cx.update_window(window, |_, window, cx| this.update(cx, |this, cx| this.start(window, cx)));
            }).detach();
        }
        match event {
            #[cfg(not(target_os = "macos"))]
            Heard::Frame => {
                let window = self.window;
                let Some(running) = &mut self.running else { return };
                let (first, replaced) = running.frame_arrived(window, cx);
                // Mesma textura com conteúdo novo: basta a raiz redesenhar.
                if first || replaced || !crate::motion::tick_root(cx) { cx.notify(); }
            }
            Heard::State(state) => {
                let was = std::mem::replace(&mut self.loading, state.loading);
                #[cfg(target_os = "macos")]
                { self.arrived = true; }
                // No meio dos redirecionamentos a barra piscaria.
                if !state.loading { self.away = away(state.url.as_deref(), &self.site.url); }
                self.home = state.url.as_deref().and_then(|u| url::Url::parse(u).ok()).is_some_and(|u| u.origin().ascii_serialization() == self.site.origin);
                // Em outra origem ou caída, não há quem responda; carga que não troca o documento (download) não a desfaz.
                if !self.home { (self.ready, self.down, self.asked_access, self.orb) = (false, false, false, None); }
                // Durante a recarga o motor ainda traz o erro da carga anterior.
                let error = state.error.or_else(|| state.unreachable.then(|| tr("own_assistant_down"))).filter(|_| !state.loading);
                self.failed_with(error, cx);
                #[cfg(not(target_os = "macos"))]
                {
                    let window = self.window;
                    if let Some(running) = &mut self.running {
                        let had = running.dialog.is_some();
                        // A caixa levou o foco; fechada, ele volta para a página.
                        if running.set_dialog(state.dialog, window, cx) && had && running.dialog.is_none() {
                            let focus = self.focus.clone();
                            let _ = cx.update_window(window, |_, window, cx| window.focus(&focus, cx));
                        }
                    }
                }
                if was && !self.loading && !self.ready && self.error.is_none() { cx.emit(Said::Waiting); }
                cx.notify();
            }
            Heard::Host(raw) if self.home => match raw.strip_prefix(self.site.token.as_str()).and_then(parse) {
                Some(Message::Document) => {
                    (self.ready, self.down, self.asked_access, self.orb) = (false, false, false, None);
                    self.failed_with(None, cx);
                    cx.notify();
                }
                Some(Message::Down) => {
                    self.down = true;
                    self.failed_with(None, cx);
                    cx.notify();
                }
                Some(Message::Ready) => {
                    self.down = false;
                    self.failed_with(None, cx);
                    self.ready = true;
                    // Entrou: quando este login vencer, a senha do cofre vale de novo.
                    #[cfg(not(target_os = "macos"))]
                    { self.signed = false; }
                    if std::mem::take(&mut self.wanted) { self.talk(); }
                    cx.emit(Said::Ready);
                    cx.notify();
                }
                Some(Message::Closed) => cx.emit(Said::Closed),
                Some(Message::Icon(png)) => cx.emit(Said::Icon(png)),
                Some(Message::Access) => {
                    self.asked_access = true;
                    cx.emit(Said::Access);
                }
                // Escondida, a página não abre o microfone nem encerra a conversa.
                Some(Message::Voice(ask)) => if self.on_screen() {
                    let gesture = self.gesture.is_some_and(|at| at.elapsed() < GESTURE);
                    match weigh(ask, gesture, cfg!(not(target_os = "macos"))) {
                        Some(ask) => {
                            // Um gesto, um pedido: o seguinte precisa de outro.
                            if !matches!(ask, VoiceAsk::Stop | VoiceAsk::Mute) { self.gesture = None; }
                            cx.emit(Said::Voice(ask));
                        }
                        None => crate::log_line("assistant: voice request refused (no recent click or key)"),
                    }
                },
                Some(Message::Orb(rect)) => if self.orb != rect { self.orb = rect; cx.emit(Said::Orb); },
                // Fora da tela, a página não troca a conversa em que a pessoa está.
                Some(Message::Session(target)) => if self.shown.get() { cx.emit(Said::Session(target)); },
                None => {}
            },
            Heard::External(url) => {
                use crate::app::browser::{EXTERNAL_EPOCH, external_paced, open_external};
                let now = EXTERNAL_EPOCH.elapsed();
                if !self.shown.get() || !external_paced(self.external, now) { return crate::log_line("assistant: machine app link refused (hidden page or repeated)"); }
                self.external = Some(now);
                open_external(&url, cx);
            }
            #[cfg(not(target_os = "macos"))]
            Heard::Copied(text) if self.gesture.is_some_and(|at| at.elapsed() < GESTURE) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Heard::Escape if self.site.transparent => cx.emit(Said::Escape),
            Heard::Closed => { self.running = None; self.fail(tr("browser_err_closed"), cx); }
            _ => {}
        }
    }

    /// O erro à vista passa a ser o da carga ou, sem ele, o do servidor fora do ar. Erro novo conta a quem chamou.
    fn failed_with(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        let error = error.or_else(|| self.down.then(|| tr("own_assistant_down")));
        let new = error.is_some() && self.error != error;
        self.error = error;
        if self.error.is_some() {
            self.ready = false;
            // Janela filha: por cima, ela esconderia o aviso e o botão.
            if cfg!(target_os = "macos") { self.hide(); }
        }
        if new { cx.emit(Said::Failed); }
    }

    /// Ainda cabe tentar o login do cofre nesta página.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn wants_login(&self) -> bool { self.home && !self.ready && !self.signed }

    /// Entra com o login do cofre, se a página à vista é da origem configurada e tem campo de senha vazio.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn sign_in(&mut self, user: &str, password: &str, cx: &mut Context<Self>) {
        if !self.wants_login() { return; }
        let Some(engine) = self.engine() else { return };
        let fill = crate::browser::inject_login_js(&self.site.origin, user, password);
        // O envio sai depois de a página processar os campos: formulário de framework lê o estado dele, não o do DOM. O
        // campo pode estar num shadow root aberto, como no preenchimento.
        let script = format!("(()=>{{const all=r=>[...r.querySelectorAll('*')].flatMap(e=>[e,...(e.shadowRoot?all(e.shadowRoot):[])]),\
            p=()=>all(document).filter(e=>e.matches('input[type=password]')&&e.offsetParent!==null&&!e.disabled&&!e.readOnly);if(p().some(e=>e.value)||!{fill})return false;\
            setTimeout(()=>{{const f=p().find(e=>e.value&&e.form);if(f)f.form.requestSubmit()}},150);return true}})()");
        let (cdp, seq) = (engine.cdp(), self.seq);
        cx.spawn(async move |this, cx| {
            // A página desenha o formulário depois de carregar.
            for wait in [0u64, 1500, 4000] {
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                if !this.read_with(cx, |this, _| this.seq == seq && this.wants_login()).unwrap_or(false) { return; }
                match cdp.call("Runtime.evaluate", json!({"expression": script, "returnByValue": true})).await {
                    Ok(done) if done["result"]["value"] == true => { let _ = this.update(cx, |this, _| if this.seq == seq { this.signed = true }); return; }
                    // Sem o detalhe: a expressão tem a senha.
                    Ok(done) if !done["exceptionDetails"].is_null() => return crate::log_line("assistant: sign-in script failed on the page"),
                    Ok(_) => {}
                    Err(_) => return crate::log_line("assistant: sign-in script did not run"),
                }
            }
        }).detach();
    }

    #[cfg(not(target_os = "macos"))]
    fn dialog_open(&self) -> bool { self.running.as_ref().is_some_and(|r| r.dialog.is_some()) }
    #[cfg(target_os = "macos")]
    fn dialog_open(&self) -> bool { false }

    fn pointer(&mut self, kind: Pointer, button: MouseButton, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        if self.dialog_open() { return; }
        match kind {
            Pointer::Down => {
                self.pressed = true;
                self.gesture = Some(Instant::now());
            }
            // Soltura de um arrasto que não começou nesta página não é dela.
            Pointer::Up if !std::mem::take(&mut self.pressed) => return,
            _ => {}
        }
        if let Some(engine) = self.engine() { engine.mouse(kind, button, at - self.origin.get(), clicks, modifiers); }
    }

    #[cfg(not(target_os = "macos"))]
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open() { return; }
        self.gesture = Some(Instant::now());
        let k = &event.keystroke;
        // Na aba o Esc é da página, que sai da conversa em tela cheia com ele.
        if self.site.transparent && k.key == "escape" { cx.stop_propagation(); return cx.emit(Said::Escape); }
        if k.key == "f5" || k.key == "r" && k.modifiers.control && !k.modifiers.alt { cx.stop_propagation(); return self.reload(window, cx); }
        let Some(engine) = self.engine().cloned() else { return };
        cx.stop_propagation();
        // A página tem área de transferência própria: a seleção é lida antes da tecla, que no Ctrl+X a apaga.
        if (k.modifiers.control && !k.modifiers.alt && !k.modifiers.shift && matches!(k.key.as_str(), "c" | "x")) || (k.modifiers.control && k.key == "insert") {
            let read = engine.cdp().call("Runtime.evaluate", json!({"expression": format!("{}(document.activeElement)", crate::browser::model::SELECTED_TEXT), "returnByValue": true}));
            cx.spawn(async move |_, cx| if let Ok(read) = read.await && let Some(text) = read["result"]["value"].as_str().filter(|t| !t.is_empty()) {
                cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned())));
            }).detach();
        }
        forward_key(&engine, k, cx);
    }

    #[cfg(not(target_os = "macos"))]
    fn probe_cursor(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.probe.1 = Some(at);
        if self.probe.0 { return; }
        let Some(engine) = self.engine() else { return };
        let p = at - self.origin.get();
        let read = engine.cdp().call("Runtime.evaluate", json!({"expression": cursor_at(f32::from(p.x), f32::from(p.y)), "returnByValue": true}));
        self.probe.0 = true;
        cx.spawn(async move |this, cx| {
            let css = read.await.ok().map(|r| r["result"]["value"].clone()).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.probe.0 = false;
                let style = cursor_style(css.as_str());
                if this.cursor != style { this.cursor = style; cx.notify(); }
                // O mouse andou durante a pergunta: pergunta de novo pelo ponto novo.
                if this.probe.1 != Some(at) && let Some(now) = this.probe.1 { this.probe_cursor(now, cx); }
            });
        }).detach();
    }

    #[cfg(not(target_os = "macos"))]
    fn answer_dialog(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(call) = self.running.as_ref().and_then(|r| r.answer_dialog(accept, cx)) else { return };
        cx.spawn(async move |this, cx| if let Err(error) = call.await {
            let _ = this.update(cx, |this, cx| {
                if let Some(running) = &mut this.running { running.dialog_failed(&error); }
                cx.notify();
            });
        }).detach();
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(not(target_os = "macos"))]
        if self.site.dark != theme::is_dark() {
            self.site.dark = theme::is_dark();
            if let Some(engine) = self.engine() { engine.set_page_style(self.site.style()); }
        }
        let framed = self.running.as_ref().is_some_and(|r| r.framed);
        let cover = |id: &'static str, body: Div| div().id(id).absolute().inset_0().flex().flex_col().items_center().justify_center().gap(px(12.)).p(px(24.))
            .bg(theme::background()).text_size(px(13.)).text_color(theme::muted()).text_center().whitespace_normal().child(body);
        // A faixa não cobre a conversa com aviso: quem a chamou abre a aba, que mostra o erro.
        let over = match &self.error {
            _ if self.site.transparent => None,
            Some(error) => Some(cover("own-assistant-error", div().max_w(px(480.)).text_color(theme::danger_text()).child(error.clone())).role(Role::Alert)
                .child(press("own-assistant-retry", Look::Plain).child(tr("retry")).on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))))),
            None if !framed => Some(cover("own-assistant-loading", div().child(tr("loading"))).role(Role::Status)),
            None => None,
        };
        let place = self.engine().filter(|_| self.error.is_none()).cloned().map(|engine| {
            let (origin, area, shown) = (self.origin.clone(), self.area.clone(), self.shown.clone());
            canvas(|_, _, _| {}, move |bounds, _, window, _| { shown.set(true); origin.set(bounds.origin); area.set(bounds.size); engine.place(bounds, window); }).absolute().inset_0()
        });
        #[cfg(not(target_os = "macos"))]
        let dialog = self.running.as_ref().and_then(|r| r.dialog.as_ref())
            .map(|d| dialog_box("own-assistant", d, cx.listener(|this, accept: &bool, _, cx| this.answer_dialog(*accept, cx))));
        #[cfg(target_os = "macos")]
        let dialog: Option<AnyElement> = None;
        let up = |button| cx.listener(move |this: &mut Self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>| this.pointer(Pointer::Up, button, event.position, event.click_count, &event.modifiers));
        // Na faixa não há barra: parada no login, ela dá lugar à aba.
        let bar = self.away.as_ref().filter(|_| !self.site.transparent && !self.ready && self.error.is_none()).map(|host| div().id("own-assistant-away").role(Role::Status)
            .flex_none().w_full().flex().items_center().gap(px(10.)).px(px(12.)).py(px(6.)).bg(theme::surface()).border_b_1().border_color(theme::border())
            .text_size(px(12.5)).text_color(theme::muted())
            .child(div().flex_1().min_w_0().truncate().child(tr("own_assistant_away").replace("{host}", host)))
            .child(press("own-assistant-home", Look::Plain).child(tr("own_assistant_back")).on_click(cx.listener(|this, _, window, cx| {
                this.reload(window, cx);
                window.focus(&this.focus, cx);
            }))));
        let page = div().id("own-assistant-page").relative().w_full().flex_1().min_h_0().overflow_hidden().track_focus(&self.focus).key_context("BrowserPage")
            .role(Role::Application).aria_label(tr("own_assistant_page"))
            .children(place).children(over).children(dialog)
            .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if this.dialog_open() || !matches!(event.button, MouseButton::Left | MouseButton::Right | MouseButton::Middle) { return; }
                window.focus(&this.focus, cx);
                this.pointer(Pointer::Down, event.button, event.position, event.click_count, &event.modifiers);
            }))
            .on_mouse_up(MouseButton::Left, up(MouseButton::Left)).on_mouse_up_out(MouseButton::Left, up(MouseButton::Left))
            .on_mouse_up(MouseButton::Right, up(MouseButton::Right)).on_mouse_up_out(MouseButton::Right, up(MouseButton::Right))
            .on_mouse_up(MouseButton::Middle, up(MouseButton::Middle)).on_mouse_up_out(MouseButton::Middle, up(MouseButton::Middle))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _cx| {
                this.pointer(Pointer::Move, MouseButton::Left, event.position, 0, &event.modifiers);
                #[cfg(not(target_os = "macos"))]
                this.probe_cursor(event.position, _cx);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let Some(engine) = this.engine() else { return };
                // O mesmo passo do painel do navegador: 3 linhas de 17,78 px por giro, com o sinal oposto ao da GPUI.
                let delta = event.delta.pixel_delta(px(17.78));
                engine.scroll(event.position - this.origin.get(), point(-delta.x, -delta.y), &event.modifiers);
                cx.stop_propagation();
            }));
        #[cfg(not(target_os = "macos"))]
        let page = page.cursor(self.cursor).on_key_down(cx.listener(Self::on_key))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if this.dialog_open() { return; }
                if let Some(engine) = this.engine() { engine.key(false, &event.keystroke); cx.stop_propagation(); }
            }));
        div().size_full().flex().flex_col().children(bar).child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::{ICON_MAX, Message, SESSION_MAX, VoiceAsk, away, parse, weigh};

    #[test]
    fn the_page_asks_the_call_only_by_known_actions_and_a_sane_rectangle() {
        let asks = |body: &str| parse(&format!(r#"{{"type":"voice",{body}}}"#));
        for (action, ask) in [("start", VoiceAsk::Start), ("stop", VoiceAsk::Stop), ("mute", VoiceAsk::Mute), ("unmute", VoiceAsk::Unmute)] {
            assert_eq!(asks(&format!(r#""action":"{action}""#)), Some(Message::Voice(ask)));
        }
        assert_eq!(asks(r#""action":"resolve","run":true"#), Some(Message::Voice(VoiceAsk::Resolve(true))));
        assert_eq!(asks(r#""action":"resolve","run":false"#), Some(Message::Voice(VoiceAsk::Resolve(false))));
        assert_eq!(asks(r#""action":"orb","rect":[10,-20.5,96,96]"#), Some(Message::Orb(Some([10., -20.5, 96., 96.]))));
        assert_eq!(asks(r#""action":"orb","rect":null"#), Some(Message::Orb(None)));
        for bad in [r#""action":"resolve""#, r#""action":"resolve","run":"true""#, r#""action":"card""#, r#""action":"record""#, r#""action":1"#, r#""rect":null"#, r#""action":"orb","rect":[1,2,3]"#, r#""action":"orb","rect":[0,0,96,96,1]"#,
            r#""action":"orb","rect":[0,0,"96",96]"#, r#""action":"orb","rect":[0,0,0,96]"#, r#""action":"orb","rect":[0,0,96,5000]"#,
            r#""action":"orb","rect":[1e300,0,96,96]"#, r#""action":"orb","rect":{"x":1}"#] {
            assert_eq!(asks(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_gesture_of_the_person_opens_the_microphone() {
        for ask in [VoiceAsk::Start, VoiceAsk::Unmute, VoiceAsk::Resolve(true), VoiceAsk::Resolve(false)] {
            assert_eq!(weigh(ask, true, true), Some(ask));
            assert_eq!(weigh(ask, false, true), None, "{ask:?}");
            assert_eq!(weigh(ask, false, false), Some(VoiceAsk::Card), "sem como ver o gesto, a pessoa clica no cartão: {ask:?}");
        }
        for ask in [VoiceAsk::Stop, VoiceAsk::Mute] { assert_eq!(weigh(ask, false, true), Some(ask), "fechar o microfone não espera gesto"); }
    }

    #[test]
    fn a_page_stopped_on_the_sign_in_is_away_from_home() {
        let home = "https://assistant.test/desk?hangar=1";
        assert_eq!(away(Some("https://login.test/error?x=1"), home).as_deref(), Some("login.test"));
        assert_eq!(away(Some("https://assistant.test:8443/desk"), home).as_deref(), Some("assistant.test"), "outra porta é outra origem");
        assert!(away(Some("https://assistant.test/oauth2/callback?code=1"), home).is_some(), "o erro do login pode ser na mesma origem");
        for near in [None, Some("https://assistant.test/desk"), Some("https://assistant.test/desk?tab=2#top"), Some("about:blank"), Some("")] { assert_eq!(away(near, home), None, "{near:?}"); }
    }

    #[test]
    fn only_the_known_messages_of_the_page_count() {
        assert_eq!(parse(r#"{"type":"ready"}"#), Some(Message::Ready));
        assert_eq!(parse(r#"{"type":"closed","extra":1}"#), Some(Message::Closed));
        assert_eq!(parse(r#"{"type":"icon","data":"data:image/png;base64,iVBORw=="}"#), Some(Message::Icon(vec![0x89, b'P', b'N', b'G'])));
        assert_eq!(parse(r#"{"type":"document"}"#), Some(Message::Document));
        assert_eq!(parse(r#"{"type":"down"}"#), Some(Message::Down));
        assert_eq!(parse(r#"{"type":"access"}"#), Some(Message::Access));
        assert_eq!(parse(r#"{"type":"session","session":" vps::site "}"#), Some(Message::Session("vps::site".into())));
        for bad in ["", "ready", "{}", r#"{"type":"talk"}"#, r#"{"type":"session"}"#, r#"{"type":"session","session":"  "}"#, r#"{"type":"session","session":"vps::"}"#, r#"{"type":"session","session":"a\nb"}"#, r#"{"type":"icon","data":"https://x.test/a.png"}"#, r#"{"type":"icon","data":"data:image/png;base64,***"}"#] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        let huge = format!(r#"{{"type":"icon","data":"data:image/png;base64,{}"}}"#, "A".repeat(ICON_MAX));
        assert_eq!(parse(&huge), None);
        let long = format!(r#"{{"type":"session","session":"{}"}}"#, "a".repeat(SESSION_MAX + 1));
        assert_eq!(parse(&long), None);
    }
}
