//! Os subagentes dentro do bloco do estilo Etapas: a linha do trabalho se divide na chamada, cada um segue no ramo da cor dele e
//! todos voltam para a linha quando o último termina.
use super::*;
use super::{agent_group::{AgentLine, AgentPhase, STEPS, chevron, group_time}, capsule_look::timeline_step, chrome::{keyed_view, motion_allowed, pulse, pulse_phase},
    panes::Area, steps_look::{StepText, fold, step_label, tile, work_icon, work_of}, working_orb::paint_dot};
use std::{cell::{Cell, RefCell}, f32::consts::{PI, TAU}, rc::Rc};

/// Centro dos ícones do bloco, de onde os ramos saem.
const RAIL: f32 = 11.;
const FIRST_LANE: f32 = 21.;
const LANE_GAP: f32 = 18.;
/// Largura de todos os ramos juntos: com muitos subagentes eles se apertam em vez de empurrar o texto.
const LANES_MAX: f32 = 90.;
const CALL_ROW: f32 = 30.;
const AGENT_ROW: f32 = 34.;
const STEP_ROW: f32 = 25.;
const ENDING_LINE: f32 = 19.;
const MARK: f32 = 20.;
const MARK_GAP: f32 = 8.;
/// Altura da curva que sai da linha e da que volta a ela.
const BEND: f32 = 18.;
/// Com mais subagentes que isto, as ações de cada um nascem fechadas.
const OPEN_UP_TO: usize = 3;

const DRAW: motion::Spec = motion::ROW_IN.lasting(650);
const BACK: motion::Spec = motion::ROW_IN.lasting(520);
const MARK_WAVE: Duration = Duration::from_millis(1100);
const PULSE_FALL: Duration = Duration::from_millis(1800);

/// Os nove quadradinhos de cada subagente, da esquerda para a direita e de cima para baixo.
const PATTERNS: [u16; 6] = [0b101_010_111, 0b010_111_011, 0b110_011_101, 0b011_110_010, 0b111_101_010, 0b001_111_110];

fn lane_x(n: usize, count: usize) -> f32 {
    RAIL + FIRST_LANE + n as f32 * LANE_GAP.min(LANES_MAX / count.saturating_sub(1).max(1) as f32)
}

/// Onde começa o desenho do subagente, à direita do último ramo.
fn indent(count: usize) -> f32 { lane_x(count.saturating_sub(1), count) + 20. }

type Spot = (f32, f32);

fn bend(from: Spot, out: Spot, back: Spot, to: Spot) -> Vec<Spot> {
    const PARTS: usize = 14;
    (0..=PARTS).map(|n| {
        let t = n as f32 / PARTS as f32;
        let u = 1. - t;
        let at = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3. * u * u * t * b + 3. * u * t * t * c + t * t * t * d;
        (at(from.0, out.0, back.0, to.0), at(from.1, out.1, back.1, to.1))
    }).collect()
}

/// O começo do caminho, até `share` do comprimento dele.
fn cut(spots: &[Spot], share: f32) -> Vec<Spot> {
    let length = |a: Spot, b: Spot| (b.0 - a.0).hypot(b.1 - a.1);
    let mut left = spots.windows(2).map(|pair| length(pair[0], pair[1])).sum::<f32>() * share.clamp(0., 1.);
    let mut out: Vec<Spot> = spots.first().copied().into_iter().collect();
    for pair in spots.windows(2) {
        let (from, to, part) = (pair[0], pair[1], length(pair[0], pair[1]));
        if part <= left { out.push(to); left -= part; continue; }
        if left > 0. { let t = left / part; out.push((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)); }
        break;
    }
    out
}

