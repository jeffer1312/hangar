//! O Computer Use na conversa: um cartão próprio com as etapas ao vivo, igual em toda pele. A vista (`run_header` e
//! `run_body`) recebe dados prontos, porque a animação da novidade e a galeria desenham a mesma.
use super::{agent_group::{chevron, line_button}, panes::Area, *};
use crate::motion;
use hangar_api::computer_use::{ComputerAction, ComputerPhase, ComputerStep, split_steps, stop_reason};

const WIDTH: f32 = 600.;
pub(super) const HEAD: f32 = 32.;
/// Do começo da linha até o título: o ponto e o vão dele. As etapas ficam sob o título.
const LEAD: f32 = 15.;
const NODE: f32 = 22.;
const ROW: f32 = 32.;
/// Etapas à vista enquanto a pessoa não abre as anteriores.
const SHOWN: usize = 4;
const CYCLE: Duration = Duration::from_secs(2);
/// Chamada acabada que ainda não foi lida: a linha espera vazia até aqui, para o desenho comum e o cartão não se trocarem à vista.
const SETTLE: Duration = Duration::from_millis(300);
/// Falhas seguidas antes de a leitura de uma chamada acabada esperar o próximo desenho da linha.
const TRIES: u8 = 3;

// A vista.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunPhase { Live, Done, Stopped }

impl RunPhase {
    fn title(self) -> String {
        tr_shared(match self { Self::Live => "computer_run_live", Self::Done => "computer_run_done", Self::Stopped => "computer_run_stopped" }, &[])
    }
    fn color(self) -> Hsla {
        match self { Self::Live => theme::accent(), Self::Done => theme::success(), Self::Stopped => theme::danger() }
    }
}

/// O verbo e o alvo; alvo vazio quando a frase já diz tudo.
pub(crate) type Phrase = (String, String);

/// Uma etapa pronta para desenhar; `enter` vai de 0 a 1 enquanto ela chega.
pub(crate) struct StepLine { pub icon: IconName, pub text: Phrase, pub time: String, pub enter: f32 }

pub(crate) struct RunFace {
    pub id: String,
    pub phase: RunPhase,
    pub machine: String,
    pub goal: String,
    pub open: bool,
    /// Quanto a seta já virou, de 0 (fechado) a 1.
    pub turn: f32,
    pub steps: Vec<StepLine>,
    /// O passo de agora e quanto o texto dele já apareceu.
    pub now: Option<(Phrase, f32)>,
    /// O motivo e o tempo em que parou.
    pub stopped: Option<(String, String)>,
}

/// O texto de uma etapa feita ou, com `doing`, do que acontece agora (`computerStepText` do core).
pub(crate) fn step_text(step: &ComputerStep, doing: bool) -> Phrase {
    use ComputerAction::*;
    let Some(action) = step.action else {
        return (tr_shared(match step.phase {
            Some(ComputerPhase::Connecting) => "computer_phase_connecting",
            Some(ComputerPhase::Reading) => "computer_phase_reading",
            Some(ComputerPhase::Deciding) => "computer_phase_deciding",
            Some(ComputerPhase::Capturing) => "computer_phase_capturing",
            Some(ComputerPhase::Asking) => "computer_phase_asking",
            Some(ComputerPhase::Working) | None => "computer_phase_working",
        }, &[]), String::new());
    };
    // O verbo que pede alvo e a frase inteira de quando ele não vem.
    let (named, alone) = match action {
        Click => ("click", "click_screen"), DoubleClick => ("double_click", "other"), Hover => ("hover", "other"), Drag => ("drag", "other"),
        Scroll => ("scroll", "scroll_screen"), Type => ("type", "type_text"), Keys => ("keys", "other"), Open => ("open", "other"),
        Close => ("close", "other"), Window => ("window", "other"), Select => ("select", "other"), Toggle => ("toggle", "other"),
        Check => ("check", "other"), Uncheck => ("uncheck", "other"), Other => ("other", "other"),
    };
    let target = step.target.clone().filter(|_| action != Other).unwrap_or_default();
    let verb = if target.is_empty() { alone } else { named };
    (tr_shared(&format!("computer_{}_{verb}", if doing { "doing" } else { "did" }), &[]), target)
}

fn step_icon(action: Option<ComputerAction>) -> IconName {
    match action {
        Some(ComputerAction::Open | ComputerAction::Close | ComputerAction::Window) => IconName::AppWindow,
        Some(ComputerAction::Keys) => IconName::Keyboard,
        Some(ComputerAction::Type) => IconName::TextCursorInput,
        _ => IconName::MousePointerClick,
    }
}

