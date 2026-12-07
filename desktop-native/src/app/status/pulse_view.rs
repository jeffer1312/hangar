//! O desenho do ícone vivo e do popover de saúde (mock `docs/superpowers/specs/2026-12-04-status-v3-mock.html`, seção 1).
//! Nada aqui pede quadro sem dado novo: anéis, barras e selo andam só quando o valor muda, o choque pulsa só com o
//! servidor fora e as pílulas das máquinas só com o popover aberto.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gpui_kit::component::{chart::AreaChart, tooltip::Tooltip};
use hangar_api::status::{AttentionTarget, MachineState, StatusSnapshot};

use super::*;
use super::agent_view::fix_button;
use super::down::{silent_for, start_button};
use super::model;
use super::pulse::{self, Badge, Glow, Pill, Tile, Top};
use super::super::settings::Page;
use super::super::sidebar::Target;
use crate::i18n::tr_shared;
use crate::tour::anchors::HEALTH_ICON;

/// Um quadro do choque e do pulso das pílulas: o bastante para a onda parecer contínua sem redesenhar a 60 quadros.
const PULSE_STEP: Duration = Duration::from_millis(50);
const SHOCK: Duration = Duration::from_millis(1600);
const MACHINE_PULSE: Duration = Duration::from_millis(2000);
/// Uma volta do traço de batimento do servidor fora (mock `.flat`, 2,2 s).
const FLATLINE: Duration = Duration::from_millis(2200);
/// O realce do ícone sob o ponteiro: o tamanho e a mola que leva até ele.
const HOVER_SCALE: f32 = 1.08;
const HOVER_GROW: Duration = Duration::from_millis(240);

thread_local! {
    // ponytail: uma janela só, como as âncoras do `popup`; com várias, a chave levaria a janela.
    static TWEENS: RefCell<HashMap<&'static str, Tween>> = RefCell::default();
    /// Um pedido de quadro adiado por vez: [área, raiz].
    static PENDING: [Cell<bool>; 2] = const { [Cell::new(false), Cell::new(false)] };
    static GROW: Cell<Option<Grow>> = const { Cell::new(None) };
}

/// Mola curta: passa um pouco do alvo e volta (ease-out-back).
fn spring(t: f32) -> f32 {
    let (c1, x) = (1.2, t.clamp(0., 1.) - 1.);
    1. + (c1 + 1.) * x.powi(3) + c1 * x.powi(2)
}

#[derive(Clone, Copy)]
struct Grow { from: f32, to: f32, start: Instant }

impl Grow {
    fn raw(self, now: Instant) -> f32 { (now.saturating_duration_since(self.start).as_secs_f32() / HOVER_GROW.as_secs_f32()).min(1.) }
    fn at(self, now: Instant) -> f32 { self.from + (self.to - self.from) * spring(self.raw(now)) }
}

/// O ponteiro entrou ou saiu do ícone: a mola parte de onde o desenho estava.
fn hover_icon(on: bool) {
    let now = Instant::now();
    GROW.with(|grow| {
        let from = grow.get().map_or(1., |g| g.at(now));
        grow.set(Some(Grow { from, to: if on { HOVER_SCALE } else { 1. }, start: now }));
    });
}

/// A escala de agora e se ainda anda; com movimento reduzido, direto no alvo.
fn icon_scale(still: bool) -> (f32, bool) {
    let now = Instant::now();
    GROW.with(|grow| grow.get().map_or((1., false), |g| if still { (g.to, false) } else { (g.at(now), g.raw(now) < 1.) }))
}

/// O traço do mock (`viewBox 0 0 320 46`) e o `stroke-dasharray: 420` dele: a fração `t` da volta já desenhada,
/// da esquerda para a direita, nos pontos do `viewBox`.
fn flatline_points(t: f32) -> Vec<(f32, f32)> {
    const PATH: [(f32, f32); 6] = [(0., 23.), (110., 23.), (120., 8.), (130., 38.), (140., 23.), (320., 23.)];
    let mut left = t.clamp(0., 1.) * 420.;
    let mut out = vec![PATH[0]];
    for pair in PATH.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let len = (x1 - x0).hypot(y1 - y0);
        if left >= len { out.push(pair[1]); left -= len; continue; }
        if left > 0. { out.push((x0 + (x1 - x0) * left / len, y0 + (y1 - y0) * left / len)); }
        break;
    }
    out
}

