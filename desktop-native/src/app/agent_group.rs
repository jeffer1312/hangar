//! Subagentes lançados juntos: um grupo só, em acordeão. A mesma linha serve à gaveta do rodapé, enquanto alguém roda, e à
//! conversa, depois que o último termina.
use std::hash::{Hash, Hasher};

use super::{panes::Area, working_orb::{ORB, OrbActivity, OrbLabelStyle}, *};
use crate::conversation::{AgentRun, Family};

const ROW: f32 = 34.;
const PAD: f32 = 9.;
const GAP: f32 = 9.;
const TASK_TEXT: f32 = 13.;
const TASK_MAX: f32 = 440.;
pub(super) const TIME_W: f32 = 52.;
pub(super) const GROUP_MAX_W: f32 = 860.;
/// Últimas ações na linha aberta.
pub(super) const STEPS: usize = 3;
const STEP: f32 = 23.;
/// Até quantos arquivos lidos ou editados em seguida aparecem pelo nome.
const FILES: usize = 3;
/// O traço de cada ação sobe até o meio da linha de cima.
const STEP_RISE: f32 = 12.;
/// Teto da altura do corpo enquanto ele abre ou fecha; aberto, fica com a altura que tiver.
const BODY_MAX: f32 = 200.;
/// Separa o grupo da linha dele nas chaves de aberto; sozinho no fim, marca que a pessoa já escolheu.
const ROW_MARK: &str = "#@";

#[derive(Clone, Debug, PartialEq)]
pub(super) enum AgentPhase { Running, Waiting, Done, Failed, Unsure(String) }

/// Uma ação do subagente.
#[derive(Clone, Debug, PartialEq, Hash)]
pub(super) struct AgentStep { pub n: u64, pub tool: String, pub text: String }

/// Um subagente como a linha dele mostra.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AgentLine {
    group: String,
    pub id: String,
    pub request: (Option<String>, String),
    /// Quem ele é na lista do disco, quando a conversa não tem a chamada para achá-lo.
    pub listed: Option<String>,
    pub task: String,
    pub kind: String,
    pub model: Option<String>,
    pub phase: AgentPhase,
    started: Option<f64>,
    finished: Option<f64>,
    pub elapsed: Option<Duration>,
    /// Nada enquanto a lista de subagentes não trouxe este.
    pub calls: Option<u64>,
    /// As últimas ações, com o nome da ferramenta e o número de cada uma na contagem, que não muda quando chega outra.
    pub steps: Vec<AgentStep>,
    /// As mesmas ações com as seguidas do mesmo tipo numa linha só, para os ramos do estilo Etapas.
    pub runs: Vec<AgentStep>,
    ending: Option<String>,
    activity: OrbActivity,
}

impl AgentLine {
    /// O que muda o desenho; o tempo fica de fora, porque corre sozinho.
    pub fn fingerprint(&self, h: &mut impl Hasher) {
        (&self.group, &self.id, &self.task, &self.kind, &self.model, self.calls, &self.steps, &self.ending).hash(h);
        (self.started.map(f64::to_bits), self.finished.map(f64::to_bits)).hash(h);
        std::mem::discriminant(&self.phase).hash(h);
        if let AgentPhase::Unsure(note) = &self.phase { note.hash(h); }
    }

    fn row_key(&self) -> String { format!("{}{ROW_MARK}{}", self.group, self.id) }

    /// Fim da linha fechada: a ação de agora, a conclusão ou o motivo.
    pub fn summary(&self) -> (String, Hsla) {
        match &self.phase {
            AgentPhase::Running => (self.steps.last().map_or_else(|| tr("agent_starting"), |step| step.text.clone()), theme::muted()),
            AgentPhase::Waiting => (super::activity::web("tool_agente_esperando"), theme::muted()),
            AgentPhase::Unsure(note) => (note.clone(), theme::muted()),
            AgentPhase::Done => (self.ending.clone().unwrap_or_else(|| tr("agent_done")), theme::body_text()),
            AgentPhase::Failed => (self.ending.clone().unwrap_or_else(|| tr("tool_failed")), theme::danger()),
        }
    }
}

pub(super) fn group_key(first: &str) -> String { format!("a-{first}") }

fn chosen_key(group: &str) -> String { format!("{group}{ROW_MARK}") }

/// Abre ou fecha a linha de `key` e fecha as outras de `groups`. `false` quando a chave não é de uma linha de subagente.
pub(super) fn toggle_row(expanded: &mut HashSet<String>, key: &str, groups: &[String]) -> bool {
    let Some((group, row)) = key.split_once(ROW_MARK) else { return false };
    let opens = !row.is_empty() && !expanded.contains(key);
    for group in groups.iter().map(String::as_str).chain([group]) {
        let mark = chosen_key(group);
        expanded.retain(|k| !k.starts_with(&mark));
        expanded.insert(mark);
    }
    if opens { expanded.insert(key.to_owned()); }
    true
}