pub(crate) fn step_line(step: &ComputerStep, time: String, enter: f32) -> StepLine {
    StepLine { icon: step_icon(step.action), text: step_text(step, false), time, enter }
}

/// "4 ações · 34 s", o que houver dos dois.
pub(crate) fn ending(actions: usize, total: Option<f64>) -> String {
    let actions = match actions {
        0 => None,
        1 => Some(tr_shared("computer_run_actions_1", &[])),
        n => Some(tr_shared("computer_run_actions", &[("n", &n.to_string())])),
    };
    actions.into_iter().chain(total.map(|secs| chrome::format_ago(span(secs)))).collect::<Vec<_>>().join(" · ")
}

/// Segundos que vieram de fora, sem negativo nem absurdo.
fn span(secs: f64) -> Duration { Duration::try_from_secs_f64(secs.max(0.)).unwrap_or_default() }

pub(crate) fn run_frame() -> Div { div().w_full().max_w(px(WIDTH)).flex().flex_col().font_family(theme::ui_font()) }

/// A linha de cima, sem o clique, que é de quem chama; `end` é o tempo correndo ou o resumo.
pub(crate) fn run_header(face: &RunFace, end: AnyElement, cx: &App) -> Button {
    let title = face.phase.title();
    let name = if face.machine.is_empty() { title.clone() } else { format!("{title}, {}", face.machine) };
    line_button(format!("{}-head", face.id), HEAD, cx).px(px(0.)).aria_expanded(face.open).accessibility_label(name)
        .child(div().w_full().h_full().min_w_0().flex().items_center().gap(px(8.))
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(face.phase.color()))
            .child(div().flex_shrink_0().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::muted()).child(face.machine.clone()))
            .child(div().flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(12.5)).font_features(chrome::tabular())
                .text_color(theme::muted()).child(end).child(chevron(face.turn))))
}

fn text_button(id: String, label: String, size: f32, color: Hsla, cx: &App) -> Button {
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(color).hover(theme::hover()).active(theme::hover()))
        // O texto começa na coluna; só o fundo do ponteiro passa dela.
        .h(px(28.)).px(px(6.)).ml(px(-6.)).rounded(px(7.)).accessibility_label(label.clone())
        .child(div().text_size(px(size)).child(label))
}

pub(crate) fn earlier_button(id: &str, hidden: usize, cx: &App) -> Button {
    let label = if hidden == 1 { tr_shared("computer_run_earlier_1", &[]) } else { tr_shared("computer_run_earlier", &[("n", &hidden.to_string())]) };
    text_button(format!("{id}-earlier"), label, 13., theme::muted(), cx)
}

fn node(tint: Hsla, fill: f32) -> Div {
    div().size(px(NODE)).flex_shrink_0().rounded_full().flex().items_center().justify_center().bg(tint.alpha(fill))
}

/// O alvo em destaque na frase apagada, num texto só, para a reticência cair no fim da linha.
fn phrase((verb, target): &Phrase) -> StyledText {
    if target.is_empty() { return StyledText::new(verb.clone()); }
    let text = format!("{verb} {target}");
    let strong = verb.len() + 1..text.len();
    StyledText::new(text).with_highlights([(strong, HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() })])
}

/// Uma linha da lista; `linked` desenha o traço até o nó de baixo.
fn node_row(node: Div, text: Div, time: Option<String>, linked: bool) -> Div {
    div().relative().min_h(px(ROW)).flex_shrink_0().flex().items_center().gap(px(10.)).text_size(px(13.5)).line_height(px(20.))
        .when(linked, |el| el.child(div().absolute().left(px(10.5)).bottom(px(-5.)).h(px(9.)).w(px(1.)).bg(theme::text().alpha(0.16))))
        .child(node)
        .child(text.flex_1().min_w_0())
        .children(time.map(|time| div().flex_shrink_0().text_size(px(12.)).font_features(chrome::tabular()).text_color(theme::muted()).child(time)))
}