/// A linha de batimento do servidor fora; `t` é a fração da volta (1 = inteira, parada).
fn flatline(t: f32) -> AnyElement {
    let bad = theme::danger();
    let points = flatline_points(t);
    div().h(px(46.)).w_full().flex_shrink_0().rounded(px(12.)).overflow_hidden().bg(bad.opacity(0.08))
        .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
            if points.len() < 2 { return; }
            let (w, h) = (f32::from(bounds.size.width) / 320., f32::from(bounds.size.height) / 46.);
            let at = |(x, y): (f32, f32)| bounds.origin + point(px(x * w), px(y * h));
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(at(points[0]));
            for &p in &points[1..] { path.line_to(at(p)); }
            if let Ok(path) = path.build() { window.paint_path(path, bad); }
        }).size_full())
        .into_any_element()
}

struct Tween { from: Vec<f32>, to: Vec<f32>, start: Instant }

impl Tween {
    fn progress(&self, now: Instant) -> f32 { motion::RING_FILL.ease(motion::RING_FILL.raw_at(self.start, now)) }

    fn value(&self, now: Instant) -> Vec<f32> {
        let t = self.progress(now);
        self.from.iter().zip(&self.to).map(|(from, to)| from + (to - from) * t).collect()
    }
}

/// O valor de agora a caminho de `target`, se ainda anda e quanto da troca já passou (0 a 1). O alvo novo parte de
/// onde o desenho estava; o primeiro desenho parte do zero, e o anel enche.
fn eased(key: &'static str, target: &[f32], still: bool) -> (Vec<f32>, bool, f32) {
    let now = Instant::now();
    TWEENS.with_borrow_mut(|tweens| {
        let tween = tweens.entry(key).or_insert_with(|| Tween { from: vec![0.; target.len()], to: target.to_vec(), start: now });
        if still { *tween = Tween { from: target.to_vec(), to: target.to_vec(), start: now.checked_sub(motion::RING_FILL.total()).unwrap_or(now) }; }
        else if tween.to != target {
            let from = if tween.from.len() == target.len() { tween.value(now) } else { vec![0.; target.len()] };
            *tween = Tween { from, to: target.to_vec(), start: now };
        }
        let progress = tween.progress(now);
        (tween.value(now), progress < 1., progress)
    })
}

/// Fase de 0 a 1 de uma onda que se repete, num relógio só.
fn phase(period: Duration) -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_secs_f32() / period.as_secs_f32()).fract()
}

/// O próximo quadro de quem desenha agora: na raiz pelo relógio dela, numa área só a área.
fn next_frame() -> impl IntoElement {
    canvas(|_, window, cx| motion::request_frame(window, cx), |_, _, _, _| {}).absolute().size_0()
}

/// Outro desenho depois de `PULSE_STEP`; na raiz pelo `tick_root`, que não acorda as áreas.
fn pulse_frame(root: bool) -> impl IntoElement {
    canvas(move |_, window, cx| {
        let slot = usize::from(root);
        if PENDING.with(|pending| pending[slot].replace(true)) { return; }
        let view = window.current_view();
        window.spawn(cx, async move |cx| {
            cx.background_executor().timer(PULSE_STEP).await;
            PENDING.with(|pending| pending[slot].set(false));
            let _ = cx.update(|_, cx| if root { motion::tick_root(cx); } else { cx.notify(view); });
        }).detach();
    }, |_, _, _, _| {}).absolute().size_0()
}

