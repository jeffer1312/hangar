//! Comparação de antes e depois: a cortina da revisão do trabalho (`.lb`/`.cortina` do desenho) e os prints de antes e
//! depois da conversa. Lado a lado, arrastar (a divisória anda pela faixa e pelo arrasto na imagem), sobrepor e, nos
//! prints, a imagem da diferença, onde arrastar marca uma máscara; zoom Ajustar/100%/200% e tela cheia. Entre pares,
//! ←/→ trocam. O Esc é do diálogo, que devolve o foco a quem abriu.
use super::*;
use crate::app::visual::model::{self as visual, Shot};
use gpui_kit::component::{DialogId, slider::{Slider, SliderEvent, SliderState}};

/// Folga do diálogo às bordas da janela e o que ele gasta além do palco (respiro e borda), como no visor.
const EDGE: f32 = 24.;
const CHROME_W: f32 = 34.;
/// Altura da janela que não é palco: título, modos, rodapé e respiros.
const CHROME_H: f32 = 200.;
const MAX_W: f32 = 980.;
/// Os prints da conversa são a tela inteira de um site: o palco vai até esta largura, como no desenho.
const WIDE_W: f32 = 1400.;
/// Tela cheia: a faixa de cima (título, modos, navegação e recolher) e o rodapé; o resto da janela é imagem.
const FULL_BAR_H: f32 = 40.;
const FULL_FOOT_H: f32 = 34.;
/// Vão entre as duas imagens do lado a lado.
const SIDE_GAP: f32 = 12.;

/// Área útil da janela: sem a sombra que o Linux desenha em volta da janela solta.
fn dialog_view(window: &Window) -> (f32, f32) {
    let (view, pad) = (window.viewport_size(), gpui_kit::component::window_paddings(window));
    (f32::from(view.width - pad.left - pad.right), f32::from(view.height - pad.top - pad.bottom))
}

/// De onde vêm as imagens: o cache da revisão do trabalho (pelo asset) ou o dos prints da conversa (pelo par).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Images { Review, Visual }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Mode { Side, Swipe, Onion, Diff }

/// Os nomes dos quatro modos dos prints, na ordem do seletor.
pub(crate) fn visual_mode_labels() -> Vec<String> { [Mode::Side, Mode::Swipe, Mode::Onion, Mode::Diff].into_iter().map(Mode::label).collect() }