/// O pedido, as etapas e o passo de agora (com o giro `spin`) ou o motivo da parada.
pub(crate) fn run_body(face: &RunFace, earlier: Option<Button>, spin: AnyElement) -> Div {
    let (count, more) = (face.steps.len(), face.now.is_some() || face.stopped.is_some());
    let steps = face.steps.iter().enumerate().map(|(at, step)| {
        node_row(node(theme::text(), 0.07).child(chrome::small_icon(step.icon, 13., theme::muted())),
            div().truncate().text_color(theme::muted()).child(phrase(&step.text)), Some(step.time.clone()), at + 1 < count || more)
            .top(px(6. * (1. - step.enter))).opacity(step.enter)
    }).collect::<Vec<_>>();
    let now = face.now.as_ref().map(|(text, shown)| div().mt(px(2.)).ml(px(-6.)).mr(px(-10.)).pl(px(6.)).pr(px(10.)).min_h(px(40.)).flex_shrink_0()
        .rounded(px(12.)).bg(theme::accent_dim()).flex().items_center().gap(px(10.)).text_size(px(13.5)).line_height(px(20.))
        .child(div().size(px(NODE)).flex_shrink_0().flex().items_center().justify_center().child(spin))
        .child(div().flex_1().min_w_0().truncate().opacity(*shown).text_color(theme::text()).child(phrase(text))));
    let stopped = face.stopped.as_ref().map(|(reason, time)| node_row(
        node(theme::danger(), 0.16).child(chrome::small_icon(IconName::X, 13., theme::danger())),
        div().py(px(5.)).whitespace_normal().line_clamp(3).text_ellipsis().text_color(theme::text())
            .child(tr_shared("computer_run_stop_reason", &[("reason", reason.as_str())])),
        Some(time.clone()), false));
    div().flex().flex_col().pl(px(LEAD))
        .when(!face.goal.is_empty(), |el| el.child(div().mt(px(-2.)).mb(px(10.)).whitespace_normal().line_clamp(2).text_ellipsis()
            .text_size(px(13.)).line_height(px(19.)).text_color(theme::muted()).child(face.goal.clone())))
        .children(earlier.map(|button| node_row(node(theme::text(), 0.).text_size(px(15.)).text_color(theme::muted()).child("⋮"),
            div().flex().child(button), None, count > 0 || more)))
        .children(steps).children(now).children(stopped)
}

// O que se sabe de cada chamada.

/// O relógio do cartão: segundos desde que o app começou a contar. Um número, e não um `Instant`, para a conta ser testada
/// sem relógio de verdade e o começo poder ser anterior ao app.
fn app_secs() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Live,
    /// Sem resultado e parada: a sessão foi interrompida.
    Cut,
    Answered,
}

enum Due { Read, Wait, Stop }

/// As etapas lidas de uma chamada, guardadas pelo id dela: rolar a conversa ou voltar a ela não lê de novo. Os momentos são
/// do `app_secs`.
// ponytail: uma entrada por execução vista enquanto o app vive, de até 200 etapas; pôr teto se um dia pesar.
#[derive(Default)]
pub(super) struct Run {
    steps: Vec<ComputerStep>,
    loaded: bool,
    /// Resposta vazia ou sem ação nem fase: fica o desenho comum da ferramenta.
    plain: bool,
    empties: u8,
    fails: u8,
    /// O `t` da primeira linha do arquivo. O servidor corta as mais antigas de uma execução muito longa.
    first: Option<f64>,
    /// Quando a primeira etapa começou.
    began: Option<f64>,
    /// Etapas que já estavam na tela e quando chegaram as seguintes.
    kept: usize,
    arrived: Option<f64>,
    /// Quando o passo de agora trocou de texto.
    swapped: Option<f64>,
    asked: Option<f64>,
    settled: Option<Stage>,
    watching: Option<Stage>,
    task: Option<Task<()>>,
}

fn same_step(a: &ComputerStep, b: &ComputerStep) -> bool { (a.t, a.phase, a.action, &a.target) == (b.t, b.phase, b.action, &b.target) }

impl Run {
    /// Resposta vazia não encerra a leitura de quem roda: à espera de permissão, o arquivo ainda não existe.
    fn wants(&self, stage: Stage) -> bool { if stage == Stage::Live { !self.plain || self.steps.is_empty() } else { self.settled != Some(stage) } }

    /// Guarda a resposta chegada em `now` e devolve se a linha muda.
    fn receive(&mut self, steps: Vec<ComputerStep>, stage: Stage, now: f64) -> bool {
        let live = stage == Stage::Live;
        if !live { self.settled = Some(stage); }
        // O arquivo saiu do servidor: vale o que já se leu.
        if steps.is_empty() && !self.steps.is_empty() { return false; }
        let (known, was_plain) = (self.loaded, self.plain);
        self.loaded = true;
        self.empties = if steps.is_empty() { self.empties.saturating_add(1) } else { 0 };
        self.plain = if steps.is_empty() { !live || self.empties > 1 } else { steps.iter().all(|step| step.phase.is_none() && step.action.is_none()) };
        if let Some(step) = steps.first() {
            self.first = self.first.into_iter().chain(step.t).reduce(f64::min);
            // A resposta que demora na rede chega com a idade atrasada: o começo mais antigo é o mais perto do certo.
            self.began = self.began.into_iter().chain(step.age_s.map(|age| now - age)).reduce(f64::min);
        }
        let same = steps.len() == self.steps.len() && steps.iter().zip(&self.steps).all(|(a, b)| same_step(a, b));
        if known && live && !same {
            let ((had, was), (has, is)) = (split_steps(&self.steps, true), split_steps(&steps, true));
            if has.len() > had.len() { (self.kept, self.arrived) = (had.len(), Some(now)); }
            if was.zip(is).is_some_and(|(was, is)| step_text(was, true) != step_text(is, true)) { self.swapped = Some(now); }
        }
        self.steps = steps;
        !known || !same || was_plain != self.plain
    }