fn stroke(spots: &[Spot], width: f32, color: Hsla, dash: Option<[f32; 2]>, window: &mut Window) {
    if spots.len() < 2 { return; }
    let options = StrokeOptions { line_width: width, line_cap: LineCap::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    if let Some(dash) = dash { path = path.dash_array(&dash.map(px)); }
    for (n, &(x, y)) in spots.iter().enumerate() {
        let at = point(px(x), px(y));
        if n == 0 { path.move_to(at) } else { path.line_to(at) }
    }
    if let Ok(path) = path.build() { window.paint_path(path, color); }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop { Call, Back, Agent(usize), Step(usize) }

/// A altura de cada parada dos ramos, gravada no desenho das linhas; o falso é a parada recortada, que não aparece.
type Stops = Rc<RefCell<Vec<(Stop, f32, bool)>>>;

fn probe(stops: &Stops, stop: Stop, top: f32, height: f32) -> impl IntoElement + use<> {
    let stops = stops.clone();
    canvas(move |bounds, window, _| {
        let seen = window.content_mask().bounds.contains(&bounds.center());
        stops.borrow_mut().push((stop, f32::from(bounds.center().y), seen));
    }, |_, _, _, _| {}).absolute().top(px(top)).left_0().w(px(1.)).h(px(height))
}

struct Lanes { done: Vec<bool>, draw: f32, back: f32, last: bool }

/// Os ramos atrás das linhas, das alturas que elas gravaram neste desenho.
fn lanes(stops: Stops, look: Lanes) -> impl IntoElement {
    let (rail, hole) = (theme::border_strong(), theme::work_fill());
    let count = look.done.len();
    let colors: Vec<Hsla> = (0..count).map(theme::agent_tint).collect();
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let stops = stops.borrow();
        let height = |stop: Stop| stops.iter().find(|(kind, ..)| *kind == stop).map(|(_, y, _)| *y);
        let (left, bottom) = (f32::from(bounds.left()), f32::from(bounds.bottom()));
        let Some(call) = height(Stop::Call) else { return };
        let back = height(Stop::Back).filter(|_| look.back > 0.);
        let rail_end = back.map_or(bottom + if look.last { 0. } else { 8. }, |y| y - 13.);
        let main = [(left + RAIL, call + 13.), (left + RAIL, call + 13. + (rail_end - call - 13.).max(0.) * look.draw)];
        stroke(&main, 1.4, rail, Some([2., 4.]), window);
        for n in (0..count).rev() {
            let (x, color) = (left + lane_x(n, count), colors[n]);
            let from = (left + RAIL, call + 12.);
            let down = (x, from.1 + BEND);
            let floor = back.map_or(bottom - 6., |y| y - 26.).max(down.1);
            let mut path = bend(from, (from.0, from.1 + 12.), (x, from.1 + 2.), down);
            let stop = stops.iter().filter(|(kind, ..)| matches!(kind, Stop::Agent(lane) | Stop::Step(lane) if *lane == n)).map(|(_, y, _)| *y).fold(down.1, f32::max);
            // Quem terminou espera os outros pontilhado.
            if look.done[n] && back.is_none() {
                path.push((x, stop.min(floor)));
                stroke(&path, 2., color, None, window);
                if floor > stop { stroke(&[(x, stop), (x, floor)], 2., color.opacity(0.45), Some([1., 5.]), window); }
                continue;
            }
            path.push((x, floor));
            stroke(&cut(&path, look.draw), 2., color, None, window);
            if let Some(y) = back {
                let home = (left + RAIL, y - 11.);
                let bend = bend((x, floor), (x, floor + 13.), (home.0, floor + 2.), home);
                stroke(&cut(&bend, look.back), 2., color, None, window);
            }
        }
        for (stop, y, _) in stops.iter().filter(|(_, _, seen)| *seen) {
            match *stop {
                Stop::Agent(n) => {
                    let (x, text) = (left + lane_x(n, count), left + indent(count) - 4.);
                    stroke(&cut(&[(x + 5., *y), (text, *y)], look.draw), 1.4, colors[n].opacity(0.55), None, window);
                    let side = px(9.);
                    window.paint_quad(quad(Bounds::centered_at(point(px(x), px(*y)), size(side, side)), side / 2., hole, px(2.), colors[n], BorderStyle::Solid));
                }
                Stop::Step(n) => paint_dot(point(px(left + lane_x(n, count)), px(*y)), 2.9, colors[n], window),
                Stop::Call | Stop::Back => {}
            }
        }
    }).absolute().inset_0()
}

