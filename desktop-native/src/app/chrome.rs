// Peças visuais repetidas entre compositor, lista e painel: a medida de cada uma é a do web.
use gpui_kit::{component::{ActiveTheme, Disableable, Icon, Sizable, StyledExt, button::*, input::{Input, InputState}}, prelude::FluentBuilder, *};
use gpui_kit::assets::IconName;
use crate::theme;
use crate::appearance::{self, SurfaceMaterial};
pub use crate::motion::ease_out;
use std::{cell::{Cell, RefCell}, rc::Rc, sync::OnceLock, time::{Duration, Instant}};

mod calm;

/// Batida das animações que se repetem: 15 por segundo, numa grade de tempo comum a todas. Cada batida redesenha a raiz,
/// que pinta as marcas flutuantes, então a cadência é o custo da sessão trabalhando. Relógios próprios,
/// fora de fase entre si, somariam quadros; na grade, as views que batem juntas saem num quadro só.
const PULSE_TICK: Duration = Duration::from_micros(66_667);
/// Duas por batida da grade: a de dentro cai no mesmo quadro que as marcas.
pub(crate) const SMOOTH_TICK: Duration = Duration::from_nanos(66_667_000 / 2);
/// Com a animação parada (sem foco, movimento reduzido, desenho por software ou fora da tela), de quanto em quanto ela
/// confere se pode voltar a andar.
const PULSE_PAUSED_CHECK: Duration = Duration::from_millis(500);

thread_local! {
    /// A janela tem o foco. Sem ele o relógio para: a marca fica parada no último quadro e nada acorda a janela.
    static WINDOW_ACTIVE: Cell<bool> = const { Cell::new(true) };
    /// Adaptador por software (WARP no RDP sem GPU): cada batida rasteriza a janela inteira na CPU, então o relógio para.
    static SOFTWARE_GPU: Cell<bool> = const { Cell::new(false) };
}

pub fn set_window_active(active: bool) { WINDOW_ACTIVE.set(active); }
pub fn window_active() -> bool { WINDOW_ACTIVE.get() }
pub fn set_software_gpu(software: bool) { SOFTWARE_GPU.set(software); }

/// Animação pode andar: sem movimento reduzido, com a janela em foco e com desenho por GPU.
pub fn motion_allowed(cx: &App) -> bool { !cx.reduce_motion() && WINDOW_ACTIVE.get() && !SOFTWARE_GPU.get() }

/// Números com dígitos da mesma largura: o valor que muda não empurra o vizinho.
pub(crate) fn tabular() -> FontFeatures { FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])) }

pub(super) fn input_field(label: String, input: &Entity<InputState>, saving: bool) -> Div {
    labeled_field(label.clone(), Input::new(input).disabled(saving).aria_label(label))
}

/// O rótulo em cima do campo; a miniatura da novidade `email-do-connect` passa um campo desenhado.
pub(crate) fn labeled_field(label: String, input: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(6.)).child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label)).child(input)
}

/// Resposta que chega antes disso não mostra esqueleto: o espaço fica vazio e a lista entra direto.
const SKELETON_DELAY: Duration = Duration::from_millis(150);

fn pulse_epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Ponto do ciclo de `period` no relógio comum, de 0 a 1: toda animação igual anda em fase, como as do kit que nascem juntas.
pub(super) fn pulse_phase(period: Duration) -> f32 {
    (pulse_epoch().elapsed().as_secs_f64() % period.as_secs_f64() / period.as_secs_f64()) as f32
}

/// Quanto falta para a próxima batida de `period` no relógio comum.
fn until_beat(period: Duration) -> Duration {
    period - Duration::from_nanos((pulse_epoch().elapsed().as_nanos() % period.as_nanos()) as u64)
}

/// Redesenha a view em intervalos `period`, só quando a animação pode andar e `awake` confirma visibilidade. Na grade do
/// relógio comum: as de mesmo período caem no mesmo quadro.
pub(super) fn pulse_every<V: 'static>(period: Duration, awake: fn(&V) -> bool, respect_motion: bool, cx: &mut Context<V>) {
    cx.spawn(async move |view, cx| loop {
        cx.background_executor().timer(until_beat(period)).await;
        let Ok(moving) = view.update(cx, |view, cx| {
            let allowed = if respect_motion { motion_allowed(cx) } else { WINDOW_ACTIVE.get() };
            let moving = allowed && awake(view);
            if moving { cx.notify(); }
            moving
        }) else { break };
        if !moving { cx.background_executor().timer(PULSE_PAUSED_CHECK).await; }
    }).detach();
}

/// Uma view que bate na grade: avisa a view e diz se ela anda (`None` quando a view saiu).
type Beat = Box<dyn FnMut(&mut App) -> Option<bool>>;

thread_local! {
    /// As views que batem na grade, avisadas todas numa atualização só: assim a janela desenha um quadro por batida.
    static BEATS: RefCell<Vec<Beat>> = RefCell::default();
    /// A vez do relógio único de pé (0 = nenhum). Cada relógio novo leva um número novo, e o de vez trocada sai ao acordar.
    static CLOCK: Cell<u64> = const { Cell::new(0) };
    /// O último número dado a um relógio.
    static CLOCKS: Cell<u64> = const { Cell::new(0) };
    /// O relógio de pé está na espera longa, com todas as views paradas.
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

/// Redesenha a view a cada batida da grade, a partir de `delay`, até ela sair da tela. Com movimento reduzido, com a
/// janela sem foco, com desenho por software, ou com `awake` dizendo que ela não está à vista, não redesenha.
pub(super) fn pulse<V: 'static>(delay: Duration, awake: fn(&V) -> bool, cx: &mut Context<V>) {
    cx.spawn(async move |view, cx| {
        cx.background_executor().timer(delay).await;
        // Um desenho no fim da espera mesmo com movimento reduzido: o esqueleto nasce vazio e, sem ele, ficava vazio.
        if view.update(cx, |_, cx| cx.notify()).is_err() { return; }
        cx.update(|cx| join_beats(Box::new(move |cx| view.update(cx, |view, cx| {
            let moving = motion_allowed(cx) && awake(view);
            if moving { cx.notify() }
            moving
        }).ok()), cx));
    }).detach();
}

/// Entra no relógio único, que nasce com a primeira view e para quando a última sai. Com ele na espera longa, a view
/// que entra põe um relógio novo no lugar: senão ela esperaria até meio segundo para começar a andar.
fn join_beats(beat: Beat, cx: &mut App) {
    BEATS.with(|beats| beats.borrow_mut().push(beat));
    if CLOCK.get() != 0 && !PAUSED.get() { return; }
    let me = CLOCKS.get() + 1;
    (CLOCKS.set(me), CLOCK.set(me), PAUSED.set(false));
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(until_beat(PULSE_TICK)).await;
        if CLOCK.get() != me { break; }
        let (moving, left) = cx.update(beat_all);
        if left == 0 { CLOCK.set(0); break; }
        // Todas paradas, o relógio só confere de novo de tempos em tempos: acordar à toa custa CPU.
        if !moving {
            PAUSED.set(true);
            cx.background_executor().timer(PULSE_PAUSED_CHECK).await;
            if CLOCK.get() != me { break; }
            PAUSED.set(false);
        }
    }).detach();
}

/// Uma batida: avisa todas as views juntas e tira as que saíram. Diz se alguma anda e quantas ficaram.
fn beat_all(cx: &mut App) -> (bool, usize) {
    // Fora do empréstimo: avisar uma view pode desenhar outra que entra no relógio agora.
    let mut beats = BEATS.with(|beats| std::mem::take(&mut *beats.borrow_mut()));
    let mut moving = false;
    beats.retain_mut(|beat| beat(cx).inspect(|on| moving |= on).is_some());
    BEATS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let joined = std::mem::replace(&mut *cell, beats);
        cell.extend(joined);
        (moving, cell.len())
    })
}

/// Ciclo do balanço da antena do robô e a abertura dele para cada lado.
const ANTENNA_SWING: Duration = Duration::from_millis(1200);
const ANTENNA_DEGREES: f32 = 15.;

/// Ângulo da antena, em graus, no ponto `phase` (0 a 1) do ciclo: vai a um lado, volta e vai ao outro.
fn antenna_angle(phase: f32) -> f32 { ANTENNA_DEGREES * (phase * std::f32::consts::TAU).sin() }

/// O robô dos agentes rodando, com a antena balançando; com movimento reduzido ou sem foco ela fica em pé, como o
/// ícone do kit.
#[derive(IntoElement)]
pub struct BotMark { key: ElementId, size: f32, color: Hsla }

impl BotMark {
    pub fn new(key: impl Into<ElementId>, size: f32, color: Hsla) -> Self { Self { key: key.into(), size, color } }
}

struct BotMarkView { size: f32, color: Hsla }

impl Render for BotMarkView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let swinging = motion_allowed(cx);
        let angle = if swinging { antenna_angle(pulse_phase(ANTENNA_SWING)) } else { 0. };
        bot_glyph(self.size, self.color, angle)
    }
}

impl RenderOnce for BotMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, color) = (self.size, self.color);
        let view = keyed_view(self.key, window, cx, |cx| { pulse(Duration::ZERO, |_: &BotMarkView| true, cx); BotMarkView { size, color } });
        view.update(cx, |view, cx| {
            if view.size != size || view.color != color { (view.size, view.color) = (size, color); cx.notify(); }
        });
        view.cached(StyleRefinement::default().size(px(size)))
    }
}

/// Barra de etapa rodando que pulsa numa view própria: a batida redesenha só ela, não a área ou a raiz que a contém.
#[derive(IntoElement)]
pub struct PulseBar { key: ElementId, color: Hsla }

impl PulseBar {
    pub fn new(key: impl Into<ElementId>, color: Hsla) -> Self { Self { key: key.into(), color } }
}

const PULSE_BAR: Duration = Duration::from_millis(1400);

struct PulseBarView { color: Hsla }

impl Render for PulseBarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wave = if motion_allowed(cx) { 0.5 - 0.5 * (pulse_phase(PULSE_BAR) * std::f32::consts::TAU).cos() } else { 1. };
        div().w_full().h(px(6.)).rounded(px(3.)).bg(self.color).opacity(0.35 + 0.65 * wave)
    }
}

impl RenderOnce for PulseBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color;
        let view = keyed_view(self.key, window, cx, |cx| { pulse(Duration::ZERO, |_: &PulseBarView| true, cx); PulseBarView { color } });
        view.update(cx, |view, cx| if view.color != color { view.color = color; cx.notify(); });
        view.cached(StyleRefinement::default().w_full().h(px(6.)))
    }
}

