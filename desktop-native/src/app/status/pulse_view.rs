//! O desenho do ícone vivo e do popover de saúde.
//! Nada aqui pede quadro sem dado novo: anéis, barras e selo andam só quando o valor muda, o choque pulsa só com o
//! servidor fora e a linha de batimento só com o popover aberto.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gpui_kit::component::{chart::AreaChart, tooltip::Tooltip};
use hangar_api::status::{AttentionTarget, MachineState, StatusSnapshot};

use super::*;
use super::agent_view::fix_button;
use super::down::{silent_for, start_button};
use super::model;
use super::pulse::{self, Badge, Glow, Pill, RailItem, Reach, Tile, Top};
use super::super::settings::Page;
use super::super::sidebar::Target;
use crate::i18n::tr_shared;
use crate::tour::anchors::{HEALTH_ICON, HEALTH_MACHINES};

/// Um quadro do choque e da linha de batimento: o bastante para a onda parecer contínua sem redesenhar a 60 quadros.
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
    health_glyph_with_glow(side, Some(glow), memory, cpu)
}

/// Versão limpa dos anéis de memória/CPU sem a sombra externa de brilho, para cartões com clipping de rolagem.
pub(crate) fn health_glyph_clean(side: f32, memory: &[f32], cpu: &[f32]) -> Div {
    health_glyph_with_glow(side, None, memory, cpu)
}

fn health_glyph_with_glow(side: f32, glow: Option<Glow>, memory: &[f32], cpu: &[f32]) -> Div {
    let (stroke, outer, inner, inset) = (side * 0.074, side * 0.968, side * 0.726, side * 0.1);
    let (memory, cpu) = (arcs(memory), arcs(cpu));
    div().relative().size(px(side)).flex_shrink_0().flex().items_center().justify_center()
        // O brilho do mock (`filter: blur(10px)`, opacidade .55): só a sombra de um círculo sem fundo. A sombra do GPUI
        // usa metade do raio como desvio, então o dobro do blur do CSS; mais apertado, o brilho vira um disco que cobre os anéis.
        .when_some(glow, |el, g| {
            let glow = glow_color(g);
            el.child(div().absolute().left(px(inset)).top(px(inset)).size(px(side - 2. * inset)).rounded_full()
                .shadow(vec![BoxShadow { color: glow.opacity(0.5), offset: point(px(0.), px(0.)), blur_radius: px(side * 0.53),
                    spread_radius: px(0.), inset: false }]))
        })
        .child(rings(memory, cpu, outer, inner, stroke))
        .child(chrome::hangar_mark(side * 0.47, theme::text()))
}

/// Os dois anéis das faixas, a memória por fora e a CPU por dentro, sobre a caixa inteira de quem os leva.
fn rings(memory: Vec<(f32, f32, Hsla)>, cpu: Vec<(f32, f32, Hsla)>, outer: f32, inner: f32, stroke: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        chrome::paint_ring_on(bounds, outer, stroke, band_track(), &memory, window);
        chrome::paint_ring_on(bounds, inner, stroke, band_track(), &cpu, window);
    }).absolute().inset_0()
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

/// A largura do trilho das máquinas à esquerda do popover.
const RAIL_WIDTH: f32 = 120.;
/// O popover de saúde com o trilho: a largura dos outros (`chrome::popover`) mais a do trilho.
pub(crate) const HEALTH_WIDE_WIDTH: f32 = 454. + RAIL_WIDTH;

fn bad_at(n: usize, machine: &str) -> String {
    let text = if n == 1 { tr("status_pulse_bad_at_one") } else { tr("status_pulse_bad_at_many").replace("{n}", &n.to_string()) };
    text.replace("{machine}", machine)
}

/// O nome acessível e a dica de uma máquina do trilho e dos chips.
fn machine_text(item: &RailItem) -> String {
    match (item.reach, item.icon.badge) {
        (Reach::Unreachable, _) => tr("status_peer_unreachable").replace("{machine}", &item.label),
        (Reach::Failed, _) => tr("status_peer_no_answer_short").replace("{machine}", &item.label),
        (_, Badge::Count(n)) => format!("{} · {}", item.label, bad_text(n)),
        _ => item.label.clone(),
    }
}