    /// Segundos do começo até o resultado; sem o horário dele, até a última linha.
    fn total(&self, ended: Option<f64>) -> Option<f64> {
        let end = ended.or_else(|| self.steps.last().and_then(|step| step.t))?;
        Some((end - self.first?).max(0.))
    }

    fn since_first(&self, t: Option<f64>) -> String { t.zip(self.first).map(|(t, first)| crate::audio::clock(t - first)).unwrap_or_default() }
}

/// O cartão entra no lugar do desenho comum. Na prévia por cima da aba (`still`) nada é lido: só vale o que já se sabe.
fn shows_card(run: Option<&Run>, still: bool) -> bool { run.map_or(!still, |run| !run.plain && (run.loaded || !still)) }

/// Quantas etapas ficam atrás do "Mais N etapas antes".
fn hidden_steps(count: usize, all: bool) -> usize { if all { 0 } else { count.saturating_sub(SHOWN) } }

/// Rodando ou parada no meio, aberto; acabou bem, recolhido. A escolha da pessoa vence.
fn is_open(phase: RunPhase, opened: bool, closed: bool) -> bool { !closed && (opened || phase != RunPhase::Done) }

/// Quais das marcas (aberto, fechado) o clique vira.
fn choice_flips(open: bool, opened: bool, closed: bool) -> [bool; 2] { [opened == open, closed != open] }

fn clock_key(row: &str) -> String { format!("run-clock-{row}") }
fn spin_key(row: &str) -> String { format!("run-spin-{row}") }

impl Hangar {
    /// À espera de permissão ou resposta o turno segue aberto, e a chamada pode estar agindo ao lado da que pergunta.
    fn turn_open(&self) -> bool { matches!(self.chat.state.state.as_str(), "working" | "awaiting_input") }

    fn computer_running(&self, call: usize) -> bool {
        self.running(call) || self.turn_open() && self.conversation.nothing_said_after(call)
    }

    /// Se a chamada `tool` é do Computer Use e está como cartão, e não no desenho comum.
    pub(super) fn computer_run_card(&self, tool: Tool) -> bool {
        self.chat.events.get(tool.call).filter(|call| conversation::is_computer_call(call)).and_then(|call| call.tool_use_id.as_deref())
            .is_some_and(|id| shows_card(self.computer_runs.get(id), self.linked_still()))
    }