/// A view da animação, guardada pela chave enquanto for desenhada em quadros seguidos. Sem o `use_keyed_state`, que
/// avisaria a view de fora a cada batida: aqui só a view pequena é marcada para redesenhar.
pub(super) fn keyed_view<V: 'static>(key: ElementId, window: &mut Window, cx: &mut App, init: impl FnOnce(&mut Context<V>) -> V) -> Entity<V> {
    window.with_global_id(key, |id, window| window.with_element_state(id, |previous: Option<Entity<V>>, _| {
        let view = previous.unwrap_or_else(|| cx.new(init));
        (view.clone(), view)
    }))
}

/// O `Spinner` do kit (mesmo ícone, giro de 0,8 s com `ease_in_out`) no relógio comum, numa view própria
/// guardada entre quadros. Parado com movimento reduzido, como o do kit.
#[derive(IntoElement)]
pub struct Spinner { key: ElementId, icon: IconName, size: Pixels, color: Hsla }

impl Spinner {
    pub fn new(key: impl Into<ElementId>, icon: IconName, size: Pixels, color: Hsla) -> Self {
        Self { key: key.into(), icon, size, color }
    }
}

struct SpinnerView { icon: IconName, size: Pixels, color: Hsla }

impl Render for SpinnerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let turn = if cx.reduce_motion() { 0. } else { ease_in_out(pulse_phase(Duration::from_millis(800))) };
        div().child(Icon::new(self.icon.clone()).with_size(self.size).text_color(self.color).transform(Transformation::rotate(percentage(turn))))
    }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (icon, size, color) = (self.icon, self.size, self.color);
        let view = keyed_view(self.key, window, cx, |cx| { pulse(Duration::ZERO, |_| true, cx); SpinnerView { icon: icon.clone(), size, color } });
        view.update(cx, |view, cx| {
            if view.icon != icon || view.size != size || view.color != color { (view.icon, view.size, view.color) = (icon, size, color); cx.notify(); }
        });
        view.cached(StyleRefinement::default().size(size))
    }
}

/// O `Skeleton` do kit (mesma cor) com o `zeron-pulse` do kit de movimento (2,4 s, em onda), no relógio comum,
/// numa view própria que só aparece depois de `SKELETON_DELAY`; até lá ocupa o mesmo espaço, vazio. Em lista, cada
/// linha anda um pouco atrás da de cima.
#[derive(IntoElement)]
pub struct Skeleton { key: ElementId, style: StyleRefinement, secondary: bool, lag: f32 }

impl Skeleton {
    pub fn new(key: impl Into<ElementId>) -> Self { Self { key: key.into(), style: StyleRefinement::default(), secondary: false, lag: 0. } }
    pub fn secondary(mut self) -> Self { self.secondary = true; self }
    /// A linha `row` de uma lista de esqueletos: a onda desce por elas.
    pub fn row(mut self, row: usize) -> Self { self.lag = row as f32 * 0.08; self }
}

impl Styled for Skeleton {
    fn style(&mut self) -> &mut StyleRefinement { &mut self.style }
}

struct SkeletonView { style: StyleRefinement, secondary: bool, born: Instant, lag: f32 }

impl Render for SkeletonView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = div().w_full().h_4().refine_style(&self.style);
        if self.born.elapsed() < SKELETON_DELAY { return base; }
        let color = if self.secondary { cx.theme().skeleton.opacity(0.5) } else { cx.theme().skeleton };
        let wave = if cx.reduce_motion() { 0. } else { crate::motion::pulse_wave((pulse_phase(crate::motion::PULSE) - self.lag).rem_euclid(1.)) };
        base.bg(color).opacity(1.0 - wave * 0.5)
    }
}

impl RenderOnce for Skeleton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (style, secondary, lag) = (self.style, self.secondary, self.lag);
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(SKELETON_DELAY, |_| true, cx);
            SkeletonView { style: style.clone(), secondary, born: Instant::now(), lag }
        });
        view.update(cx, |view, cx| {
            if view.style != style || view.secondary != secondary { (view.style, view.secondary) = (style.clone(), secondary); cx.notify(); }
        });
        view.cached(style)
    }
}

/// Ícone que respira (o `breathe` do botão Atividade do web: opacidade 0,55 → 1 e escala 0,92 → 1,05 em 1,5 s), no
/// relógio comum, numa view própria; inteiro e parado com movimento reduzido.
#[derive(IntoElement)]
pub struct Breathing { key: ElementId, icon: IconName, size: Pixels, color: Hsla }

impl Breathing {
    pub fn new(key: impl Into<ElementId>, icon: IconName, size: Pixels, color: Hsla) -> Self { Self { key: key.into(), icon, size, color } }
}

struct BreathingView { icon: IconName, size: Pixels, color: Hsla }

impl Render for BreathingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let k = if cx.reduce_motion() { 1. } else {
            let p = pulse_phase(Duration::from_millis(1500));
            ease_in_out(if p < 0.5 { 2. * p } else { 2. - 2. * p })
        };
        let (opacity, scale) = (0.55 + 0.45 * k, 0.92 + 0.13 * k);
        // A escala muda o tamanho do ícone, não um `transform`: o da GPUI corta o desenho de ícone que não é quadrado cheio.
        div().size(self.size).flex().items_center().justify_center()
            .child(Icon::new(self.icon.clone()).size(self.size * scale).text_color(self.color.opacity(opacity)))
    }
}

impl RenderOnce for Breathing {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (icon, size, color) = (self.icon, self.size, self.color);
        let view = keyed_view(self.key, window, cx, |cx| { pulse(Duration::ZERO, |_| true, cx); BreathingView { icon: icon.clone(), size, color } });
        view.update(cx, |view, cx| {
            if view.icon != icon || view.size != size || view.color != color { (view.icon, view.size, view.color) = (icon, size, color); cx.notify(); }
        });
        // Sem encolher: dentro do botão a caixa guardada perdia largura e o ícone saía cortado à direita.
        view.cached(StyleRefinement::default().size(size).flex_shrink_0())
    }
}

// A marca "trabalhando" do web (HangarWorking.svelte), no quadro de 24: raio, abertura e atraso de entrada e de giro de cada arco.
const MARK_ARCS: [(f32, f32, f32, f32); 3] = [(9.1, 30., 0., 0.), (6.35, 18., 0.09, 0.48), (3.6, 6., 0.18, 0.96)];
const MARK_STROKE: f32 = 1.55;
const MARK_DRAW: f32 = 0.72;
const MARK_LOOP: f32 = 0.9;
const MARK_CYCLE: f32 = 3.2;

/// Um quadro da marca: escala do conjunto e, por arco, quanto do traço está desenhado e o giro total em graus.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MarkFrame { scale: f32, arcs: [(f32, f32); 3] }

/// `t` em segundos desde que a marca apareceu; `None` é a marca completa e parada (movimento reduzido).
fn mark_frame(t: Option<f32>) -> MarkFrame {
    let Some(t) = t else { return MarkFrame { scale: 1., arcs: [(1., 0.); 3] } };
    let cycle = |start: f32| (t >= start).then(|| (t - start) % MARK_CYCLE / MARK_CYCLE);
    // Trecho de `from` a `to` do ciclo, com a curva aplicada em cada trecho, como o keyframe do CSS.
    let span = |c: f32, from: f32, to: f32| ease_out(((c - from) / (to - from)).clamp(0., 1.));
    let whole = cycle(MARK_LOOP);
    let scale = whole.map_or(1., |c| match c {
        c if c < 0.63 => 1.,
        c if c < 0.78 => 1. - 0.56 * span(c, 0.63, 0.78),
        c if c < 0.90 => 0.44 + 0.62 * span(c, 0.78, 0.90),
        c => 1.06 - 0.06 * span(c, 0.90, 1.),
    });
    let mut arcs = [(0., 0.); 3];
    for (k, &(_, _, enter, phase)) in MARK_ARCS.iter().enumerate() {
        let drawn = if t < enter { 0. } else { ease_out(((t - enter) / MARK_DRAW).min(1.)) };
        let turn = cycle(MARK_LOOP + phase).map_or(0., |p| if p < 0.33 { 360. * span(p, 0., 0.33) } else { 0. });
        let spiral = whole.map_or(0., |c| if c < 0.63 { 0. } else { 360. * (k + 1) as f32 * span(c, 0.63, 1.) });
        arcs[k] = (drawn, turn + spiral);
    }
    MarkFrame { scale, arcs }
}

fn paint_mark(bounds: Bounds<Pixels>, frame: MarkFrame, color: Hsla, window: &mut Window) {
    let unit = f32::from(bounds.size.width) / 24.;
    let center = bounds.center();
    let width = MARK_STROKE * unit * frame.scale;
    // Os três arcos num path só, com as pontas redondas do próprio traço (o `stroke-linecap="round"` do web): um lote de
    // path por quadro. Cada lote rasteriza numa textura do tamanho da janela.
    let options = StrokeOptions { line_width: width, line_cap: LineCap::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    let mut any = false;
    for (&(radius, gap, _, _), &(drawn, turn)) in MARK_ARCS.iter().zip(&frame.arcs) {
        if drawn <= 0. { continue; }
        let radius = radius * unit * frame.scale;
        let start = 180. - gap + turn;
        let sweep = (180. + 2. * gap) * drawn;
        let at = |deg: f32| {
            let rad = deg.to_radians();
            point(center.x + px(radius * rad.cos()), center.y + px(radius * rad.sin()))
        };
        let steps = (sweep / 6.).ceil().max(2.) as usize;
        path.move_to(at(start));
        for step in 1..=steps { path.line_to(at(start + sweep * step as f32 / steps as f32)); }
        any = true;
    }
    if any && let Ok(path) = path.build() { window.paint_path(path, color); }
}

/// A marca animada "trabalhando" (três arcos: entrada que se desenha, onda de giro e respiro), no relógio comum,
/// numa view própria guardada entre quadros. Fora da área visível (barra rolada, aba fora da faixa) para de
/// pedir quadro; com movimento reduzido fica completa e parada.
#[derive(IntoElement)]
pub struct WorkingMark { key: ElementId, size: f32, color: Hsla }

impl WorkingMark {
    pub fn new(key: impl Into<ElementId>, size: f32, color: Hsla) -> Self { Self { key: key.into(), size, color } }
}

struct WorkingMarkView { size: f32, color: Hsla, born: Instant, visible: Rc<Cell<bool>> }

impl Render for WorkingMarkView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = mark_frame((!cx.reduce_motion()).then(|| self.born.elapsed().as_secs_f32()));
        let (color, visible) = (self.color, self.visible.clone());
        div().size(px(self.size)).flex_shrink_0().child(canvas(
            move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
            move |bounds, _, window, _| paint_mark(bounds, frame, color, window),
        ).size_full())
    }
}