impl Mode {
    fn label(self) -> String {
        tr_shared(match self { Mode::Side => "visual_mode_side", Mode::Swipe => "visual_mode_swipe", Mode::Onion => "visual_mode_onion", Mode::Diff => "visual_mode_diff" }, &[])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Zoom { Fit, Actual, Double }

impl Zoom {
    const ALL: [Zoom; 3] = [Zoom::Fit, Zoom::Actual, Zoom::Double];

    fn factor(self) -> Option<f32> {
        match self { Zoom::Fit => None, Zoom::Actual => Some(1.), Zoom::Double => Some(2.) }
    }

    fn label(self) -> String {
        match self { Zoom::Fit => tr_shared("visual_zoom_fit", &[]), Zoom::Actual => "100%".into(), Zoom::Double => "200%".into() }
    }
}

pub(in crate::app) struct Pair {
    pub(in crate::app) title: String,
    pub(in crate::app) before: String,
    pub(in crate::app) after: String,
    /// Tamanho declarado pelo conector ou pelo par; sem ele, o da imagem de antes.
    pub(in crate::app) size: Option<(u32, u32)>,
    /// Par de prints da conversa (tamanhos, mudança e máscaras); sem ele, um par da revisão, só com antes e depois.
    pub(in crate::app) shot: Option<visual::Pair>,
}

/// O que ocupa o lugar de uma imagem: ela, a busca em curso ou a falha.
enum Fill { Image(Arc<RenderImage>), Loading, Failed }

impl Fill {
    fn image(&self) -> Option<Arc<RenderImage>> { match self { Fill::Image(image) => Some(image.clone()), _ => None } }
}

pub(in crate::app) struct Compare {
    hangar: WeakEntity<Hangar>,
    images: Images,
    pairs: Vec<Pair>,
    index: usize,
    labels: (String, String),
    /// Comparação de uma decisão: sem navegação entre pares.
    single: bool,
    /// Cobrindo a janela inteira, fora do diálogo.
    full: bool,
    mode: Mode,
    zoom: Zoom,
    /// Posição da divisória, de 0 a 100.
    split: f32,
    /// Opacidade do depois no sobrepor, de 0 a 100.
    fade: f32,
    slider: Entity<SliderState>,
    fader: Entity<SliderState>,
    /// "Mascarar área" armado: o próximo arrasto na diferença vira máscara.
    masking: bool,
    /// Arrasto da máscara em curso: onde começou e onde o ponteiro está, na janela.
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    focus: FocusHandle,
    /// Onde a imagem (a de antes, no lado a lado) caiu no último quadro: a divisória e a máscara contam a partir dela.
    frame: Option<Bounds<Pixels>>,
    /// O diálogo em que está; nenhum em tela cheia.
    pub(in crate::app) dialog: Option<DialogId>,
    _subscriptions: Vec<Subscription>,
}

/// Palco que cabe na janela mantendo a proporção da imagem, até `max_w` de largura. Em `full` ele ocupa a largura
/// inteira da janela, como uma página no navegador, e o que passar da altura rola.
pub(super) fn stage_size(viewport: (f32, f32), image: (f32, f32), full: bool, max_w: f32) -> (f32, f32) {
    if full {
        let w = viewport.0.max(160.);
        return (w, w * image.1 / image.0.max(1.));
    }
    let (w, max_h) = (max_w.min(viewport.0 - EDGE * 2.) - CHROME_W, viewport.1 - CHROME_H - EDGE * 2.);
    let (w, max_h) = (w.max(160.), max_h.max(120.));
    let h = w * image.1 / image.0.max(1.);
    if h > max_h { (max_h * image.0 / image.1.max(1.), max_h) } else { (w, h) }
}

/// O tamanho de cada imagem e o do conteúdo inteiro (as duas e o vão, no lado a lado). Ajustar cabe em `fit`; com zoom,
/// a imagem vai ao tamanho do print vezes o fator, e o palco rola.
pub(super) fn layout(fit: (f32, f32), image: (f32, f32), zoom: Zoom, side: bool) -> ((f32, f32), (f32, f32)) {
    let ratio = image.1 / image.0.max(1.);
    let frame = match zoom.factor() {
        Some(factor) => (image.0 * factor, image.1 * factor),
        None if side => {
            let w = ((fit.0 - SIDE_GAP) / 2.).min(fit.1 / ratio.max(0.01)).max(40.);
            (w, w * ratio)
        }
        None => fit,
    };
    let content = if side { (frame.0 * 2. + SIDE_GAP, frame.1) } else { frame };
    (frame, content)
}

/// Ajustar: o tamanho de cada imagem e o do conteúdo no palco `fit`.
pub(crate) fn fit_layout(fit: (f32, f32), image: (f32, f32), side: bool) -> ((f32, f32), (f32, f32)) { layout(fit, image, Zoom::Fit, side) }

/// Posição da divisória (0 a 100) para o ponteiro em `x`, dentro do palco que começa em `left` e tem `width`.
pub(super) fn split_at(x: f32, left: f32, width: f32) -> f32 {
    if width <= 0. { return 50.; }
    ((x - left) / width * 100.).clamp(0., 100.).round()
}

impl Compare {
    fn pair(&self) -> &Pair { &self.pairs[self.index] }

    /// O par de prints como está agora no painel (as máscaras mudam com o diálogo aberto); sem ele, o de quando abriu.
    fn shot(&self, cx: &App) -> Option<visual::Pair> {
        let stored = self.pair().shot.as_ref()?;
        Some(self.hangar.upgrade().and_then(|h| h.read(cx).visual.pair(&stored.id).cloned()).unwrap_or_else(|| stored.clone()))
    }

    /// Ler pelo `update` marca a imagem como desenhada: o teto do cache não a tira do diálogo aberto.
    fn fill(&self, which: Shot, cx: &mut App) -> Fill {
        let Some(hangar) = self.hangar.upgrade() else { return Fill::Loading };
        match self.images {
            Images::Review => {
                let asset = match which { Shot::Before => self.pair().before.clone(), Shot::After => self.pair().after.clone(), Shot::Diff => return Fill::Failed };
                hangar.update(cx, |h, _| h.work_review.image(&asset, true)).map_or(Fill::Loading, Fill::Image)
            }
            Images::Visual => {
                let Some(shot) = self.shot(cx) else { return Fill::Failed };
                hangar.update(cx, |h, _| match h.visual.image(&shot, which, true) {
                    Some(image) => Fill::Image(image),
                    None if h.visual.failed(&shot, which, true) => Fill::Failed,
                    None => Fill::Loading,
                })
            }
        }
    }

    fn image(&self, which: Shot, cx: &mut App) -> Option<Arc<RenderImage>> { self.fill(which, cx).image() }

    /// Pede as imagens que o modo mostra; cada cache busca uma vez só.
    fn want(&self, window: &mut Window, cx: &mut App) {
        match self.images {
            Images::Review => {
                let (before, after) = (self.pair().before.clone(), self.pair().after.clone());
                let _ = self.hangar.update(cx, |h, cx| {
                    h.want_review_image(&before, true, window, cx);
                    h.want_review_image(&after, true, window, cx);
                });
            }
            Images::Visual => {
                let Some(shot) = self.shot(cx) else { return };
                let shots: &[Shot] = if self.mode == Mode::Diff { &[Shot::Diff] } else { &[Shot::Before, Shot::After] };
                let _ = self.hangar.update(cx, |h, cx| { for which in shots { h.want_visual_image(&shot, *which, true, window, cx); } });
            }
        }
    }

    /// Tamanho do print: o declarado ou, sem ele, o da imagem de antes.
    fn natural(&self, cx: &mut App) -> (f32, f32) {
        if let Some((w, h)) = self.pair().size.filter(|(w, h)| *w > 0 && *h > 0) { return (w as f32, h as f32); }
        self.image(Shot::Before, cx).map(|i| {
            let s = i.size(0);
            (s.width.0 as f32, s.height.0 as f32)
        }).unwrap_or((16., 9.))
    }

    fn max_w(&self) -> f32 { if self.images == Images::Visual { WIDE_W } else { MAX_W } }

    fn stage(&self, window: &Window, cx: &mut App) -> (f32, f32) {
        stage_size(dialog_view(window), self.natural(cx), self.full, self.max_w())
    }

    /// Os modos do par: a diferença só existe nos prints da conversa.
    fn modes(&self) -> Vec<Mode> {
        if self.images == Images::Visual { vec![Mode::Side, Mode::Swipe, Mode::Onion, Mode::Diff] } else { vec![Mode::Side, Mode::Swipe, Mode::Onion] }
    }

    /// Sai do diálogo e a raiz do app passa a desenhar só a cortina, por cima de lista, abas e painel.
    fn enter_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity();
        window.close_dialog(cx);
        (self.full, self.dialog) = (true, None);
        let _ = self.hangar.update(cx, |hangar, cx| { hangar.work_review.full = Some(me); cx.notify(); });
    }

    /// Volta ao diálogo no mesmo par e com a divisória onde estava.
    fn leave_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.full = false;
        let me = cx.entity();
        // O diálogo devolve o foco a quem estava focado ao abrir: a raiz, não a cortina que sai da tela.
        let _ = self.hangar.update(cx, |hangar, cx| { hangar.work_review.full = None; hangar.root_focus.focus(window, cx); cx.notify(); });
        self.dialog = Some(show(me, self.focus.clone(), window, cx));
    }