    /// O cartão da chamada, ou `None` para ela ficar no desenho comum da pele.
    pub(super) fn render_computer_run(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let call = &self.chat.events[tool.call];
        if !conversation::is_computer_call(call) { return None; }
        let (row, id) = (call.id.clone(), call.tool_use_id.clone()?);
        let input = |field: &str| call.tool_input.as_ref().and_then(|input| input.get(field)).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_owned();
        let machine = input("alvo");
        let goal = Some(input("texto")).filter(|goal| !goal.is_empty()).unwrap_or_else(|| input("intencao"));
        let result = tool.result.map(|i| &self.chat.events[i]);
        let stage = match result { Some(_) => Stage::Answered, None if self.computer_running(tool.call) => Stage::Live, None => Stage::Cut };
        let reason = match result {
            Some(result) => stop_reason(result.result.as_deref().unwrap_or_default(), result.is_error == Some(true)),
            None => (stage == Stage::Cut).then(String::new),
        };
        let ended = result.and_then(|result| result.ts);
        let still = self.linked_still();
        if !still { self.watch_computer_run(&id, &row, stage, cx); }

        let blank = Run::default();
        let run = self.computer_runs.get(&id);
        if !shows_card(run, still) { return None; }
        let (run, clock) = (run.unwrap_or(&blank), app_secs());
        if stage != Stage::Live && !run.loaded && run.fails == 0 && run.asked.is_some_and(|at| span(clock - at) < SETTLE) {
            return Some(div().h(px(HEAD)).into_any_element());
        }
        let phase = match (stage, &reason) { (Stage::Live, _) => RunPhase::Live, (_, Some(_)) => RunPhase::Stopped, (_, None) => RunPhase::Done };
        let (done, current) = split_steps(&run.steps, stage == Stage::Live);
        // Quanto da entrada já passou, sem curva; parado ou com movimento reduzido, tudo.
        let raw = |spec: motion::Spec, since: Option<f64>| since.filter(|_| !cx.reduce_motion()).map_or(1., |at| spec.raw_after(span(clock - at)));
        let eased = |spec: motion::Spec, raw: f32| if raw < 1. { spec.ease(raw) } else { 1. };
        let (entering, fading) = (raw(motion::ROW_IN, run.arrived), raw(motion::RUN_SWAP, run.swapped));
        if entering < 1. || fading < 1. { motion::request_frame(window, cx); }
        let (entering, fading) = (eased(motion::ROW_IN, entering), eased(motion::RUN_SWAP, fading));
        let all_key = format!("{row}#run-all");
        let from = hidden_steps(done.len(), self.expanded.contains(&all_key));
        let steps: Vec<StepLine> = done.iter().enumerate().skip(from).map(|(at, step)| {
            step_line(step, run.since_first(step.t), if run.arrived.is_some() && at >= run.kept { entering } else { 1. })
        }).collect();
        let connecting = ComputerStep { phase: Some(ComputerPhase::Connecting), ..Default::default() };
        let now = (stage == Stage::Live).then(|| (step_text(current.unwrap_or(&connecting), true), fading));
        let total = run.total(ended);
        let stopped = reason.filter(|reason| !reason.is_empty()).map(|reason| (reason, total.map(crate::audio::clock).unwrap_or_default()));
        let summary = ending(done.len(), total);
        // Até a primeira resposta conta do primeiro desenho; ela corrige pela idade que o servidor diz.
        let running = span(clock - run.began.or(run.asked).unwrap_or(clock));

        let choice = [format!("{row}#run-open"), format!("{row}#run-closed")];
        let (opened, closed) = (self.expanded.contains(&choice[0]), self.expanded.contains(&choice[1]));
        let open = is_open(phase, opened, closed);
        let turn = motion::turn(SharedString::from(format!("{row}-run-turn")), open, motion::RUN_SWAP, window, cx);
        let face = RunFace { id: format!("run-{row}"), phase, machine, goal, open, turn, steps, now, stopped };
        let end = match Instant::now().checked_sub(running).filter(|_| !still) {
            _ if phase != RunPhase::Live => div().child(summary).into_any_element(),
            Some(since) => div().w(px(52.)).h(px(16.)).flex().child(self.ago_slot(Area::Conversation, clock_key(&row), since, None,
                chrome::ElapsedLook::Clock { size: 12.5, color: theme::muted() })).into_any_element(),
            None => div().child(crate::audio::clock(running.as_secs_f64())).into_any_element(),
        };
        let flips: Vec<String> = choice.into_iter().zip(choice_flips(open, opened, closed)).filter_map(|(key, flip)| flip.then_some(key)).collect();
        let header = run_header(&face, end, cx).on_click(cx.listener(move |this, _, _, cx| {
            for key in &flips { this.toggle(key.clone(), cx); }
        }));
        let body = open.then(|| {
            let spin = if still { chrome::spin_ring(16., theme::accent(), 0.).into_any_element() }
                else { self.spin_ring_slot(Area::Conversation, spin_key(&row), 16., theme::accent()) };
            let earlier = (from > 0).then(|| earlier_button(&face.id, from, cx).on_click(cx.listener(move |this, _, _, cx| this.toggle(all_key.clone(), cx))));
            run_body(&face, earlier, spin)
        });
        // A entrada e a saída cruas de sempre, pela mesma chave e pelo mesmo corpo do desenho comum.
        let answer = (open && stage != Stage::Live).then(|| {
            let (shown, key) = (self.expanded.contains(&row), row.clone());
            let button = text_button(format!("{}-answer", face.id), tr_shared("computer_run_see_answer", &[]), 12.5, theme::accent_text(), cx)
                .aria_expanded(shown).on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
            let body = shown.then(|| self.tool_body(tool, &row, cx));
            div().flex().flex_col().pl(px(LEAD)).pt(px(2.)).child(div().flex().child(button)).children(body)
        });
        Some(div().w_full().flex().flex_col().child(run_frame().child(header).children(body)).children(answer).into_any_element())
    }