impl RenderOnce for WorkingMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, color) = (self.size, self.color);
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &WorkingMarkView| view.visible.get(), cx);
            WorkingMarkView { size, color, born: Instant::now(), visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| {
            if view.size != size || view.color != color { (view.size, view.color) = (size, color); cx.notify(); }
        });
        view.cached(StyleRefinement::default().size(px(size)))
    }
}

/// Volta do anel do passo de agora do Computer Use.
const SPIN_RING: Duration = Duration::from_millis(900);

/// O anel com um quarto aceso, na volta `turn` (0 a 1).
pub(crate) fn spin_ring(size: f32, color: Hsla, turn: f32) -> Div {
    div().size(px(size)).flex_shrink_0().child(canvas(|_, _, _| {}, move |bounds, _, window, _|
        paint_ring_on(bounds, size, 2., color.alpha(0.28), &[(turn, 0.25, color)], window)).size_full())
}

/// O `spin_ring` girando no relógio comum numa view própria, como a `WorkingMark`; parado com movimento reduzido.
#[derive(IntoElement)]
pub struct SpinRing { key: ElementId, size: f32, color: Hsla }

impl SpinRing {
    pub fn new(key: impl Into<ElementId>, size: f32, color: Hsla) -> Self { Self { key: key.into(), size, color } }
}

struct SpinRingView { size: f32, color: Hsla, visible: Rc<Cell<bool>> }

impl Render for SpinRingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let turn = if cx.reduce_motion() { 0. } else { pulse_phase(SPIN_RING) };
        let visible = self.visible.clone();
        spin_ring(self.size, self.color, turn).relative()
            .child(canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)), |_, _, _, _| {})
                .absolute().inset_0())
    }
}

impl RenderOnce for SpinRing {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, color) = (self.size, self.color);
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &SpinRingView| view.visible.get(), cx);
            SpinRingView { size, color, visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| {
            if view.size != size || view.color != color { (view.size, view.color) = (size, color); cx.notify(); }
        });
        view.cached(StyleRefinement::default().size(px(size)))
    }
}

/// Segundos desde `since` ("6s", "1m 5s", "1h 2m"), numa view própria com chave que se redesenha só na virada de cada
/// segundo, como a `WorkingMark`: a área em volta não acorda.
#[derive(IntoElement)]
pub struct Elapsed { key: ElementId, since: Instant, suffix: Option<SharedString>, look: ElapsedLook }

/// Como o tempo aparece: os segundos curtos da linha de trabalho ou o "há 5 min" da conversa nova, com a medida dele.
#[derive(Clone, Copy, PartialEq)]
pub enum ElapsedLook {
    Plain,
    /// "há 12 s" no tamanho e na cor dados.
    Ago { size: f32, color: Hsla, weight: FontWeight },
    /// "· há 12 s" da linha ao vivo; os primeiros `done` bytes do que vem depois são o que já foi feito, o resto os tokens.
    Work { size: f32, done: usize },
    /// Os segundos curtos encostados à direita do lugar.
    End { size: f32, color: Hsla },
    /// "1:04" encostado à direita, com dígitos da mesma largura.
    Clock { size: f32, color: Hsla },
}

impl Elapsed {
    pub fn new(key: impl Into<ElementId>, since: Instant) -> Self { Self { key: key.into(), since, suffix: None, look: ElapsedLook::Plain } }
    /// Texto depois dos segundos, separado por " · ".
    pub fn suffix(mut self, suffix: Option<SharedString>) -> Self { self.suffix = suffix; self }
    pub fn look(mut self, look: ElapsedLook) -> Self { self.look = look; self }
}

/// O que já foi feito e, mais apagados, os tokens: faltando lugar, corta sem passar do fim da linha.
pub fn work_details(done: &str, tokens: &str) -> Div {
    div().min_w_0().overflow_hidden().flex().items_center().gap(px(12.)).whitespace_nowrap().text_size(px(12.5))
        .when(!done.is_empty(), |el| el.child(div().flex_none().text_color(theme::muted()).child(done.to_owned())))
        .when(!tokens.is_empty(), |el| el.child(div().min_w_0().truncate().text_color(theme::faint()).child(tokens.to_owned())))
}

struct ElapsedView { since: Instant, suffix: Option<SharedString>, look: ElapsedLook }

impl Render for ElapsedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let ElapsedLook::Ago { size, color, weight } = self.look {
            let text = crate::i18n::tr("beta_ago").replace("{time}", &format_ago(self.since.elapsed()));
            return div().size_full().min_w_0().flex().items_center().gap(px(10.)).whitespace_nowrap()
                .child(div().flex_none().text_size(px(size)).text_color(color).font_weight(weight)
                    .child(text));
        }
        if let ElapsedLook::Work { size, done } = self.look {
            let text = crate::i18n::tr("beta_ago").replace("{time}", &format_ago(self.since.elapsed()));
            let (done, tokens) = self.suffix.as_deref().unwrap_or_default().split_at(done);
            return div().size_full().min_w_0().flex().items_center().gap(px(10.)).whitespace_nowrap()
                .child(div().flex_none().text_size(px(size)).text_color(theme::muted()).font_weight(FontWeight::MEDIUM).child(format!("· {text}")))
                .child(work_details(done, tokens));
        }
        if let ElapsedLook::Clock { size, color } = self.look {
            return div().size_full().flex().items_center().justify_end().whitespace_nowrap().font_features(tabular()).text_size(px(size)).text_color(color)
                .child(crate::audio::clock(self.since.elapsed().as_secs_f64()));
        }
        let elapsed = format_elapsed(self.since.elapsed());
        if let ElapsedLook::End { size, color } = self.look {
            return div().size_full().flex().items_center().justify_end().whitespace_nowrap().text_size(px(size)).text_color(color).child(elapsed);
        }
        div().size_full().min_w_0().flex().items_center().pt(px(1.)).text_size(px(11.)).text_color(theme::faint())
            .child(div().min_w_0().truncate().child(match &self.suffix { Some(suffix) => format!("{elapsed} · {suffix}"), None => elapsed }))
    }
}

impl RenderOnce for Elapsed {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (since, suffix, look) = (self.since, self.suffix, self.look);
        let view = keyed_view(self.key, window, cx, |cx| {
            cx.spawn(async move |view, cx| loop {
                let Ok(since) = view.read_with(cx, |view: &ElapsedView, _| view.since) else { break };
                let into = Duration::from_nanos((since.elapsed().as_nanos() % 1_000_000_000) as u64);
                // Vira o segundo na batida seguinte da grade comum: com a marca animando, sai no mesmo quadro que ela.
                let turn = Duration::from_secs(1) - into;
                let off = (pulse_epoch().elapsed() + turn).as_nanos() % PULSE_TICK.as_nanos();
                let turn = turn + Duration::from_nanos(((PULSE_TICK.as_nanos() - off) % PULSE_TICK.as_nanos()) as u64);
                cx.background_executor().timer(turn).await;
                // Sem foco o segundo não vira: ninguém olha, e cada virada redesenha a raiz.
                if view.update(cx, |_, cx| if WINDOW_ACTIVE.get() { cx.notify() }).is_err() { break; }
            }).detach();
            ElapsedView { since, suffix: suffix.clone(), look }
        });
        // O começo vem de um horário de parede convertido a cada desenho e varia em microssegundos: só um salto conta.
        view.update(cx, |view, cx| {
            if view.suffix != suffix || view.look != look { (view.suffix, view.look) = (suffix, look); cx.notify(); }
            if since.saturating_duration_since(view.since).max(view.since.saturating_duration_since(since)) > Duration::from_millis(500) {
                view.since = since;
                cx.notify();
            }
        });
        view.cached(StyleRefinement::default().size_full())
    }
}

/// Aparência do brilho que percorre um rótulo ao vivo (`Shimmer`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShimmerStyle {
    pub size: f32,
    pub weight: FontWeight,
    /// Cor da faixa que passa; sem ela, a do texto.
    pub lit: Option<Hsla>,
}

impl Default for ShimmerStyle {
    fn default() -> Self { Self { size: 14., weight: FontWeight::NORMAL, lit: None } }
}

/// Texto apagado com uma faixa clara passando (o brilho do título do grupo que roda, como no Zeron), numa view própria no relógio comum; fora da área visível para de pedir
/// quadro, e com movimento reduzido fica parado.
#[derive(IntoElement)]
pub struct Shimmer { key: ElementId, text: SharedString, style: ShimmerStyle }

impl Shimmer {
    pub fn new(key: impl Into<ElementId>, text: SharedString) -> Self {
        Self { key: key.into(), text, style: ShimmerStyle::default() }
    }

    pub fn with_style(mut self, style: ShimmerStyle) -> Self {
        self.style = style;
        self
    }
}

/// Rótulo animado no relógio comum: pede quadro só enquanto aparece na área visível, e o texto trocado o redesenha.
struct LiveLabel { text: SharedString, style: ShimmerStyle, born: Instant, visible: Rc<Cell<bool>> }

fn live_label(key: ElementId, text: SharedString, style: ShimmerStyle, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let view = keyed_view(key, window, cx, |cx| {
        pulse(Duration::ZERO, |view: &LiveLabel| view.visible.get(), cx);
        LiveLabel { text: text.clone(), style, born: Instant::now(), visible: Rc::new(Cell::new(true)) }
    });
    view.update(cx, |view, cx| if view.text != text || view.style != style { view.text = text; view.style = style; cx.notify(); });
    view.cached(StyleRefinement::default().size_full())
}

/// Cor por letra, de `base` a `lit`: `amount` recebe a posição estimada da letra no texto (0 a 1), sem medir glifo.
pub(super) fn lit_letters(text: &str, base: Hsla, lit: Hsla, amount: impl Fn(f32) -> f32) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let chars = text.chars().count().max(1) as f32;
    text.char_indices().enumerate().filter_map(|(n, (at, ch))| {
        let amount = amount((n as f32 + 0.5) / chars);
        (amount > 0.).then(|| (at..at + ch.len_utf8(), HighlightStyle { color: Some(base.blend(lit.alpha(amount))), ..Default::default() }))
    }).collect()
}

impl Render for LiveLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = theme::muted();
        let lit = self.style.lit.unwrap_or_else(theme::text);
        let highlights = if cx.reduce_motion() { Vec::new() } else {
            let phase = (self.born.elapsed().as_secs_f32() / crate::motion::TOOL_SHIMMER.as_secs_f32()).fract();
            lit_letters(&self.text, base, lit, |x| crate::motion::shimmer_amount(x, phase))
        };
        let visible = self.visible.clone();
        div().size_full().min_w_0().flex().items_center().text_size(px(self.style.size)).font_weight(self.style.weight).text_color(base)
            .child(div().min_w_0().truncate().child(StyledText::new(self.text.clone()).with_highlights(highlights)))
            .child(canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)), |_, _, _, _| {})
                .absolute().inset_0())
    }
}