/// Os quadradinhos do subagente. `wave`: o ponto do ciclo da onda que passa por eles; parado, o desenho dele.
fn paint_pixels(bounds: Bounds<Pixels>, n: usize, color: Hsla, wave: Option<f32>, window: &mut Window) {
    let unit = f32::from(bounds.size.width) / MARK;
    let side = px(3.6 * unit);
    for i in 0..9 {
        let lit = PATTERNS[n % PATTERNS.len()] >> (8 - i) & 1 == 1;
        let alpha = match wave {
            Some(phase) => 0.2 + 0.8 * (0.5 + 0.5 * ((phase - i as f32 * 0.17) * TAU).sin()).powi(2),
            None => if lit { 1. } else { 0.18 },
        };
        let at = bounds.origin + point(px((3.3 + (i % 3) as f32 * 4.9) * unit), px((3.3 + (i / 3) as f32 * 4.9) * unit));
        window.paint_quad(fill(Bounds::new(at, size(side, side)), color.opacity(alpha)).corner_radii(px(unit)));
    }
}

fn mark_box(n: usize, side: f32) -> Div {
    div().flex_none().size(px(side)).rounded(px(side * 0.3)).bg(theme::tint_fill(theme::agent_tint(n)))
}

/// O desenho do subagente `n` do lote, parado.
pub(super) fn mark(n: usize, side: f32) -> Div {
    let color = theme::agent_tint(n);
    mark_box(n, side).child(canvas(|_, _, _| {}, move |bounds, _, window, _| paint_pixels(bounds, n, color, None, window)).size_full())
}

/// O mesmo desenho com uma onda passando, numa view própria no relógio comum.
#[derive(IntoElement)]
pub(super) struct LiveMark { key: ElementId, n: usize }

impl LiveMark {
    pub fn new(key: impl Into<ElementId>, n: usize) -> Self { Self { key: key.into(), n } }
}

struct LiveMarkView { n: usize, visible: Rc<Cell<bool>> }

impl Render for LiveMarkView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (n, visible, color) = (self.n, self.visible.clone(), theme::agent_tint(self.n));
        let wave = motion_allowed(cx).then(|| pulse_phase(MARK_WAVE));
        canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
            move |bounds, _, window, _| paint_pixels(bounds, n, color, wave, window)).size_full()
    }
}

impl RenderOnce for LiveMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let n = self.n;
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &LiveMarkView| view.visible.get(), cx);
            LiveMarkView { n, visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| if view.n != n { view.n = n; cx.notify(); });
        view.cached(StyleRefinement::default().size_full())
    }
}

/// O pulso que desce o ramo de quem trabalha e a ponta acesa dele; ocupa a faixa do ramo.
#[derive(IntoElement)]
pub(super) struct BranchPulse { key: ElementId, color: Hsla }

impl BranchPulse {
    pub fn new(key: impl Into<ElementId>, color: Hsla) -> Self { Self { key: key.into(), color } }
}

struct BranchPulseView { color: Hsla, visible: Rc<Cell<bool>> }

impl Render for BranchPulseView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (color, visible) = (self.color, self.visible.clone());
        let phase = motion_allowed(cx).then(|| (pulse_phase(PULSE_FALL), pulse_phase(MARK_WAVE)));
        canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)), move |bounds, _, window, _| {
            let (x, tip) = (bounds.center().x, bounds.bottom() - px(6.));
            if let Some((fall, glow)) = phase {
                let y = bounds.top() + (tip - bounds.top()) * fall;
                paint_dot(point(x, y), 3., color.opacity((fall * PI).sin().max(0.)), window);
                paint_dot(point(x, tip), 4.2 + 1.8 * motion::pulse_wave(glow), color.opacity(0.22), window);
            }
            paint_dot(point(x, tip), 3.2, color, window);
        }).size_full()
    }
}

impl RenderOnce for BranchPulse {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color;
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &BranchPulseView| view.visible.get(), cx);
            BranchPulseView { color, visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| if view.color != color { view.color = color; cx.notify(); });
        view.cached(StyleRefinement::default().size_full())
    }
}