    /// Anterior, posição e próxima; sem elas na comparação de uma decisão.
    fn nav(&self, cx: &mut Context<Self>) -> Option<Div> {
        let n = self.pairs.len();
        (!self.single && n > 1).then(|| div().flex_shrink_0().flex().items_center().gap(px(6.)).text_xs().text_color(theme::muted())
            .child(Button::new("work-review-curtain-previous").outline().xsmall().label(tr_shared("work_review_previous_short", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.step(false, window, cx))))
            .child(div().whitespace_nowrap().child(tr_shared("work_review_position", &[("index", &(self.index + 1).to_string()), ("total", &n.to_string())])))
            .child(Button::new("work-review-curtain-next").outline().xsmall().label(tr_shared("work_review_next_short", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.step(true, window, cx)))))
    }

    fn set_split(&mut self, split: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.split == split { return; }
        self.split = split;
        self.slider.update(cx, |slider, cx| slider.set_value(split, window, cx));
        cx.notify();
    }

    fn drag_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = self.frame else { return };
        self.set_split(split_at(f32::from(at.x), f32::from(frame.origin.x), f32::from(frame.size.width)), window, cx);
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        (self.mode, self.masking, self.drag) = (mode, false, None);
        self.want(window, cx);
        cx.notify();
    }

    fn set_zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        self.zoom = zoom;
        cx.notify();
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.pairs.len();
        if self.single || n < 2 { return; }
        self.index = if forward { (self.index + 1) % n } else { (self.index + n - 1) % n };
        (self.masking, self.drag) = (false, None);
        self.want(window, cx);
        self.set_split(50., window, cx);
        cx.notify();
    }

    /// O arrasto na diferença acabou: a área vira máscara, somada às que o par já tem.
    fn finish_mask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((a, b)) = self.drag.take() else { return };
        cx.notify();
        let (Some(frame), Some(shot)) = (self.frame, self.shot(cx)) else { return };
        let bounds = (f32::from(frame.origin.x), f32::from(frame.origin.y), f32::from(frame.size.width), f32::from(frame.size.height));
        let size = if shot.width > 0 && shot.height > 0 { (shot.width, shot.height) } else {
            let (w, h) = self.natural(cx);
            (w as u32, h as u32)
        };
        let Some(rect) = visual::mask_rect((f32::from(a.x), f32::from(a.y)), (f32::from(b.x), f32::from(b.y)), bounds, size) else { return };
        if shot.masks.len() >= visual::MAX_MASKS { return; }
        self.masking = false;
        let mut masks = shot.masks.clone();
        masks.push(rect);
        let id = shot.id.clone();
        let _ = self.hangar.update(cx, |h, cx| h.save_visual_masks(id, masks, window, cx));
    }

    fn clear_masks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shot) = self.shot(cx) else { return };
        (self.masking, self.drag) = (false, None);
        let _ = self.hangar.update(cx, |h, cx| h.save_visual_masks(shot.id.clone(), Vec::new(), window, cx));
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "left" if !self.single => self.step(false, window, cx),
            "right" if !self.single => self.step(true, window, cx),
            "escape" if self.drag.is_some() || self.masking => { (self.masking, self.drag) = (false, None); cx.notify(); }
            "escape" if self.full => self.leave_full(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Mede onde a imagem caiu neste quadro.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        canvas(move |bounds, window, cx| {
            if entity.read(cx).frame == Some(bounds) { return; }
            let entity = entity.clone();
            window.defer(cx, move |_, cx| entity.update(cx, |this, _| this.frame = Some(bounds)));
        }, |_, _, _, _| {}).absolute().size_full()
    }

    /// As imagens do modo, no tamanho `frame` cada uma.
    fn render_images(&mut self, frame: (f32, f32), cx: &mut Context<Self>) -> AnyElement {
        let (w, h) = frame;
        let after_tag = |this: &Self| if this.mode == Mode::Onion {
            let pct = this.fade.round().to_string();
            if this.images == Images::Visual { tr_shared("visual_opacity_after", &[("pct", &pct)]) } else { format!("{} \u{b7} {pct}%", this.labels.1) }
        } else { this.labels.1.clone() };
        match self.mode {
            Mode::Side => {
                let (before, after) = (self.fill(Shot::Before, cx), self.fill(Shot::After, cx));
                side_row(picture("work-review-curtain", w, h, before).child(self.measure(cx)).child(tag(self.labels.0.clone(), false)),
                    picture("work-review-curtain-after", w, h, after).child(tag(self.labels.1.clone(), true)))
                    .into_any_element()
            }
            Mode::Swipe => {
                let (before, after) = (self.fill(Shot::Before, cx), self.fill(Shot::After, cx));
                let cut = (w * self.split / 100.).round();
                frame_box("work-review-curtain", w, h).cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.drag_to(event.position, window, cx);
                    }))
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                        if event.pressed_button == Some(MouseButton::Left) { this.drag_to(event.position, window, cx); }
                    }))
                    .child(self.measure(cx))
                    .children(before.image().map(|image| super::cover(image, w, h, 0.)))
                    .children(after.image().map(|image| swipe_after(image, w, h, cut)))
                    // Cada lado que falta marca a sua faixa: antes até a divisória, depois dela em diante.
                    .children(missing("work-review-curtain-loading", &before, 0., cut, h))
                    .children(missing("work-review-curtain-after-loading", &after, cut, w - cut, h))
                    .child(swipe_line(cut))
                    .child(tag(self.labels.0.clone(), false))
                    .child(tag(after_tag(self), true))
                    .into_any_element()
            }
            Mode::Onion => {
                let (before, after) = (self.fill(Shot::Before, cx), self.fill(Shot::After, cx));
                let opacity = self.fade / 100.;
                let half = (w / 2.).round();
                frame_box("work-review-curtain", w, h)
                    .child(self.measure(cx))
                    .children(before.image().map(|image| super::cover(image, w, h, 0.)))
                    .children(after.image().map(|image| onion_after(image, w, h, opacity)))
                    // As duas imagens ocupam o palco inteiro: o marcador de cada uma fica na metade da etiqueta dela.
                    .children(missing("work-review-curtain-loading", &before, 0., half, h))
                    .children(missing("work-review-curtain-after-loading", &after, half, w - half, h))
                    .child(tag(self.labels.0.clone(), false))
                    .child(tag(after_tag(self), true))
                    .into_any_element()
            }
            Mode::Diff => {
                let diff = self.fill(Shot::Diff, cx);
                // A área sendo arrastada, no lugar dela sobre a imagem.
                let marking = self.drag.zip(self.frame).map(|((a, b), frame)| {
                    let (left, top) = (f32::from(frame.origin.x), f32::from(frame.origin.y));
                    let x0 = (f32::from(a.x.min(b.x)) - left).clamp(0., w);
                    let x1 = (f32::from(a.x.max(b.x)) - left).clamp(0., w);
                    let y0 = (f32::from(a.y.min(b.y)) - top).clamp(0., h);
                    let y1 = (f32::from(a.y.max(b.y)) - top).clamp(0., h);
                    div().absolute().left(px(x0)).top(px(y0)).w(px(x1 - x0)).h(px(y1 - y0)).border_1().border_dashed()
                        .border_color(theme::warning()).bg(theme::warning().opacity(0.22))
                });
                let masking = self.masking;
                picture("work-review-curtain", w, h, diff).child(self.measure(cx))
                    .when(masking, |el| el.cursor(CursorStyle::Crosshair))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        if this.masking { this.drag = Some((event.position, event.position)); cx.notify(); }
                    }))
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if event.pressed_button != Some(MouseButton::Left) { return; }
                        if let Some((_, end)) = this.drag.as_mut() { *end = event.position; cx.notify(); }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, window, cx| this.finish_mask(window, cx)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, window, cx| this.finish_mask(window, cx)))
                    .children(marking)
                    .into_any_element()
            }
        }
    }

    /// O controle do modo no meio do rodapé: a divisória, a opacidade ou o resumo da diferença.
    fn render_mode_control(&self, shot: Option<&visual::Pair>, saving: bool, error: Option<String>) -> Vec<AnyElement> {
        let prints = self.images == Images::Visual;
        let slider_box = |slider: &Entity<SliderState>, label: String| div().w(px(320.)).child(Slider::new(slider).accessibility_label(label)
            .w_full().bg(theme::accent()).text_color(theme::text()));
        let mut parts = Vec::new();
        match self.mode {
            Mode::Side => {}
            Mode::Swipe => {
                if prints { parts.push(div().whitespace_nowrap().child(tr_shared("visual_divider", &[])).into_any_element()); }
                parts.push(slider_box(&self.slider, tr_shared("work_review_divider_label", &[])).into_any_element());
            }
            Mode::Onion => {
                parts.push(div().whitespace_nowrap().child(self.labels.0.clone()).into_any_element());
                parts.push(slider_box(&self.fader, tr_shared("visual_mode_onion", &[])).into_any_element());
                parts.push(div().whitespace_nowrap().child(self.labels.1.clone()).into_any_element());
            }
            Mode::Diff => {
                let Some(shot) = shot else { return parts };
                parts.extend(diff_summary(shot.changed, shot.regions.len(), shot.masks.len()));
                if self.masking { parts.push(div().min_w_0().truncate().text_color(theme::text()).child(tr_shared("visual_mask_hint", &[])).into_any_element()); }
                if saving { parts.push(chrome::Spinner::new("visual-mask-saving", IconName::LoaderCircle, px(12.), theme::accent()).into_any_element()); }
                if let Some(error) = error {
                    parts.push(div().id("visual-mask-error").role(Role::Alert).min_w_0().truncate().text_color(theme::danger()).child(error).into_any_element());
                }
            }
        }
        parts
    }
}