/// A linha aberta e a chave que a fecha: a escolhida ou, sem escolha nenhuma, a primeira que falhou.
fn open_row(expanded: &HashSet<String>, lines: &[AgentLine]) -> Option<(usize, String)> {
    if let Some(at) = lines.iter().position(|line| expanded.contains(&line.row_key())) { return Some((at, lines[at].row_key())); }
    if lines.iter().any(|line| expanded.contains(&chosen_key(&line.group))) { return None; }
    lines.iter().position(|line| line.phase == AgentPhase::Failed).map(|at| (at, chosen_key(&lines[at].group)))
}

/// Uma ação do subagente em uma linha: verbo e arquivo, o comando enxuto ou a descrição do script.
fn step_text(name: &str, target: &str) -> String {
    let target = target.trim();
    let named = |verb: String, target: &str| if target.is_empty() { verb } else { conversation::one_line(&format!("{verb} {target}"), 140) };
    match conversation::family(Some(name)) {
        Family::Read | Family::Edit | Family::Create => named(rows::verb(Some(name)), target.rsplit(['/', '\\']).next().unwrap_or(target)),
        Family::Run if !target.is_empty() => conversation::one_line(&if name == "REPL" { target.to_owned() } else { conversation::command_label(target) }, 140),
        _ => named(rows::verb(Some(name)), target),
    }
}

/// O que junta ações seguidas de um subagente numa linha.
#[derive(Clone, Copy, PartialEq)]
enum Joined { Read, Edit, Code, Web, Command }

fn joined(name: &str) -> Option<Joined> {
    match steps_look::work_of(Some(name)) {
        theme::Work::Look if conversation::family(Some(name)) == Family::Read => Some(Joined::Read),
        theme::Work::Look if name != "ToolSearch" => Some(Joined::Code),
        theme::Work::Edit => Some(Joined::Edit),
        theme::Work::Web => Some(Joined::Web),
        // O script traz a descrição dele, que diz mais que a conta.
        theme::Work::Command if name != "REPL" => Some(Joined::Command),
        _ => None,
    }
}

/// O caminho da pasta da sessão sai do texto: é comprido e igual em todas as linhas.
fn inside(target: &str, dir: Option<&str>) -> String {
    let Some(dir) = dir.map(|dir| dir.trim_end_matches('/')).filter(|dir| dir.len() > 1) else { return target.to_owned() };
    let (mut out, mut rest) = (String::with_capacity(target.len()), target);
    while let Some(at) = rest.find(dir) {
        let (before, after) = (&rest[..at], &rest[at + dir.len()..]);
        let quote = before.chars().next_back().filter(|c| matches!(c, '\'' | '"'));
        // No meio de outro caminho, ou começo de um nome maior, não é ela.
        let starts = (if before.is_empty() { out.chars().next_back() } else { before.chars().next_back() }).is_none_or(|c| c.is_whitespace() || "'\"=(:".contains(c));
        let closed = quote.filter(|quote| after.starts_with(*quote)).map(|_| &after[1..]);
        let (kept, next) = match (closed, after.chars().next()) {
            _ if !starts => (None, after),
            (Some(path), _) if path.starts_with('/') => (Some((&before[..at - 1], "")), &path[1..]),
            (Some(path), _) => (Some((&before[..at - 1], ".")), path),
            (None, Some('/')) => (Some((before, "")), &after[1..]),
            (None, next) if next.is_none_or(|c| c.is_whitespace() || "'\");:".contains(c)) => (Some((before, ".")), after),
            _ => (None, after),
        };
        match kept { Some((head, tail)) => { out.push_str(head); out.push_str(tail); } None => { out.push_str(before); out.push_str(dir); } }
        rest = next;
    }
    out + rest
}

/// O número da sequência que já vinha de antes do corte da lista: a primeira ação dela não é conhecida.
pub(super) const CUT: u64 = u64::MAX;