/// Hangar, Agentes e o resto do PC, nesta ordem em todo lugar (mock: violeta, laranja e cinza). Fixas, fora do destaque do
/// tema, e opacas: os arcos são pontos que se cobrem, e cor translúcida somaria até o branco.
pub(crate) fn band_colors() -> [Hsla; 3] {
    let dark = theme::is_dark();
    [rgb(if dark { 0x7c7ff0 } else { 0x5b5fd6 }).into(), super::super::costs::chart(2), rest_gray()]
}

/// O trilho dos anéis das faixas (mock: o texto a 9 %), bem abaixo do cinza do resto para os dois não se confundirem.
pub(crate) fn band_track() -> Hsla { theme::text().opacity(0.09) }

/// O cinza do resto do PC: o texto a 28 % sobre o cartão do mock, já misturado.
pub(crate) fn rest_gray() -> Hsla { rgb(if theme::is_dark() { 0x56565c } else { 0xbcbcc3 }).into() }

fn band_names() -> [String; 3] { [tr("status_pulse_band_hangar"), tr("status_pulse_band_agents"), tr("status_pulse_band_rest")] }

pub(crate) fn arcs(bands: &[f32]) -> Vec<(f32, f32, Hsla)> {
    let mut start = 0.;
    bands.iter().zip(band_colors()).map(|(&share, color)| {
        let arc = (start, share, color);
        start += share;
        arc
    }).collect()
}

fn glow_color(glow: Glow) -> Hsla {
    match glow { Glow::Ok => theme::success(), Glow::Warn => theme::warning(), Glow::Bad => theme::danger() }
}

/// O desenho do ícone, sem clique nem selo: o brilho na cor do estado, a memória no anel de fora, a CPU no de dentro e a
/// marca. O ícone da barra e a animação da novidade desenham por aqui.
pub(crate) fn health_glyph(side: f32, glow: Glow, memory: &[f32], cpu: &[f32]) -> Div {
    let glow = glow_color(glow);
    let (memory, cpu) = (arcs(memory), arcs(cpu));
    let (stroke, outer, inner, inset) = (side * 0.074, side * 0.968, side * 0.726, side * 0.1);
    div().relative().size(px(side)).flex_shrink_0().flex().items_center().justify_center()
        // O brilho do mock (`filter: blur(10px)`, opacidade .55): só a sombra de um círculo sem fundo. A sombra do GPUI
        // usa metade do raio como desvio, então o dobro do blur do CSS; mais apertado, o brilho vira um disco que cobre os anéis.
        .child(div().absolute().left(px(inset)).top(px(inset)).size(px(side - 2. * inset)).rounded_full()
            .shadow(vec![BoxShadow { color: glow.opacity(0.5), offset: point(px(0.), px(0.)), blur_radius: px(side * 0.53),
                spread_radius: px(0.), inset: false }]))
        .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
            chrome::paint_ring_on(bounds, outer, stroke, band_track(), &memory, window);
            chrome::paint_ring_on(bounds, inner, stroke, band_track(), &cpu, window);
        }).absolute().inset_0())
        .child(chrome::hangar_mark(side * 0.47, theme::text()))
}

fn bad_text(n: usize) -> String {
    if n == 1 { tr("status_pulse_bad_one") } else { tr("status_pulse_bad_many").replace("{n}", &n.to_string()) }
}

fn on_danger() -> Hsla { hsla(0., 0., 1., 1.) }

/// Anel de nota do cabeçalho do popover, com o número, o check ou o "!" no meio.
fn score(share: f32, color: Hsla, center: AnyElement) -> Div {
    div().relative().size(px(54.)).flex_shrink_0()
        .child(chrome::ring_canvas(54., 51., 5., Some((0., share, color))))
        .child(div().absolute().inset_0().flex().items_center().justify_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(color).child(center))
}

fn head(score: Div, title: String, sub: String) -> AnyElement {
    div().flex().items_center().gap(px(12.)).child(score)
        .child(div().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
            .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(sub)))
        .into_any_element()
}

