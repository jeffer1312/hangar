//! Cortina de antes e depois (`.lb`/`.cortina` do desenho): as duas imagens uma sobre a outra, a de depois cortada na
//! divisória. A divisória anda pela faixa, pelo arrasto na imagem e, entre as corrigidas, ←/→ trocam o par. O Esc é do
//! diálogo, que devolve o foco a quem abriu.
use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

/// Folga do diálogo às bordas da janela e o que ele gasta além do palco (respiro e borda), como no visor.
const EDGE: f32 = 24.;
const CHROME_W: f32 = 34.;
/// Altura da janela que não é palco: título, faixa, navegação e respiros.
const CHROME_H: f32 = 200.;
const MAX_W: f32 = 980.;
/// Tela cheia: a faixa fina de cima, com título, divisória, navegação e recolher; o resto da janela é imagem.
const FULL_BAR_H: f32 = 36.;

/// Área útil da janela: sem a sombra que o Linux desenha em volta da janela solta.
fn dialog_view(window: &Window) -> (f32, f32) {
    let (view, pad) = (window.viewport_size(), gpui_kit::component::window_paddings(window));
    (f32::from(view.width - pad.left - pad.right), f32::from(view.height - pad.top - pad.bottom))
}

pub(super) struct Pair { pub(super) title: String, pub(super) before: String, pub(super) after: String,
    /// Tamanho declarado pelo conector; sem ele, o da imagem de antes.
    pub(super) size: Option<(u32, u32)> }

pub(super) struct Compare {
    hangar: WeakEntity<Hangar>,
    pairs: Vec<Pair>,
    index: usize,
    labels: (String, String),
    /// Comparação de uma decisão: sem navegação entre pares.
    single: bool,
    /// Cobrindo a janela inteira, fora do diálogo.
    full: bool,
    /// Posição da divisória, de 0 a 100.
    split: f32,
    slider: Entity<SliderState>,
    focus: FocusHandle,
    stage: Option<Bounds<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

/// Palco que cabe na janela mantendo a proporção da imagem. Em `full` ele ocupa a largura inteira da janela, como uma
/// página no navegador, e o que passar da altura rola.
pub(super) fn stage_size(viewport: (f32, f32), image: (f32, f32), full: bool) -> (f32, f32) {
    if full {
        let w = viewport.0.max(160.);
        return (w, w * image.1 / image.0.max(1.));
    }
    let (w, max_h) = (MAX_W.min(viewport.0 - EDGE * 2.) - CHROME_W, viewport.1 - CHROME_H - EDGE * 2.);
    let (w, max_h) = (w.max(160.), max_h.max(120.));
    let h = w * image.1 / image.0.max(1.);
    if h > max_h { (max_h * image.0 / image.1.max(1.), max_h) } else { (w, h) }
}

/// Posição da divisória (0 a 100) para o ponteiro em `x`, dentro do palco que começa em `left` e tem `width`.
pub(super) fn split_at(x: f32, left: f32, width: f32) -> f32 {
    if width <= 0. { return 50.; }
    ((x - left) / width * 100.).clamp(0., 100.).round()
}

impl Compare {
    /// Ler pelo `update` marca as duas como desenhadas: o teto do cache não as tira da cortina aberta.
    fn images(&self, cx: &mut App) -> (Option<Arc<RenderImage>>, Option<Arc<RenderImage>>) {
        let pair = &self.pairs[self.index];
        self.hangar.upgrade().map(|h| h.update(cx, |h, _| { let p = &mut h.work_review; (p.image(&pair.before, true), p.image(&pair.after, true)) }))
            .unwrap_or_default()
    }

    fn stage(&self, window: &Window, cx: &mut App) -> (f32, f32) {
        let pair = &self.pairs[self.index];
        let image = pair.size.map(|(w, h)| (w as f32, h as f32)).or_else(|| self.images(cx).0.map(|i| {
            let s = i.size(0);
            (s.width.0 as f32, s.height.0 as f32)
        })).unwrap_or((16., 9.));
        stage_size(dialog_view(window), image, self.full)
    }

    /// Sai do diálogo e a raiz do app passa a desenhar só a cortina, por cima de lista, abas e painel.
    fn enter_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity();
        window.close_dialog(cx);
        self.full = true;
        let _ = self.hangar.update(cx, |hangar, cx| { hangar.work_review.full = Some(me); cx.notify(); });
    }