/// O estado do subagente no fim da linha dele.
fn state_pill(phase: &AgentPhase, tint: Hsla) -> Option<Div> {
    let (text, color, fill, icon) = match phase {
        AgentPhase::Running => (tr("steps_agent_working"), tint, theme::tint_fill(tint), None),
        AgentPhase::Done => (tr("steps_agent_done"), theme::success_text(), theme::tint_fill(theme::success()), Some(IconName::CircleCheck)),
        AgentPhase::Failed => (tr("tool_failed"), theme::danger_text(), theme::tint_fill(theme::danger()), Some(IconName::CircleX)),
        AgentPhase::Waiting | AgentPhase::Unsure(_) => return None,
    };
    Some(div().flex_none().h(px(19.)).px(px(7.)).rounded(px(6.)).bg(fill).flex().items_center().gap(px(4.))
        .text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(color).children(icon.map(|icon| chrome::small_icon(icon, 12., color))).child(text))
}

struct Face<'a> { n: usize, task: &'a str, who: &'a str, phase: &'a AgentPhase }

/// A linha do subagente: o desenho dele, a tarefa, quem é, o estado e o tempo.
fn head_button(id: String, face: &Face, mark: Div, time: Div, turn: f32, cx: &App) -> Button {
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .flex_1().min_w_0().h(px(AGENT_ROW - 4.)).px(px(0.)).rounded(px(7.)).toggled(turn >= 0.5).accessibility_label(format!("{}. {}", face.task, face.who))
        .child(div().w_full().min_w_0().flex().items_center().gap(px(MARK_GAP)).pr(px(4.))
            .child(mark)
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.))
                .child(div().flex_none().max_w(relative(0.7)).truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(face.task.to_owned()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(face.who.to_owned())))
            .children(state_pill(face.phase, theme::agent_tint(face.n)))
            .child(time)
            .child(chevron(turn)))
}

fn head_row(stops: &Stops, n: usize, count: usize, head: Button, chat: Option<Button>) -> Div {
    div().relative().w_full().h(px(AGENT_ROW)).pl(px(indent(count))).flex().items_center().gap(px(2.))
        .child(probe(stops, Stop::Agent(n), 0., AGENT_ROW)).child(head).children(chat)
}

/// Uma ação do subagente. `shown`: quanto dela já chegou, ou quanto falta para sair.
fn step_row(stops: &Stops, n: usize, count: usize, tool: &str, text: AnyElement, shown: f32) -> Div {
    div().relative().w_full().h(px(STEP_ROW * shown)).flex_none().when(shown < 1., |el| el.overflow_hidden().opacity(shown))
        .pl(px(indent(count) + MARK + MARK_GAP)).pr(px(34.)).flex().items_center().gap(px(8.))
        .child(probe(stops, Stop::Step(n), 0., STEP_ROW * shown))
        .child(tile(work_icon(tool), theme::work(work_of(Some(tool))), 18.))
        .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(theme::muted()).child(text))
}

fn plain(text: &str) -> AnyElement { div().w_full().truncate().child(text.to_owned()).into_any_element() }

fn ending_row(stops: &Stops, n: usize, count: usize, text: String, color: Hsla, whole: bool) -> Div {
    div().relative().w_full().min_w_0().pl(px(indent(count) + MARK + MARK_GAP)).pr(px(34.)).pt(px(3.)).pb(px(8.))
        .child(probe(stops, Stop::Step(n), 3., ENDING_LINE))
        .child(div().w_full().text_size(px(13.)).line_height(px(ENDING_LINE)).text_color(color).when(!whole, |el| el.line_clamp(2).text_ellipsis()).child(text))
}

struct Branch { rows: Vec<Div>, done: bool, pulse: Option<AnyElement> }