impl RenderOnce for Shimmer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement { live_label(self.key, self.text, self.style, window, cx) }
}

/// Período da animação "Pulso + Halo" do cérebro na cápsula ao vivo.
const BRAIN_PULSE_PERIOD: f32 = 1.85;

/// Badge do cérebro (`IconName::Brain`) em alto contraste: parado quando concluído, ou recebe o slot animado
/// (`Floating::BrainPulse`) enquanto o turno pensa ao vivo.
pub fn brain_badge(size_px: f32, icon_size: f32, live: Option<AnyElement>) -> Div {
    let base = div().flex_none().size(px(size_px)).rounded(px(7.)).flex().items_center().justify_center();
    match live {
        Some(slot) => base.child(slot),
        // Parado acompanha a superfície do tema (sem tingir de azul no Neutro); ao vivo o pulso ganha a cor de destaque.
        None if theme::before_themes() => base.bg(theme::accent().alpha(0.16)).border_1().border_color(theme::accent().alpha(0.24))
            .child(small_icon(IconName::Brain, icon_size, theme::accent_text())),
        None => base.child(small_icon(IconName::Brain, icon_size, theme::faint())),
    }
}

/// Cérebro animado ("Pulso + Halo"): anel suave expandindo ao redor do badge enquanto o fundo e o `IconName::Brain`
/// respiram em brilho. Só pede quadros enquanto visível na tela; com movimento reduzido fica parado em alto contraste.
#[derive(IntoElement)]
pub struct BrainPulse { key: ElementId, icon_size: f32 }

impl BrainPulse {
    pub fn new(key: impl Into<ElementId>, icon_size: f32) -> Self { Self { key: key.into(), icon_size } }
}

struct BrainPulseView { icon_size: f32, born: Instant, visible: Rc<Cell<bool>> }

impl Render for BrainPulseView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (visible, icon_size, born) = (self.visible.clone(), self.icon_size, self.born);
        canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
            move |bounds, _, window, cx| {
                let accent = theme::accent();
                let accent_ink = theme::accent_text();
                let reduced = cx.reduce_motion();
                let (bg_alpha, border_alpha, ink) = if reduced {
                    (0.16, 0.24, accent_ink)
                } else {
                    let phase = (born.elapsed().as_secs_f32() / BRAIN_PULSE_PERIOD).fract();
                    let wave = crate::motion::pulse_wave(phase);
                    if phase < 0.72 {
                        let t = crate::motion::ease_out(phase / 0.72);
                        let expand = -0.5 + 3.2 * t;
                        let ring = Bounds {
                            origin: point(bounds.origin.x - px(expand), bounds.origin.y - px(expand)),
                            size: size(bounds.size.width + px(expand * 2.), bounds.size.height + px(expand * 2.)),
                        };
                        window.paint_quad(outline(ring, accent_ink.alpha(0.55 * (1. - t)), BorderStyle::Solid)
                            .border_widths(px(1.5)).corner_radii(px(7. + expand.max(0.))));
                    }
                    let ink = accent_ink.blend(theme::text().alpha(0.55 * wave));
                    (0.14 + 0.12 * wave, 0.24 + 0.14 * wave, ink)
                };
                window.paint_quad(fill(bounds, accent.alpha(bg_alpha)).corner_radii(px(7.)));
                window.paint_quad(outline(bounds, accent.alpha(border_alpha), BorderStyle::Solid)
                    .border_widths(px(1.)).corner_radii(px(7.)));
                let center = bounds.center();
                let half = px(icon_size / 2.);
                let icon_bounds = Bounds { origin: point(center.x - half, center.y - half), size: size(px(icon_size), px(icon_size)) };
                let _ = window.paint_svg(icon_bounds, IconName::Brain.path(), None, TransformationMatrix::unit(), ink, cx);
            }).size_full()
    }
}

impl RenderOnce for BrainPulse {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon_size = self.icon_size;
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &BrainPulseView| view.visible.get(), cx);
            BrainPulseView { icon_size, born: Instant::now(), visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| if (view.icon_size - icon_size).abs() > 0.01 { view.icon_size = icon_size; cx.notify(); });
        view.cached(StyleRefinement::default().size_full())
    }
}

pub fn format_elapsed(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

/// Tempo da conversa nova ("12 s", "5 min", "1 h 5 min"): o minuto basta depois do primeiro.
pub fn format_ago(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ if secs % 3600 / 60 == 0 => format!("{} h", secs / 3600),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

/// Botão só com ícone (`.btn.icon` do mock): 28×28, raio 6, ícone 16.
pub fn icon_button(id: impl Into<ElementId>, icon: IconName, tip: String, cx: &App) -> Button {
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
        .hover(theme::hover()).active(theme::hover()))
        .icon(Icon::new(icon).size(px(16.))).tooltip(tip.clone()).accessibility_label(tip)
        .w(px(28.)).h(px(28.)).rounded(px(6.))
}

/// Pílula de seletor do compositor: 26 de altura; respeita `composer_pills: "ghost"` (sem caixa/borda em repouso,
/// mantendo o hover) e, fora dele, usa destaque suave na caixa solta e contorno a 3:1 nos temas novos.
pub fn pill_button(id: impl Into<ElementId>, cx: &App) -> Button {
    let ghost = appearance::get().composer_pills == appearance::ComposerPills::Ghost;
    let fill = if !ghost && theme::is_floating() { theme::accent_dim() } else { transparent_black() };
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(fill).foreground(theme::text())
        .hover(theme::hover()).active(theme::hover()))
        .bg(fill).h(px(26.)).px(px(8.)).rounded(px(6.)).text_size(px(12.5))
        .when(!ghost && !theme::legacy(), |el| el.border_1().border_color(theme::control_border()))
}

/// Tecla de atalho mostrada ao lado de uma ação.
pub fn kbd(keys: impl Into<SharedString>) -> Div {
    div().flex_shrink_0().px(px(4.)).rounded(px(4.)).border_1().border_color(theme::border_strong())
        .font_family(theme::MONO).text_size(px(11.)).text_color(theme::faint()).child(keys.into())
}

/// Selo quadrado do provider na cor da marca, com os mesmos traçados do `ProviderGlyph` do web;
/// Pi e omp não têm marca vetorial e ficam no glifo tipográfico (π, Ω), como lá.
pub fn provider_glyph(provider: &str, size: f32) -> Div {
    let (color, glyph) = theme::provider(provider);
    let seal = div().size(px(size)).flex_shrink_0().rounded(px(4.)).bg(color.opacity(0.2)).flex().items_center().justify_center()
        .text_color(color);
    match provider_logo(provider, size * 0.72, color) {
        Some(logo) => seal.child(logo),
        None => seal.text_size(px(10.)).font_weight(FontWeight::BOLD).child(glyph),
    }
}

/// Logo vetorial do provider; `None` para quem não tem marca.
pub fn provider_logo(provider: &str, size: f32, color: Hsla) -> Option<Svg> {
    let path = match provider {
        "claude" => "providers/claude.svg", "codex" => "providers/codex.svg", "kimi" => "providers/kimi.svg",
        "pi" => "providers/pi.svg", "omp" => "providers/omp.svg", "antigravity" => "providers/antigravity.svg",
        "opencode" => "providers/opencode.svg",
        _ => return None,
    };
    Some(svg().path(path).size(px(size)).flex_shrink_0().text_color(color))
}

/// O logo do agente na cor dele; sem agente conhecido, a marca do Hangar.
pub fn agent_mark(glyph: &str, size: f32) -> Svg {
    let color = if glyph == "codex" { theme::text() } else { theme::provider(glyph).0 };
    // O Assistente não é um agente: a marca do Hangar no destaque (a viva é a `assistant::mark`).
    provider_logo(glyph, size, color).unwrap_or_else(|| hangar_mark(size, if glyph == "assistant" { theme::accent() } else { theme::muted() }))
}

/// O que o avatar da sessão mostra: o agente dentro do círculo e o estado no anel, como o `SessionAvatar` do app.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarLook { glyph: SharedString, state: AvatarState, limited: bool, ring: Option<Hsla>, helper: Option<Helper>, calm: Option<calm::Calm> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarState { Working, Waiting, Ready, Other }

/// Quem trabalha pela sessão, no selo da marca: o robô para os subagentes do próprio agente e para filha do Claude; o logo
/// do agente para as outras filhas do Hangar (`activeChildrenByParent` no core).
#[derive(Clone, Debug, PartialEq)]
pub enum Helper { Bot, Agent(SharedString) }

impl Helper {
    pub fn of(glyph: &str) -> Self {
        if glyph != "claude" && super::create::PROVIDERS.contains(&glyph) { Self::Agent(glyph.to_owned().into()) } else { Self::Bot }
    }

    /// O selo é um só: agentes diferentes juntos ficam no robô.
    pub fn together(all: impl IntoIterator<Item = Self>) -> Option<Self> {
        all.into_iter().reduce(|kept, next| if kept == next { kept } else { Self::Bot })
    }
}

impl AvatarLook {
    pub fn new(provider: &str, engine: Option<&str>, state_name: &str, limited: bool) -> Self {
        // Motor GPT pelo Claude Code roda o modelo da OpenAI: o logo é o dele.
        let gpt = engine.is_some_and(|e| { let e = e.to_ascii_lowercase(); ["gpt", "openai", "codex"].iter().any(|k| e.contains(k)) });
        let glyph = if provider == "claude" && gpt { "codex" } else { provider };
        let state = match state_name { "working" => AvatarState::Working, "awaiting_input" => AvatarState::Waiting, "idle" => AvatarState::Ready, _ => AvatarState::Other };
        // Sessão morta fica com o anel vermelho: sem ele pareceria só parada.
        let ring = (state_name == "dead").then(theme::danger);
        Self { glyph: glyph.to_owned().into(), state, limited, ring, helper: None, calm: None }
    }

    /// Alguém trabalhando por ela: o selo diz quem e, com a sessão quieta, um anel tracejado gira em volta.
    pub fn helper(mut self, helper: Option<Helper>) -> Self { self.helper = helper; self }

    /// Anel numa cor própria, para um estado que o app não tem (envio recusado, problema da sessão).
    pub fn ring(mut self, color: Hsla) -> Self { self.ring = Some(color); self }

    pub fn working(&self) -> bool { self.state == AvatarState::Working }
    /// Tem o que animar: o trabalho da sessão, o robô ou o anel de quem trabalha por ela.
    pub fn animated(&self) -> bool {
        // No limite a ampulheta cobre o robô.
        self.spins() || self.orbits() || self.helper == Some(Helper::Bot) && !(self.limited && self.state == AvatarState::Ready)
    }
    /// O anel segue sendo da sessão: trabalhando fica o giro do trabalho, esperando e no limite ficam no laranja. Sem estado
    /// (mostrado no fim da linha) não se sabe se ela trabalha, e fica sem ele.
    fn orbits(&self) -> bool { self.helper.is_some() && self.ring.is_none() && self.state == AvatarState::Ready && !self.limited }
    pub fn glyph(&self) -> &str { &self.glyph }
}