    /// Volta ao diálogo no mesmo par e com a divisória onde estava.
    fn leave_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.full = false;
        let me = cx.entity();
        // O diálogo devolve o foco a quem estava focado ao abrir: a raiz, não a cortina que sai da tela.
        let _ = self.hangar.update(cx, |hangar, cx| { hangar.work_review.full = None; hangar.root_focus.focus(window, cx); cx.notify(); });
        show(me, self.focus.clone(), window, cx);
    }

    /// Posição e anterior/próxima; sem elas na comparação de uma decisão.
    fn nav(&self, cx: &mut Context<Self>) -> Option<Div> {
        let n = self.pairs.len();
        (!self.single && n > 1).then(|| div().flex().items_center().gap(px(6.)).text_xs().text_color(theme::muted())
            .child(tr_shared("work_review_position", &[("index", &(self.index + 1).to_string()), ("total", &n.to_string())]))
            .when(!self.full, |el| el.child(div().flex_1()))
            .child(Button::new("work-review-curtain-previous").outline().xsmall().label(tr_shared("work_review_previous", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.step(false, window, cx))))
            .child(Button::new("work-review-curtain-next").outline().xsmall().label(tr_shared("work_review_next", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.step(true, window, cx)))))
    }

    fn set_split(&mut self, split: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.split == split { return; }
        self.split = split;
        self.slider.update(cx, |slider, cx| slider.set_value(split, window, cx));
        cx.notify();
    }

    fn drag_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stage) = self.stage else { return };
        self.set_split(split_at(f32::from(at.x), f32::from(stage.origin.x), f32::from(stage.size.width)), window, cx);
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.pairs.len();
        if self.single || n < 2 { return; }
        self.index = if forward { (self.index + 1) % n } else { (self.index + n - 1) % n };
        let (before, after) = (self.pairs[self.index].before.clone(), self.pairs[self.index].after.clone());
        let _ = self.hangar.update(cx, |hangar, cx| {
            hangar.want_review_image(&before, true, window, cx);
            hangar.want_review_image(&after, true, window, cx);
        });
        self.set_split(50., window, cx);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "left" if !self.single => self.step(false, window, cx),
            "right" if !self.single => self.step(true, window, cx),
            "escape" if self.full => self.leave_full(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn tag(text: String, right: bool) -> Div {
    div().absolute().top(px(8.)).when(right, |el| el.right(px(8.))).when(!right, |el| el.left(px(8.)))
        .px(px(7.)).py(px(2.)).rounded(px(6.)).bg(theme::scrim()).text_size(px(11.)).text_color(theme::text()).child(text)
}

impl Render for Compare {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // O diálogo fechado devolve o foco a quem o abriu depois da animação; em tela cheia ele volta para cá (Esc, ←/→).
        // Outro diálogo aberto por cima (atualização, confirmação) fica com o teclado.
        if self.full && !window.has_active_dialog(cx) && !self.focus.contains_focused(window, cx) {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let (w, h) = self.stage(window, cx);
        let (before, after) = self.images(cx);
        let cut = (w * self.split / 100.).round();
        let entity = cx.entity();
        let stage = div().id("work-review-curtain").relative().flex_none().w(px(w)).h(px(h)).overflow_hidden().bg(theme::inset())
            .when(!self.full, |el| el.rounded(px(6.)).border_1().border_color(theme::border())).cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.drag_to(event.position, window, cx);
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button == Some(MouseButton::Left) { this.drag_to(event.position, window, cx); }
            }))
            .child(canvas(move |bounds, window, cx| {
                if entity.read(cx).stage == Some(bounds) { return; }
                let entity = entity.clone();
                window.defer(cx, move |_, cx| entity.update(cx, |this, _| this.stage = Some(bounds)));
            }, |_, _, _, _| {}).absolute().size_full())
            .when(before.is_none() && after.is_none(), |el| el.flex().items_center().justify_center()
                .child(chrome::Spinner::new("work-review-curtain-loading", IconName::LoaderCircle, px(16.), theme::accent())))
            .children(before.map(|image| super::cover(image, w, h, 0.)))
            .children(after.map(|image| div().absolute().top_0().left(px(cut)).w(px((w - cut).max(0.))).h(px(h)).overflow_hidden()
                .child(super::cover(image, w, h, -cut))))
            .child(div().absolute().top_0().bottom_0().left(px(cut - 1.)).w(px(2.)).bg(theme::accent()))
            .child(tag(self.labels.0.clone(), false))
            .child(tag(self.labels.1.clone(), true));
        let full_label = tr(if self.full { "video_exit_fullscreen" } else { "video_fullscreen" });
        let full_button = Button::new("work-review-curtain-full").ghost().xsmall()
            .icon(if self.full { IconName::Minimize } else { IconName::Maximize })
            .tooltip(full_label.clone()).accessibility_label(full_label)
            .on_click(cx.listener(|this, _, window, cx| if this.full { this.leave_full(window, cx) } else { this.enter_full(window, cx) }));
        let title = div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(self.pairs[self.index].title.clone());
        let slider = Slider::new(&self.slider).accessibility_label(tr_shared("work_review_divider_label", &[]))
            .w_full().bg(theme::accent()).text_color(theme::text());
        let nav = self.nav(cx);
        let root = div().id("work-review-compare").track_focus(&self.focus).key_context("WorkReviewCompare").on_key_down(cx.listener(Self::on_key));
        if self.full {
            // Imagem mais baixa que a janela fica no meio da altura; mais alta, rola.
            let top = ((dialog_view(window).1 - FULL_BAR_H - h) / 2.).max(0.);
            return root.size_full().flex().flex_col()
                .child(div().flex_none().w_full().h(px(FULL_BAR_H)).px(px(10.)).flex().items_center().gap(px(12.)).text_size(px(13.))
                    .child(div().w(px(220.)).min_w_0().overflow_hidden().flex().child(title))
                    .child(div().flex_1().min_w_0().child(slider))
                    .children(nav).child(full_button))
                .child(div().id(("work-review-curtain-scroll", self.index)).flex_1().min_h_0().overflow_y_scroll().child(div().pt(px(top)).child(stage)))
                .into_any_element();
        }
        root.flex().flex_col()
            .child(div().flex().items_center().gap_2().mb(px(10.)).text_size(px(13.))
                .child(title)
                .child(full_button)
                .child(Button::new("work-review-curtain-close").outline().xsmall().label(tr("close"))
                    .on_click(|_, window, cx| window.close_dialog(cx))))
            .child(stage)
            .child(div().mt(px(8.)).child(slider))
            .children(nav.map(|nav| nav.mt(px(8.))))
            .into_any_element()
    }
}