/// A chamada, os ramos e a volta. `draw`: quanto dos ramos já se desenhou; `back`: quanto da volta.
fn assemble(stops: Stops, branches: Vec<Branch>, facts: String, failed: usize, draw: f32, back: f32, last: bool) -> Div {
    let count = branches.len();
    let node = |icon| tile(icon, theme::accent(), 22.).mt(px(1.));
    let line = |text: &StepText| div().flex_1().min_w_0().h(px(24.)).pl(px(4.)).pr(px(4.)).flex().items_center().gap(px(10.)).child(step_label(text));
    let called = StepText::new(IconName::Split, "steps_called", chrome::subagents_label(count)).faint(if count > 1 { tr("steps_together") } else { String::new() });
    let call = div().relative().w_full().h(px(CALL_ROW)).flex().items_start().gap(px(10.)).child(probe(&stops, Stop::Call, 1., 22.)).child(node(IconName::Split)).child(line(&called));
    let returned = (back > 0.).then(|| {
        let text = StepText { icon: IconName::GitMerge, verb: String::new(), strong: rows::counted("steps_agents_back", count), faint: facts, mono: false };
        let line = line(&text).when(failed > 0, |el| el.child(div().flex_none().text_size(px(12.)).text_color(theme::danger()).child(rows::failed_count(failed))));
        div().relative().w_full().when(back < 1., |el| el.h(px(24. * back)).overflow_hidden().opacity(back))
            .child(probe(&stops, Stop::Back, 1., 22.)).child(timeline_step(last, node(IconName::GitMerge), line))
    });
    let look = Lanes { done: branches.iter().map(|branch| branch.done).collect(), draw, back, last };
    let (mut rows, mut pulses) = (Vec::new(), Vec::new());
    for (n, branch) in branches.into_iter().enumerate() {
        rows.extend(branch.rows);
        pulses.extend(branch.pulse.filter(|_| draw >= 1.).map(|pulse| div().absolute().left(px(lane_x(n, count) - 6.)).w(px(12.))
            .top(px(12. + 12. + BEND)).bottom_0().child(pulse)));
    }
    div().relative().w_full().flex().flex_col().child(call).children(rows).children(returned).child(lanes(stops, look)).children(pulses)
}

fn is_agent(event: &ChatEvent) -> bool { conversation::is_agent_call(event.tool_name.as_deref()) }

impl Hangar {
    /// O subagente desta chamada ainda trabalha.
    pub(super) fn branch_open(&self, call: usize) -> bool {
        if !self.chat.events.get(call).is_some_and(is_agent) { return false; }
        if self.in_tab_preview { return self.conversation.pinned.contains(&call); }
        matches!(self.agent_phase(call), Some(AgentPhase::Running | AgentPhase::Waiting))
    }

    /// Quando o subagente desta chamada terminou.
    pub(super) fn branch_end(&self, call: usize) -> Option<f64> {
        if !self.chat.events.get(call).is_some_and(is_agent) { return None; }
        if self.in_tab_preview { return self.conversation.activity.agents.iter().find(|agent| agent.call == call)?.finished_at; }
        self.effective_agent(call)?.finished_at
    }

    /// Quantos subagentes do grupo ainda rodam.
    pub(super) fn branches_open(&self, item: &Item) -> usize {
        match item {
            Item::Group { tools, .. } if steps_look::on() => tools.iter().filter(|tool| self.conversation.pinned.contains(&tool.call)).count(),
            _ => 0,
        }
    }

    /// Os subagentes chamados juntos, cada um no seu ramo. `None` quando as chamadas não são de subagente.
    pub(super) fn render_branches(&self, tools: &[Tool], row: &str, batch: Option<usize>, last: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let first = self.chat.events.get(tools.first()?.call).filter(|event| is_agent(event))?;
        let id = batch.map_or_else(|| format!("{row}-branches-{}", first.id), |batch| steps_look::script_branches(row, batch));
        let lines: Vec<AgentLine> = tools.iter().filter_map(|tool| self.agent_line(row, tool.call)).collect();
        (!lines.is_empty()).then(|| self.render_branch_lines(id, &lines, row, last, window, cx))
    }