/// Resumo da diferença no rodapé: quanto da tela mudou, as regiões e as áreas mascaradas.
pub(crate) fn diff_summary(changed: f64, regions: usize, masks: usize) -> [AnyElement; 2] {
    let stat = div().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::warning())
        .child(tr_shared("visual_diff_stat", &[("pct", &visual::percent(changed, &tr("decimal")))]));
    let regions = match regions { 1 => tr_shared("visual_regions_one", &[]), n => tr_shared("visual_regions", &[("count", &n.to_string())]) };
    let masked = match masks {
        0 => None,
        1 => Some(tr_shared("visual_masked_one", &[])),
        n => Some(tr_shared("visual_masked", &[("count", &n.to_string())])),
    };
    let detail = std::iter::once(regions).chain(masked).map(|t| format!("\u{b7} {t}")).collect::<Vec<_>>().join(" ");
    [stat.into_any_element(), div().min_w_0().truncate().child(detail).into_any_element()]
}

/// Título do par e, nos prints, a hora do turno.
pub(crate) fn heading(title: String, mono: bool, time: Option<String>) -> Div {
    let title = div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).when(mono, |el| el.font_family(theme::MONO)).child(title);
    let turn = time.map(|time| div().flex_shrink_0().whitespace_nowrap().text_xs().text_color(theme::muted())
        .child(format!("\u{b7} {}", tr_shared("visual_turn_at", &[("time", &time)]))));
    div().flex_1().min_w_0().flex().items_center().gap_2().child(title).children(turn)
}

