//! Uma página do duelo na tela. Onde há motor ela é viva, num contexto só dela, sem as cores do app; no macOS é a imagem
//! que o servidor tira. Nada que a página peça ao app (abrir link, copiar) é atendido: quem a escreveu é um agente.
use super::*;
use std::cell::{Cell, RefCell};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::app::page_card::{Running, dialog_box, forward_key, forward_pointer};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::browser::{Engine, Pointer};

/// A largura de computador em que a página é desenhada antes de caber no painel.
pub(super) const DESKTOP: f32 = 1280.;
const PHONE: f32 = 390.;
/// A moldura do foco, sempre reservada: a página não muda de tamanho quando ela acende.
const RING: f32 = 2.;
#[cfg_attr(target_os = "macos", allow(dead_code))]
const HTML_SECONDS: u64 = 60;
/// O servidor pode ter uma fila de imagens na frente.
pub(super) const SHOT_SECONDS: u64 = 90;
/// Altura da área da página na votação em duplas.
pub(super) const PAGE_HEIGHT: f32 = 560.;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Body { Loading, Ready, Failed(String), NoImage }

/// O painel mudou de estado; quadro novo da página não conta, para a tela em volta não redesenhar a cada um.
struct Changed;

/// O HTML das páginas do pedido da vez: cada uma volta em outros duelos dele.
pub(super) type Pages = Rc<RefCell<HashMap<String, Rc<str>>>>;

// No macOS não há motor: janela, HTML, aperto e volta do foco só servem à página viva.
/// De onde vem a página e para quem o foco volta no Esc.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
struct Source { pub api: Api, pub runtime: Arc<Runtime>, pub window: AnyWindowHandle, pub run: String, pub page: String, pub pages: Pages, pub label: String, pub live: bool, pub phone: bool, pub height: f32, pub back: FocusHandle }

#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
pub(super) struct Pane {
    source: Source,
    body: Body,
    focus: FocusHandle,
    origin: Rc<Cell<Point<Pixels>>>,
    /// Largura da área na última pintura: a da imagem parada.
    width: Rc<Cell<f32>>,
    pressed: bool,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    running: Option<Running>,
    shot: Option<Arc<RenderImage>>,
    /// Pedido à vista: a resposta de um anterior não entra.
    seq: u64,
    _load: Task<()>,
}

impl EventEmitter<Changed> for Pane {}

/// Quanto a página encolhe para a largura toda dela caber na área.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn fit(phone: bool, width: f32) -> f32 { if phone { (width / PHONE).min(1.) } else { width / DESKTOP } }

impl Pane {
    fn new(source: Source, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let pane = cx.new(|cx| {
            // O atlas só solta textura a pedido.
            cx.on_release(|pane: &mut Self, cx| if let Some(image) = pane.shot.take() { cx.drop_image(image, None) }).detach();
            Self {
                source, body: Body::Loading, focus: cx.focus_handle().tab_index(0).tab_stop(true), origin: Rc::default(), width: Rc::new(Cell::new(0.)), pressed: false,
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                running: None,
                shot: None, seq: 0, _load: Task::ready(()),
            }
        });
        pane.update(cx, |pane, cx| pane.start(window, cx));
        pane
    }

    /// A página está inteira na tela: só então dá para votar nela.
    pub(super) fn ready(&self) -> bool { self.body == Body::Ready }
    pub(super) fn loading(&self) -> bool { self.body == Body::Loading }

    /// Um `alert` ou `prompt` da página está aberto: a tecla é dele.
    pub(super) fn dialog_open(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        return self.running.as_ref().is_some_and(|running| running.dialog.is_some());
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        false
    }