/// Os anéis pequenos da máquina (memória por fora, CPU por dentro, as mesmas faixas do ícone) e o número vermelho;
/// fora de alcance, vazios e apagados.
fn machine_rings(item: &RailItem, side: f32) -> Div {
    let (memory, cpu) = (arcs(&item.icon.memory), arcs(&item.icon.cpu));
    let (stroke, outer, inner) = (side * 0.08, side * 0.9, side * 0.63);
    let count = match item.icon.badge { Badge::Count(n) => Some(n), _ => None };
    div().relative().size(px(side)).flex_shrink_0().when(item.reach == Reach::Unreachable, |el| el.opacity(0.45))
        .child(rings(memory, cpu, outer, inner, stroke))
        .children(count.map(|n| div().absolute().top(px(-4.)).right(px(-7.)).min_w(px(15.)).h(px(15.)).px(px(3.)).rounded(px(8.))
            .bg(theme::danger()).border_1().border_color(theme::background()).flex().items_center().justify_center()
            .text_size(px(9.)).font_weight(FontWeight::BOLD).text_color(on_danger()).child(n.to_string())))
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

/// `id` da máquina escolhida: `None` é esta.
fn picked(item: &RailItem, pick: Option<&str>) -> bool { if item.this { pick.is_none() } else { pick == Some(item.id.as_str()) } }

/// Minigráfico da CPU da sessão (% de um núcleo, de 0 a 100); sem dois pontos, só o espaço.
fn spark(id: String, series: &[f64], color: Hsla) -> AnyElement {
    struct Row { key: SharedString, v: f64 }
    let slot = div().w(relative(0.22)).h(px(30.)).flex_shrink_0();
    if series.len() < 2 { return slot.into_any_element(); }
    let high = series.iter().copied().fold(3., f64::max);
    let rows: Vec<Row> = series.iter().enumerate().map(|(i, &v)| Row { key: i.to_string().into(), v }).collect();
    slot.child(AreaChart::new(rows).id(SharedString::from(id)).x(|r: &Row| r.key.clone()).x_axis(false).grid(false)
        .y(|r: &Row| r.v).stroke(color).fill(color.opacity(0.18)).linear().y_domain(0., high * 1.12).y_padding(0., 0.))
        .into_any_element()
}

/// Bloco "Memória do PC" ou "CPU do PC": a barra em três faixas anda do valor anterior ao novo.
fn tile(key: &'static str, title: String, tile: &Tile, still: bool) -> (AnyElement, bool) {
    let (bands, moving, _) = eased(key, &tile.bands, still);
    let colors = band_colors();
    let bar = div().h(px(5.)).w_full().rounded_full().overflow_hidden().bg(band_track()).flex()
        .children(bands.iter().zip(colors).filter(|(share, _)| **share > 0.).map(|(&share, color)| div().h_full().w(relative(share)).bg(color)));
    let (value, total) = match &tile.memory_percent {
        Some(percent) => (percent.clone(), format!("{} {}", tile.value, tile.total)),
        None => (tile.value.clone(), tile.total.clone()),
    };
    let el = div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).rounded(px(11.)).px(px(12.)).py(px(9.)).bg(theme::text().opacity(0.04))
        .border_1().border_color(theme::border())
        .child(div().text_size(px(12.)).text_color(theme::muted()).child(title))
        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(value))
        .child(div().min_w_0().text_size(px(11.5)).text_color(theme::muted()).whitespace_normal().child(total))
        .child(bar.mt(px(4.)))
        .into_any_element();
    (el, moving)
}

/// O trilho em si, com os itens de `rail_item`.
pub(crate) fn rail_column(items: impl IntoIterator<Item = Stateful<Div>>) -> Stateful<Div> {
    div().id("health-rail").min_h_0().overflow_y_scroll().w(px(RAIL_WIDTH)).flex_shrink_0().flex().flex_col().gap(px(4.)).px(px(6.)).py(px(12.)).rounded_l(px(12.))
        .bg(theme::text().opacity(0.03)).border_r_1().border_color(theme::border()).role(Role::TabList).aria_label(tr("status_machines_title"))
        .children(items)
}