const AVATAR_PULSE: Duration = Duration::from_millis(1600);
const AVATAR_TURN: Duration = Duration::from_millis(1400);
/// Volta do anel tracejado dos subagentes: devagar, para não parecer o trabalho da sessão.
const SUBAGENT_ORBIT: Duration = Duration::from_millis(7000);
const ORBIT_DASHES: usize = 10;

/// Os traços do anel de quem trabalha pela sessão, com a volta em `turn` (0 a 1).
fn orbit_dashes(turn: f32) -> [(f32, f32, Hsla); ORBIT_DASHES] {
    std::array::from_fn(|i| (turn + i as f32 / ORBIT_DASHES as f32, 0.55 / ORBIT_DASHES as f32, theme::accent()))
}

/// O avatar parado, ou num quadro da animação (`motion` = respiro 0..1 e giro em graus). Trabalhando sem `motion` é o
/// movimento reduzido: anel no destaque, brilho fixo e a bolinha no alto.
pub fn session_avatar(look: &AvatarLook, side: f32, motion: Option<(f32, f32)>) -> Div {
    if let Some(calm) = look.calm { return calm::avatar(look, calm, side, motion); }
    let accent = theme::accent();
    let working = look.working();
    let ready = look.state == AvatarState::Ready;
    let limited_badge = ready && look.limited;
    let orbit = look.orbits();
    let (orbit_turn, antenna) = match motion {
        Some(_) => (pulse_phase(SUBAGENT_ORBIT), antenna_angle(pulse_phase(ANTENNA_SWING))),
        None => (0., 0.),
    };
    let ring = if let Some(color) = look.ring { color }
        else if look.state == AvatarState::Waiting || (ready && look.limited) { theme::warning() }
        else if working && motion.is_none() { accent } else { theme::muted().opacity(0.4) };
    let logo = side * 20. / 36.;
    let glyph = look.glyph.as_ref();
    let inner = agent_mark(glyph, logo);
    let badge = (side * 14. / 36.).max(8.);
    div().relative().size(px(side)).flex_shrink_0().flex().items_center().justify_center()
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let center = bounds.center();
            let circle = |diameter: f32| Bounds::centered_at(center, size(px(diameter), px(diameter)));
            if working {
                let (glow, scale) = motion.map_or((0.2, 1.), |(p, _)| (0.12 + p * 0.2, 0.9 + p * 0.18));
                let d = (side - 6.) * scale;
                // O halo largo faz as vezes do `boxShadow` de 10 px do app.
                window.paint_quad(fill(circle(d + 8.), accent.opacity(glow * 0.35)).corner_radii(px((d + 8.) / 2.)));
                window.paint_quad(fill(circle(d), accent.opacity(glow)).corner_radii(px(d / 2.)));
            }
            let d = side - 2.;
            if orbit {
                paint_ring_on(bounds, d, 1.6, transparent_black(), &orbit_dashes(orbit_turn), window);
            } else {
                window.paint_quad(quad(circle(d), px(d / 2.), transparent_black(), px(1.5), ring, BorderStyle::Solid));
            }
            if working {
                let dot = (side * 5. / 36.).max(3.);
                let angle = (motion.map_or(0., |(_, turn)| turn) - 90.).to_radians();
                let radius = side / 2. - 1.75;
                let at = point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                window.paint_quad(fill(Bounds::centered_at(at, size(px(dot), px(dot))), accent).corner_radii(px(dot / 2.)));
            }
        }).absolute().inset_0())
        .child(inner)
        .when(ready && (look.helper.is_none() || limited_badge), |el| el.child(div().absolute().right(px(-1.)).bottom(px(-1.)).size(px(badge)).rounded_full()
            .bg(if look.limited { theme::warning() } else { theme::success() }).flex().items_center().justify_center()
            .child(small_icon(if look.limited { IconName::Hourglass } else { IconName::Check }, badge * 0.72, theme::surface()))))
        .children(look.helper.as_ref().filter(|_| !limited_badge).map(|helper|
            helper_badge(div().absolute().right(px(-1.)).bottom(px(-1.)).size(px(badge)), helper, badge, theme::surface(), antenna)))
}

/// O selo de quem trabalha pela sessão, na caixa redonda `at` de lado `side`: o robô cheio no destaque, ou o logo do agente
/// na cor dele sobre `back`, com o contorno no destaque.
fn helper_badge(at: Div, helper: &Helper, side: f32, back: Hsla, antenna: f32) -> Div {
    let at = at.rounded_full().flex().items_center().justify_center();
    match helper {
        Helper::Bot => at.bg(theme::accent()).child(bot_glyph(side * 0.7, theme::surface(), antenna)),
        Helper::Agent(glyph) => at.bg(back).border_1().border_color(theme::accent()).child(agent_mark(glyph, side * 0.62)),
    }
}

/// O robô dos agentes com a antena no ângulo dado; quem anima (a `BotMark`, o avatar vivo) decide o ângulo.
fn bot_glyph(size: f32, color: Hsla, antenna: f32) -> Div {
    div().relative().size(px(size)).flex_shrink_0()
        .child(svg().path(crate::BOT_BODY).absolute().top_0().left_0().size(px(size)).text_color(color))
        .child(svg().path(crate::BOT_ANTENNA).absolute().top_0().left_0().w(px(size)).h(px(size * 16. / 24.))
            .text_color(color).with_transformation(Transformation::rotate(radians(antenna.to_radians()))))
}

/// O avatar trabalhando, animado no relógio comum numa view própria guardada entre quadros, como a `WorkingMark`:
/// fora da área visível para de pedir quadro, e com movimento reduzido fica parado.
#[derive(IntoElement)]
pub struct LiveAvatar { key: ElementId, look: AvatarLook, size: f32 }

impl LiveAvatar {
    pub fn new(key: impl Into<ElementId>, look: AvatarLook, size: f32) -> Self { Self { key: key.into(), look, size } }
}

struct LiveAvatarView { look: AvatarLook, size: f32, visible: Rc<Cell<bool>> }

impl Render for LiveAvatarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Respiro de 800 ms em vai e volta e uma volta da bolinha a cada 1400 ms.
        let motion = (!cx.reduce_motion()).then(|| (crate::motion::pulse_wave(pulse_phase(AVATAR_PULSE)), pulse_phase(AVATAR_TURN) * 360.));
        let visible = self.visible.clone();
        session_avatar(&self.look, self.size, motion)
            .child(canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)), |_, _, _, _| {})
                .absolute().inset_0())
    }
}

impl RenderOnce for LiveAvatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (look, size) = (self.look, self.size);
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &LiveAvatarView| view.visible.get(), cx);
            LiveAvatarView { look: look.clone(), size, visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| {
            if view.size != size || view.look != look { (view.size, view.look) = (size, look); cx.notify(); }
        });
        view.cached(StyleRefinement::default().size(px(size)))
    }
}

pub(super) const GLASS_BLUR: Pixels = px(16.);

/// O cartão pinta o desfoque antes do seu conteúdo, sobre o que já foi desenhado atrás dele.
pub fn paint_glass(bounds: Bounds<Pixels>, radius: Pixels, window: &mut Window) {
    window.paint_layer(|window| window.paint_backdrop_blur(bounds, Corners::all(radius), GLASS_BLUR));
}

pub struct Glass { child: AnyElement, radius: Pixels }

impl Glass {
    pub fn new(child: impl IntoElement, radius: Pixels) -> Self { Self { child: child.into_any_element(), radius } }
}

impl Element for Glass {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.paint_layer(|window| {
            window.paint_backdrop_blur(bounds, Corners::all(self.radius), GLASS_BLUR);
            self.child.paint(window, cx);
        });
    }
}

/// Painel grande (barra lateral, painel direito, abas, compositor) com o vidro atrás quando há imagem para borrar.
pub fn glass_panel(panel: impl IntoElement, radius: Pixels) -> AnyElement {
    if theme::panel_glass() { Glass::new(panel, radius).into_any_element() } else { panel.into_any_element() }
}

/// Os lados em que a folha do conteúdo encosta na moldura; o canto só arredonda entre dois deles.
#[derive(Clone, Copy)]
pub struct SheetSides { pub top: bool, pub right: bool, pub bottom: bool, pub left: bool }

/// Linha e cantos da folha, por cima do conteúdo: o GPUI só recorta em retângulo, então a cor da moldura cobre a ponta.
/// Sem `frame` as pontas ficam como estão: na folha solta a tampa apagaria a sombra dela.
pub fn sheet_edge(sides: SheetSides, frame: Option<Hsla>) -> Div {
    let radius = theme::page_radius();
    let SheetSides { top, right, bottom, left } = sides;
    // Sem barra lateral a faixa de cima ou de baixo arredonda os dois cantos dela.
    let bars_only = !left && !right;
    let corners = [top && (left || bars_only), top && (right || bars_only), bottom && (right || bars_only), bottom && (left || bars_only)];
    div().absolute().inset_0()
        .children(frame.map(|frame| canvas(|_, _, _| {}, move |area, _, window, _| {
            let r = px(radius);
            for (at, _) in corners.iter().enumerate().filter(|(_, on)| **on) {
                let (x, dx) = if matches!(at, 0 | 3) { (area.left(), 1.) } else { (area.right(), -1.) };
                let (y, dy) = if at < 2 { (area.top(), 1.) } else { (area.bottom(), -1.) };
                let mut tip = PathBuilder::fill();
                tip.move_to(point(x, y));
                for step in 0..=12 {
                    let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 12.;
                    tip.line_to(point(x + r * (dx * (1. - angle.sin())), y + r * (dy * (1. - angle.cos()))));
                }
                tip.close();
                if let Ok(path) = tip.build() { window.paint_path(path, frame); }
            }
        }).absolute().inset_0()))
        .child(div().absolute().inset_0().border_color(theme::border())
            .when(top, |el| el.border_t_1()).when(right, |el| el.border_r_1())
            .when(bottom, |el| el.border_b_1()).when(left, |el| el.border_l_1())
            .when(corners[0], |el| el.rounded_tl(px(radius))).when(corners[1], |el| el.rounded_tr(px(radius)))
            .when(corners[2], |el| el.rounded_br(px(radius))).when(corners[3], |el| el.rounded_bl(px(radius))))
}