    /// Fora da tela enquanto a outra está ampliada: o motor para de mandar quadros.
    pub(super) fn hide(&self) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Some(running) = &self.running { running.engine.hide(); }
    }

    pub(super) fn set_phone(&mut self, phone: bool, cx: &mut Context<Self>) {
        if self.source.phone == phone { return; }
        self.source.phone = phone;
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Some(running) = &self.running { running.engine.hide_scrollbars(phone); }
        // A viva só muda de largura; a imagem é tirada de novo na outra.
        if !self.source.live { self.fetch_shot(cx); }
        cx.notify();
    }

    pub(super) fn set_height(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.source.height == height { return; }
        self.source.height = height;
        cx.notify();
    }

    fn settle(&mut self, body: Body, cx: &mut Context<Self>) {
        if self.body != body { self.body = body; cx.emit(Changed); }
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if self.source.live {
            self.seq += 1;
            self.running = None;
            self.settle(Body::Loading, cx);
            let starter = match Engine::prepare(window, cx) {
                Ok(starter) => starter,
                Err(error) => { eprintln!("[duelo] página sem motor: {error}"); return self.settle(Body::Failed(tr("bench_duel_engine_failed")), cx); }
            };
            // Sem limite: o motor manda com `try_send` e quadro perdido não volta.
            let (events, received) = async_channel::unbounded();
            let (api, runtime, run, page, seq) = (self.source.api.clone(), self.source.runtime.clone(), self.source.run.clone(), self.source.page.clone(), self.seq);
            let pages = self.source.pages.clone();
            let known = pages.borrow().get(&page).cloned();
            let width = if self.source.phone { PHONE } else { DESKTOP };
            // Fundo branco e esquema claro nas duas: o tema do app não pode mudar o que se compara.
            let style = crate::browser::PageStyle { background: Some((255, 255, 255)), dark: Some(false) };
            self._load = cx.spawn(async move |this, cx| {
                let html = match known {
                    Some(html) => Ok(html),
                    None => {
                        let asked = page.clone();
                        let read = runtime.spawn(async move { api.duel_page(&run, &asked, HTML_SECONDS).await }).await;
                        read.unwrap_or_else(|_| Err(Failure::local("network_error"))).map(|html| {
                            let html: Rc<str> = html.into();
                            pages.borrow_mut().insert(page, html.clone());
                            html
                        })
                    }
                };
                let engine = match html {
                    Ok(html) => starter.start_page(html, width, style, events).await.map(Rc::new).map_err(|error| {
                        eprintln!("[duelo] motor da página falhou: {error}");
                        tr("bench_duel_engine_failed")
                    }),
                    Err(error) => Err(duel_failure(&error)),
                };
                let _ = this.update(cx, |this, cx| this.engine_ready(seq, engine, received, cx));
            });
            return;
        }
        let _ = window;
        self.fetch_shot(cx);
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn engine_ready(&mut self, seq: u64, engine: Result<Rc<Engine>, String>, received: async_channel::Receiver<crate::browser::Event>, cx: &mut Context<Self>) {
        if seq != self.seq { return; }
        let engine = match engine { Ok(engine) => engine, Err(error) => return self.settle(Body::Failed(error), cx) };
        let drain = cx.spawn(async move |this, cx| {
            while let Ok(event) = received.recv().await {
                if this.update(cx, |this, cx| this.event(event, cx)).is_err() { break; }
            }
        });
        // No celular a barra não ocupa largura: com ela a página teria menos que os 390 px.
        engine.hide_scrollbars(self.source.phone);
        // Pronta só no primeiro quadro, que vem depois de ela ocupar o lugar na tela.
        self.running = Some(Running { engine, _drain: drain, framed: false, theme_sent: None, at: None, dialog: None, _tally: None });
        cx.notify();
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn event(&mut self, event: crate::browser::Event, cx: &mut Context<Self>) {
        let window = self.source.window;
        let Some(running) = &mut self.running else { return };
        match event {
            crate::browser::Event::Frame => {
                running.frame_arrived(window, cx);
                self.settle(Body::Ready, cx);
            }
            crate::browser::Event::State(state) => {
                let had = running.dialog.is_some();
                if !running.set_dialog(state.dialog, window, cx) { return; }
                // A caixa levou o foco; fechada, ele volta para a página.
                if had && running.dialog.is_none() {
                    let focus = self.focus.clone();
                    let _ = cx.update_window(window, |_, window, cx| window.focus(&focus, cx));
                }
                cx.notify();
            }
            crate::browser::Event::Closed => {
                self.running = None;
                self.settle(Body::Failed(tr("bench_duel_engine_failed")), cx);
            }
            _ => {}
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn answer_dialog(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(call) = self.running.as_ref().and_then(|r| r.answer_dialog(accept, cx)) else { return };
        cx.spawn(async move |this, cx| if let Err(error) = call.await {
            let _ = this.update(cx, |this, cx| {
                if let Some(running) = &mut this.running { running.dialog_failed(&error); }
                cx.notify();
            });
        }).detach();
    }

    fn fetch_shot(&mut self, cx: &mut Context<Self>) {
        self.seq += 1;
        self.settle(Body::Loading, cx);
        let (api, run, page, seq) = (self.source.api.clone(), self.source.run.clone(), self.source.page.clone(), self.seq);
        let width = if self.source.phone { PHONE } else { DESKTOP } as u32;
        let task = self.source.runtime.spawn(async move {
            let bytes = api.duel_shot(&run, &page, width, false, SHOT_SECONDS).await?;
            Ok::<_, Failure>(tokio::task::spawn_blocking(move || crate::media::decode(&bytes, 4096, 8192, None)).await.ok().flatten())
        });
        self._load = cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq { return; }
                let body = match result {
                    Ok(Some(image)) => {
                        if let Some(old) = this.shot.replace(image) { cx.drop_image(old, None); }
                        Body::Ready
                    }
                    Ok(None) => Body::Failed(tr("bench_duel_image_failed")),
                    Err(error) if error.code.as_deref() == Some(NO_IMAGE) => Body::NoImage,
                    Err(error) => Body::Failed(duel_failure(&error)),
                };
                this.settle(body, cx);
            });
        });
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn pointer(&mut self, kind: Pointer, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        forward_pointer(self.running.as_ref(), &mut self.pressed, kind, at - self.origin.get(), clicks, modifiers);
    }

    /// A tecla é da página; o Esc devolve o foco à votação. Com a caixa da página aberta, a tecla é dela.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open() { return; }
        let Some(running) = &self.running else { return };
        cx.stop_propagation();
        if event.keystroke.key == "escape" { window.focus(&self.source.back, cx); return; }
        forward_key(&running.engine, &event.keystroke, cx);
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open() { return; }
        let Some(running) = &self.running else { return };
        cx.stop_propagation();
        running.engine.key(false, &event.keystroke);
    }

    /// A área da página: no computador, a largura toda do painel; no celular, a de um celular no meio dele.
    fn surface(&self) -> impl IntoElement + use<> {
        let (origin, width, phone, still) = (self.origin.clone(), self.width.clone(), self.source.phone, !self.source.live);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let engine = self.running.as_ref().map(|r| r.engine.clone());
        canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |bounds, hitbox, window, _| {
            origin.set(bounds.origin);
            let now = f32::from(bounds.size.width);
            // A imagem parada segue a largura da área; no meio da pintura o `refresh` não vale.
            if (width.replace(now) - now).abs() > 0.5 && still { window.on_next_frame(|window, _| window.refresh()); }
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            if let Some(engine) = engine.clone() {
                engine.set_zoom(fit(phone, now));
                engine.place(bounds, window);
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) { return; }
                    let delta = event.delta.pixel_delta(px(16.));
                    engine.wheel(event.position - bounds.origin, point(-delta.x, -delta.y));
                    cx.stop_propagation();
                });
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            let _ = (phone, &hitbox);
        }).absolute().inset_0()
    }
}