/// Uma máquina do trilho. Na página larga o estado fica ao lado dos anéis.
pub(crate) fn rail_item(i: usize, item: &RailItem, on: bool, wide: bool) -> Stateful<Div> {
    let text = machine_text(item);
    let (color, state) = match item.reach {
        Reach::Unreachable => (theme::warning(), tr("status_peer_down")),
        Reach::Failed => (theme::muted(), tr("status_machine_unknown")),
        Reach::Loading => (theme::muted(), tr("loading")),
        Reach::Ready if item.this => (theme::success(), tr("status_machine_this")),
        Reach::Ready => (theme::success(), tr("status_machine_up")),
    };
    let label = div().min_w_0().text_color(if on { theme::text() } else { theme::muted() })
        .child(div().whitespace_normal().font_weight(FontWeight::MEDIUM).child(item.label.clone()))
        .when(wide, |el| el.flex_1().text_size(px(12.5)).child(div().flex().items_center().gap(px(5.)).mt(px(3.)).text_size(px(11.5))
            .child(machine_dot(color, None)).child(div().min_w_0().truncate().child(state))))
        .when(!wide, |el| el.w_full().text_size(px(11.)).text_center());
    div().id(SharedString::from(format!("health-rail-{i}"))).relative().cursor_pointer().role(Role::Tab).aria_selected(on).aria_label(text.clone())
        .focusable().tab_stop(true).focus_visible(|el| el.border_color(theme::accent_focus()))
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        .w_full().flex_shrink_0().flex().items_center().gap(px(if wide { 9. } else { 3. })).px(px(if wide { 8. } else { 3. })).py(px(7.))
        .when(!wide, |el| el.flex_col()).rounded(px(10.)).border_1().border_color(transparent_black())
        .map(|el| if on { el.bg(theme::accent_dim()).border_color(theme::accent().opacity(0.28)) } else { el.hover(|el| el.bg(theme::hover())) })
        .child(machine_rings(item, 32.)).child(label)
}

/// O que um clique do corpo do popover faz; quem desenha só para ver (a animação da novidade) não liga nada.
pub(crate) enum HealthAct { See(AttentionTarget), Connect, Soft, Session(String), Sessions, Open }

pub(crate) type HealthClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(super) fn session_count(n: u32) -> String {
    if n == 1 { tr("status_pulse_session_one") } else { tr("status_pulse_sessions").replace("{n}", &n.to_string()) }
}

pub(super) fn machine_heading(machine: String, health: pulse::Health, sub: String, compact: bool) -> Div {
    let (color, title) = match health.glow {
        Glow::Bad => (theme::danger(), bad_text(health.bad)),
        Glow::Warn => (theme::warning(), tr("status_pulse_busy")),
        Glow::Ok => (theme::success(), tr("status_all_ok")),
    };
    div().flex().flex_col().min_w_0().gap(px(3.))
        .child(div().flex().flex_wrap().items_center().gap(px(8.))
            .child(div().text_size(px(if compact { 16. } else { 20. })).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(machine))
            .child(div().flex().items_center().gap(px(5.)).text_color(color).text_size(px(12.))
                .child(chrome::small_icon(if health.glow == Glow::Ok { IconName::Check } else { IconName::TriangleAlert }, 14., color)).child(title)))
        .when(!sub.is_empty(), |el| el.child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(sub)))
}