    /// Cada linha no seu ramo.
    pub(super) fn render_branch_lines(&self, id: String, lines: &[AgentLine], row: &str, last: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = lines.len();
        let still = self.linked_still();
        let whole = !lines.iter().any(|line| matches!(line.phase, AgentPhase::Running | AgentPhase::Waiting));
        let draw = if whole || still { 1. } else { motion::enter(SharedString::from(format!("{id}-draw")), DRAW, window, cx) };
        let back = if still { if whole { 1. } else { 0. } } else { motion::turn_alone(SharedString::from(format!("{id}-back")), whole, BACK, window, cx) };
        let stops = Stops::default();
        let mut branches = Vec::with_capacity(count);
        for (n, line) in lines.iter().enumerate() { branches.push(self.render_branch(&stops, line, n, count, row, still, window, cx)); }
        let calls = lines.iter().map(|line| line.calls).collect::<Option<Vec<_>>>().map(|calls| calls.into_iter().sum::<u64>() as usize);
        let facts = [group_time(lines).map(chrome::format_elapsed), calls.map(|calls| rows::counted("chip_calls", calls))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let failed = lines.iter().filter(|line| line.phase == AgentPhase::Failed).count();
        assemble(stops, branches, facts, failed, draw, back, last)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_branch(&self, stops: &Stops, line: &AgentLine, n: usize, count: usize, row: &str, still: bool, window: &mut Window, cx: &mut Context<Self>) -> Branch {
        let key = format!("{row}#agent-{}", line.id);
        let (tint, live) = (theme::agent_tint(n), line.phase == AgentPhase::Running && !still);
        let open = (count <= OPEN_UP_TO) != self.expanded.contains(&key);
        let fold = fold(format!("{key}-fold"), open, still, window, cx);
        let who = [Some(line.kind.clone()), line.model.clone(), line.calls.map(|calls| rows::counted("chip_calls", calls as usize))]
            .into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let face = Face { n, task: &line.task, who: &who, phase: &line.phase };
        let drawn = if live { mark_box(n, MARK).child(self.agent_mark_slot(Area::Conversation, format!("{key}-pixels"), n)) } else { mark(n, MARK) };
        let toggle = key.clone();
        let head = head_button(key.clone(), &face, drawn, self.agent_time(Area::Conversation, &key, line, live), fold.turn, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle.clone(), cx)));
        let chat = (!self.in_tab_preview).then(|| {
            let (label, request) = (tr_shared("linked_children_open", &[]), line.request.clone());
            Button::new(SharedString::from(format!("{key}-chat")))
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::faint()).hover(theme::hover()).active(theme::hover()))
                .size(px(26.)).p(px(0.)).rounded(px(7.)).tooltip(label.clone()).accessibility_label(format!("{label}: {}", line.task))
                .child(chrome::small_icon(IconName::ExternalLink, 13., theme::faint()))
                .on_click(cx.listener(move |this, _, _, cx| this.open_agent(request.clone(), cx)))
        });
        let mut rows = vec![head_row(stops, n, count, head, chat)];
        if fold.shown() && !line.runs.is_empty() {
            let end = line.runs.len() - 1;
            let arrived = line.runs.last().filter(|_| live)
                .map_or(1., |step| motion::enter(SharedString::from(format!("{key}-step-{}", step.n)), motion::TOOL_REVEAL, window, cx));
            let kept = line.runs.len().saturating_sub(STEPS);
            // A ação que chega abre o lugar dela enquanto a mais velha fecha o seu.
            let from = if arrived < 1. { kept.saturating_sub(1) } else { kept };
            let steps = line.runs.iter().enumerate().skip(from).map(|(at, step)| {
                let shown = if at < kept { 1. - arrived } else if at == end { arrived } else { 1. };
                let text = if live && at == end {
                    self.styled_shimmer_slot(Area::Conversation, format!("{key}-now"), step.text.clone(), chrome::ShimmerStyle { size: 12.5, weight: FontWeight::NORMAL, lit: Some(tint) })
                } else { plain(&step.text) };
                step_row(stops, n, count, &step.tool, text, shown)
            }).collect::<Vec<_>>();
            rows.push(fold.wrap(div().w_full().flex().flex_col().children(steps)));
        }
        if line.phase != AgentPhase::Running {
            let (text, color) = line.summary();
            let color = if line.phase == AgentPhase::Done { theme::text() } else { color };
            rows.push(ending_row(stops, n, count, text, color, open));
        }
        let pulse = live.then(|| self.branch_pulse_slot(Area::Conversation, format!("{key}-pulse"), tint));
        Branch { rows, done: !matches!(line.phase, AgentPhase::Running | AgentPhase::Waiting), pulse }
    }
}