/// Aviso sério: a faixa vermelha do mock, com a ação à direita.
fn alert(text: String, action: Option<Stateful<Div>>) -> AnyElement {
    let bad = theme::danger();
    div().flex().items_center().gap(px(10.)).px(px(10.)).py(px(9.)).rounded(px(10.))
        .bg(linear_gradient(90., linear_color_stop(bad.opacity(0.22), 0.), linear_color_stop(bad.opacity(0.06), 1.)))
        .border_1().border_color(bad.opacity(0.35)).text_size(px(12.5))
        .child(div().size(px(24.)).flex_shrink_0().rounded(px(7.)).bg(bad.opacity(0.3)).flex().items_center().justify_center()
            .text_color(bad).font_weight(FontWeight::BOLD).child("!"))
        .child(div().flex_1().min_w_0().whitespace_normal().child(text))
        .children(action)
        .into_any_element()
}

/// Ponto da máquina; aberto o popover, a onda que se espalha e some.
fn machine_dot(color: Hsla, wave: Option<f32>) -> Div {
    let dot = div().relative().size(px(7.)).flex_shrink_0().rounded_full().bg(color);
    let Some(t) = wave else { return dot };
    let side = 7. * (1. + 1.6 * t);
    let at = (7. - side) / 2.;
    dot.child(div().absolute().left(px(at)).top(px(at)).size(px(side)).rounded_full().bg(color.opacity(0.7 * (1. - t))))
}

fn pills(machines: &[Pill], down: bool, wave: Option<f32>) -> Option<AnyElement> {
    (!machines.is_empty()).then(|| div().flex().flex_wrap().gap(px(6.)).children(machines.iter().map(|pill| {
        let color = match pill.state {
            _ if down && pill.this => theme::danger(),
            MachineState::Ok => theme::success(),
            MachineState::Down => theme::warning(),
            MachineState::Unknown => theme::faint(),
        };
        let text = match &pill.latency { Some(ms) => format!("{} {ms}", pill.label), None => pill.label.clone() };
        div().flex().items_center().gap(px(6.)).px(px(9.)).py(px(4.)).rounded_full().bg(theme::text().opacity(0.05))
            .text_size(px(11.5)).child(machine_dot(color, wave)).child(text)
    })).into_any_element())
}

/// Minigráfico da CPU da sessão (% de um núcleo, de 0 a 100); sem dois pontos, só o espaço.
fn spark(id: String, series: &[f64], color: Hsla) -> AnyElement {
    struct Row { key: SharedString, v: f64 }
    let slot = div().w(px(58.)).h(px(18.)).flex_shrink_0();
    if series.len() < 2 { return slot.into_any_element(); }
    let high = series.iter().copied().fold(100., f64::max);
    let rows: Vec<Row> = series.iter().enumerate().map(|(i, &v)| Row { key: i.to_string().into(), v }).collect();
    slot.child(AreaChart::new(rows).id(SharedString::from(id)).x(|r: &Row| r.key.clone()).x_axis(false).grid(false)
        .y(|r: &Row| r.v).stroke(color).fill(color.opacity(0.18)).linear().y_domain(0., high).y_padding(0., 0.))
        .into_any_element()
}

/// Bloco "Memória do PC" ou "CPU do PC": a barra em três faixas anda do valor anterior ao novo.
fn tile(key: &'static str, title: String, tile: &Tile, still: bool) -> (AnyElement, bool) {
    let (bands, moving, _) = eased(key, &tile.bands, still);
    let colors = band_colors();
    let bar = div().h(px(9.)).w_full().rounded(px(5.)).overflow_hidden().bg(theme::text().opacity(0.07)).flex().gap(px(2.))
        .children(bands.iter().zip(colors).filter(|(share, _)| **share > 0.).map(|(&share, color)| div().h_full().w(relative(share)).bg(color)));
    let legend = div().flex().flex_wrap().gap_x(px(10.)).gap_y(px(2.)).text_size(px(10.5)).text_color(theme::muted())
        .children(band_names().into_iter().zip(colors).zip(&tile.legend).map(|((name, color), value)| div().flex().items_center().gap(px(4.))
            .child(div().size(px(8.)).rounded(px(2.)).bg(color)).child(name)
            .child(div().text_color(theme::text()).font_weight(FontWeight::SEMIBOLD).child(value.clone()))));
    let el = div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).rounded(px(12.)).p(px(10.)).bg(theme::text().opacity(0.04))
        .border_1().border_color(theme::border())
        .child(div().flex().justify_between().gap(px(6.)).text_size(px(11.)).text_color(theme::muted())
            .child(div().min_w_0().truncate().child(title)).child(div().flex_shrink_0().child(tile.total.clone())))
        .child(div().flex().items_baseline().gap(px(5.)).min_w_0()
            .child(div().flex_shrink_0().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(tile.value.clone()))
            .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(tile.note.clone())))
        .child(bar)
        .child(legend)
        .into_any_element();
    (el, moving)
}