    /// Lê as etapas: a cada ciclo enquanto a chamada roda e a linha está à vista, e uma vez quando ela acaba. Quem liga é o
    /// desenho da linha, então fora da tela nada começa.
    fn watch_computer_run(&mut self, id: &str, row: &str, stage: Stage, cx: &mut Context<Self>) {
        let Some((api, session)) = self.session_api().zip(self.selected.as_ref().map(|session| session.name.clone())) else { return };
        let run = self.computer_runs.entry(id.to_owned()).or_default();
        if run.watching == Some(stage) || !run.wants(stage) { return; }
        (run.watching, run.fails) = (Some(stage), 0);
        run.asked.get_or_insert_with(app_secs);
        let (id, row) = (id.to_owned(), row.to_owned());
        if stage != Stage::Live && !run.loaded {
            let (id, row) = (id.clone(), row.clone());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SETTLE).await;
                let _ = this.update(cx, |this, cx| {
                    if this.computer_runs.get(&id).is_some_and(|run| !run.loaded) { this.computer_run_changed(&row, cx); }
                });
            }).detach();
        }
        // Guardada na entrada: a chamada que acaba troca de leitura na hora, e a antiga é cancelada.
        run.task = Some(cx.spawn(async move |this, cx| {
            'watch: loop {
                let Ok(reply) = this.update(cx, |this, _| {
                    let (api, session, id) = (api.clone(), session.clone(), id.clone());
                    spawn_request(&this.runtime, async move { api.tool_progress(&session, &id).await })
                }) else { break };
                let reply = reply.await;
                if !this.update(cx, |this, cx| this.computer_run_read(&id, &row, stage, reply, cx)).unwrap_or(false) { break; }
                loop {
                    cx.background_executor().timer(CYCLE).await;
                    match this.update(cx, |this, cx| this.computer_run_due(&id, &row, stage, cx)) {
                        Ok(Due::Read) => break,
                        Ok(Due::Wait) => {}
                        Ok(Due::Stop) | Err(_) => break 'watch,
                    }
                }
            }
        }));
    }

    fn computer_run_due(&mut self, id: &str, row: &str, stage: Stage, cx: &mut Context<Self>) -> Due {
        // O relógio e o giro só têm lugar gravado enquanto a linha é desenhada: rolou para fora ou trocou de conversa, acabou.
        let (clock, spin) = (clock_key(row), spin_key(row));
        // Ainda sem etapa, a linha é a comum e não tem esses lugares: vale a conversa aberta com o turno por acabar.
        let open_row = |this: &Self| this.turn_open() && this.row_ids.iter().any(|id| id == row);
        let waiting = self.computer_runs.get(id).is_some_and(|run| run.steps.is_empty())
            && (open_row(self) || self.subagent_beside() && self.with_tab_preview_slot(cx, |this, _| open_row(this)).unwrap_or(false));
        let in_view = stage != Stage::Live || waiting || self.panes.any_in_view(&[clock.as_str(), spin.as_str()]);
        // Sem foco segue lendo: agindo nesta mesma máquina, o Computer Use tira o foco do Hangar, que continua à vista.
        let hidden = self.window_tray.hidden || self.page_open();
        let Some(run) = self.computer_runs.get_mut(id).filter(|run| run.watching == Some(stage)) else { return Due::Stop };
        if !in_view { run.watching = None; return Due::Stop; }
        if hidden { Due::Wait } else { Due::Read }
    }

    /// Devolve se ainda há o que ler. Erro de rede fica calado: vale o que já se sabe até o próximo ciclo.
    fn computer_run_read(&mut self, id: &str, row: &str, stage: Stage, reply: Result<Vec<ComputerStep>, Failure>, cx: &mut Context<Self>) -> bool {
        let Some(run) = self.computer_runs.get_mut(id) else { return false };
        let (changed, again) = match reply {
            Ok(steps) => {
                run.fails = 0;
                let changed = run.receive(steps, stage, app_secs());
                (changed, stage == Stage::Live && run.wants(stage))
            }
            Err(_) => {
                run.fails = run.fails.saturating_add(1);
                (run.fails == 1 && !run.loaded, stage == Stage::Live || run.fails < TRIES)
            }
        };
        if !again { run.watching = None; }
        if changed { self.computer_run_changed(row, cx); }
        again
    }

    /// As etapas mudam a altura da linha: remede e redesenha só ela, na conversa principal e na do painel ao lado.
    fn computer_run_changed(&mut self, row: &str, cx: &mut Context<Self>) {
        self.refresh_run_row(row, cx);
        if self.subagent_beside() { self.with_tab_preview_slot(cx, |this, cx| this.refresh_run_row(row, cx)); }
    }

    fn refresh_run_row(&mut self, row: &str, cx: &mut Context<Self>) {
        let Some(at) = self.row_ids.iter().position(|id| id == row) else { return };
        self.follow_content_changed(cx);
        self.list_state.remeasure_items(at..at + 1);
        self.redraw(Area::Conversation, cx);
    }
}