/// Um subagente de exemplo: as ações como ferramenta e texto, e a conclusão.
pub(crate) struct SampleAgent { pub task: String, pub who: String, pub steps: Vec<(&'static str, String)>, pub ending: String, pub time: &'static str }

/// O bloco com subagentes de exemplo, só para olhar. `shown`: quantas ações de cada um já chegaram; com uma a mais que todas,
/// ele terminou.
pub(crate) fn sample(id: &str, agents: &[SampleAgent], shown: &[usize], window: &mut Window, cx: &App) -> AnyElement {
    let (stops, count) = (Stops::default(), agents.len());
    let done = |n: usize| shown[n] > agents[n].steps.len();
    let whole = (0..count).all(done);
    let branches = agents.iter().enumerate().map(|(n, agent)| {
        let key = format!("{id}-{n}");
        let phase = if done(n) { AgentPhase::Done } else { AgentPhase::Running };
        let drawn = if done(n) { mark(n, MARK) } else { mark_box(n, MARK).child(LiveMark::new(SharedString::from(format!("{key}-pixels")), n)) };
        let time = div().flex_none().text_size(px(11.5)).text_color(theme::muted()).when(done(n), |el| el.child(agent.time));
        let head = head_button(key.clone(), &Face { n, task: &agent.task, who: &agent.who, phase: &phase }, drawn, time, 1., cx).tab_stop(false);
        let mut rows = vec![head_row(&stops, n, count, head, None)];
        for (at, (tool, text)) in agent.steps.iter().take(shown[n]).enumerate() {
            let arrived = motion::enter(SharedString::from(format!("{key}-step-{at}")), motion::TOOL_REVEAL, window, cx);
            rows.push(step_row(&stops, n, count, tool, plain(text), arrived));
        }
        if done(n) { rows.push(ending_row(&stops, n, count, agent.ending.clone(), theme::text(), false)); }
        let pulse = (!done(n)).then(|| BranchPulse::new(SharedString::from(format!("{key}-pulse")), theme::agent_tint(n)).into_any_element());
        Branch { rows, done: done(n), pulse }
    }).collect();
    let back = motion::turn_alone(SharedString::from(format!("{id}-back")), whole, BACK, window, cx);
    div().w_full().px(px(11.)).py(px(9.)).rounded(px(12.)).bg(theme::work_fill())
        .child(assemble(stops, branches, String::new(), 0, 1., back, true)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{LANES_MAX, RAIL, cut, indent, lane_x};
    use core::prelude::v1::test;

    #[test]
    fn many_branches_squeeze_instead_of_pushing_the_text_away() {
        assert!(lane_x(0, 1) > RAIL);
        assert_eq!(lane_x(1, 2) - lane_x(0, 2), 18.);
        assert!(lane_x(19, 20) - lane_x(0, 20) <= LANES_MAX + 0.01);
        assert!(lane_x(7, 20) < lane_x(8, 20));
        assert!(indent(2) > lane_x(1, 2));
    }

    #[test]
    fn a_branch_is_drawn_from_its_start_to_the_asked_share() {
        let path = [(0., 0.), (0., 10.), (10., 10.)];
        assert_eq!(cut(&path, 0.), [(0., 0.)]);
        assert_eq!(cut(&path, 0.25), [(0., 0.), (0., 5.)]);
        assert_eq!(cut(&path, 0.75), [(0., 0.), (0., 10.), (5., 10.)]);
        assert_eq!(cut(&path, 1.), path);
    }
}