/// Os avisos sérios de agora, com o texto da página e o bloco para onde levam, e o "de pé há".
fn serious(snapshot: &StatusSnapshot) -> (Vec<(String, AttentionTarget, bool)>, Option<String>) {
    // Os mesmos textos do bloco de saúde da página, sem montar a página.
    let now = model::snapshot_now(snapshot);
    let items = snapshot.attention.iter().filter(|item| pulse::is_current(item))
        .map(|item| (model::attention_text(item, now), item.target, model::opens_connect(item))).collect();
    (items, model::uptime(snapshot, now))
}

impl Hangar {
    /// A marca do Hangar viva: anel de fora a memória do PC, de dentro a CPU, nas três faixas; brilho no estado e o selo com
    /// os problemas sérios. `anchored`: esta é a cópia à vista (na troca de forma da barra as duas desenham).
    pub(in crate::app) fn render_health_icon(&self, side: f32, anchored: bool, cx: &mut Context<Self>) -> AnyElement {
        let model = pulse::icon(self.status_snapshot(), self.server_down());
        let still = cx.reduce_motion();
        let (scale, growing) = icon_scale(still);
        // O ícone cresce por dentro e a margem negativa segura o lugar dele na barra.
        let (slot, side) = (side, side * scale);
        let target: Vec<f32> = model.memory.iter().chain(&model.cpu).copied().collect();
        let (rings, moving, _) = eased("health-rings", &target, still);
        let code = match model.badge { Badge::None => 0., Badge::Down => -1., Badge::Count(n) => n as f32 };
        let (_, popping, pop) = eased("health-badge", &[code], still);
        let down = model.badge == Badge::Down;
        let shock = down.then(|| if still || !chrome::window_active() { 0.35 } else { phase(SHOCK) });
        let title = tr("status_pulse_title");
        let label = match model.badge {
            Badge::None => title,
            Badge::Down => format!("{title}: {}", tr("status_pulse_down_title")),
            Badge::Count(n) => format!("{title}: {}", bad_text(n)),
        };
        let badge = match model.badge { Badge::None => None, Badge::Down => Some("!".to_owned()), Badge::Count(n) => Some(n.to_string()) };
        let open = self.health_open;
        let tip = label.clone();
        let icon = health_glyph(side, model.glow, &rings[..3], &rings[3..]).id("hangar-health-icon").m(px((slot - side) / 2.))
            .rounded_full().cursor_pointer().hover(|el| el.bg(theme::hover())).when(open, |el| el.bg(theme::selected_row()))
            .role(Role::Button).aria_label(label)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .children(shock.map(|t| {
                let ring = side * (0.9 + 0.7 * t) + 6.;
                let at = (side - ring) / 2.;
                div().absolute().left(px(at)).top(px(at)).size(px(ring)).rounded_full().border_2()
                    .border_color(theme::danger().opacity(0.9 * (1. - t)))
            }))
            .children(badge.map(|text| div().absolute().top(px(-4. - 3. * (1. - pop))).right(px(-6.)).min_w(px(18.)).h(px(18.)).px(px(5.))
                .rounded(px(9.)).bg(theme::danger()).border_2().border_color(theme::background()).opacity(pop)
                .flex().items_center().justify_center().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(on_danger()).child(text)))
            .when(moving || popping || growing, |el| el.child(next_frame()))
            // O único pulso com o popover fechado: mostra uma falha real.
            .when(shock.is_some() && !still && chrome::window_active(), |el| el.child(pulse_frame(false)))
            // O popover mora na raiz, que não redesenha com a barra: o retrato novo chega a ele por aqui.
            .when(open, |el| el.child(canvas(|_, window, _| window.on_next_frame(|_, cx| { motion::tick_root(cx); }), |_, _, _, _| {})
                .absolute().size_0()))
            .on_hover(cx.listener(|_, hovered: &bool, _, cx| { hover_icon(*hovered); cx.notify(); }))
            .on_click(cx.listener(|this, _, _, cx| {
                let open = !this.health_open;
                this.close_popups();
                this.health_open = open;
                cx.notify();
            }));
        let wrap = div().relative().flex_shrink_0().child(icon);
        if anchored { popup::anchor(wrap, HEALTH_ICON).into_any_element() } else { wrap.into_any_element() }
    }