/// O corpo do popover com a máquina de pé: cabeçalho, avisos sérios, memória e CPU, sessões que mais gastam, avisos leves
/// e "Abrir Status". `remote`: o nome da outra máquina mostrada, cujas sessões não abrem. `keys`: as das barras que andam.
/// `machines`: as pílulas das máquinas, quando não há trilho.
#[allow(clippy::too_many_arguments)]
pub(crate) fn health_body(panel: pulse::Panel, items: Vec<model::AttentionItem>, uptime: Option<String>, remote: Option<String>, still: bool,
    keys: [&'static str; 2], machines: Option<AnyElement>, mut wire: impl FnMut(HealthAct) -> Option<HealthClick>) -> Vec<AnyElement> {
    let health = panel.health;
    let machine = remote.clone().unwrap_or(panel.machine);
    let sessions = panel.sessions.map(session_count);
    let sub = uptime.into_iter().chain(sessions).collect::<Vec<_>>().join(" · ");
    let mut out = vec![machine_heading(machine, health, sub, true).into_any_element()];
    for (i, model::AttentionItem { text, target, connect, .. }) in items.into_iter().enumerate() {
        // O Connect de outra máquina se vê no Status dela: a página do Connect daqui é a deste servidor.
        let connect = connect && remote.is_none();
        let see = div().id(SharedString::from(format!("health-see-{i}"))).flex_shrink_0().cursor_pointer().role(Role::Button)
            .text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::danger()).whitespace_nowrap()
            .child(if connect { tr_shared("status_open_connect", &[]) } else { tr("status_pulse_see") });
        let act = if connect { HealthAct::Connect } else { HealthAct::See(target) };
        out.push(alert(text, Some(match wire(act) { Some(click) => see.on_click(click), None => see })));
    }
    let mut tiles = Vec::new();
    let mut moving = false;
    for (key, title, data) in [(keys[0], "status_server_memory", &panel.memory), (keys[1], "status_cpu_now", &panel.cpu)] {
        if let Some(data) = data {
            let (el, tile_moving) = tile(key, tr_shared(title, &[]), data, still);
            moving |= tile_moving;
            tiles.push(el);
        }
    }
    if !tiles.is_empty() { out.push(div().flex().gap(px(10.)).children(tiles).when(moving, |el| el.child(next_frame())).into_any_element()); }
    if let (Some(memory), Some(cpu)) = (panel.memory, panel.cpu) {
        let rows = model::BANDS.into_iter().zip(memory.legend).zip(cpu.legend).map(|((band, mem), cpu)| (band, mem, cpu));
        out.push(view::band_table(rows, memory.free, cpu.free).into_any_element());
    }
    if let Some(n) = panel.sessions {
        let clicks: Vec<_> = panel.top.iter().map(|item| remote.is_none().then(|| wire(HealthAct::Session(item.name.clone()))).flatten()).collect();
        out.push(top_block(&panel.top, clicks, wire(HealthAct::Sessions), n == 0).pt(px(10.)).border_t_1().border_color(theme::border()).into_any_element());
    }
    out.extend(machines);
    let mut footer = div().flex().flex_wrap().items_center().justify_between().gap(px(6.)).pt(px(10.)).border_t_1().border_color(theme::border());
    if health.warn > 0 {
        let text = if health.warn == 1 { tr("status_pulse_soft_one") } else { tr("status_pulse_soft_many").replace("{n}", &health.warn.to_string()) };
        let soft = action_link("health-soft", text).text_color(theme::warning());
        footer = footer.child(match wire(HealthAct::Soft) { Some(click) => soft.on_click(click), None => soft });
    } else if health.bad == 0 {
        footer = footer.child(div().text_size(px(12.)).text_color(theme::muted()).child(tr_shared("status_no_warnings", &[])));
    }
    let open = Button::new("health-open-status").primary().small()
        .label(remote.map_or_else(|| tr("status_pulse_open"), |machine| tr("status_pulse_open_at").replace("{machine}", &machine)));
    out.push(footer.child(div().ml_auto().child(match wire(HealthAct::Open) { Some(click) => open.on_click(click), None => open })).into_any_element());
    out
}