/// Rodapé: o tamanho de antes, o controle do modo no meio, a nota e o tamanho de depois.
pub(crate) fn footer(sizes: Option<(String, String)>, control: Vec<AnyElement>, note: Option<Div>) -> Div {
    div().w_full().flex().items_center().gap(px(14.)).text_size(px(12.5)).text_color(theme::muted())
        .children(sizes.as_ref().map(|(before, _)| div().flex_shrink_0().whitespace_nowrap().child(before.clone())))
        .child(div().flex_1().min_w_0().flex().items_center().justify_center().gap(px(10.)).children(control))
        .children(note)
        .children(sizes.map(|(_, after)| div().flex_shrink_0().whitespace_nowrap().child(after)))
}

/// Lado a lado: as duas imagens com o vão entre elas.
pub(crate) fn side_row(before: impl IntoElement, after: impl IntoElement) -> Div { div().flex().gap(px(SIDE_GAP)).child(before).child(after) }

/// Arrastar: o depois da divisória em diante, por cima do antes.
pub(crate) fn swipe_after(image: Arc<RenderImage>, w: f32, h: f32, cut: f32) -> Div {
    div().absolute().top_0().left(px(cut)).w(px((w - cut).max(0.))).h(px(h)).overflow_hidden().child(super::cover(image, w, h, -cut))
}

pub(crate) fn swipe_line(cut: f32) -> Div { div().absolute().top_0().bottom_0().left(px(cut - 1.)).w(px(2.)).bg(theme::accent()) }

/// Sobrepor: o depois por cima do antes, na opacidade de 0 a 1.
pub(crate) fn onion_after(image: Arc<RenderImage>, w: f32, h: f32, opacity: f32) -> Div {
    div().absolute().inset_0().opacity(opacity).child(super::cover(image, w, h, 0.))
}