    /// O popover do ícone: o resumo do servidor de pé, o painel curto do servidor fora ou a leitura que ainda não chegou.
    pub(in crate::app) fn render_health_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let still = cx.reduce_motion() || !window.is_window_active();
        let wave = (!still).then(|| phase(MACHINE_PULSE));
        let (body, animate) = if self.server_down() {
            (self.health_down(wave, cx), wave.is_some())
        } else if let Some(snapshot) = self.status_snapshot() {
            let (panel, (items, uptime)) = (pulse::panel(snapshot), serious(snapshot));
            let pulsing = wave.is_some() && !panel.machines.is_empty();
            (self.health_up(panel, items, uptime, wave, cx), pulsing)
        } else {
            (self.health_waiting(cx), false)
        };
        div().p(px(16.)).flex().flex_col().gap(px(12.)).children(body)
            .when(animate, |el| el.child(pulse_frame(true)))
            .into_any_element()
    }

    fn health_up(&self, panel: pulse::Panel, items: Vec<(String, AttentionTarget, bool)>, uptime: Option<String>, wave: Option<f32>,
        cx: &mut Context<Self>) -> Vec<AnyElement> {
        let still = cx.reduce_motion();
        let health = panel.health;
        let (share, color, center, title) = match health.glow {
            Glow::Bad => (0.6, theme::danger(), div().child(health.bad.to_string()).into_any_element(), bad_text(health.bad)),
            Glow::Warn => (0.6, theme::warning(), div().child("!").into_any_element(), tr("status_pulse_busy")),
            Glow::Ok => (1., theme::success(), chrome::small_icon(IconName::Check, 16., theme::success()).into_any_element(), tr("status_all_ok")),
        };
        let sessions = panel.sessions.map(|n| if n == 1 { tr("status_pulse_session_one") } else { tr("status_pulse_sessions").replace("{n}", &n.to_string()) });
        let sub = uptime.into_iter().chain(sessions).collect::<Vec<_>>().join(" · ");
        let mut out = vec![head(score(share, color, center), title, sub)];
        out.extend(items.into_iter().enumerate().map(|(i, (text, target, connect))| {
            let see = div().id(SharedString::from(format!("health-see-{i}"))).flex_shrink_0().cursor_pointer().role(Role::Button)
                .text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::danger()).whitespace_nowrap()
                .child(if connect { tr_shared("status_open_connect", &[]) } else { tr("status_pulse_see") })
                .on_click(cx.listener(move |this, _, window, cx| if connect { this.health_open_connect(window, cx) } else { this.health_open_status(Some(target), window, cx) }));
            alert(text, Some(see))
        }));
        let mut moving = false;
        let tiles: Vec<AnyElement> = [("health-tile-memory", tr("status_pulse_memory"), panel.memory), ("health-tile-cpu", tr("status_pulse_cpu"), panel.cpu)]
            .into_iter().filter_map(|(key, title, data)| data.map(|data| {
                let (el, tile_moving) = tile(key, title, &data, still);
                moving |= tile_moving;
                el
            })).collect();
        if !tiles.is_empty() { out.push(div().flex().flex_col().gap(px(8.)).children(tiles).when(moving, |el| el.child(next_frame())).into_any_element()); }
        if !panel.top.is_empty() { out.push(self.health_top(&panel.top, cx)); }
        out.extend(pills(&panel.machines, false, wave));
        if health.warn > 0 {
            let text = if health.warn == 1 { tr("status_pulse_soft_one") } else { tr("status_pulse_soft_many").replace("{n}", &health.warn.to_string()) };
            out.push(div().id("health-soft").flex().items_center().gap(px(6.)).cursor_pointer().role(Role::Button).text_size(px(11.5))
                .text_color(theme::muted()).hover(|el| el.text_color(theme::text()))
                .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(theme::warning())).child(text)
                .on_click(cx.listener(|this, _, window, cx| this.health_open_status(None, window, cx))).into_any_element());
        }
        out.push(div().flex().justify_end().gap(px(6.))
            .child(Button::new("health-open-status").primary().small().label(tr("status_pulse_open"))
                .on_click(cx.listener(|this, _, window, cx| this.health_open_status(None, window, cx))))
            .into_any_element());
        out
    }

    fn health_top(&self, top: &[Top], cx: &mut Context<Self>) -> AnyElement {
        let agents = band_colors()[1];
        div().flex().flex_col()
            .child(div().flex().justify_between().mb(px(2.)).text_size(px(11.)).text_color(theme::muted())
                .child(tr("status_pulse_top")).child(tr("status_pulse_top_cpu")))
            .children(top.iter().enumerate().map(|(i, item)| {
                let color = if item.cpu > 50. { theme::warning() } else { agents };
                let provider = super::super::orchestration::provider_name(&item.provider);
                let name = item.name.clone();
                div().id(SharedString::from(format!("health-top-{i}"))).flex().items_center().gap(px(8.)).p(px(6.)).rounded(px(8.))
                    .cursor_pointer().hover(|el| el.bg(theme::hover())).role(Role::Button)
                    .aria_label(format!("{} · {provider} · {}", item.name, item.text))
                    .child(div().flex_1().min_w_0().flex().items_baseline().gap(px(4.))
                        .child(div().min_w_0().truncate().text_size(px(12.5)).child(item.name.clone()))
                        .child(div().flex_shrink_0().text_size(px(10.5)).text_color(theme::muted()).child(provider)))
                    .child(spark(format!("health-spark-{i}"), &item.series, color))
                    .child(div().w(px(70.)).flex_shrink_0().flex().flex_col().items_end().gap(px(3.)).text_size(px(11.))
                        .child(item.text.clone())
                        .child(div().h(px(5.)).w_full().rounded(px(3.)).overflow_hidden().bg(theme::text().opacity(0.08))
                            .child(div().h_full().rounded(px(3.)).bg(color).w(relative((item.cpu.clamp(0., 100.) / 100.) as f32)))))
                    .on_click(cx.listener(move |this, _, window, cx| this.health_open_session(&name, window, cx)))
            }))
            .into_any_element()
    }

    /// Servidor fora: nesta máquina, Reiniciar e o conserto pelo agente; de outra, só tentar de novo.
    fn health_down(&mut self, wave: Option<f32>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let local = self.local_probe().is_some();
        if local { self.agent_detect(cx); }
        let silent = self.list_down_since.map_or_else(|| tr("status_down_silent"), |since| silent_for(since.elapsed()));
        let bang = div().child("!").into_any_element();
        // Anda junto do pulso das pílulas: só com o popover aberto e sem movimento reduzido.
        let line = if wave.is_some() { phase(FLATLINE) } else { 1. };
        let mut out = vec![head(score(1., theme::danger(), bang), tr("status_pulse_down_title"), silent), flatline(line),
            alert(tr("status_pulse_down_note"), None)];
        let machines = self.status_snapshot().map(pulse::pills).unwrap_or_default();
        out.extend(pills(&machines, true, wave));
        let buttons = if local {
            let choices = self.agent_choices();
            let fix = choices.get(self.device.status.agent_pick).or(choices.first()).cloned().map(|choice| {
                let account = choice.account.clone().unwrap_or_else(|| tr("status_agent_account_default"));
                let agent = choice.agent;
                // O andamento do agente aparece na página Status, que abre junto.
                fix_button(agent, &account).custom(ButtonCustomVariant::new(cx).color(theme::text().opacity(0.05)).foreground(theme::text())
                    .hover(theme::hover()).active(theme::hover())).on_click(cx.listener(move |this, _, window, cx| {
                    this.agent_start(agent, cx);
                    this.health_open_status(None, window, cx);
                }))
            });
            let bad = theme::danger();
            let start = start_button().custom(ButtonCustomVariant::new(cx).color(bad).foreground(on_danger()).hover(bad.opacity(0.88))
                .active(bad.opacity(0.8))).on_click(cx.listener(|this, _, _, cx| this.local_start(cx)));
            div().flex().flex_wrap().justify_end().gap(px(6.)).children(fix).child(start)
        } else {
            div().flex().justify_end().gap(px(6.))
                .child(Button::new("health-down-retry").outline().small().icon(IconName::RotateCw).label(tr("status_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.status_retry(cx))))
                .child(Button::new("health-open-status").primary().small().label(tr("status_pulse_open"))
                    .on_click(cx.listener(|this, _, window, cx| this.health_open_status(None, window, cx))))
        };
        out.push(buttons.into_any_element());
        out
    }

    /// Antes do primeiro retrato: o carregando, ou a falha da conexão com o tentar de novo.
    fn health_waiting(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(error) = self.status_feed.error.as_ref() else { return vec![popup::skeleton("health", 3).into_any_element()] };
        let (text, _) = failure_text(&self.server_label(cx), error);
        vec![div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text).into_any_element(),
            div().flex().justify_end().child(Button::new("health-retry").outline().small().icon(IconName::RotateCw).label(tr("status_retry"))
                .on_click(cx.listener(|this, _, _, cx| this.status_retry(cx)))).into_any_element()]
    }

    /// "Abrir Status" e "Ver no Status": a página, no bloco do aviso quando há um.
    fn health_open_status(&mut self, target: Option<AttentionTarget>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popups();
        self.open_settings(Page::Status, window, cx);
        if let Some(target) = target { self.status_jump(target, cx); }
    }

    fn health_open_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popups();
        self.open_settings(Page::Connect, window, cx);
    }

    fn health_open_session(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = Target::new(&self.active_key(), name);
        self.close_popups();
        if self.settings.is_some() { self.close_settings(window, cx); }
        self.open_target(&target, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn flatline_draws_left_to_right_and_holds_whole() {
        // Começo: só o primeiro ponto, nada a desenhar.
        assert_eq!(flatline_points(0.), vec![(0., 23.)]);
        // Metade da volta = 210 de 420: depois do pico (177,7 de traço), 32,3 adiante na reta final.
        let half = flatline_points(0.5);
        assert_eq!(half.len(), 6);
        let (x, y) = half[5];
        assert!((x - 172.32).abs() < 0.05 && y == 23., "{x} {y}");
        // O traço tem 357,7; o fim da volta (e o desenho parado) é a linha inteira.
        assert_eq!(flatline_points(1.).last(), Some(&(320., 23.)));
        assert_eq!(flatline_points(0.86).len(), 6);
    }

    #[test]
    fn hover_spring_overshoots_and_settles() {
        assert!(spring(0.).abs() < 1e-6);
        assert!((spring(1.) - 1.).abs() < 1e-6);
        let peak = (0..=100).map(|i| spring(i as f32 / 100.)).fold(0., f32::max);
        assert!(peak > 1. && peak < 1.15, "{peak}");
    }
}