/// Superfície dos popovers do compositor: mesma borda de vidro e sombra `--elev-2` do web.
pub fn popover(content: AnyElement, narrow: bool) -> AnyElement {
    popover_rounded(div().when(narrow, |el| el.w(px(380.))).child(content), 12.)
}

/// A mesma superfície com outro raio: o do modo noite acompanha o mostrador redondo.
pub fn popover_rounded(content: Div, radius: f32) -> AnyElement {
    let surface = content.rounded(px(radius)).border_1().border_color(theme::glass_border())
        .bg(theme::popup_fill(theme::raised())).shadow(theme::popover_shadow());
    if appearance::get().surface_material == SurfaceMaterial::Glass { Glass::new(surface, px(radius)).into_any_element() }
    else { surface.into_any_element() }
}

/// Alerta de sim ou não. O Enter do kit confirma o alerta ao descer a tecla, com o foco onde estiver: no Cancelar, Enter
/// confirmaria. Aqui o Enter segue para o botão focado, e só o clique no botão de confirmar entra no confirmar do kit,
/// que fecha com a animação e devolve o foco como antes. `act` devolve se o alerta fecha.
pub fn confirm_alert(window: &mut Window, cx: &mut App, title: String, description: String, ok: String, variant: ButtonVariant,
    act: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    confirm_alert_with(window, cx, title, description, None, ok, variant, act)
}

/// O mesmo alerta com uma caixa de marcar abaixo do texto; quem chama lê a escolha na célula ao confirmar.
#[allow(clippy::too_many_arguments)]
pub fn confirm_alert_with(window: &mut Window, cx: &mut App, title: String, description: String, check: Option<(String, Rc<Cell<bool>>)>,
    ok: String, variant: ButtonVariant, act: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    let body = move |_: &mut Window, _: &mut App| div()
        .child(alert_description(description.clone()))
        .when_some(check.clone(), |el, (label, value)| el.child(confirm_check("confirm-check", label, value)))
        .into_any_element();
    confirm_dialog(window, cx, px(360.), px(150.), Some(title), Rc::new(body), Rc::new(|| true), ok, Some(variant), |d| d, act)
}

/// O mesmo alerta, mais largo e com o texto do Cancelar de quem chama.
pub fn confirm_alert_or(window: &mut Window, cx: &mut App, title: String, description: String, cancel: String, ok: String,
    act: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    let body = move |_: &mut Window, _: &mut App| alert_description(description.clone()).into_any_element();
    confirm_dialog_or(window, cx, px(440.), px(170.), Some(title), Rc::new(body), Rc::new(|| true), cancel, ok, Some(ButtonVariant::Primary), |d| d, act)
}

/// Título do alerta de confirmação.
pub fn alert_title(title: String) -> Div { div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title) }

/// O texto do alerta de confirmação, abaixo do título.
pub fn alert_description(text: String) -> Div {
    div().text_size(px(13.)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(text)
}

/// O Cancelar do alerta; o `confirm_dialog` liga foco e clique.
pub fn alert_cancel_button() -> Button { Button::new("cancel").label(crate::i18n::tr("cancel")) }

/// O confirmar do alerta: na variante pedida ou, sem ela, o `light_button`; o `confirm_dialog` liga foco e clique.
pub fn alert_ok_button(variant: Option<ButtonVariant>, enabled: bool, ok: String, cx: &App) -> Button {
    match variant { Some(variant) => Button::new("ok").with_variant(variant).disabled(!enabled), None => light_button("ok", enabled, cx) }.label(ok)
}

/// Botão claro de tinta escura (o inverso do texto), como o Enviar colado; apagado, o cinza do Enviar parado.
pub fn light_button(id: impl Into<ElementId>, enabled: bool, cx: &App) -> Button {
    let (fill, ink) = if enabled { (theme::text(), theme::background()) } else { (theme::raised(), theme::faint()) };
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(fill.opacity(0.88)).active(fill.opacity(0.8)))
        .bg(fill).disabled(!enabled)
}

/// Caixa de marcar dos alertas. A borda do kit some no vidro: a opção ganha caixa própria para ser vista.
pub fn confirm_check(id: &'static str, label: String, value: Rc<Cell<bool>>) -> Div {
    use gpui_kit::component::checkbox::Checkbox;
    div().mt(px(12.)).px(px(10.)).py(px(8.)).rounded(px(8.)).border_1().border_color(theme::border_strong()).bg(theme::inset())
        .child(Checkbox::new(id).label(label).checked(value.get())
            .on_click(move |checked: &bool, window, _| { value.set(*checked); window.refresh(); }))
}

/// O alerta com corpo livre, redesenhado a cada quadro. `enabled` trava o confirmar; `height` é a altura esperada,
/// para centrar. Sem `title`, o corpo traz o próprio cabeçalho; sem `variant`, o confirmar é o `light_button`;
/// `restyle` ajusta a superfície.
#[allow(clippy::too_many_arguments)]
pub fn confirm_dialog(window: &mut Window, cx: &mut App, width: Pixels, height: Pixels, title: Option<String>,
    body: Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>, enabled: Rc<dyn Fn() -> bool>,
    ok: String, variant: Option<ButtonVariant>, restyle: fn(gpui_kit::component::dialog::Dialog) -> gpui_kit::component::dialog::Dialog,
    act: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    confirm_dialog_or(window, cx, width, height, title, body, enabled, crate::i18n::tr("cancel"), ok, variant, restyle, act)
}

#[allow(clippy::too_many_arguments)]
fn confirm_dialog_or(window: &mut Window, cx: &mut App, width: Pixels, height: Pixels, title: Option<String>,
    body: Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>, enabled: Rc<dyn Fn() -> bool>, cancel: String,
    ok: String, variant: Option<ButtonVariant>, restyle: fn(gpui_kit::component::dialog::Dialog) -> gpui_kit::component::dialog::Dialog,
    act: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    use gpui_kit::{base::actions::{Cancel, Confirm}, component::{WindowExt, dialog::DialogFooter}};
    let act = Rc::new(act);
    let pressed = Rc::new(Cell::new(false));
    // Cada botão despacha a partir de um nó dentro dele, como o rodapé do kit: pelo foco, uma superfície que o
    // tomasse deixaria o botão mudo. O nó não entra na ordem do Tab.
    let (cancel_from, ok_from) = (cx.focus_handle(), cx.focus_handle());
    let (cancel_focus, ok_focus) = (cx.focus_handle(), cx.focus_handle());
    let initial_focus = cancel_focus.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let (act, confirm, enabled) = (act.clone(), pressed.clone(), enabled.clone());
        let (press, cancel_from, ok_from) = (pressed.clone(), cancel_from.clone(), ok_from.clone());
        let anchor = |from: &FocusHandle| div().absolute().size_0().track_focus(from);
        let top = super::popup::centered_top(window.viewport_size().height, height);
        restyle(super::popup::dialog(dialog)).w(width).close_button(false).margin_top(top)
            .when_some(title.clone(), |d, title| d.title(alert_title(title)))
            .child(body(window, cx))
            .footer(DialogFooter::new()
                .child(OwnFocus { id: "cancel".into(), focus: Some(cancel_focus.clone()),
                    button: alert_cancel_button().label(cancel.clone()).child(anchor(&cancel_from))
                        .on_key_down(swap_on_arrows(cancel_focus.clone(), ok_focus.clone()))
                        .on_click(move |_, window, cx| cancel_from.dispatch_action(&Cancel, window, cx)) })
                .child(OwnFocus { id: "ok".into(), focus: Some(ok_focus.clone()),
                    button: alert_ok_button(variant, enabled(), ok.clone(), cx).child(anchor(&ok_from))
                        .on_key_down(swap_on_arrows(cancel_focus.clone(), ok_focus.clone()))
                        .on_click(move |_, window, cx| {
                            press.set(true);
                            ok_from.dispatch_action(&Confirm { secondary: false }, window, cx);
                            press.set(false);
                        }) }))
            .on_ok(move |event, window, cx| {
                if confirm.take() { enabled() && act(window, cx) } else { super::machines::enter_to_focused(event, window, cx) }
            })
    });
    window.on_next_frame(move |window, cx| initial_focus.focus(window, cx));
}

/// As setas trocam o foco entre os dois botões, como o Tab: com dois, ir e voltar dão a mesma volta.
fn swap_on_arrows(a: FocusHandle, b: FocusHandle) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() || !matches!(keystroke.key.as_str(), "left" | "right" | "up" | "down") { return; }
        if a.is_focused(window) { b.focus(window, cx) } else { a.focus(window, cx) }
        cx.stop_propagation();
    }
}

/// O `Button` do kit só usa o foco que ele mesmo guarda no estado com chave pelo id, e não aceita outro. Registrado ali antes do
/// primeiro desenho dele, o foco do dono vira o do botão; o caminho na árvore é o do `FocusOnClick`.
#[derive(IntoElement)]
pub(super) struct OwnFocus {
    /// O mesmo id dado ao `Button`.
    pub(super) id: ElementId,
    pub(super) button: Button,
    pub(super) focus: Option<FocusHandle>,
}

impl RenderOnce for OwnFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some(focus) = self.focus {
            window.with_id(std::any::type_name::<Button>(), |window| { window.use_keyed_state(self.id, cx, move |_, _| focus); });
        }
        self.button
    }
}

/// Rótulo de seção (lista e painel): 12px, peso médio, sem caixa alta, como no mock.
pub fn section_label(title: String) -> Div {
    div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(title)
}

/// `StateChip`: na lista o ocioso vira só o ponto verde; nos outros estados, pílula com ponto e nome.
/// O limite de uso não leva ponto: não é atividade, é um aviso.
pub fn state_chip(state: &str, label: String, large: bool) -> AnyElement {
    if state == "idle" && !large { return div().size(px(7.)).mx(px(4.)).flex_shrink_0().rounded_full().bg(theme::success()).into_any_element(); }
    let (bg, fg) = theme::pill(state);
    div().flex_shrink_0().h(px(22.)).px(px(9.)).flex().items_center().gap(px(6.)).rounded_full().bg(bg).text_color(fg)
        .text_size(px(12.)).font_weight(FontWeight::MEDIUM)
        .when(state != "limited", |el| el.child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(fg)))
        .child(label).into_any_element()
}