/// Uma imagem já carregada no palco.
pub(crate) fn picture_of(id: &'static str, w: f32, h: f32, image: Arc<RenderImage>) -> Stateful<Div> { picture(id, w, h, Fill::Image(image)) }

pub(crate) fn tag(text: String, right: bool) -> Div {
    div().absolute().top(px(8.)).when(right, |el| el.right(px(8.))).when(!right, |el| el.left(px(8.)))
        .px(px(7.)).py(px(2.)).rounded(px(6.)).bg(theme::scrim()).text_size(px(11.)).text_color(theme::text()).child(text)
}

fn spinner(id: &'static str) -> Div {
    div().absolute().inset_0().flex().items_center().justify_center()
        .child(chrome::Spinner::new(id, IconName::LoaderCircle, px(16.), theme::accent()))
}

/// A caixa de uma imagem, do tamanho dela no palco.
fn frame_box(id: &'static str, w: f32, h: f32) -> Stateful<Div> {
    div().id(id).relative().flex_none().w(px(w)).h(px(h)).overflow_hidden().bg(theme::inset())
}

/// Uma imagem no palco: ela, o marcador da busca ou o da falha.
fn picture(id: &'static str, w: f32, h: f32, fill: Fill) -> Stateful<Div> {
    let frame = frame_box(id, w, h);
    let spinner_id = if id == "work-review-curtain" { "work-review-curtain-loading" } else { "work-review-curtain-after-loading" };
    match fill {
        Fill::Image(image) => frame.child(super::cover(image, w, h, 0.)),
        other => frame.children(placeholder(spinner_id, &other)),
    }
}

/// O marcador de uma imagem que não está no quadro: a busca em curso ou a falha; nada para a imagem.
fn placeholder(spinner_id: &'static str, fill: &Fill) -> Option<Div> {
    match fill {
        Fill::Image(_) => None,
        Fill::Loading => Some(spinner(spinner_id)),
        Fill::Failed => Some(div().absolute().inset_0().flex().items_center().justify_center().child(chrome::small_icon(IconName::Image, 20., theme::faint()))),
    }
}

/// O marcador de `placeholder` na faixa do palco que começa em `left` e tem `width`.
fn missing(spinner_id: &'static str, fill: &Fill, left: f32, width: f32, h: f32) -> Option<Div> {
    placeholder(spinner_id, fill).map(|mark| div().absolute().top_0().left(px(left)).w(px(width.max(0.))).h(px(h)).child(mark))
}

impl Render for Compare {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // O diálogo fechado devolve o foco a quem o abriu depois da animação; em tela cheia ele volta para cá (Esc, ←/→).
        // Outro diálogo aberto por cima (atualização, confirmação) fica com o teclado.
        if self.full && !window.has_active_dialog(cx) && !self.focus.contains_focused(window, cx) {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let prints = self.images == Images::Visual;
        // Sem o painel por baixo, quem gira o cache dos prints é a tela cheia: senão nenhuma imagem vista nela sai dele.
        if self.full && prints { let _ = self.hangar.update(cx, |h, _| h.visual.next_frame()); }
        self.want(window, cx);
        let shot = self.shot(cx);
        let (saving, mask_error) = self.hangar.upgrade().map(|h| {
            let panel = &h.read(cx).visual;
            (panel.saving_masks(), panel.mask_error())
        }).unwrap_or_default();
        let natural = self.natural(cx);
        let fit = self.stage(window, cx);
        let view = dialog_view(window);
        let (vw, vh) = if self.full { (view.0, (view.1 - FULL_BAR_H - FULL_FOOT_H).max(120.)) } else { fit };
        let (frame, content) = layout(fit, natural, self.zoom, self.mode == Mode::Side);
        // Menor que o palco, a imagem fica no meio dele; maior, o palco rola.
        let plane = (content.0.max(vw), content.1.max(vh));
        let origin = ((plane.0 - content.0) / 2., (plane.1 - content.1) / 2.);
        let images = self.render_images(frame, cx);
        let stage = div().id(("work-review-curtain-scroll", self.index)).relative().flex_none().w(px(vw)).h(px(vh)).overflow_scroll().bg(theme::inset())
            .when(!self.full, |el| el.rounded(px(6.)).border_1().border_color(theme::border()))
            .child(div().relative().w(px(plane.0)).h(px(plane.1)).child(div().absolute().left(px(origin.0)).top(px(origin.1)).child(images)));
        let full_label = tr(if self.full { "video_exit_fullscreen" } else { "video_fullscreen" });
        let full_button = Button::new("work-review-curtain-full").ghost().xsmall()
            .icon(if self.full { IconName::Minimize } else { IconName::Maximize })
            .tooltip(full_label.clone()).accessibility_label(full_label)
            .on_click(cx.listener(|this, _, window, cx| if this.full { this.leave_full(window, cx) } else { this.enter_full(window, cx) }));
        let heading = heading(self.pair().title.clone(), prints, shot.as_ref().map(|s| visual::clock(s.created_at)));
        let modes = self.modes();
        let labels: Vec<String> = modes.iter().map(|m| m.label()).collect();
        let picked = modes.iter().position(|m| *m == self.mode).unwrap_or(0);
        let mode_picker = crate::app::settings::segments_where("compare-mode", &labels, &[], picked, &[true; 4][..modes.len()], false, String::new(),
            move |this: &mut Compare, n, window, cx| if let Some(mode) = modes.get(n) { this.set_mode(*mode, window, cx) }, cx);
        let zoom_labels: Vec<String> = Zoom::ALL.iter().map(|z| z.label()).collect();
        let zoom_picked = Zoom::ALL.iter().position(|z| *z == self.zoom).unwrap_or(0);
        let zoom_picker = crate::app::settings::segments_where("compare-zoom", &zoom_labels, &[], zoom_picked, &[true; 3], false, String::new(),
            |this: &mut Compare, n, _, cx| this.set_zoom(Zoom::ALL[n], cx), cx);
        // Mascarar só na diferença dos prints; limpar só com máscara gravada.
        let mask_buttons = (prints && self.mode == Mode::Diff).then(|| {
            let count = shot.as_ref().map_or(0, |s| s.masks.len());
            div().flex_shrink_0().flex().items_center().gap(px(6.))
                .child(Button::new("visual-mask").outline().xsmall().icon(IconName::Square).label(tr_shared("visual_mask", &[]))
                    .selected(self.masking).tooltip(tr_shared("visual_mask_hint", &[])).disabled(saving || count >= visual::MAX_MASKS)
                    .on_click(cx.listener(|this, _, _, cx| { (this.masking, this.drag) = (!this.masking, None); cx.notify(); })))
                .when(count > 0, |el| el.child(Button::new("visual-mask-clear").ghost().xsmall().label(tr_shared("visual_mask_clear", &[]))
                    .disabled(saving).on_click(cx.listener(|this, _, window, cx| this.clear_masks(window, cx)))))
        });
        let sizes = shot.as_ref().map(|s| crate::app::visual::size_labels(s.width, s.height, s.before_bytes, s.after_bytes));
        // A diferença tirada pelo Hangar voltou ao agente no fim do turno; a pedida por ferramenta, não.
        let note = shot.as_ref().filter(|s| self.mode == Mode::Diff && s.source == "auto")
            .map(|_| div().flex_shrink_0().whitespace_nowrap().text_color(theme::faint()).child(tr_shared("visual_agent_note", &[])));
        let control = self.render_mode_control(shot.as_ref(), saving, mask_error);
        // A comparação em HTML do par: no diálogo de página (Linux e Windows) e numa aba do navegador da sessão.
        let html_id = shot.as_ref().filter(|s| prints && s.html).map(|s| s.id.clone());
        let here = self.hangar.upgrade().is_some_and(|h| h.read(cx).visual_browser_here());
        let page_buttons = html_id.map(|id| {
            #[allow(unused_mut)]
            let mut row = div().flex_shrink_0().flex().items_center().gap(px(6.));
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            {
                let id = id.clone();
                row = row.child(Button::new("visual-page").outline().xsmall().icon(IconName::Code).label(tr_shared("visual_page", &[]))
                    .tooltip(tr_shared("visual_page_hint", &[]))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = this.hangar.update(cx, |h, cx| h.open_visual_page(id.clone(), window, cx));
                    })));
            }
            if here {
                row = row.child(Button::new("visual-open-browser").ghost().xsmall().icon(IconName::Globe).label(tr_shared("visual_open_browser", &[]))
                    .tooltip(tr_shared("visual_open_browser_hint", &[]))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = this.hangar.update(cx, |h, cx| h.open_visual_in_browser(id.clone(), window, cx));
                    })));
            }
            row
        });
        let footer = footer(sizes, control, note);
        let nav = self.nav(cx);
        let root = div().id("work-review-compare").track_focus(&self.focus).key_context("WorkReviewCompare").on_key_down(cx.listener(Self::on_key));
        if self.full {
            return root.size_full().flex().flex_col()
                .child(div().flex_none().w_full().h(px(FULL_BAR_H)).px(px(10.)).flex().items_center().gap(px(12.)).text_size(px(13.))
                    .child(heading).child(mode_picker).children(mask_buttons).children(page_buttons).child(zoom_picker).children(nav).child(full_button))
                .child(stage)
                .child(div().flex_none().w_full().h(px(FULL_FOOT_H)).px(px(10.)).flex().items_center().child(footer))
                .into_any_element();
        }
        root.flex().flex_col()
            .child(div().flex().items_center().gap_2().mb(px(10.)).text_size(px(13.))
                .child(heading)
                .children(page_buttons)
                .children(nav)
                .child(full_button)
                .child(Button::new("work-review-curtain-close").outline().xsmall().label(tr("close"))
                    .on_click(|_, window, cx| window.close_dialog(cx))))
            // Diálogo estreito: os controles descem para outra linha em vez de serem cortados.
            .child(div().flex().flex_wrap().items_center().gap_2().mb(px(10.)).child(mode_picker).child(div().flex_1()).children(mask_buttons).child(zoom_picker))
            .child(stage)
            .child(footer.mt(px(8.)))
            .into_any_element()
    }
}