/// O mesmo resumo de sessões no popover e na visão geral. As de outra máquina só informam.
pub(super) fn top_block(top: &[Top], clicks: Vec<Option<HealthClick>>, all: Option<HealthClick>, empty: bool) -> Div {
    let agents = band_colors()[1];
    let see = action_link("health-all-sessions", tr_shared("status_open_all", &[]));
    div().flex().flex_col()
        .child(div().flex().items_center().justify_between().mb(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
            .child(tr_shared("status_sessions_cpu", &[])).child(match all { Some(click) => see.on_click(click), None => see }))
        .when(top.is_empty(), |el| el.child(div().py(px(10.)).text_size(px(12.)).text_color(theme::muted())
            .child(if empty { tr("status_sessions_none") } else { tr_shared("status_no_reading", &[]) })))
        .children(top.iter().zip(clicks).enumerate().map(|(i, (item, click))| {
            let hot = item.cpu > 50.;
            let color = if hot { theme::warning() } else { agents };
            let provider = super::super::orchestration::provider_name(&item.provider);
            let row = div().id(SharedString::from(format!("health-top-{i}"))).flex().items_center().gap(px(10.)).py(px(5.)).px(px(7.)).rounded(px(8.))
                .when(hot, |el| el.bg(theme::accent_dim()))
                .when(click.is_some(), |el| el.cursor_pointer().hover(|el| el.bg(theme::hover())).role(Role::Button).focusable().tab_stop(true)
                    .focus_visible(|el| el.border_1().border_color(theme::accent_focus())))
                .aria_label(format!("{} · {provider} · {}", item.name, item.text))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().min_w_0().whitespace_normal().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(item.name.clone()))
                    .child(div().text_size(px(11.5)).text_color(theme::muted()).child(provider)))
                .child(spark(format!("health-spark-{i}"), &item.series, color))
                .child(div().w(px(62.)).flex_shrink_0().flex().flex_col().items_end().gap(px(4.)).text_size(px(12.5))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(color).child(item.text.clone()))
                    .child(div().h(px(5.)).w_full().rounded_full().overflow_hidden().bg(band_track())
                        .child(div().h_full().rounded_full().bg(color).w(relative((item.cpu.clamp(0., 100.) / 100.) as f32)))));
            match click { Some(click) => row.on_click(click), None => row }
        }))
}

fn action_link(id: &'static str, text: String) -> Stateful<Div> {
    div().id(id).role(Role::Button).aria_label(text.clone()).focusable().tab_stop(true).cursor_pointer()
        .focus_visible(|el| el.border_1().border_color(theme::accent_focus()))
        .text_size(px(12.)).text_color(theme::accent_text()).hover(|el| el.text_color(theme::text())).child(text)
}

/// Os avisos sérios de agora, com o texto da página e o bloco para onde levam, e o "de pé há".
pub(crate) fn serious(snapshot: &StatusSnapshot) -> (Vec<model::AttentionItem>, Option<String>) {
    // Os mesmos textos do bloco de saúde da página, sem montar a página.
    let now = model::snapshot_now(snapshot);
    let items = snapshot.attention.iter().filter(|item| pulse::is_current(item))
        .map(|item| model::attention_item(item, now)).collect();
    (items, model::uptime(snapshot, now))
}