/// Abre a cortina no par `index`; as imagens já foram pedidas por quem chama.
pub(super) fn open(pairs: Vec<Pair>, index: usize, labels: (String, String), single: bool, window: &mut Window, cx: &mut Context<Hangar>) {
    let owner = cx.entity();
    let compare = cx.new(|cx| {
        let slider = cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value(50.));
        let slide = cx.subscribe(&slider, |this: &mut Compare, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            this.split = value.start();
            cx.notify();
        });
        // As imagens chegam no `Hangar`: a cortina redesenha junto.
        let images = cx.observe(&owner, |_, _, cx| cx.notify());
        Compare { hangar: owner.downgrade(), pairs, index, labels, single, full: false, split: 50., slider, focus: cx.focus_handle(), stage: None,
            _subscriptions: vec![slide, images] }
    });
    let focus = compare.read(cx).focus.clone();
    show(compare, focus, window, cx);
}

/// O foco vem de quem chama: a cortina pode estar no meio de um `update`, que não deixa ser lida.
fn show(compare: Entity<Compare>, focus: FocusHandle, window: &mut Window, cx: &mut App) {
    let shown = compare.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let (w, h) = shown.update(cx, |compare, cx| compare.stage(window, cx));
        let top = ((dialog_view(window).1 - h - CHROME_H) / 2.).max(EDGE);
        dialog.w(px(w + CHROME_W)).margin_top(px(top)).close_button(false).child(shown.clone())
    });
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
}

#[cfg(test)]
mod tests {
    use super::{split_at, stage_size};

    #[test]
    fn stage_keeps_the_ratio_inside_the_window() {
        // Janela larga: o palco usa os 980 menos a borda do diálogo, e a altura segue 16:9.
        assert_eq!(stage_size((1600., 1200.), (1600., 900.), false), (946., 532.125));
        // Janela baixa: a altura manda e a largura encolhe na mesma proporção.
        let (w, h) = stage_size((1600., 600.), (1600., 900.), false);
        assert!((w - 625.778).abs() < 0.01 && h == 352., "{w}×{h}");
        // Tela cheia: a largura inteira da janela, sem os 980 nem respiro.
        assert_eq!(stage_size((1600., 1200.), (1600., 900.), true), (1600., 900.));
        // Janela baixa em tela cheia: a largura continua inteira e a altura passa da janela (rola).
        assert_eq!(stage_size((1524., 742.), (1600., 900.), true), (1524., 857.25));
    }

    #[test]
    fn split_follows_the_pointer_and_stays_inside() {
        assert_eq!(split_at(150., 100., 200.), 25.);
        assert_eq!(split_at(50., 100., 200.), 0.);
        assert_eq!(split_at(400., 100., 200.), 100.);
    }
}