/// Os painéis de uma tela, com o id da página de cada um. Cada página viva ocupa uma vaga do app até o `release_panes`.
pub(super) struct PaneSet { pub key: String, pub pages: Vec<(String, Entity<Pane>)>, _changed: Vec<Subscription> }

impl PaneSet {
    pub(super) fn set_phone(&self, phone: bool, cx: &mut App) { for (_, pane) in &self.pages { pane.update(cx, |pane, cx| pane.set_phone(phone, cx)); } }
}

/// O que as páginas de uma tela têm em comum.
pub(super) struct Common { pub api: Api, pub run: String, pub pages: Pages, pub phone: bool, pub height: f32, pub back: FocusHandle }

/// A largura em que as páginas se desenham: a do computador ou a do celular.
pub(super) fn page_devices(ids: [&'static str; 2], phone: bool, change: fn(&mut Hangar, bool, &mut Context<Hangar>), window: &mut Window, cx: &mut Context<Hangar>) -> Div {
    seg([(false, ids[0], "bench_duel_computer"), (true, ids[1], "bench_duel_phone")].into_iter().map(|(value, id, key)| {
        seg_option(SharedString::from(id), tr(key), phone == value, false, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| { change(this, value, cx); cx.notify(); })).into_any_element()
    }).collect())
}