/// Durante o trabalho, o selo do cabeçalho mostra há quanto tempo o turno começou.
pub fn beta_state_chip(state: &str, label: String, since: Option<Instant>) -> AnyElement {
    let (bg, fg) = theme::pill(state);
    let icon = match state {
        // Parado de propósito: a conversa já anima o trabalho em andamento; aqui basta o ponto e o tempo.
        "working" => Some(div().size(px(8.)).rounded_full().bg(theme::accent()).into_any_element()),
        "awaiting_input" => Some(small_icon(IconName::MessageCircle, 14., fg).into_any_element()),
        "idle" => Some(small_icon(IconName::CircleCheck, 14., fg).into_any_element()),
        "dead" => Some(small_icon(IconName::CircleX, 14., fg).into_any_element()),
        _ => None,
    };
    div().id("header-state").flex_shrink_0().h(px(30.)).px(px(12.)).flex().items_center().gap(px(7.)).rounded_full()
        .bg(bg).text_color(fg).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap()
        .children(icon).child(label)
        .when_some(since, |el, since| {
            let shown = format_ago(since.elapsed());
            el.child(div().font_weight(FontWeight::NORMAL).text_color(theme::muted()).text_size(px(12.))
                    .child(crate::i18n::tr("beta_ago").replace("{time}", &shown)))
                // Sem a marca animada no selo, nada garante outro desenho da raiz durante um turno longo e calado.
                .child(div().absolute().size_0().child(AgoTick { key: "header-state-tick".into(), since, shown }))
        })
        .into_any_element()
}

/// Quantos subagentes rodam: "1 subagente", "N subagentes".
pub fn subagents_label(count: usize) -> String {
    if count == 1 { crate::i18n::tr_shared("linked_children_count_one", &[]) }
    else { crate::i18n::tr_shared("linked_children_count", &[("count", &count.to_string())]) }
}

/// Etiqueta dos subagentes na linha (`short`: só o robô e o número, no cartão estreito). O robô fica parado para não
/// redesenhar a view guardada da área; quem balança é o selo do avatar, pintado fora dela.
pub fn subagents_tag(count: usize, short: bool) -> Div {
    div().flex_shrink_0().h(px(16.)).px(px(5.)).flex().items_center().gap(px(3.)).rounded(px(5.))
        .bg(theme::accent().opacity(0.16)).border_1().border_color(theme::accent().opacity(0.35))
        .text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).whitespace_nowrap()
        .child(bot_glyph(11., theme::accent_text(), 0.))
        .child(if short { count.to_string() } else { subagents_label(count) })
}

/// A vaga da revisão na linha ou na aba: a etiqueta dos subagentes antes da revisão; nada quando não há nenhuma.
/// `short` é a aba, estreita: a etiqueta curta e o espaço menor.
pub fn subagents_and_review(subagents: usize, short: bool, review: Option<impl IntoElement>) -> Option<Div> {
    let tag = (subagents > 0).then(|| if short { subagents_tag(subagents, true) } else {
        div().flex_shrink_0().flex().items_center().gap(px(4.)).text_size(px(11.5)).text_color(theme::muted())
            .child(bot_glyph(11., theme::muted(), 0.)).child(subagents_label(subagents))
    });
    (tag.is_some() || review.is_some())
        .then(|| div().flex_shrink_0().flex().items_center().gap(px(if short { 4. } else { 6. })).children(tag).children(review))
}

/// Pílula dos subagentes no cabeçalho, ao lado do selo do estado: o robô, quantos e há quanto tempo roda o mais
/// antigo (`since`). O clique abre a gaveta Agentes.
pub fn subagents_chip(count: usize, since: Option<Instant>, open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let color = theme::accent_text();
    let label = subagents_label(count);
    div().id("header-subagents").flex_shrink_0().h(px(28.)).px(px(12.)).flex().items_center().gap(px(7.)).rounded_full()
        .bg(theme::accent().opacity(0.10)).border_1().border_color(theme::accent().opacity(0.45)).text_color(color)
        .text_size(px(13.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap().cursor_pointer()
        .hover(|el| el.bg(theme::accent().opacity(0.18)))
        .focusable().tab_stop(true).focus_visible(|el| el.border_color(theme::accent_focus()))
        .role(Role::Button).aria_label(format!("{label} ({})", crate::i18n::tr_shared("subagents_open_hint", &[])))
        .on_click(open)
        .child(BotMark::new("header-subagents-bot", 14., color)).child(label)
        .when_some(since, |el, since| {
            let shown = format_ago(since.elapsed());
            el.child(div().font_weight(FontWeight::NORMAL).text_color(theme::muted()).child(format!("· {shown}")))
                .child(div().absolute().size_0().child(AgoTick { key: "header-subagents-tick".into(), since, shown }))
        })
        .into_any_element()
}

/// Linha fina de brilho correndo, sem começo nem fim: ainda há trabalho, sem prazo para acabar. Parada com
/// movimento reduzido.
#[derive(IntoElement)]
pub struct SlideBar { key: ElementId, color: Hsla }

impl SlideBar {
    pub fn new(key: impl Into<ElementId>, color: Hsla) -> Self { Self { key: key.into(), color } }
}

const SLIDE_BAR: Duration = Duration::from_millis(2400);
/// Fração da largura que o brilho ocupa.
const SLIDE_SPAN: f32 = 0.3;

struct SlideBarView { color: Hsla }

impl Render for SlideBarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = self.color;
        let phase = motion_allowed(cx).then(|| { let t = pulse_phase(SLIDE_BAR); t * t * (3. - 2. * t) });
        div().size_full().relative().overflow_hidden().rounded(px(1.)).bg(color.opacity(0.12))
            .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let Some(phase) = phase else { return };
                let width = f32::from(bounds.size.width);
                let span = width * SLIDE_SPAN;
                let left = -span + (width + span) * phase;
                // Três faixas de opacidade crescente até o meio: o degradê sem medir a largura em pixels.
                for (inset, alpha) in [(0., 0.25), (0.2, 0.55), (0.38, 1.)] {
                    let x = left + span * inset;
                    let w = span * (1. - 2. * inset);
                    let at = Bounds::new(point(bounds.origin.x + px(x), bounds.origin.y), size(px(w), bounds.size.height));
                    window.paint_quad(fill(at, color.opacity(alpha)));
                }
            }).absolute().inset_0())
    }
}

impl RenderOnce for SlideBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color;
        let view = keyed_view(self.key, window, cx, |cx| { pulse(Duration::ZERO, |_: &SlideBarView| true, cx); SlideBarView { color } });
        view.update(cx, |view, cx| if view.color != color { view.color = color; cx.notify(); });
        view.cached(StyleRefinement::default().size_full())
    }
}

/// Redesenha a raiz quando o texto de `format_ago` desde `since` muda, sem pintar nada: o tempo fica em quem o
/// desenha, com a medida e o estilo de lá.
#[derive(IntoElement)]
struct AgoTick { key: ElementId, since: Instant, shown: String }

struct AgoTickView { since: Instant }

impl Render for AgoTickView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
}

impl RenderOnce for AgoTick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (since, mut shown) = (self.since, self.shown);
        let view = keyed_view(self.key, window, cx, |cx| {
            cx.spawn(async move |view, cx| {
                // A referência é o texto que este desenho pintou: lido de novo agora, ele podia já ter virado.
                loop {
                    // Confere a cada segundo: o começo do turno pode mudar, e só a troca do texto redesenha.
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let Ok(text) = view.update(cx, |view: &mut AgoTickView, cx| {
                        let text = format_ago(view.since.elapsed());
                        (WINDOW_ACTIVE.get() && text != shown).then(|| { cx.notify(); text })
                    }) else { break };
                    if let Some(text) = text { shown = text; }
                }
            }).detach();
            AgoTickView { since }
        });
        view.update(cx, |view, _| view.since = since);
        view
    }
}

/// Uso do contexto e o ponto em que o Claude compacta sozinho, os dois em % da janela.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContextLevel { pub pct: f64, pub compact: Option<f64> }

impl ContextLevel {
    pub fn plain(pct: f64) -> Self { Self { pct, compact: None } }

    pub fn new(pct: f64, window: Option<f64>, compact_at: Option<f64>) -> Self {
        Self { pct, compact: window.filter(|w| *w > 0.).zip(compact_at).map(|(window, at)| (at / window * 100.).clamp(0., 100.)) }
    }

    pub fn of(status: &crate::status::StatusFields) -> Option<Self> {
        status.ctx_pct.map(|pct| Self::new(pct, status.ctx_total, status.ctx_compact_at))
    }

    /// A cor de aviso; `None` longe dele. Com ponto de compactação o aviso é chegar perto dele, não encher a janela.
    pub fn alert(self) -> Option<Hsla> {
        match self.compact {
            Some(at) => (self.pct >= at * 0.9).then(theme::warning),
            None if self.pct >= 90. => Some(theme::danger()),
            None => (self.pct >= 70.).then(theme::warning),
        }
    }

    pub fn color(self) -> Hsla { self.alert().unwrap_or_else(theme::accent) }
}

pub fn meter(pct: f64) -> AnyElement { context_meter(ContextLevel::plain(pct)) }

/// O `meter` com o risco de onde o Claude compacta sozinho.
pub fn context_meter(level: ContextLevel) -> AnyElement {
    div().relative().h(px(4.)).w_full().rounded_full().bg(theme::raised())
        .child(div().h_full().rounded_full().bg(level.color()).w(relative((level.pct.clamp(0., 100.) / 100.) as f32)))
        .children(level.compact.map(compact_tick))
        .into_any_element()
}

/// O risco sobre uma barra de contexto, `at` em %; a barra precisa ser `relative` e não cortar o que passa dela.
pub fn compact_tick(at: f64) -> Div {
    div().absolute().left(relative((at / 100.) as f32)).top(px(-2.)).bottom(px(-2.)).ml(px(-1.)).w(px(2.)).rounded_full().bg(theme::text())
}

/// Anel de uso do rodapé (caixa de 16 px, anel de 14, traço 2), com a cor do `meter`. O trilho é um quad SDF só de
/// borda na tinta do texto; o arco usa `PathBuilder::stroke` com ponta redonda (ou quad SDF quando fecha a volta)
/// para antialiasing contínuo sem serrilhado. Sem dado, só o trilho.
pub fn ring(level: Option<ContextLevel>) -> AnyElement { context_ring(level, 16., 14., 2.) }

/// O mesmo anel em outra medida: `side` é a caixa, `diameter` o anel e `stroke` o traço.
pub fn context_ring(level: Option<ContextLevel>, side: f32, diameter: f32, stroke: f32) -> AnyElement {
    let arc = level.map(|l| (0., l.pct.clamp(0., 100.) as f32 / 100., l.color()));
    let compact = level.and_then(|l| l.compact);
    div().size(px(side)).flex_shrink_0().child(canvas(|_, _, _| (), move |bounds, _, window, _| {
        paint_ring(bounds, diameter, stroke, arc.as_slice(), window);
        let Some(at) = compact else { return };
        let angle = std::f32::consts::TAU * (at / 100.) as f32 - std::f32::consts::FRAC_PI_2;
        let center = bounds.center();
        let on = |radius: f32| point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(on(diameter / 2. - stroke - 1.));
        path.line_to(on(diameter / 2. + 1.));
        if let Ok(path) = path.build() { window.paint_path(path, theme::text()); }
    }).size_full()).into_any_element()
}