/// Abre a comparação no par `index`; as imagens que faltam são pedidas no primeiro desenho.
pub(in crate::app) fn open(images: Images, pairs: Vec<Pair>, index: usize, labels: (String, String), single: bool, window: &mut Window, cx: &mut Context<Hangar>)
    -> Option<WeakEntity<Compare>> {
    if pairs.is_empty() { return None; }
    let index = index.min(pairs.len() - 1);
    let owner = cx.entity();
    let compare = cx.new(|cx| {
        let slider = cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value(50.));
        let fader = cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value(50.));
        let slide = cx.subscribe(&slider, |this: &mut Compare, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            this.split = value.start();
            cx.notify();
        });
        let fade = cx.subscribe(&fader, |this: &mut Compare, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            this.fade = value.start();
            cx.notify();
        });
        // As imagens e as máscaras chegam no `Hangar`: a comparação redesenha junto.
        let arrivals = cx.observe(&owner, |_, _, cx| cx.notify());
        Compare { hangar: owner.downgrade(), images, pairs, index, labels, single, full: false, mode: Mode::Swipe, zoom: Zoom::Fit, split: 50., fade: 50.,
            slider, fader, masking: false, drag: None, focus: cx.focus_handle(), frame: None, dialog: None, _subscriptions: vec![slide, fade, arrivals] }
    });
    let focus = compare.read(cx).focus.clone();
    let dialog = show(compare.clone(), focus, window, cx);
    compare.update(cx, |compare, _| compare.dialog = Some(dialog));
    Some(compare.downgrade())
}