/// As últimas ações com as seguidas do mesmo tipo juntas. `recent` é o fim da lista, e a ação 0 dele é a de número `first`.
fn run_steps(recent: &[(String, String)], first: u64, dir: Option<&str>) -> Vec<AgentStep> {
    let kinds: Vec<Option<Joined>> = recent.iter().map(|(name, _)| joined(name)).collect();
    let runs = capsule_look::action_runs(&kinds);
    let from = runs.len().saturating_sub(STEPS + 1);
    runs.into_iter().skip(from).map(|run| {
        let (name, target) = &recent[run.end - 1];
        let cut = first > 0 && run.start == 0 && run.len() > 1;
        let many = |n: usize| format!("{n}{}", if cut { "+" } else { "" });
        let mut files: Vec<&str> = Vec::new();
        for (_, path) in &recent[run.clone()] { let file = path.rsplit(['/', '\\']).next().unwrap_or(path); if !files.contains(&file) { files.push(file); } }
        let text = match joined(name).filter(|_| run.len() > 1) {
            Some(Joined::Read | Joined::Edit) if files.len() <= FILES => format!("{} {}", rows::verb(Some(name)), files.join(", ")),
            Some(Joined::Read) => tr("steps_files_read").replace("{n}", &many(files.len())),
            Some(Joined::Edit) => tr("capsule_edits").replace("{n}", &many(run.len())),
            Some(Joined::Code) => tr("steps_code_searches").replace("{n}", &many(run.len())),
            Some(Joined::Web) => tr("steps_web_searches").replace("{n}", &many(run.len())),
            Some(Joined::Command) => tr("steps_ran_commands").replace("{n}", &many(run.len())),
            None => step_text(name, &inside(target, dir)),
        };
        AgentStep { n: if cut { CUT } else { first + run.start as u64 }, tool: name.clone(), text }
    }).collect()
}

/// A primeira frase do que o subagente respondeu. Resposta que é só dado (JSON, bloco de código) não vira frase.
pub(super) fn ending_text(text: &str) -> Option<String> {
    let body = text.trim();
    if body.starts_with('{') || body.starts_with("```") || body.starts_with('[') && !body.contains("](") { return None; }
    let said: Vec<&str> = body.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("---")).collect();
    let said = if said.is_empty() { body.to_owned() } else { said.join("\n") };
    Some(conversation::thought_summary(&capsule_look::strip_markdown_inline(&said))).filter(|text| !text.is_empty())
}

fn activity_of(tool: Option<&str>) -> OrbActivity {
    match conversation::family(tool) {
        Family::Read | Family::Search => OrbActivity::Search,
        Family::Edit | Family::Create => OrbActivity::Edit,
        Family::Run => OrbActivity::Run,
        Family::Other => OrbActivity::Think,
    }
}

/// Do começo do primeiro ao fim do último; sem o horário de algum, nada.
fn group_time(lines: &[AgentLine]) -> Option<Duration> {
    let start = lines.iter().map(|line| line.started).collect::<Option<Vec<_>>>()?.into_iter().reduce(f64::min)?;
    let end = lines.iter().map(|line| line.finished).collect::<Option<Vec<_>>>()?.into_iter().reduce(f64::max)?;
    Duration::try_from_secs_f64((end - start).max(0.)).ok()
}