impl Hangar {
    /// A marca do Hangar viva: anel de fora a memória do PC, de dentro a CPU, nas três faixas; brilho no estado e o selo com
    /// os problemas sérios. `anchored`: esta é a cópia à vista (na troca de forma da barra as duas desenham).
    pub(in crate::app) fn render_health_icon(&self, side: f32, anchored: bool, cx: &mut Context<Self>) -> AnyElement {
        let health = self.health_icon();
        let model = health.icon;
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
            Badge::Count(n) if health.remote.is_empty() => format!("{title}: {}", bad_text(n)),
            // Onde estão: os desta máquina primeiro, depois os de cada outra pelo nome.
            Badge::Count(_) => {
                let mine = match health.local.badge { Badge::Count(n) => Some(bad_text(n)), _ => None };
                let parts: Vec<String> = mine.into_iter().chain(health.remote.iter().map(|(machine, n)| bad_at(*n, machine))).collect();
                format!("{title}: {}", parts.join(" · "))
            }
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
                // Abre sempre nesta máquina, e as outras chegam já, sem esperar o relógio.
                if open {
                    this.status_feed.peers.selected = None;
                    this.device.status.popover_scroll.set_offset(point(px(0.), px(0.)));
                    this.status_peers_now();
                }
                cx.notify();
            }));
        let wrap = div().relative().flex_shrink_0().child(icon);
        if anchored { popup::anchor(wrap, HEALTH_ICON).into_any_element() } else { wrap.into_any_element() }
    }

    /// O popover mais largo, com o trilho das máquinas: só com duas ou mais, mesmo se o servidor ativo estiver fora.
    pub(in crate::app) fn health_wide(&self) -> bool { !self.health_rail().is_empty() }

    /// O popover do ícone: o resumo do servidor de pé, o painel curto do servidor fora ou a leitura que ainda não chegou.
    /// Com outras máquinas, o trilho à esquerda troca o corpo inteiro para a escolhida.
    pub(in crate::app) fn render_health_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let still = cx.reduce_motion() || !window.is_window_active();
        let wave = (!still).then(|| phase(MACHINE_PULSE));
        let down = self.server_down();
        let rail = self.health_rail().to_vec();
        let pick = self.status_feed.peers.selected.clone()
            .filter(|id| rail.iter().any(|item| !item.this && item.id == *id))
            .or_else(|| (!self.status_is_preview() && self.active_invite())
                .then(|| self.status_own_servers().into_iter().next().map(|s| s.id))
                .flatten());
        let (mut body, animate) = if let Some(id) = pick.as_deref() {
            let label = self.status_peer_label(id);
            let body = match self.status_peer_reading(id, false) {
                (_, Some(snapshot)) => {
                    let (panel, (items, uptime)) = (pulse::panel(snapshot), serious(snapshot));
                    self.health_up(panel, items, uptime, Some(label), None, cx)
                }
                (reach @ (Reach::Failed | Reach::Unreachable), _) => self.health_peer_failed(id, label, reach == Reach::Failed, cx),
                _ => vec![popup::skeleton("health", 3).into_any_element()],
            };
            (body, false)
        } else if down {
            (self.health_down(wave, cx), wave.is_some())
        } else if let Some(snapshot) = self.status_snapshot() {
            let (panel, (items, uptime)) = (pulse::panel(snapshot), serious(snapshot));
            // Uma máquina só, sem trilho: as pílulas de antes, com o estado e a latência de cada uma.
            let machines = if rail.is_empty() { pills(&pulse::pills(snapshot), false, wave) } else { None };
            let pulsing = wave.is_some() && machines.is_some();
            (self.health_up(panel, items, uptime, None, machines, cx), pulsing)
        } else {
            (self.health_waiting(cx), false)
        };
        if (pick.is_some() || !down) && self.status_reading(pick.as_deref(), false).is_none() {
            let label = pick.as_deref().map_or_else(|| tr("status_pulse_open"),
                |id| tr("status_pulse_open_at").replace("{machine}", &self.status_peer_label(id)));
            body.push(div().flex().justify_end().child(Button::new("health-peer-status").primary().small().label(label)
                .on_click(cx.listener(|this, _, window, cx| this.health_open_status(None, window, cx)))).into_any_element());
        }
        let limit = (f32::from(window.viewport_size().height) - 90.).max(120.);
        let title = div().flex().items_center().justify_between().gap(px(8.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
            .child(tr("status_title")).when((pick.is_some() || !down) && self.status_reading(pick.as_deref(), false).is_some(), |el|
                el.child(self.status_refresh_button(pick.as_deref(), false, cx)));
        let column = div().id("health-content").max_h(px(limit)).overflow_y_scroll()
            .child(div().p(px(16.)).flex().flex_col().gap(px(10.)).child(title).children(body))
            .when(animate, |el| el.child(pulse_frame(true)));
        if rail.is_empty() { return column.into_any_element(); }
        // Uma falha ocupa poucas linhas, mas a lista de máquinas precisa continuar acessível.
        let column = column.min_h(px(limit.min(486.)));
        let rail_width = RAIL_WIDTH.min(f32::from(window.viewport_size().width) * 0.23);
        div().relative().pl(px(rail_width)).child(div().absolute().left_0().top_0().bottom_0().w(px(rail_width)).flex()
            .child(self.health_rail_view(&rail, pick.as_deref(), cx))).child(column).into_any_element()
    }

    /// O trilho: uma máquina por linha, com os anéis e o nome; clicar troca o popover para ela.
    fn health_rail_view(&self, rail: &[RailItem], pick: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        popup::anchor(rail_column(rail.iter().enumerate().map(|(i, item)| {
            let id = (!item.this).then(|| item.id.clone());
            rail_item(i, item, picked(item, pick), false).on_click(cx.listener(move |this, _, _, cx| {
                this.status_feed.peers.selected = id.clone();
                this.device.status.popover_scroll.scroll_to_item(i);
                match &id { Some(id) => this.status_peer_now(id, false), None => { this.status_peers_poll(); } }
                this.notify_areas(panes::AreaSet::NAV | panes::AreaSet::TOP, cx);
            }))
        })).w_full().track_scroll(&self.device.status.popover_scroll), HEALTH_MACHINES).into_any_element()
    }

    pub(super) fn status_machine_rail(&self, width: f32, cx: &mut Context<Self>) -> Option<(f32, AnyElement)> {
        let rail = self.health_rail();
        if rail.is_empty() { return None; }
        let pick = self.status_feed.peers.page.as_deref();
        let wide = width >= 720.;
        let rail_width = if wide { 184. } else { 100. };
        let list = div().id("status-machines").role(Role::TabList).aria_label(tr("status_machines_title"))
            .flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.)).px(px(8.))
            .track_scroll(&self.device.status.rail_scroll)
            .children(rail.iter().enumerate().map(|(i, item)| {
                let id = (!item.this).then(|| item.id.clone());
                rail_item(i, item, picked(item, pick), wide)
                    .on_click(cx.listener(move |this, _, _, cx| this.status_page_pick(id.clone(), false, cx)))
            }));
        let show = self.status_reading(pick, true).is_some_and(|s| s.machines.is_some());
        let sidebar = div().flex().flex_col().flex_shrink_0().w(px(rail_width)).h_full().min_h_0().border_r_1().border_color(theme::border())
            .bg(theme::text().opacity(0.025))
            .child(div().flex().items_center().justify_between().px(px(if wide { 14. } else { 6. })).py(px(14.))
                .text_size(px(if wide { 13. } else { 11. })).font_weight(FontWeight::SEMIBOLD).child(tr("status_machines_title"))
                .child(div().text_color(theme::muted()).child(rail.len().to_string())))
            .child(list)
            .when(show, |el| el.child(div().p(px(8.)).border_t_1().border_color(theme::border())
                .child(Button::new("status-sidebar-machines").small().ghost().w_full().h_auto().min_h(px(34.))
                    .accessibility_label(tr_shared("status_machines_versions", &[]))
                    .child(div().whitespace_normal().text_size(px(12.)).child(tr_shared("status_machines_versions", &[])))
                    .on_click(cx.listener(|this, _, _, cx| this.status_select(this.device.status.tab, Some(StatusDetail::Machines), cx))))));
        Some((rail_width, sidebar.into_any_element()))
    }

    pub(super) fn status_refresh_button(&self, peer: Option<&str>, page: bool, cx: &mut Context<Self>) -> Button {
        let label = tr_shared("status_refresh", &[]);
        let (busy, failed) = match peer {
            Some(id) => (self.status_feed.peers.busy(id), self.status_feed.peers.refresh_failed(id)),
            None => (!self.status_live() && (!self.status_feed.failed || self.status_feed.manual_refresh) && self.status_feed.error.is_none(),
                self.status_feed.refresh_failed()),
        };
        let age = self.status_reading(peer, page).and_then(|s| model::reading_age(s, chrono::Utc::now()));
        let text = if busy { tr("accounts_refreshing") } else { age.unwrap_or_else(|| label.clone()) };
        let peer = peer.map(str::to_owned);
        Button::new("status-refresh").small().outline().icon(IconName::RotateCw).disabled(busy)
            .accessibility_label(format!("{label} · {text}")).tooltip(label).label(text)
            .when(failed, |el| el.child(chrome::small_icon(IconName::TriangleAlert, 14., theme::warning())).tooltip(tr("status_error_title")))
            .on_click(cx.listener(move |this, _, _, cx| {
                match peer.as_deref() {
                    Some(id) => this.status_peer_now(id, true),
                    None => this.status_connect(true),
                }
                this.status_redraw(true, cx);
            }))
    }

    /// A outra máquina não mandou o retrato: o cabeçalho com o nome dela e, se ela está de pé na lista desta, o tentar de
    /// novo (fora do ar, não há o que pedir). Neutro: é falha de acompanhamento, não ação da pessoa nem este servidor parado.
    fn health_peer_failed(&self, id: &str, label: String, retry: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = id.to_owned();
        let center = chrome::small_icon(IconName::Clock, 16., theme::muted()).into_any_element();
        let sub = if retry { tr("status_peer_no_answer") } else { tr("status_peer_down") };
        let mut out = vec![head(score(1., theme::faint(), center), label, sub)];
        if retry {
            out.push(div().flex().justify_end().child(Button::new("health-peer-retry").outline().small().icon(IconName::RotateCw).label(tr("status_retry"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.status_peer_now(&id, true);
                    this.notify_areas(panes::AreaSet::NAV | panes::AreaSet::TOP, cx);
                }))).into_any_element());
        }
        out
    }

    /// `remote`: o nome da outra máquina mostrada; sem as ações deste servidor e sem abrir as sessões dela.
    fn health_up(&self, panel: pulse::Panel, items: Vec<model::AttentionItem>, uptime: Option<String>, remote: Option<String>,
        machines: Option<AnyElement>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut panel = panel;
        if panel.machine.is_empty() && remote.is_none() { panel.machine = self.server_label(cx); }
        health_body(panel, items, uptime, remote, cx.reduce_motion(), ["health-tile-memory", "health-tile-cpu"], machines, |act| {
            let click: HealthClick = match act {
                HealthAct::See(target) => Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| this.health_open_status(Some(target), window, cx))),
                HealthAct::Connect => Box::new(cx.listener(|this, _: &ClickEvent, window, cx| this.health_open_connect(window, cx))),
                HealthAct::Soft => Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.health_open_status(None, window, cx);
                    this.device.status.detail_page = Some(StatusDetail::Alerts);
                })),
                HealthAct::Sessions => Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.health_open_status(None, window, cx);
                    this.status_all_sessions(cx);
                })),
                HealthAct::Open => Box::new(cx.listener(|this, _: &ClickEvent, window, cx| this.health_open_status(None, window, cx))),
                HealthAct::Session(name) => Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| this.health_open_session(&name, window, cx))),
            };
            Some(click)
        })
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
        // Sem trilho (uma máquina só no app), mantém as pílulas do último retrato.
        if self.health_rail().is_empty() {
            let machines = self.status_snapshot().map(pulse::pills).unwrap_or_default();
            out.extend(pills(&machines, true, wave));
        }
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
                .child(Button::new("health-open-status").outline().small().label(tr("status_pulse_open"))
                    .on_click(cx.listener(|this, _, window, cx| this.health_open_status(None, window, cx))))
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

    /// "Abrir Status" e "Ver no Status": a página, na máquina escolhida no trilho e no bloco do aviso quando há um.
    fn health_open_status(&mut self, target: Option<AttentionTarget>, window: &mut Window, cx: &mut Context<Self>) {
        let pick = self.status_feed.peers.selected.clone();
        self.close_popups();
        self.open_settings(Page::Status, window, cx);
        if pick.is_some() { self.status_page_pick(pick, false, cx); }
        self.device.status.tab = StatusTab::Overview;
        self.device.status.detail_page = None;
        if let Some(target) = target { self.status_jump(target, cx); }
    }

    pub(super) fn health_open_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