/// Anel de progresso de uma transferência, no acento: `share` de 0 a 1. Sem tamanho conhecido, um quarto de arco que
/// gira; com movimento reduzido, parado.
pub fn progress_ring(id: impl Into<ElementId>, share: Option<f32>, side: f32, stroke: f32, still: bool) -> AnyElement {
    let diameter = side - stroke;
    let still = still || !window_active();
    match share {
        Some(share) => ring_canvas(side, diameter, stroke, Some((0., share.clamp(0., 1.), theme::accent()))).into_any_element(),
        None if still => ring_canvas(side, diameter, stroke, Some((0., 0.25, theme::accent()))).into_any_element(),
        None => div().size(px(side)).flex_shrink_0()
            .with_animation(id, Animation::new(Duration::from_millis(1100)).repeat(),
                move |el, t| el.child(ring_canvas(side, diameter, stroke, Some((t, 0.25, theme::accent())))))
            .into_any_element(),
    }
}

/// O trilho e os arcos `(início em voltas, fração, cor)`, na ordem: cada um cobre a ponta do anterior.
pub(crate) fn ring_canvas(side: f32, diameter: f32, stroke: f32, arcs: impl IntoIterator<Item = (f32, f32, Hsla)>) -> Div {
    let arcs: Vec<_> = arcs.into_iter().collect();
    div().size(px(side)).flex_shrink_0()
        .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint_ring(bounds, diameter, stroke, &arcs, window)).size_full())
}

/// O anel do `ring_canvas` no centro de `bounds`, para quem pinta vários anéis no mesmo canvas.
pub(crate) fn paint_ring(bounds: Bounds<Pixels>, diameter: f32, stroke: f32, arcs: &[(f32, f32, Hsla)], window: &mut Window) {
    paint_ring_on(bounds, diameter, stroke, theme::text().opacity(0.16), arcs, window);
}

/// O mesmo anel com outro trilho: os anéis das faixas usam um trilho mais apagado que o cinza do resto do PC.
pub(crate) fn paint_ring_on(bounds: Bounds<Pixels>, diameter: f32, stroke: f32, track: Hsla, arcs: &[(f32, f32, Hsla)], window: &mut Window) {
    let ring = Bounds::centered_at(bounds.center(), size(px(diameter), px(diameter)));
    window.paint_quad(outline(ring, track, BorderStyle::Solid).border_widths(px(stroke)).corner_radii(px(diameter / 2.)));
    let (center, radius) = (bounds.center(), (diameter - stroke) / 2.);
    if theme::before_themes() {
        for &(start, share, color) in arcs.iter().filter(|(_, share, _)| *share > 0.) {
            // Um ponto a cada meio pixel de arco, do topo em sentido horário.
            let steps = (std::f32::consts::TAU * radius * share / 0.5).ceil().max(1.) as usize;
            for step in 0..=steps {
                let angle = std::f32::consts::TAU * (start + share * step as f32 / steps as f32) - std::f32::consts::FRAC_PI_2;
                let at = point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                window.paint_quad(fill(Bounds::centered_at(at, size(px(stroke), px(stroke))), color).corner_radii(px(stroke / 2.)));
            }
        }
        return;
    }
    if radius <= 0. { return; }
    let options = StrokeOptions { line_width: stroke, line_cap: LineCap::Round, ..Default::default() };
    for &(start, share, color) in arcs.iter().filter(|(_, share, _)| *share > 0.) {
        let share = share.min(1.);
        if share >= 0.999 {
            window.paint_quad(outline(ring, color, BorderStyle::Solid).border_widths(px(stroke)).corner_radii(px(diameter / 2.)));
            continue;
        }
        // Arco único vetorizado do topo em sentido horário: antialiasing contínuo de GPU, sem carimbar micro-quads.
        let at = |frac: f32| {
            let angle = std::f32::consts::TAU * frac - std::f32::consts::FRAC_PI_2;
            point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()))
        };
        let steps = (share * 96.).ceil().max(3.) as usize;
        let mut path = PathBuilder::stroke(px(stroke)).with_style(PathStyle::Stroke(options));
        path.move_to(at(start));
        for step in 1..=steps { path.line_to(at(start + share * step as f32 / steps as f32)); }
        if let Ok(path) = path.build() { window.paint_path(path, color); }
    }
}

/// O check que se desenha (tour do assistente e "Tudo pronto"): `a → b → c` em pontos do desenho, `unit` px por ponto a
/// partir de `origin`, traçado até `drawn` (0 a 1) com pontas e quina redondas.
pub(crate) fn paint_drawn_check(origin: Point<Pixels>, unit: f32, [a, b, c]: [(f32, f32); 3], width: f32, drawn: f32, color: Hsla, window: &mut Window) {
    if drawn <= 0. { return; }
    let at = |x: f32, y: f32| point(origin.x + px(x * unit), origin.y + px(y * unit));
    let (first, second) = ((b.0 - a.0).hypot(b.1 - a.1), (c.0 - b.0).hypot(c.1 - b.1));
    let len = drawn * (first + second);
    let options = StrokeOptions { line_width: width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    path.move_to(at(a.0, a.1));
    let f = (len / first).min(1.);
    path.line_to(at(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
    if len > first {
        let g = ((len - first) / second).min(1.);
        path.line_to(at(b.0 + (c.0 - b.0) * g, b.1 + (c.1 - b.1) * g));
    }
    if let Ok(path) = path.build() { window.paint_path(path, color); }
}

/// Cor do número do uso, com o mesmo aviso do anel; `calm` longe do aviso e apagado sem dado.
pub fn level_text(level: Option<ContextLevel>, calm: Hsla) -> Hsla { level.map_or_else(theme::faint, |l| l.alert().unwrap_or(calm)) }

/// Marca do Hangar (dois arcos), tingida pela cor do estado.
pub fn hangar_mark(size: f32, color: Hsla) -> Svg {
    svg().path(crate::HANGAR_MARK).size(px(size)).flex_shrink_0().text_color(color)
}

/// Ícone de uma ferramenta de memória do Hangar (`memory_*`), pelo asset da ação (`memory_card::memory_glyph`).
pub fn memory_mark(glyph: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(glyph).size(px(size)).flex_shrink_0().text_color(color)
}

/// Sessão sem terminal: o desenho do `SessionSignals` do web (lucide não tem terminal cortado).
pub fn no_terminal_mark(size: f32, color: Hsla) -> Svg {
    svg().path(crate::NO_TERMINAL).size(px(size)).flex_shrink_0().text_color(color)
}

/// O triângulo que abre e fecha um grupo: `turn` 0 aponta para a direita, 1 para baixo.
pub fn fold_triangle(turn: f32) -> impl IntoElement {
    fold_triangle_colored(turn, theme::faint())
}

pub(super) fn fold_triangle_colored(turn: f32, color: Hsla) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (sin, cos) = (turn * std::f32::consts::FRAC_PI_2).sin_cos();
        let center = bounds.center();
        let at = |x: f32, y: f32| point(center.x + px(x * cos - y * sin), center.y + px(x * sin + y * cos));
        let mut path = PathBuilder::fill();
        path.move_to(at(-2.5, -3.5));
        path.line_to(at(2.5, 0.));
        path.line_to(at(-2.5, 3.5));
        path.close();
        if let Ok(path) = path.build() { window.paint_path(path, color); }
    }).size(px(9.)).flex_shrink_0()
}

/// Botão cheio de alto contraste: branco no escuro, escuro no claro.
pub(crate) fn contrast(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx).color(theme::text()).foreground(theme::background()).hover(theme::text().opacity(0.88)).active(theme::text().opacity(0.8))
}

pub fn small_icon(icon: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(icon).size(px(size)).text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_antenna_swings_to_each_side_and_comes_back_upright() {
        assert_eq!(antenna_angle(0.), 0.);
        assert!((antenna_angle(0.25) - 15.).abs() < 1e-3);
        assert!(antenna_angle(0.5).abs() < 1e-3);
        assert!((antenna_angle(0.75) + 15.).abs() < 1e-3);
    }

    #[test]
    fn context_warns_near_the_compact_point_instead_of_the_full_window() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../packages/core/src/contextTone.fixtures.json")).unwrap();
        for case in cases {
            let level = ContextLevel { pct: case["pct"].as_f64().unwrap(), compact: case["compact"].as_f64() };
            let tone = match case["tone"].as_str().unwrap() { "calm" => None, "near" => Some(theme::warning()), _ => Some(theme::danger()) };
            assert_eq!(level.alert(), tone, "{case}");
        }
        assert!(ContextLevel::new(20., Some(1_000_000.), Some(517_000.)).compact.is_some_and(|at| (at - 51.7).abs() < 1e-9));
        assert_eq!(ContextLevel::new(20., None, Some(517_000.)).compact, None);
    }

    #[test]
    fn avatar_shows_the_agent_behind_the_engine_and_the_app_states() {
        let look = AvatarLook::new("claude", Some("gpt-6-luna"), "working", false);
        assert_eq!((look.glyph.as_ref(), look.state), ("codex", AvatarState::Working));
        assert_eq!(AvatarLook::new("claude", Some("kimi-k3"), "idle", false).glyph.as_ref(), "claude");
        assert_eq!(AvatarLook::new("codex", None, "awaiting_input", false).state, AvatarState::Waiting);
        assert_eq!(AvatarLook::new("pi", None, "dead", false).ring, Some(theme::danger()));
        assert_eq!(AvatarLook::new("pi", None, "reconnecting", false).ring, None);
        // Limitada trabalhando continua animando, como no app.
        assert!(AvatarLook::new("claude", None, "working", true).working());
    }

    #[test]
    fn the_badge_names_the_child_agent_and_falls_back_to_the_bot() {
        let together = |glyphs: &[&str]| Helper::together(glyphs.iter().map(|g| Helper::of(g)));
        assert_eq!(together(&[]), None);
        assert_eq!(together(&["antigravity", "antigravity"]), Some(Helper::Agent("antigravity".into())));
        assert_eq!(together(&["claude"]), Some(Helper::Bot));
        assert_eq!(together(&["codex", "opencode", "opencode"]), Some(Helper::Bot));
        // Quieta com filha rodando, a marca gira; trabalhando ou esperando a pessoa, o anel segue sendo da sessão.
        let look = |state: &str| AvatarLook::new("claude", None, state, false).helper(together(&["codex"]));
        assert!(look("idle").orbits() && look("idle").animated());
        assert!(!look("working").orbits() && !look("").orbits());
        assert!(!look("awaiting_input").animated());
        assert!(!AvatarLook::new("claude", None, "idle", true).helper(Some(Helper::Bot)).animated());
    }
}