impl Hangar {
    /// Um painel para cada página (o id e o nome dela). `held`: as vagas já tomadas pelos painéis que estes substituem.
    pub(super) fn open_panes(&mut self, key: String, held: usize, pages: Vec<(String, String)>, common: Common, window: &mut Window, cx: &mut Context<Self>) -> PaneSet {
        let live = self.pages.live();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if live { for _ in held..pages.len() { self.pin_page_slot(cx); } }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let _ = held;
        let pages: Vec<(String, Entity<Pane>)> = pages.into_iter().map(|(id, label)| {
            let pane = Pane::new(Source {
                api: common.api.clone(), runtime: self.runtime.clone(), window: window.window_handle(), run: common.run.clone(), page: id.clone(), pages: common.pages.clone(), label, live, phone: common.phone, height: common.height, back: common.back.clone(),
            }, window, cx);
            (id, pane)
        }).collect();
        let changed = pages.iter().map(|(_, pane)| cx.subscribe(pane, |_, _, _: &Changed, cx| cx.notify())).collect();
        PaneSet { key, pages, _changed: changed }
    }

    /// Os motores caem, e as vagas voltam para as páginas da conversa.
    pub(super) fn release_panes(&mut self, set: PaneSet, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        crate::browser::Engine::hold_pages_idle(cx);
        #[cfg(not(target_os = "linux"))]
        let _ = cx;
        if self.pages.live() { for _ in &set.pages { self.pages.unpin(); } }
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Por cima da página: uma borda dela apareceria como moldura branca mesmo sem foco.
        let ring = (self.focus.is_focused(window) && window.last_input_was_keyboard())
            .then(|| div().absolute().inset_0().border(px(RING)).border_color(theme::accent_focus()));
        let label = self.source.label.clone();
        let over = |id: &'static str, role: Role, body: Div| div().id(id).absolute().inset_0().flex().items_center().justify_center().px(px(24.)).role(role).bg(theme::settings_card()).child(body).into_any_element();
        let words = |text: String| div().max_w(px(420.)).text_size(px(13.)).text_center().text_color(theme::muted()).whitespace_normal().child(text);
        let cover = match &self.body {
            Body::Ready => None,
            Body::Loading => Some(over("bench-duel-page-loading", Role::Status, div().flex().items_center().gap(px(8.))
                .child(chrome::Spinner::new("bench-duel-page-spin", IconName::LoaderCircle, px(15.), theme::muted())).child(words(fill("bench_duel_page_loading", &[("page", &label)]))))),
            Body::NoImage => Some(over("bench-duel-page-none", Role::Status, words(tr("bench_duel_no_image")))),
            Body::Failed(error) => Some(over("bench-duel-page-error", Role::Alert, div().flex().flex_col().items_center().gap(px(12.))
                .child(words(error.clone()).text_color(theme::danger_text()))
                .child(press("bench-duel-page-retry", Look::Plain).child(tr("retry")).on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))))),
        };
        let still = self.shot.as_ref().filter(|_| !self.source.live && self.body == Body::Ready).map(|image| {
            let natural = image.size(0);
            let ratio = natural.height.0 as f32 / natural.width.0.max(1) as f32;
            let width = self.width.get();
            div().id("bench-duel-page-scroll").absolute().inset_0().overflow_y_scroll().child(img(image.clone()).w(px(width)).h(px(width * ratio)))
        });
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let dialog = self.running.as_ref().and_then(|r| r.dialog.as_ref())
            .map(|d| dialog_box(&self.source.page, d, cx.listener(|this, accept: &bool, _, cx| this.answer_dialog(*accept, cx))));
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let dialog: Option<AnyElement> = None;
        let page = div().id("bench-duel-page").relative().h_full().overflow_hidden().bg(gpui_kit::white())
            .map(|el| if self.source.phone { el.w(px(PHONE)).max_w_full() } else { el.w_full() })
            .track_focus(&self.focus).key_context("BrowserPage").role(Role::Application).aria_label(label)
            .child(self.surface()).children(still).children(cover).children(dialog).children(ring);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let page = page.on_key_down(cx.listener(Self::on_key)).on_key_up(cx.listener(Self::on_key_up))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if this.dialog_open() || !this.ready() { return; }
                window.focus(&this.focus, cx);
                this.pointer(Pointer::Down, event.position, event.click_count, &event.modifiers);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.position, 0, &event.modifiers)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.position, 0, &event.modifiers)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| this.pointer(Pointer::Move, event.position, 0, &event.modifiers)));
        div().relative().w_full().h(px(self.source.height)).flex().justify_center().bg(theme::page_backdrop()).child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn the_page_shrinks_to_the_pane_and_the_phone_never_grows() {
        assert_eq!((fit(false, 640.), fit(false, 1280.)), (0.5, 1.));
        assert_eq!((fit(true, 390.), fit(true, 800.), fit(true, 195.)), (1., 1., 0.5));
    }
}