/// O foco vem de quem chama: a cortina pode estar no meio de um `update`, que não deixa ser lida.
fn show(compare: Entity<Compare>, focus: FocusHandle, window: &mut Window, cx: &mut App) -> DialogId {
    let shown = compare.clone();
    let id = window.open_dialog_with_id(cx, move |dialog, window, cx| {
        let (w, h) = shown.update(cx, |compare, cx| compare.stage(window, cx));
        let top = ((dialog_view(window).1 - h - CHROME_H) / 2.).max(EDGE);
        dialog.w(px(w + CHROME_W)).margin_top(px(top)).close_button(false).child(shown.clone())
    });
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    id
}

#[cfg(test)]
mod tests {
    use super::{MAX_W, WIDE_W, Zoom, layout, split_at, stage_size};

    #[test]
    fn stage_keeps_the_ratio_inside_the_window() {
        // Janela larga: o palco usa os 980 menos a borda do diálogo, e a altura segue 16:9.
        assert_eq!(stage_size((1600., 1200.), (1600., 900.), false, MAX_W), (946., 532.125));
        // Janela baixa: a altura manda e a largura encolhe na mesma proporção.
        let (w, h) = stage_size((1600., 600.), (1600., 900.), false, MAX_W);
        assert!((w - 625.778).abs() < 0.01 && h == 352., "{w}×{h}");
        // Tela cheia: a largura inteira da janela, sem os 980 nem respiro.
        assert_eq!(stage_size((1600., 1200.), (1600., 900.), true, MAX_W), (1600., 900.));
        // Janela baixa em tela cheia: a largura continua inteira e a altura passa da janela (rola).
        assert_eq!(stage_size((1524., 742.), (1600., 900.), true, MAX_W), (1524., 857.25));
        // Os prints da conversa vão até 1400 de largura numa janela que comporta.
        assert_eq!(stage_size((1900., 1400.), (1280., 800.), false, WIDE_W).0, 1366.);
    }

    #[test]
    fn split_follows_the_pointer_and_stays_inside() {
        assert_eq!(split_at(150., 100., 200.), 25.);
        assert_eq!(split_at(50., 100., 200.), 0.);
        assert_eq!(split_at(400., 100., 200.), 100.);
    }

    #[test]
    fn layout_fits_or_zooms_one_or_two_images() {
        // Ajustar: uma imagem ocupa o palco; duas dividem a largura com o vão e mantêm a proporção.
        assert_eq!(layout((800., 500.), (1280., 800.), Zoom::Fit, false), ((800., 500.), (800., 500.)));
        assert_eq!(layout((812., 500.), (1280., 800.), Zoom::Fit, true), ((400., 250.), (812., 250.)));
        // 100% e 200%: o tamanho do print vezes o fator, as duas lado a lado com o vão.
        assert_eq!(layout((800., 500.), (1280., 800.), Zoom::Actual, false), ((1280., 800.), (1280., 800.)));
        assert_eq!(layout((800., 500.), (1280., 800.), Zoom::Double, true), ((2560., 1600.), (5132., 1600.)));
    }
}