/// Quanto durou e quantas chamadas fizeram, o que se souber.
pub(super) fn group_facts(lines: &[AgentLine]) -> String {
    let calls = lines.iter().map(|line| line.calls).collect::<Option<Vec<_>>>().map(|calls| calls.into_iter().sum::<u64>() as usize);
    [group_time(lines).map(chrome::format_elapsed), calls.map(|calls| rows::counted("chip_calls", calls))].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// "2 concluídos" e "1 falhou", o que houver, com a cor de cada um.
pub(super) fn outcome_counts(lines: &[AgentLine]) -> Vec<(String, Hsla)> {
    let count = |phase: AgentPhase| lines.iter().filter(|line| line.phase == phase).count();
    let (done, failed) = (count(AgentPhase::Done), count(AgentPhase::Failed));
    let mut out = Vec::new();
    if done > 0 { out.push((rows::counted("agents_done", done), theme::success())); }
    if failed > 0 { out.push((rows::failed_count(failed), theme::danger())); }
    out
}

/// Quanto o que abre em `key` já abriu, de 0 a 1, indo e voltando; o primeiro desenho já nasce no lugar.
pub(super) fn fold_turn(key: String, open: bool, window: &mut Window, cx: &App) -> f32 {
    motion::turn_alone(SharedString::from(key), open, motion::ROW_OPEN, window, cx)
}

/// Corpo que abre e fecha: recortado enquanto anda, solto quando termina.
pub(super) fn folding(body: Div, turn: f32, max: f32) -> Div {
    body.when(turn < 1., |el| el.max_h(px(max * turn)).overflow_hidden().opacity(turn))
}

pub(super) fn chevron(turn: f32) -> Icon {
    chrome::small_icon(IconName::ChevronRight, 13., theme::faint()).transform(Transformation::rotate(percentage(0.25 * turn)))
}

pub(super) fn line_button(id: String, height: f32, cx: &App) -> Button {
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .w_full().h(px(height)).px(px(PAD)).rounded(px(8.))
}

pub(super) fn text_width(text: &str, size: f32, window: &Window) -> f32 {
    let mut style = window.text_style();
    style.font_weight = FontWeight::MEDIUM;
    let line = window.text_system().shape_line(SharedString::from(text.to_owned()), px(size), &[style.to_run(text.len())], None);
    f32::from(line.width)
}

impl Hangar {
    /// Só a fase do subagente da chamada `call`, para contar sem montar a linha.
    pub(super) fn agent_phase(&self, call: usize) -> Option<AgentPhase> {
        super::activity::agent_request(self.chat.events.get(call)?)?;
        Some(self.phase_of(call, self.effective_agent(call).as_ref()))
    }

    fn phase_of(&self, call: usize, run: Option<&AgentRun>) -> AgentPhase {
        let preview = self.in_tab_preview;
        let result = self.conversation.paired.get(&call).map(|&i| &self.chat.events[i]);
        let failed = result.is_some_and(|result| result.is_error == Some(true)) || !preview && self.agent_failed(call);
        let note = (!preview && !failed).then(|| self.codex_agent_state_note(call)).flatten();
        // De fundo, o resultado da chamada só confirma o lançamento: sem a lista não dá para dizer que acabou bem.
        let unknown = !preview && self.agent_work(call).is_none() && self.subagents_unread() && result.is_some_and(|result| result.bg_agent_id.is_some());
        let ended = !preview && self.agent_ended(call);
        match (run, note) {
            _ if failed => AgentPhase::Failed,
            (Some(run), _) if run.waiting => AgentPhase::Waiting,
            (_, Some(note)) => AgentPhase::Unsure(note),
            (Some(run), None) if run.running => AgentPhase::Running,
            _ if result.is_none() && !ended => AgentPhase::Unsure(tr("tool_no_result")),
            _ if unknown => AgentPhase::Unsure(super::activity::web("atividade_estado_indisponivel")),
            _ => AgentPhase::Done,
        }
    }

    /// O subagente da chamada `call` como a linha dele mostra. Na prévia da aba vale só o que a conversa traz: a lista do
    /// disco é a da sessão aberta.
    pub(super) fn agent_line(&self, group: &str, call: usize) -> Option<AgentLine> {
        let event = self.chat.events.get(call)?;
        let request = super::activity::agent_request(event)?;
        let input = |field: &str| event.tool_input.as_ref().and_then(|i| i.get(field)).and_then(Value::as_str)
            .map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let preview = self.in_tab_preview;
        let run: Option<AgentRun> = if preview { self.conversation.activity.agents.iter().find(|agent| agent.call == call).cloned() }
            else { self.effective_agent(call) };
        let result = self.conversation.paired.get(&call).map(|&i| &self.chat.events[i]);
        let refused = result.filter(|result| result.is_error == Some(true));
        let work = if preview { None } else { self.agent_work(call) };
        let phase = self.phase_of(call, run.as_ref());
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.;
        let elapsed = run.as_ref().filter(|run| match phase {
            AgentPhase::Running | AgentPhase::Done => true, AgentPhase::Failed => !run.running, _ => false,
        }).and_then(|run| run.elapsed(now));
        let steps = work.map(|(calls, recent, _)| {
            // Uma além das que ficam: é a que sai de cena quando chega outra.
            let from = recent.len().saturating_sub(STEPS + 1);
            recent.iter().enumerate().skip(from)
                .map(|(at, (name, target))| AgentStep { n: (calls + at as u64).saturating_sub(recent.len() as u64), tool: name.clone(), text: step_text(name, target) }).collect()
        }).unwrap_or_default();
        let runs = work.filter(|_| steps_look::on()).map(|(calls, recent, _)| run_steps(recent, calls.saturating_sub(recent.len() as u64), self.session_dir())).unwrap_or_default();
        let said = work.and_then(|(_, _, text)| ending_text(text));
        let ending = match phase {
            AgentPhase::Done => said,
            AgentPhase::Failed => refused.and_then(|result| result.result.as_deref()?.lines().map(str::trim).find(|line| !line.is_empty()))
                .map(|line| conversation::one_line(line, 140)).or(said),
            _ => None,
        };
        Some(AgentLine {
            group: group.to_owned(), id: event.id.clone(),
            task: run.as_ref().map_or_else(|| request.1.clone(), |run| run.description.clone()),
            request, listed: None,
            kind: input("subagent_type").or_else(|| input("agent_type")).unwrap_or_else(|| conversation::tool_display_name("Agent")),
            model: if preview { input("model") } else { self.agent_card_model(call, input("model")) },
            phase, elapsed,
            started: run.as_ref().and_then(|run| run.started_at),
            finished: run.as_ref().filter(|run| !run.running).and_then(|run| run.finished_at),
            calls: work.map(|(calls, _, _)| calls),
            activity: activity_of(work.and_then(|(_, recent, _)| recent.last()).map(|(name, _)| name.as_str())),
            steps, runs, ending,
        })
    }

    fn session_dir(&self) -> Option<&str> { self.selected.as_ref().and_then(|session| session.cwd.as_deref()) }

    /// Os subagentes lançados por um script que ainda roda, lidos da lista do disco.
    pub(super) fn script_agent_lines(&self, group: &str, since: f64) -> Vec<AgentLine> {
        let now = side::now_seconds();
        self.subs_apart(since).into_iter().map(|(sub, phase, ended)| {
            let task = sub.title.clone().unwrap_or_else(|| super::activity::web("atividade_subagente"));
            AgentLine {
                group: group.to_owned(), id: format!("script-{}", sub.agent_id), listed: Some(sub.agent_id.clone()),
                request: (sub.prompt.clone(), task.clone()), task,
                kind: sub.agent_type.clone().unwrap_or_else(|| conversation::tool_display_name("Agent")), model: sub.model.clone(),
                ending: ending_text(&sub.last_text).filter(|_| phase != AgentPhase::Running), phase,
                started: sub.started, finished: ended,
                elapsed: sub.started.and_then(|from| Duration::try_from_secs_f64((ended.unwrap_or(now) - from).max(0.)).ok()),
                calls: Some(sub.calls), steps: Vec::new(),
                runs: run_steps(&sub.recent, sub.calls.saturating_sub(sub.recent.len() as u64), self.session_dir()),
                activity: activity_of(sub.recent.last().map(|(name, _)| name.as_str())),
            }
        }).collect()
    }

    /// As linhas dos subagentes, uma aberta por vez. As tarefas ocupam a mesma largura, para as ações começarem juntas.
    pub(super) fn render_agent_lines(&self, area: Area, lines: &[AgentLine], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = if self.in_tab_preview { None } else { open_row(&self.expanded, lines) };
        let task_w = lines.iter().map(|line| text_width(&line.task, TASK_TEXT, window)).fold(0., f32::max).ceil().min(TASK_MAX);
        let mut rows = Vec::with_capacity(lines.len());
        for (at, line) in lines.iter().enumerate() {
            let closes = open.as_ref().filter(|(row, _)| *row == at).map(|(_, key)| key.clone());
            rows.push(self.render_agent_line(area, line, closes, task_w, window, cx));
        }
        let unread = lines.first().filter(|_| !self.in_tab_preview && self.subagents_unread()).map(|line| {
            div().w_full().flex().items_center().gap(px(8.)).px(px(PAD)).py(px(4.)).text_size(px(12.5)).text_color(theme::warning())
                .child(div().min_w_0().truncate().child(super::activity::web("atividade_erro_subagentes")))
                .child(Button::new(SharedString::from(format!("{}-retry", line.row_key()))).ghost().small().label(tr("retry"))
                    .on_click(cx.listener(|this, _, _, _| this.count_subagents())))
        });
        div().w_full().flex().flex_col().gap(px(1.)).children(rows).children(unread)
    }

    /// Há quanto tempo o subagente trabalha, andando sozinho, ou quanto ele levou.
    pub(super) fn agent_time(&self, area: Area, key: &str, line: &AgentLine, live: bool) -> Div {
        let since = line.elapsed.filter(|_| live).and_then(|elapsed| Instant::now().checked_sub(elapsed));
        div().w(px(TIME_W)).h(px(16.)).flex_shrink_0().flex().items_center().justify_end().text_size(px(11.5)).text_color(theme::muted())
            .map(|el| match (since, line.elapsed) {
                (Some(since), _) => el.child(self.ago_slot(area, format!("{key}-elapsed"), since, None, chrome::ElapsedLook::End { size: 11.5, color: theme::muted() })),
                (None, Some(elapsed)) => el.child(chrome::format_elapsed(elapsed)),
                (None, None) => el,
            })
    }

    /// `closes`: a chave que fecha a linha, quando ela está aberta.
    fn render_agent_line(&self, area: Area, line: &AgentLine, closes: Option<String>, task_w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (preview, key, open) = (self.in_tab_preview, line.row_key(), closes.is_some());
        let turn = if preview { 0. } else { fold_turn(format!("{key}-turn"), open, window, cx) };
        let live = line.phase == AgentPhase::Running && !preview;
        let lead = if live {
            self.orb_label_slot(area, format!("{key}-orb"), line.activity, line.task.clone(), OrbLabelStyle { gap: GAP, size: TASK_TEXT, weight: FontWeight::MEDIUM })
        } else {
            let mark = match line.phase {
                AgentPhase::Done => chrome::small_icon(IconName::CircleCheck, 15., theme::success()).into_any_element(),
                AgentPhase::Failed => chrome::small_icon(IconName::CircleX, 15., theme::danger()).into_any_element(),
                AgentPhase::Waiting => chrome::small_icon(IconName::Hourglass, 13., theme::muted()).into_any_element(),
                AgentPhase::Running | AgentPhase::Unsure(_) => div().size(px(7.)).rounded_full().bg(theme::accent()).into_any_element(),
            };
            let shown = if preview { 1. } else { motion::enter(SharedString::from(format!("{key}-mark")), motion::FADE_QUICK, window, cx) };
            div().min_w_0().flex().items_center().gap(px(GAP))
                .child(div().size(px(ORB)).flex_shrink_0().flex().items_center().justify_center().opacity(shown).child(mark))
                .child(div().min_w_0().truncate().text_size(px(TASK_TEXT)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(line.task.clone()))
                .into_any_element()
        };
        let (summary, color) = line.summary();
        let steps = steps_look::on();
        let time = self.agent_time(area, &key, line, live);
        let name = format!("{}. {summary}", line.task);
        let head = div().w_full().h_full().min_w_0().flex().items_center().gap(px(GAP))
            .child(div().w(px(ORB + GAP + task_w)).min_w_0().flex_shrink(1.).flex().child(lead))
            .child(div().flex_1().min_w_0().pl(px(7.)).truncate().text_size(px(12.5)).map(|el| if steps && !preview {
                el.text_color(theme::faint()).child([Some(line.kind.clone()), line.model.clone()].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "))
            } else { el.text_color(color).when(!open, |el| el.child(summary.clone())) }))
            .child(time)
            .when(!preview, |el| el.child(chevron(turn)));
        if preview { return div().w_full().h(px(ROW)).px(px(PAD)).child(head).into_any_element(); }
        // No estilo Etapas a resposta fica embaixo do nome.
        let below = (steps && !open).then(|| div().w_full().min_w_0().pl(px(PAD + ORB + GAP)).pr(px(PAD + 22.)).pb(px(6.))
            .text_size(px(13.)).line_height(px(19.)).text_color(if line.phase == AgentPhase::Failed { color } else { theme::muted() }).line_clamp(2).text_ellipsis().child(summary));
        let toggle = closes.unwrap_or_else(|| key.clone());
        div().w_full().flex().flex_col().rounded(px(8.)).when(open, |el| el.bg(theme::text().alpha(0.035)))
            .child(line_button(key.clone(), ROW, cx).toggled(open).accessibility_label(name).child(head)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle.clone(), cx))))
            .children(below)
            .when(turn > 0., |el| el.child(folding(self.render_agent_body(line, &key, window, cx), turn, BODY_MAX)))
            .into_any_element()
    }

    /// O que a linha aberta mostra: a conclusão, as últimas ações e quem é o subagente.
    fn render_agent_body(&self, line: &AgentLine, key: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let live = line.phase == AgentPhase::Running;
        let (ending, color) = line.summary();
        let ending = matches!(line.phase, AgentPhase::Done | AgentPhase::Failed).then(|| div().pt(px(2.)).pb(px(6.)).text_size(px(13.)).line_height(px(19.))
            .text_color(if line.phase == AgentPhase::Failed { color } else { theme::text() }).child(ending));
        // Aberta agora, as ações já estão lá; depois disso, só a que chega entra andando.
        let settled = motion::enter(SharedString::from(format!("{key}-body")), motion::TOOL_REVEAL, window, cx);
        let arrival = line.steps.last().map(|step| motion::enter(SharedString::from(format!("{key}-step-{}", step.n)), motion::TOOL_REVEAL, window, cx));
        let t = arrival.filter(|_| live && settled >= 1.).unwrap_or(1.);
        let last = line.steps.len().saturating_sub(1);
        let kept = line.steps.len().saturating_sub(STEPS);
        let from = if t < 1. { kept.saturating_sub(1) } else { kept };
        let steps = line.steps.iter().enumerate().skip(from).map(|(at, step)| {
            let shown = if at < kept { 1. - t } else if at == last { t } else { 1. };
            let height = if at == last { STEP * t } else { STEP };
            div().relative().w_full().h(px(height)).flex_shrink_0().pl(px(16.)).flex().items_center().opacity(shown)
                .child(div().absolute().left(px(3.)).top(px(-STEP_RISE)).w(px(9.)).h(px(STEP)).border_l_1().border_b_1().border_color(theme::border_strong()).rounded_bl(px(6.)))
                .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(if live && at == last { theme::text() } else { theme::muted() }).child(step.text.clone()))
        }).collect::<Vec<_>>();
        // A lista cheia não muda de altura: a ação que chega empurra a mais velha para fora por cima.
        let height = if kept > 0 { STEP * STEPS as f32 } else { STEP * (last as f32 + t) };
        let steps = (!steps.is_empty()).then(|| div().w_full().mt(px(-STEP_RISE)).pt(px(STEP_RISE)).h(px(height + STEP_RISE)).overflow_hidden()
            .flex().flex_col().justify_end().children(steps));
        let faint = |text: String| div().flex_shrink_0().child(text);
        let request = line.request.clone();
        let label = tr_shared("linked_children_open", &[]);
        div().w_full().flex().flex_col().pl(px(PAD + ORB + GAP + 1.)).pr(px(PAD)).pb(px(9.))
            .children(ending)
            .children(steps)
            .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).pt(px(7.)).text_size(px(12.)).text_color(theme::faint())
                .child(faint(line.kind.clone()))
                .when_some(line.model.clone(), |el, model| el.child(faint("·".into()))
                    .child(div().min_w_0().truncate().font_family(theme::MONO).text_size(px(11.)).child(model)))
                .when_some(line.calls, |el, calls| el.child(faint("·".into())).child(faint(rows::counted("chip_calls", calls as usize))))
                .child(div().flex_1())
                .child(Button::new(SharedString::from(format!("{key}-chat")))
                    .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::accent_text()).hover(theme::accent_dim()).active(theme::accent_dim()))
                    .h(px(26.)).px(px(9.)).rounded(px(7.)).border_1().border_color(theme::border()).accessibility_label(label.clone())
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).child(label)
                        .child(chrome::small_icon(IconName::ExternalLink, 12., theme::accent_text())))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_agent(request.clone(), cx)))))
    }

    /// O grupo na conversa, depois que o último termina: uma linha fechada, que só abre no clique.
    pub(super) fn render_agent_group(&self, id: &str, tools: &[Tool], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lines: Vec<AgentLine> = tools.iter().filter_map(|tool| self.agent_line(id, tool.call)).collect();
        let open = self.expanded.contains(id);
        let turn = fold_turn(format!("{id}-turn"), open, window, cx);
        let facts = group_facts(&lines);
        let title = chrome::subagents_label(lines.len());
        let counts = outcome_counts(&lines);
        let name = [title.clone(), facts.clone()].into_iter().chain(counts.iter().map(|(text, _)| text.clone())).filter(|text| !text.is_empty()).collect::<Vec<_>>().join(", ");
        let key = id.to_owned();
        // No bloco de trabalho a linha segue as colunas do resumo de pensamento: ícone, contagem, tempo e seta.
        let block = !theme::before_themes();
        let head = line_button(format!("{id}-head"), if block { 28. } else { 32. }, cx).when(block, |el| el.px(px(4.))).toggled(open).accessibility_label(name)
            .child(div().w_full().h_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.))
                .child(div().when(block, |el| el.w(px(24.)).flex_shrink_0().flex().justify_center())
                    .child(chrome::small_icon(IconName::Bot, if block { 15. } else { 14. }, if block { theme::faint() } else { theme::muted() })))
                .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).text_color(if block { theme::muted() } else { theme::text() }).child(title))
                .child(div().flex_1().min_w_0().truncate().when(block, |el| el.text_size(px(12.))).text_color(theme::faint()).child(facts))
                .children(counts.into_iter().map(|(text, color)| div().flex_shrink_0().when(block, |el| el.text_size(px(12.))).text_color(color).child(text)))
                .when(block, |el| el.child(div().w(px(TIME_W)).flex_shrink_0()))
                .child(chevron(turn)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        let body = (turn > 0.).then(|| {
            let max = lines.len() as f32 * (ROW + 1.) + BODY_MAX;
            folding(self.render_agent_lines(Area::Conversation, &lines, window, cx).pt(px(2.)), turn, max)
        });
        div().w_full().flex().flex_col()
            .when(!block, |el| el.max_w(px(GROUP_MAX_W)).p(px(4.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed()))
            .font_family(theme::ui_font()).child(head).children(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob traz o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn line(id: &str, phase: AgentPhase) -> AgentLine {
        AgentLine { group: "a-1".into(), id: id.into(), request: (None, String::new()), listed: None, task: id.into(), kind: String::new(), model: None, phase,
            started: Some(10.), finished: Some(20.), elapsed: None, calls: Some(1), steps: Vec::new(), runs: Vec::new(), ending: None, activity: OrbActivity::Think }
    }

    #[test]
    fn repeated_actions_in_a_row_become_one_line() {
        crate::i18n::english_in_this_thread(false);
        let act = |name: &str, target: &str| (name.to_owned(), target.to_owned());
        let recent = [act("Read", "/r/a.rs"), act("Read", "/r/b.rs"), act("Read", "/r/a.rs"), act("Grep", "x"), act("Grep", "y"), act("Bash", "ls '/r/sub'/c")];
        let texts = |first: u64| run_steps(&recent, first, Some("/r")).into_iter().map(|step| (step.n, step.text)).collect::<Vec<_>>();
        assert_eq!(texts(0), [(0, "Leu a.rs, b.rs".to_owned()), (3, "Fez 2 buscas no código".to_owned()), (5, "ls '/r/sub'/c".replace("/r/", ""))]);
        let cut = |first: u64| run_steps(&recent[3..5], first, None).remove(0);
        assert_eq!((cut(9).n, cut(9).text.as_str()), (CUT, "Fez 2+ buscas no código"), "a lista começa no meio da sequência");
        assert_eq!(cut(9), cut(10), "a mesma sequência não vira outra linha a cada ação nova");
        assert_eq!(run_steps(&[act("ToolSearch", "x"), act("Grep", "y")], 0, None).len(), 2);
    }

    #[test]
    fn the_session_folder_leaves_the_text_only_where_it_is_the_path() {
        let text = |target: &str| inside(target, Some("/app"));
        assert_eq!(text("cat '/app'/a.js \"/app/b c.js\" /app/d.js"), "cat a.js \"b c.js\" d.js");
        assert_eq!(text("cd /app && find '/app' -type f"), "cd . && find . -type f");
        assert_eq!(text("ls src/app/x /app-novo/y"), "ls src/app/x /app-novo/y");
    }

    #[test]
    fn one_row_opens_at_a_time_and_a_closed_one_stays_closed() {
        let lines = [line("1", AgentPhase::Done), line("2", AgentPhase::Failed), line("3", AgentPhase::Running)];
        let mut expanded = HashSet::new();
        let opened = |expanded: &HashSet<String>| open_row(expanded, &lines).map(|(at, _)| at);
        assert_eq!(opened(&expanded), Some(1), "sem escolha, abre a que falhou");
        let close = open_row(&expanded, &lines).unwrap().1;
        assert!(toggle_row(&mut expanded, &close, &[]));
        assert_eq!(opened(&expanded), None, "fechada pela pessoa, não reabre sozinha");
        toggle_row(&mut expanded, &lines[0].row_key(), &[]);
        assert_eq!(opened(&expanded), Some(0));
        toggle_row(&mut expanded, &lines[2].row_key(), &[]);
        assert_eq!(opened(&expanded), Some(2), "abrir uma fecha a outra");
        toggle_row(&mut expanded, &lines[2].row_key(), &[]);
        assert_eq!(opened(&expanded), None);
    }

    #[test]
    fn a_row_closes_the_ones_of_the_batches_beside_it_and_keeps_other_keys() {
        let mut expanded: HashSet<String> = ["a-1#@x", "a-9", "t1#tabela"].map(String::from).into();
        assert!(toggle_row(&mut expanded, "a-9#@y", &["a-1".into(), "a-9".into()]));
        assert!(!expanded.contains("a-1#@x") && expanded.contains("a-9#@y") && expanded.contains("a-9") && expanded.contains("t1#tabela"));
        assert!(!toggle_row(&mut expanded, "t1#tabela", &[]), "chave de outra linha segue o caminho comum");
    }

    #[test]
    fn a_step_says_the_file_the_command_or_the_script() {
        assert!(step_text("Read", "/repo/src/app.rs").ends_with(" app.rs"));
        assert!(step_text("Edit", "C:\\repo\\app.rs").ends_with(" app.rs"));
        assert_eq!(step_text("Bash", "cd /repo && cargo check 2>&1 | tail -5"), "cargo check");
        assert_eq!(step_text("REPL", "Lê os testes"), "Lê os testes");
        assert_eq!(step_text("Bash", ""), rows::verb(Some("Bash")));
    }

    #[test]
    fn the_ending_is_a_sentence_and_never_raw_data_or_markdown() {
        assert_eq!(ending_text("## Resultado\n\nA **pílula** só aparece com `footer`. Depois some.").as_deref(), Some("A pílula só aparece com footer."));
        assert_eq!(ending_text("[Guia](https://x.dev) pronto.").as_deref(), Some("Guia pronto."));
        for raw in ["{\"ok\":true}", "[1, 2]", "```json\n{}\n```", "  "] { assert_eq!(ending_text(raw), None, "{raw}"); }
    }

    #[test]
    fn the_group_counts_outcomes_and_spans_from_first_start_to_last_end() {
        let mut lines = vec![line("1", AgentPhase::Done), line("2", AgentPhase::Failed), line("3", AgentPhase::Running)];
        assert_eq!(outcome_counts(&lines).len(), 2);
        assert!(outcome_counts(&lines[2..]).is_empty());
        lines[1].finished = Some(83.);
        assert_eq!(group_time(&lines), Some(Duration::from_secs(73)));
        lines[0].finished = None;
        assert_eq!(group_time(&lines), None);
    }
}