/// `HANGAR_NATIVE_PREVIEW=computer-run-<live|long|done|stopped>` (build de debug): o cartão parado em cada estado, para a galeria.
#[cfg(debug_assertions)]
pub(super) fn open_preview(name: &str, window: &mut Window, cx: &mut App) {
    use gpui_kit::component::WindowExt;
    use ComputerAction::*;
    type Sample = (ComputerAction, &'static str, f64);
    static SHORT: [Sample; 4] = [(Window, "Hangar", 13.), (Click, "Voltar", 18.),
        (Click, "ícone de saúde do Hangar, no topo da barra lateral", 24.), (Type, "Buscar conversas", 29.)];
    static LONG: [Sample; 12] = [(Window, "Hangar", 4.), (Click, "Configurações", 9.), (Click, "Aparência", 14.), (Keys, "Esc", 17.),
        (Click, "Máquinas", 22.), (Click, "DELPHI-02", 28.), (Keys, "Tab", 31.), (Type, "Nome da máquina", 36.), (Click, "Salvar", 41.),
        (Window, "Bloco de Notas", 47.), (Type, "campo de texto", 55.), (Keys, "Ctrl + S", 61.)];
    let (phase, sample, secs): (RunPhase, &'static [Sample], f64) = match name {
        "computer-run-long" => (RunPhase::Live, &LONG[..], 64.),
        "computer-run-done" => (RunPhase::Done, &SHORT[..], 34.),
        "computer-run-stopped" => (RunPhase::Stopped, &SHORT[..], 52.),
        _ => (RunPhase::Live, &SHORT[..2], 19.),
    };
    window.open_dialog(cx, move |dialog, _, cx| {
        let (from, open) = (hidden_steps(sample.len(), false), phase != RunPhase::Done);
        let steps = sample[from..].iter().map(|(action, target, t)| {
            step_line(&ComputerStep { action: Some(*action), target: Some((*target).to_owned()), ..Default::default() }, crate::audio::clock(*t), 1.)
        }).collect();
        let reading = ComputerStep { phase: Some(ComputerPhase::Reading), ..Default::default() };
        let face = RunFace { id: "run-preview".into(), phase, machine: "DELPHI-02".into(), goal: "Abrir o Hangar e conferir a saúde das máquinas".into(),
            open, turn: if open { 1. } else { 0. }, steps, now: (phase == RunPhase::Live).then(|| (step_text(&reading, true), 1.)),
            stopped: (phase == RunPhase::Stopped).then(|| ("a janela do Hangar fechou no meio".to_owned(), crate::audio::clock(secs))) };
        let end = if phase == RunPhase::Live { crate::audio::clock(secs) } else { ending(sample.len(), Some(secs)) };
        let header = run_header(&face, div().child(end).into_any_element(), cx);
        let spin = chrome::SpinRing::new("run-preview-spin", 16., theme::accent()).into_any_element();
        let body = open.then(|| run_body(&face, (from > 0).then(|| earlier_button(&face.id, from, cx)), spin));
        super::popup::dialog(dialog).w(px(680.)).title("Computer Use").child(run_frame().child(header).children(body))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn phase(t: f64, age: f64, phase: ComputerPhase) -> ComputerStep { ComputerStep { t: Some(t), age_s: Some(age), phase: Some(phase), ..Default::default() } }
    fn click(t: f64, target: &str) -> ComputerStep {
        ComputerStep { t: Some(t), age_s: Some(0.), action: Some(ComputerAction::Click), target: Some(target.into()), ..Default::default() }
    }

    #[test]
    fn the_person_choice_beats_the_default() {
        assert!(is_open(RunPhase::Live, false, false) && is_open(RunPhase::Stopped, false, false));
        assert!(!is_open(RunPhase::Done, false, false), "acabou bem: recolhe");
        for phase in [RunPhase::Live, RunPhase::Stopped, RunPhase::Done] {
            for (opened, closed) in [(false, false), (true, false), (false, true)] {
                let open = is_open(phase, opened, closed);
                let [flip_open, flip_closed] = choice_flips(open, opened, closed);
                let (opened, closed) = (opened != flip_open, closed != flip_closed);
                assert_eq!((opened, closed), (!open, open), "o clique grava uma escolha só");
                for later in [RunPhase::Live, RunPhase::Stopped, RunPhase::Done] { assert_eq!(is_open(later, opened, closed), !open); }
            }
        }
    }

    #[test]
    fn a_long_list_shows_the_last_four() {
        assert_eq!([0, 4, 5, 12].map(|count| hidden_steps(count, false)), [0, 0, 1, 8]);
        assert_eq!(hidden_steps(12, true), 0);
    }

    #[test]
    fn the_live_clock_starts_at_the_age_the_server_gives() {
        let mut run = Run::default();
        assert!(run.receive(vec![phase(1000., 19., ComputerPhase::Reading)], Stage::Live, 5.));
        assert_eq!(run.began, Some(-14.), "o começo pode ser anterior ao app");
        // A mesma etapa dois segundos depois, com a resposta atrasada em um: o começo não anda para a frente.
        assert!(!run.receive(vec![phase(1000., 20., ComputerPhase::Reading)], Stage::Live, 7.));
        assert_eq!(run.began, Some(-14.));
    }

    #[test]
    fn the_total_ends_at_the_result_or_at_the_last_line() {
        let mut run = Run::default();
        assert_eq!(run.total(Some(10.)), None);
        run.receive(vec![phase(1000., 0., ComputerPhase::Connecting), click(1013., "Voltar")], Stage::Answered, 0.);
        assert_eq!((run.total(Some(1034.)), run.total(None)), (Some(34.), Some(13.)));
        assert_eq!(run.total(Some(990.)), Some(0.), "relógio que voltou não vira tempo negativo");
        assert_eq!(run.since_first(Some(1013.)), "0:13");
        assert_eq!(run.since_first(None), "");
    }

    #[test]
    fn only_steps_that_arrive_later_enter_moving() {
        let mut run = Run::default();
        let (start, back, save) = (phase(1., 5., ComputerPhase::Connecting), click(2., "Voltar"), click(4., "Salvar"));
        run.receive(vec![start.clone(), back.clone(), phase(3., 0., ComputerPhase::Reading)], Stage::Live, 10.);
        assert_eq!((run.arrived, run.swapped), (None, None), "o que já existia não anima");
        assert!(run.receive(vec![start.clone(), back.clone(), save.clone(), phase(5., 0., ComputerPhase::Reading)], Stage::Live, 12.));
        assert_eq!((run.kept, run.arrived), (1, Some(12.)));
        assert_eq!(run.swapped, None, "a fase de agora continua a mesma");
        run.receive(vec![start, back, save, phase(6., 0., ComputerPhase::Deciding)], Stage::Live, 14.);
        assert_eq!((run.arrived, run.swapped), (Some(12.), Some(14.)));
    }

    #[test]
    fn without_steps_the_call_keeps_the_ordinary_look() {
        let mut run = Run::default();
        run.receive(Vec::new(), Stage::Live, 0.);
        assert!(shows_card(Some(&run), false), "a primeira resposta vazia ainda é a conexão");
        run.receive(Vec::new(), Stage::Live, 2.);
        assert!(!shows_card(Some(&run), false) && run.wants(Stage::Live), "à espera de permissão o arquivo ainda não existe");
        assert!(run.wants(Stage::Answered), "acabou: confere mais uma vez");
        run.receive(vec![click(1., "Voltar")], Stage::Answered, 4.);
        assert!(shows_card(Some(&run), false) && !run.wants(Stage::Answered));
        let mut old_server = Run::default();
        old_server.receive(vec![ComputerStep { t: Some(1.), ..Default::default() }], Stage::Live, 0.);
        assert!(!shows_card(Some(&old_server), false));
        assert!(!shows_card(None, true), "a prévia da aba não lê");
    }

    #[test]
    fn a_file_that_left_the_server_keeps_what_was_read() {
        let mut run = Run::default();
        run.receive(vec![click(1., "Voltar")], Stage::Live, 0.);
        assert!(!run.receive(Vec::new(), Stage::Answered, 2.));
        assert!(run.steps.len() == 1 && !run.wants(Stage::Answered) && shows_card(Some(&run), false));
    }

    #[test]
    fn a_step_without_a_target_says_the_whole_sentence() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(step_text(&click(1., "Voltar"), false), ("Clicou em".into(), "Voltar".into()));
        assert_eq!(step_text(&ComputerStep { target: None, ..click(1., "") }, true), ("Clicando na tela".into(), String::new()));
        let keys = ComputerStep { action: Some(ComputerAction::Keys), ..Default::default() };
        assert_eq!(step_text(&keys, false).0, "Fez uma ação na tela");
        assert_eq!(step_text(&ComputerStep::default(), true).0, "Trabalhando");
        assert_eq!(ending(4, Some(34.)), "4 ações · 34 s");
        assert_eq!(ending(1, None), "1 ação");
    }
}
