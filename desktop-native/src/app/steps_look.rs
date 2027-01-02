//! Estilo Etapas: o trabalho de um turno num bloco que diz quanto pensou, o que mudou e quanto durou, e dentro dele uma linha por etapa
//! num trilho só, com o nome do que foi feito em palavras. O que cada etapa abre é o que o app já mostrava (arquivo,
//! edição, memória); resultado que é só dado vira campos com nome (`readable`).
use super::*;
use super::capsule_look::{CapsuleFilter, CapsuleSummary, summarize_capsule, timeline_step};
use crate::{conversation::{Family, Task, TaskStatus}, editdiff, theme::Work};
use std::{cell::Cell, rc::Rc};

/// Etapas à vista num bloco aberto; as de antes ficam a um clique.
const RECENT: usize = 10;
/// Linhas de um arquivo lido na conversa; o resto se vê abrindo o arquivo.
const READ_LINES: usize = 40;
const READ_LINE_CHARS: usize = 400;
/// Leituras e buscas seguidas, e edições do mesmo arquivo, viram uma linha a partir de duas; comandos e chamadas iguais, de três.
const PAIR_MIN: usize = 2;
const SAME_MIN: usize = 3;

const OPEN: motion::Spec = motion::ROW_IN.lasting(300);
const CLOSE: motion::Spec = motion::ROW_IN.lasting(200);
const STEP_IN: motion::Spec = motion::ROW_IN.lasting(320);
/// Um pouco mais longo que a entrada de uma etapa: enquanto o bloco se monta, nenhuma delas entra andando.
const SETTLE: motion::Spec = motion::ROW_IN.lasting(380);
const MARK: motion::Spec = motion::ROW_CHECK.lasting(360);
/// Quanto o bloco ainda espera aberto depois do último subagente.
const RETURN: Duration = Duration::from_millis(2400);
const STAGGER: u64 = 28;
const STAGGERED: usize = 9;
/// Marca da assinatura da linha que fecha o turno.
pub(super) const TURN_END: &str = "|turn-end";

pub(super) fn on() -> bool { appearance::get().tool_look == appearance::ToolLook::Steps }

/// Uma parte que abre e fecha pela altura medida dela. Aberta, solta a altura.
pub(super) struct Fold { pub turn: f32, since: Option<Duration>, height: Rc<Cell<f32>> }

pub(super) fn fold(key: String, open: bool, still: bool, window: &mut Window, cx: &App) -> Fold {
    type State = (bool, Option<Instant>, Rc<Cell<f32>>);
    let (at, height) = window.with_global_id(ElementId::Name(key.into()), |id, window| window.with_element_state(id, |state: Option<State>, _| {
        let (was, at, height) = state.unwrap_or_else(|| (open, None, Rc::default()));
        let at = if was == open { at } else { Some(Instant::now()) };
        ((at, height.clone()), (open, at, height))
    }));
    let Some(at) = at.filter(|_| !still && !cx.reduce_motion()) else { return Fold { turn: if open { 1. } else { 0. }, since: None, height } };
    let spec = if open { OPEN } else { CLOSE };
    let raw = spec.raw(at);
    if raw < 1. || open && at.elapsed() < STEP_IN.after(STAGGERED as u64 * STAGGER).total() { motion::request_frame(window, cx); }
    let t = spec.ease(raw);
    Fold { turn: if open { t } else { 1. - t }, since: open.then(|| at.elapsed()), height }
}

impl Fold {
    pub fn shown(&self) -> bool { self.turn > 0. }

    /// A linha `n` do que abriu agora: chega um pouco depois da anterior.
    pub fn row(&self, n: usize, row: Div) -> Div {
        let Some(since) = self.since else { return row };
        let spec = STEP_IN.after(n.min(STAGGERED) as u64 * STAGGER);
        let raw = spec.raw_after(since);
        if raw >= 1. { return row; }
        let t = spec.ease(raw);
        row.relative().opacity(t).top(px(8. * (1. - t)))
    }

    pub fn wrap(self, body: impl IntoElement) -> Div {
        let height = self.height.clone();
        let probe = canvas(move |bounds, _, _| height.set(f32::from(bounds.size.height)), |_, _, _, _| {}).absolute().inset_0();
        let measured = div().w_full().relative().child(body).child(probe);
        if self.turn >= 1. { return measured; }
        div().w_full().relative().overflow_hidden().h(px(self.height.get() * self.turn)).opacity(self.turn)
            .child(measured.absolute().top_0().left_0().right_0())
    }
}

/// Uma etapa em palavras: o que foi feito, em quê e, apagado, o detalhe.
#[derive(Debug, PartialEq)]
pub(super) struct StepText { pub icon: IconName, pub verb: String, pub strong: String, pub faint: String, pub mono: bool }

impl StepText {
    pub fn new(icon: IconName, verb: &str, strong: String) -> Self {
        Self { icon, verb: tr(verb), strong, faint: String::new(), mono: false }
    }

    pub fn thought(text: &str) -> Self {
        Self { icon: IconName::Brain, verb: String::new(), strong: conversation::thought_summary(text), faint: String::new(), mono: false }
    }

    pub fn faint(mut self, text: String) -> Self { self.faint = text; self }
    fn mono(mut self) -> Self { self.mono = true; self }

    pub fn name(&self) -> String {
        [&self.verb, &self.strong, &self.faint].into_iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join(" ")
    }
}

/// O nome do arquivo e as últimas pastas dele.
fn place(path: &str) -> (String, String) {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    let Some((file, dirs)) = parts.split_last() else { return Default::default() };
    ((*file).to_owned(), dirs[dirs.len().saturating_sub(3)..].join("/"))
}

/// A família da chamada, com a edição que chega por outro nome (o `apply_patch` do Codex).
fn family_of(call: &ChatEvent) -> Family {
    let name = call.tool_name.as_deref();
    match conversation::family(name) {
        Family::Other if name.is_some_and(|name| name.eq_ignore_ascii_case("write")) => Family::Create,
        Family::Other if editdiff::is_edit(name) => Family::Edit,
        family => family,
    }
}

/// O tipo de trabalho de uma ferramenta pelo nome dela.
pub(super) fn work_of(name: Option<&str>) -> Work {
    match conversation::family(name) {
        Family::Search if matches!(name, Some("WebSearch" | "WebFetch")) => Work::Web,
        Family::Read | Family::Search => Work::Look,
        Family::Edit | Family::Create => Work::Edit,
        Family::Run => Work::Command,
        Family::Other => Work::Tool,
    }
}

/// O mesmo para uma chamada da conversa, que diz mais que o nome.
fn work_kind(call: &ChatEvent) -> Work {
    match family_of(call) {
        Family::Read if command_output(editdiff::input_path(call.tool_input.as_ref())) => Work::Command,
        Family::Edit | Family::Create => Work::Edit,
        _ => work_of(call.tool_name.as_deref()),
    }
}

/// O ícone de uma ação conhecida só pelo nome da ferramenta.
pub(super) fn work_icon(name: &str) -> IconName {
    match conversation::family(Some(name)) {
        Family::Read => IconName::FileText,
        Family::Edit => IconName::FilePen,
        Family::Create => IconName::FilePlus,
        Family::Search => match name { "WebSearch" => IconName::Globe, "WebFetch" => IconName::BookOpen, _ => IconName::Search },
        Family::Run => if name == "REPL" { IconName::Code } else { IconName::Terminal },
        Family::Other if name == "Skill" => IconName::Puzzle,
        Family::Other if conversation::mcp_parts(name).is_some() => IconName::Plug,
        Family::Other => IconName::Wrench,
    }
}

/// O ícone num quadradinho da mesma cor.
pub(super) fn tile(icon: IconName, color: Hsla, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded(px(size * 0.3)).bg(theme::tint_fill(color)).flex().items_center().justify_center()
        .child(chrome::small_icon(icon, size * 0.64, color))
}

/// Os arquivos de uma edição; o `apply_patch` muda vários numa chamada só.
fn edited_paths(call: &ChatEvent) -> Vec<String> {
    let mut paths: Vec<String> = match call.tool_input.as_ref().and_then(|input| input.get("file_path")) {
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => vec![editdiff::input_path(call.tool_input.as_ref()).to_owned()],
    };
    paths.retain(|path| !path.is_empty());
    if paths.is_empty() { paths = editdiff::of(call).iter().flat_map(|edits| edits.iter()).map(|edit| edit.path.clone()).collect(); }
    // O Codex que escreve o patch dentro de um script nem sempre o manda separado.
    if paths.is_empty() && let Some(code) = call.tool_input.as_ref().and_then(|input| input.get("code")).and_then(Value::as_str) {
        // Dentro de aspas a quebra de linha vem escrita, e não quebrada.
        paths = code.lines().flat_map(|line| line.split("\\n")).filter_map(|line| ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|mark| line.strip_prefix(mark)))
            .map(|path| path.trim().to_owned()).collect();
    }
    let mut seen = HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    paths
}

/// Código no lugar de um comando: o REPL do Claude e o `exec` do Codex.
fn is_script(call: &ChatEvent) -> bool {
    let has = |key: &str| call.tool_input.as_ref().and_then(|input| input.get(key)).is_some_and(Value::is_string);
    call.tool_name.as_deref() == Some("REPL")
        || conversation::family(call.tool_name.as_deref()) == Family::Run && has("code") && !has("command") && !has("cmd")
}

pub(super) fn brain_tile() -> Div { tile(IconName::Brain, theme::work(Work::Think), 22.) }

pub(super) fn step_text(call: &ChatEvent) -> StepText {
    let name = call.tool_name.as_deref();
    let input = call.tool_input.as_ref();
    let field = |key: &str| input.and_then(|i| i.get(key)).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let summary = || conversation::summarize_input(name, input);
    let file = |icon, verb: &str| {
        let (file, dir) = place(editdiff::input_path(input));
        StepText::new(icon, verb, file).faint(dir)
    };
    let edited = |icon, verb: &str| match edited_paths(call).as_slice() {
        [only] => { let (file, dir) = place(only); StepText::new(icon, verb, file).faint(dir) }
        paths => StepText::new(icon, verb, paths.iter().map(|path| place(path).0).collect::<Vec<_>>().join(", ")),
    };
    match family_of(call) {
        Family::Read if command_output(editdiff::input_path(input)) => StepText::new(IconName::Terminal, "steps_read_output", String::new()),
        Family::Read => {
            let text = file(IconName::FileText, "chip_read");
            let number = |key: &str| input.and_then(|i| i.get(key)).and_then(Value::as_u64);
            match (number("offset"), number("limit")) {
                (None, None) => text,
                (from, limit) => {
                    let from = from.unwrap_or(1).max(1);
                    let lines = match limit {
                        Some(limit) => tr("steps_lines").replace("{from}", &from.to_string()).replace("{to}", &(from + limit).saturating_sub(1).to_string()),
                        None => tr("steps_lines_from").replace("{from}", &from.to_string()),
                    };
                    let faint = [text.faint.clone(), lines].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                    text.faint(faint)
                }
            }
        }
        Family::Edit => edited(IconName::FilePen, "chip_edit"),
        Family::Create => edited(IconName::FilePlus, "chip_create"),
        Family::Search => match name {
            Some("WebSearch") => StepText::new(IconName::Globe, "steps_web", summary()),
            Some("WebFetch") => {
                let url = field("url").unwrap_or_default();
                StepText::new(IconName::BookOpen, "steps_page", accounts::host(url).to_owned()).faint(conversation::one_line(url, 90))
            }
            Some("ToolSearch") => StepText { icon: IconName::Wrench, verb: String::new(), strong: tr_shared("ferr_desktop_linha_ferramentas", &[]),
                faint: String::new(), mono: false },
            _ => StepText::new(IconName::Search, "chip_search", field("pattern").map(|p| conversation::one_line(p, 80)).unwrap_or_else(summary))
                .faint(field("path").map(|path| place(path).0).unwrap_or_default()),
        },
        Family::Run if is_script(call) => match field("description") {
            Some(description) => StepText::new(IconName::Code, "steps_script", conversation::one_line(description, 120)),
            // A primeira linha do código não diz nada a quem não programa.
            None => StepText::new(IconName::Code, "steps_script_bare", String::new()),
        },
        Family::Run => {
            let command = field("command").map(|command| command_text(after_cd(command))).unwrap_or_else(|| command_text(&summary()));
            match field("description") {
                Some(description) => StepText { icon: IconName::Terminal, verb: String::new(), strong: conversation::one_line(description, 110), faint: command, mono: true },
                None => StepText::new(IconName::Terminal, "steps_command_bare", String::new()).faint(command).mono(),
            }
        }
        Family::Other => match name.unwrap_or_default() {
            "Skill" => StepText::new(IconName::Puzzle, "steps_skill", field("skill").unwrap_or_default().to_owned()),
            "AskUserQuestion" => {
                let asked = input.and_then(|i| i.get("questions")).and_then(|q| q.get(0)).and_then(|q| q.get("question")).and_then(Value::as_str);
                StepText::new(IconName::MessageCircleQuestionMark, "steps_asked", conversation::one_line(asked.unwrap_or_default(), 130))
            }
            tool if conversation::is_agent_call(Some(tool)) => StepText::new(IconName::Bot, "steps_called",
                conversation::one_line(field("description").or_else(|| field("task_name")).unwrap_or_default(), 110)),
            _ if sends_files(call) => StepText::new(IconName::Send, "steps_sent", String::new()),
            tool => {
                let hint = conversation::one_line(&summary(), 110);
                match conversation::mcp_parts(tool) {
                    Some((server, tool)) => StepText::new(IconName::Plug, "steps_used", readable::words(tool))
                        .faint([readable::words(server), hint].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")),
                    None => StepText::new(IconName::Wrench, "steps_used", readable::words(tool)).faint(hint),
                }
            }
        },
    }
}

fn command_text(command: &str) -> String { conversation::one_line(&conversation::command_label(command), 120) }

/// O comando sem o `cd <pasta>` da frente: a pasta é comprida e esconde o que foi rodado.
fn after_cd(command: &str) -> &str {
    let command = command.trim();
    // Só quando os parênteses das pontas são um par: em "(a); (b)" eles são de grupos diferentes.
    let command = command.strip_prefix('(').and_then(|inner| inner.strip_suffix(')'))
        .filter(|inner| inner.find(')').is_none_or(|close| inner.find('(').is_some_and(|open| open < close))).unwrap_or(command);
    let Some(path) = command.strip_prefix("cd ").map(str::trim_start) else { return command };
    // O separador de dentro das aspas é parte do nome da pasta.
    let quoted = path.chars().next().filter(|c| matches!(c, '"' | '\'')).and_then(|quote| path[1..].find(quote)).map_or(0, |at| at + 2);
    let rest = path[quoted..].find(['&', ';', '\n']).map_or("", |at| path[quoted + at..].trim_start_matches(['&', ';', '\n', ' ']));
    if rest.is_empty() { command } else { rest }
}

/// O que junta chamadas seguidas numa linha: leituras e buscas entre si, comandos entre si, edições do mesmo arquivo, a
/// mesma ferramenta de um servidor, os subagentes do mesmo lote. O resto fica uma por linha.
#[derive(Clone, Debug, PartialEq)]
enum Same { Look, Command, Edit(String), Tool(String), Agents }

/// O arquivo temporário em que o Claude guarda a saída de um comando: o nome é um código, e ler é parte do comando.
fn command_output(path: &str) -> bool {
    path.contains("/tool-results/") || path.ends_with(".output") && path.contains("/tasks/")
}

fn same(event: &ChatEvent) -> Option<Same> {
    if event.kind == "thinking" { return None; }
    if conversation::is_agent_call(event.tool_name.as_deref()) { return Some(Same::Agents); }
    let name = event.tool_name.as_deref();
    match family_of(event) {
        Family::Read if command_output(editdiff::input_path(event.tool_input.as_ref())) => Some(Same::Command),
        Family::Read => Some(Same::Look),
        Family::Edit => match edited_paths(event).as_mut_slice() { [only] => Some(Same::Edit(std::mem::take(only))), _ => None },
        Family::Search if !matches!(name, Some("WebSearch" | "WebFetch" | "ToolSearch")) => Some(Same::Look),
        Family::Run if name != Some("REPL") => Some(Same::Command),
        // Cada skill e cada pergunta é outra: juntas, só a última teria nome.
        Family::Other if matches!(name, Some("Skill" | "AskUserQuestion")) => None,
        // A memória tem ícone e cartão por ação, e o arquivo enviado aparece na linha dele.
        Family::Other if memory_card::memory_action(name).is_none() && !sends_files(event) => name.map(|name| Same::Tool(name.to_owned())),
        _ => None,
    }
}

pub(super) fn step_runs(events: &[ChatEvent], tools: &[Tool]) -> Vec<std::ops::Range<usize>> {
    let kinds: Vec<Option<Same>> = tools.iter().map(|t| same(&events[t.call])).collect();
    capsule_look::action_runs(&kinds).into_iter().flat_map(|run| {
        let min = if matches!(kinds[run.start], Some(Same::Look | Same::Edit(_) | Same::Agents)) { PAIR_MIN } else { SAME_MIN };
        if run.len() >= min { vec![run] } else { run.map(|at| at..at + 1).collect() }
    }).collect()
}

/// A linha que junta várias: "5 arquivos lidos e 2 buscas", "4 comandos".
pub(super) fn run_text(events: &[ChatEvent], tools: &[Tool]) -> StepText {
    let last = &events[tools[tools.len() - 1].call];
    let base = StepText { icon: IconName::Terminal, verb: String::new(), strong: String::new(), faint: String::new(), mono: false };
    match same(last) {
        Some(Same::Look) => {
            let summary = summarize_capsule(events, tools, |_| false, |_| false);
            let reads = (summary.reads > 0).then(|| rows::counted("steps_files_read", summary.reads));
            let strong = match (reads, summary.searches) {
                (Some(reads), 0) => reads,
                (Some(reads), n) => format!("{reads} {}", rows::counted("steps_and_searches", n)),
                (None, n) => super::rows::counted("capsule_searches", n),
            };
            StepText { icon: IconName::FolderSearch, strong, ..base }
        }
        Some(Same::Edit(_)) => StepText { faint: rows::counted("capsule_edits", tools.len()), ..step_text(last) },
        Some(Same::Tool(_)) => StepText { faint: rows::counted("steps_times", tools.len()), ..step_text(last) },
        Some(Same::Agents) => StepText::new(IconName::Bot, "steps_called", chrome::subagents_label(tools.len())),
        _ => {
            let commands: Vec<&ChatEvent> = tools.iter().map(|t| &events[t.call])
                .filter(|call| conversation::family(call.tool_name.as_deref()) == Family::Run).collect();
            let Some(last) = commands.last() else { return step_text(last) };
            StepText { strong: rows::counted("capsule_commands", commands.len()), faint: step_text(last).faint, mono: true, ..base }
        }
    }
}

/// O texto de um arquivo lido, sem a numeração que a ferramenta põe em cada linha.
fn without_numbers(text: &str) -> String {
    let text = text.split("\n<system-reminder>").next().unwrap_or(text);
    let bare = |line: &str| -> Option<String> {
        let rest = line.trim_start();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0).then(|| rest[digits..].strip_prefix('\t').or_else(|| rest[digits..].strip_prefix('→')).map(str::to_owned)).flatten()
    };
    let lines: Option<Vec<String>> = text.lines().map(bare).collect();
    lines.filter(|lines| !lines.is_empty()).map_or_else(|| text.to_owned(), |lines| lines.join("\n"))
}

/// "+148 −37" das edições que valeram.
pub(super) fn edit_totals(events: &[ChatEvent], tools: &[Tool]) -> (usize, usize) {
    tools.iter().filter(|t| t.result.is_none_or(|i| events[i].is_error != Some(true)))
        .filter_map(|t| editdiff::shown(&events[t.call], t.result.map(|i| &events[i]))).map(|edits| editdiff::totals(&edits)).fold((0, 0), |sum, (a, r)| (sum.0 + a, sum.1 + r))
}

/// `None` quando não há linha a contar: falhou, ou o formato da edição é outro.
fn totals_view((added, removed): (usize, usize)) -> Option<Div> {
    (added + removed > 0).then(|| div().flex_none().flex().gap(px(6.)).font_family(theme::CODE_MONO).text_size(px(12.))
        .when(added > 0, |el| el.child(div().text_color(theme::success()).child(format!("+{added}"))))
        .when(removed > 0, |el| el.child(div().text_color(theme::removed()).child(format!("−{removed}")))))
}

/// O título do bloco fechado e, no fim da linha, quanto durou. Sem pensamento ou com subagentes, a duração é o próprio título.
fn header_title(summary: &CapsuleSummary) -> (String, Option<String>) {
    let time = summary.duration.map(chrome::format_elapsed);
    if summary.thoughts > 0 && summary.agents == 0 { return (capsule_look::capsule_headline(summary), time); }
    (time.map_or_else(|| tr("steps_worked"), |time| tr("steps_worked_for").replace("{time}", &time)), None)
}

/// Quem trabalhou e que tipos de ação foram usados, no fim do bloco fechado.
fn used(events: &[ChatEvent], tools: &[Tool], agents: usize) -> Div {
    const KINDS: [(Work, IconName); 5] = [(Work::Command, IconName::Terminal), (Work::Look, IconName::FileText), (Work::Edit, IconName::FilePen),
        (Work::Web, IconName::Globe), (Work::Tool, IconName::Plug)];
    const AGENTS: usize = 3;
    let mut seen = [false; KINDS.len()];
    for event in tools.iter().map(|t| &events[t.call]).filter(|event| event.kind != "thinking" && !steps_branches::is_agent(event)) {
        let kind = work_kind(event);
        if let Some(at) = KINDS.iter().position(|(k, _)| *k == kind) { seen[at] = true; }
        if !seen.contains(&false) { break; }
    }
    div().flex_none().flex().items_center().gap(px(5.))
        .children((0..agents.min(AGENTS)).map(|n| steps_branches::mark(n, 18.)))
        .children(KINDS.into_iter().zip(seen).filter(|(_, seen)| *seen).map(|((kind, icon), _)| tile(icon, theme::work(kind), 18.)))
}

/// O cabeçalho do bloco fechado: quanto pensou, o que mudou, o que falhou e quanto durou. `working`: o turno parou e algum
/// subagente ainda trabalha.
pub(super) fn header_button(id: String, events: &[ChatEvent], tools: &[Tool], summary: &CapsuleSummary, working: bool, turn: f32, cx: &App) -> Button {
    let (title, clock) = if working { (tr("steps_agents_working"), None) } else { header_title(summary) };
    let (icon, tint) = if summary.thoughts > 0 && summary.agents == 0 { (IconName::Brain, theme::work(Work::Think)) } else { (IconName::Layers2, theme::accent()) };
    let edits = edit_totals(events, tools);
    // O resumo é o de todos os estilos e conta como ação a edição que chega por outro nome.
    let renamed = tools.iter().map(|t| &events[t.call]).filter(|call| conversation::family(call.tool_name.as_deref()) != family_of(call)).count();
    let edited = summary.edits + renamed;
    let looked = [("capsule_files", summary.reads), ("capsule_searches", summary.searches)].into_iter().filter(|(_, n)| *n > 0)
        .map(|(key, n)| rows::counted(key, n)).collect::<Vec<_>>().join(" · ");
    let agents = (summary.agents > 0).then(|| chrome::subagents_label(summary.agents));
    let fact = if edited > 0 { Some(rows::counted("capsule_edits", edited)) }
        else if summary.commands > 0 { Some(rows::counted("capsule_commands", summary.commands)) }
        else if !looked.is_empty() { Some(looked) }
        else if summary.others > 0 || agents.is_none() { Some(rows::counted("capsule_actions", summary.others.max(1))) }
        else { None };
    let thought = (summary.agents > 0 && summary.thoughts > 0).then(|| capsule_look::capsule_headline(summary).to_lowercase());
    let fact = [agents, fact, thought].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let memory = capsule_look::capsule_memory_item(summary);
    let failed = (summary.failed > 0).then(|| rows::failed_count(summary.failed));
    let name = [Some(title.clone()), Some(fact.clone()), memory.clone(), failed.clone(), clock.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .w_full().h(px(32.)).px(px(5.)).rounded(px(8.)).toggled(turn >= 0.5).accessibility_label(name)
        .child(div().w_full().min_w_0().flex().items_center().gap(px(10.)).text_size(px(12.5)).text_color(theme::muted())
            .child(tile(icon, tint, 22.))
            .child(div().flex_1().min_w_0().pl(px(4.)).flex().items_center().gap(px(14.)).overflow_hidden()
                .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .child(div().min_w_0().overflow_hidden().flex().items_center().gap(px(7.)).child(div().min_w_0().truncate().child(fact)).children(totals_view(edits)))
                .when_some(memory, |el, memory| el.child(div().flex_none().text_color(theme::accent_text()).child(memory)))
                .when_some(failed, |el, failed| el.child(div().flex_none().flex().items_center().gap(px(5.)).text_color(theme::danger())
                    .child(chrome::small_icon(IconName::CircleX, 14., theme::danger())).child(failed))))
            .when(turn < 1., |el| el.child(used(events, tools, summary.agents).opacity(1. - turn)))
            .when_some(clock, |el, clock| el.child(div().flex_none().text_size(px(12.)).text_color(theme::faint()).child(clock)))
            .child(agent_group::chevron(turn)))
}

/// A chave dos ramos do lote `batch` lançado por script.
pub(super) fn script_branches(row: &str, batch: usize) -> String { format!("{row}-script-{batch}") }

/// O texto de uma etapa: o que foi feito, em quê e, apagado, o detalhe.
pub(super) fn step_label(text: &StepText) -> Div {
    let detailed = !text.faint.is_empty();
    div().flex_1().min_w_0().flex().items_center().gap(px(7.)).text_size(px(13.))
        .when(!text.verb.is_empty(), |el| el.child(div().flex_none().text_color(theme::muted()).child(text.verb.clone())))
        .when(!text.strong.is_empty(), |el| el.child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text())
            .when(detailed, |el| el.flex_none().max_w(relative(0.7))).child(text.strong.clone())))
        .when(detailed, |el| el.child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint())
            .when(text.mono, |el| el.font_family(theme::CODE_MONO).text_size(px(11.5))).child(text.faint.clone())))
}

/// A linha de uma etapa. A coluna da seta fica no mesmo lugar em todas.
pub(super) fn step_button(id: String, text: &StepText, ending: Option<AnyElement>, turn: f32, cx: &App) -> Button {
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .w_full().h(px(24.)).px(px(4.)).rounded(px(6.)).toggled(turn >= 0.5).accessibility_label(text.name())
        .child(div().w_full().min_w_0().flex().items_center().gap(px(10.))
            .child(step_label(text))
            .children(ending)
            .child(agent_group::chevron(turn)))
}

/// O ícone da etapa no trilho, na cor do tipo de trabalho. `mark`: de 0 a 1 desde que ela terminou; a que falhou balança.
pub(super) fn step_node(call: &ChatEvent, icon: IconName, updated: bool, failed: bool, mark: f32) -> Div {
    let name = call.tool_name.as_deref();
    let size = 14. * (0.72 + 0.28 * mark);
    let color = if failed { theme::danger() } else if conversation::is_agent_call(name) { theme::accent() } else { theme::work(work_kind(call)) };
    let icon = if failed { chrome::small_icon(IconName::CircleX, size, color).into_any_element() }
        else if memory_card::memory_action(name).is_some() { rows::tool_icon(name, updated, size, color) }
        else { chrome::small_icon(icon, size, color).into_any_element() };
    let shake = if failed { (mark * std::f32::consts::TAU * 1.5).sin() * 3. * (1. - mark) } else { 0. };
    div().flex_none().size(px(22.)).mt(px(1.)).rounded(px(7.)).bg(theme::tint_fill(color)).relative().left(px(shake)).opacity(0.3 + 0.7 * mark).flex().items_center().justify_center().child(icon)
}

/// Fim da linha: o tamanho da edição, a falha, o que ainda roda ou quanto levou.
pub(super) fn step_ending(call: &ChatEvent, result: Option<&ChatEvent>, failed: bool, running: bool) -> Option<AnyElement> {
    let small = |text: String, color: Hsla| div().flex_none().text_size(px(12.)).text_color(color).child(text).into_any_element();
    if failed { return Some(small(tr("tool_failed"), theme::danger())); }
    if running { return Some(small(tr("steps_running"), theme::accent_text())); }
    if let Some(edits) = result.and_then(|_| editdiff::shown(call, result)) { return totals_view(editdiff::totals(&edits)).map(IntoElement::into_any_element); }
    let took = result?.ts? - call.ts?;
    (took >= 1.).then(|| small(chrome::format_elapsed(Duration::from_secs_f64(took.min(1e9))), theme::faint()))
}

/// As etapas de um bloco, uma embaixo da outra no trilho.
pub(super) fn track(rows: Vec<AnyElement>) -> Div {
    div().w_full().mt(px(3.)).pt(px(7.)).pb(px(6.)).pl(px(5.)).pr(px(4.)).border_t_1().border_color(theme::border()).flex().flex_col().gap(px(8.)).children(rows)
}

/// Fim da linha que junta várias: quantas falharam, o que ainda roda, o tamanho da edição ou quanto levou.
pub(super) fn run_ending(events: &[ChatEvent], tools: &[Tool], failed: usize, running: bool) -> Option<AnyElement> {
    let small = |text: String, color: Hsla| div().flex_none().text_size(px(12.)).text_color(color).child(text).into_any_element();
    let (first, end) = (tools.first()?, tools.last()?);
    if failed > 0 { return Some(small(rows::failed_count(failed), theme::danger())); }
    if running { return Some(small(tr("steps_running"), theme::accent_text())); }
    if matches!(same(&events[end.call]), Some(Same::Edit(_))) { return totals_view(edit_totals(events, tools)).map(IntoElement::into_any_element); }
    let took = events[end.result?].ts? - events[first.call].ts?;
    (took >= 1.).then(|| small(chrome::format_elapsed(Duration::from_secs_f64(took.min(1e9))), theme::faint()))
}

/// O comando de terminal de uma chamada, cercado para o realce.
pub(super) fn command_of(call: &ChatEvent) -> Option<String> {
    if conversation::family(call.tool_name.as_deref()) != Family::Run || call.tool_name.as_deref() == Some("REPL") { return None; }
    let input = call.tool_input.as_ref()?;
    let command = ["command", "cmd"].into_iter().find_map(|key| input.get(key)?.as_str())?.trim();
    (!command.is_empty()).then(|| conversation::fenced_as(conversation::clip(command, 2_000).0, "bash"))
}

/// O pedido de uma ferramenta de vários campos; um campo só já está na linha da etapa.
pub(super) fn asked(id: &str, call: &ChatEvent) -> Option<Div> {
    let input = call.tool_input.as_ref().filter(|input| input.len() > 1 && conversation::family(call.tool_name.as_deref()) == Family::Other)?;
    Some(body_box().px(px(12.)).py(px(9.)).child(readable::value_view(&format!("{id}-ask"), &readable::of_input(input))))
}

pub(super) fn data_box(id: &str, data: &readable::Readable) -> Div {
    body_box().px(px(12.)).py(px(10.)).child(readable::view(&format!("{id}-data"), data))
}

pub(super) fn quiet(id: String, icon: IconName, label: String, cx: &App) -> Button {
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
        .h(px(24.)).px(px(7.)).rounded(px(6.)).accessibility_label(label.clone())
        .child(div().flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(theme::muted()).child(chrome::small_icon(icon, 13., theme::muted())).child(label))
}

pub(super) fn body_box() -> Div {
    div().w_full().min_w_0().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::inset()).overflow_hidden()
}

/// Um arquivo mudado no turno e quanto mudou nele.
#[derive(Clone, Debug, PartialEq)]
struct ChangedFile { path: String, added: usize, removed: usize, created: bool }

/// Se a mensagem `at` abre um turno: o recado de outra sessão que chega com o agente ainda trabalhando entra no que já corre.
fn opens_turn(events: &[ChatEvent], at: usize) -> bool {
    let message = &events[at];
    if message.kind != "user_msg" || !message.reached_agent() { return false; }
    conversation::coord_message(message.text.as_deref().unwrap_or_default()).is_none()
        || events[..at].iter().rev().find(|e| matches!(e.kind.as_str(), "assistant_msg" | "tool_use" | "tool_result" | "thinking"))
            .is_none_or(|e| e.is_agent_speech() && !e.is_progress_update())
}

/// As edições que valeram no turno que a resposta `reply` fechou, cada uma com o resultado dela.
fn turn_edits<'a>(events: &'a [ChatEvent], paired: &'a HashMap<usize, usize>, reply: usize) -> impl Iterator<Item = (&'a ChatEvent, &'a ChatEvent)> {
    let start = (0..reply).rev().find(|&at| opens_turn(events, at)).map_or(0, |at| at + 1);
    (start..reply).filter(|&at| events[at].kind == "tool_use" && matches!(family_of(&events[at]), Family::Edit | Family::Create))
        .filter_map(move |at| Some((&events[at], &events[*paired.get(&at)?]))).filter(|(_, result)| result.is_error != Some(true))
}

fn changed_files(events: &[ChatEvent], paired: &HashMap<usize, usize>, reply: usize) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut add = |path: &str, added: usize, removed: usize, created: bool| match files.iter_mut().find(|file| file.path == path) {
        Some(file) => { file.added += added; file.removed += removed; }
        None => files.push(ChangedFile { path: path.to_owned(), added, removed, created }),
    };
    for (call, result) in turn_edits(events, paired, reply) {
        for edit in editdiff::shown(call, Some(result)).iter().flat_map(|edits| edits.iter()) {
            // O patch gravado no resultado compara com o que já havia: o arquivo não é novo.
            add(&edit.path, edit.added, edit.removed, !edit.patched && family_of(call) == Family::Create);
        }
        // O arquivo apagado e o caderno não têm diff.
        edited_paths(call).iter().for_each(|path| add(path, 0, 0, false));
    }
    files
}

impl Hangar {
    /// Se a mensagem da linha `index` é a resposta que fechou um turno: depois dela só vem você ou nada, com a sessão parada.
    pub(super) fn ends_turn(&self, index: usize) -> bool {
        let items = self.prefix_items();
        let Some(Item::Event(at)) = items.get(index) else { return false };
        let events = &self.chat.events;
        if !events.get(*at).is_some_and(|e| e.kind == "assistant_msg" && e.is_error != Some(true)) { return false; }
        // A mensagem que ainda espera a vez não fecha nada.
        let waits = |item: &Item| matches!(item, Item::Event(i) if events[*i].kind == "user_msg" && !events[*i].reached_agent());
        items[index + 1..].iter().find(|item| !matches!(item, Item::Tasks { .. }) && !waits(item) && !collapsed(item, events, |event| self.event_collapsed(event)))
            .map_or(!self.chat.in_turn(), |next| matches!(next, Item::Event(i) if opens_turn(events, *i)))
    }

    /// Quantas edições teve o turno que esta resposta fechou; entra na assinatura da linha, porque o cartão tem altura. Não
    /// calcula diff: roda para a conversa inteira quando ela abre.
    pub(super) fn turn_end_size(&self, index: usize) -> Option<usize> {
        if !on() || !self.ends_turn(index) { return None; }
        let Some(Item::Event(at)) = self.prefix_items().get(index) else { return None };
        Some(turn_edits(&self.chat.events, &self.conversation.paired, *at).count())
    }

    /// A linha já desenhada que passou a fechar o turno, ou deixou de fechar: ela precisa ser refeita.
    pub(super) fn turn_end_moved(&self, items: usize) -> Option<usize> {
        if !on() { return None; }
        let spoken = self.prefix_items().iter().rposition(|item| matches!(item, Item::Event(i) if self.chat.events[*i].kind == "assistant_msg"));
        let was = self.row_signatures.iter().take(items).rposition(|signature| signature.contains(TURN_END));
        [spoken, was].into_iter().flatten()
            .filter(|&at| self.row_signatures.get(at).is_some_and(|signature| signature.contains(TURN_END) != self.ends_turn(at))).min()
    }

    /// Os arquivos mudados no turno, abaixo da resposta. O clique num deles abre o arquivo no visualizador do app.
    pub(super) fn render_changed_files(&mut self, id: &str, reply: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = changed_files(&self.chat.events, &self.conversation.paired, reply);
        if files.is_empty() { return None; }
        let key = format!("{id}#files");
        let open = self.expanded.contains(&key);
        let fold = fold(format!("{key}-fold"), open, self.in_tab_preview, window, cx);
        let title = rows::counted("steps_files_changed", files.len());
        let total = files.iter().fold((0, 0), |sum, file| (sum.0 + file.added, sum.1 + file.removed));
        let toggle = key.clone();
        let head = Button::new(SharedString::from(format!("{key}-head")))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .w_full().h(px(38.)).px(px(11.)).rounded(px(11.)).toggled(open).accessibility_label(title.clone())
            .child(div().w_full().min_w_0().flex().items_center().gap(px(10.)).text_size(px(13.))
                .child(tile(IconName::FileDiff, theme::work(Work::Edit), 22.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(title))
                .children(totals_view(total).map(|total| total.opacity(1. - fold.turn)))
                .child(agent_group::chevron(fold.turn)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle.clone(), cx)));
        let body = fold.shown().then(|| {
            let rows: Vec<AnyElement> = files.iter().enumerate().map(|(n, file)| {
                let (name, dir) = place(&file.path);
                let path = file.path.clone();
                let label = tr("citation_open").replace("{path}", &file.path);
                fold.row(n, div().w_full().child(Button::new(SharedString::from(format!("{key}-{n}")))
                    .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                    .w_full().h(px(30.)).px(px(11.)).rounded(px(8.)).accessibility_label(label)
                    .child(div().w_full().min_w_0().flex().items_center().gap(px(10.)).text_size(px(13.))
                        .child(div().size(px(22.)).flex_none().flex().items_center().justify_center()
                            .child(chrome::small_icon(if file.created { IconName::FilePlus } else { IconName::FilePen }, 15., theme::work(Work::Edit))))
                        .child(div().flex_none().max_w(relative(0.6)).truncate().child(name))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(dir))
                        .children(totals_view((file.added, file.removed))))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_file(path.clone(), None, window, cx))))).into_any_element()
            }).collect();
            div().w_full().py(px(4.)).border_t_1().border_color(theme::border()).flex().flex_col().children(rows)
        });
        Some(div().w_full().mt(px(8.)).mb(px(8.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed()).font_family(theme::ui_font())
            .child(head).children(body.map(|body| fold.wrap(body))).into_any_element())
    }

    /// O trabalho de um trecho do turno. Rodando, nasce aberto e mostra cada etapa chegando; terminado, recolhe na linha
    /// que resume. Só pensamento continua no desenho dele.
    pub(super) fn render_steps_group(&mut self, row: &str, parts: &[Tool], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut summary = summarize_capsule(&self.chat.events, parts, |call| self.agent_failed(call), |tool| self.memory_saved(tool));
        let mut branched = false;
        if summary.agents > 0 {
            branched = parts.iter().any(|tool| self.branch_open(tool.call));
            // O resultado de quem roda em segundo plano só confirma o lançamento: o bloco dura até o último deles terminar.
            let ended = parts.iter().filter_map(|tool| self.branch_end(tool.call)).reduce(f64::max);
            let lasted = summary.first_ts.zip(ended).and_then(|(from, to)| Duration::try_from_secs_f64((to - from).round()).ok());
            summary.duration = summary.duration.max(lasted);
        }
        if summary.actions == 0 && summary.thoughts > 0 { return self.render_capsule_group(row, parts, cx); }
        self.deactivate_capsule_scrolls(row);
        let hosts = self.work_line_host() == Some(row);
        let live = hosts || self.steps_group_in_turn().is_some_and(|at| self.prefix_items()[at].id(&self.chat.events) == row);
        let script = parts.iter().map(|tool| &self.chat.events[tool.call]).find(|call| live && !self.in_tab_preview && is_script(call));
        let apart = script.and_then(|call| call.ts).map(|since| self.script_agent_lines(row, since)).unwrap_or_default();
        let absorbed = live && self.live_group_at().is_some() && !self.chat.live_thinking.trim().is_empty();
        let mut visible: Vec<Tool> = parts.iter().copied().filter(|&tool| {
            let event = &self.chat.events[tool.call];
            if event.kind == "thinking" { conversation::is_visible_thinking(event) }
            else { !capsule_look::is_hidden_tool(&self.chat.events, tool, |call| self.agent_failed(call)) }
        }).collect();
        // Só o carregador de ferramentas: sem ele o bloco viria vazio.
        if visible.is_empty() { visible = parts.to_vec(); }
        let mut runs = step_runs(&self.chat.events, &visible);
        // Com subagente trabalhando o bloco segue aberto depois do turno: fechado, ele esconderia quem ainda roda. E espera um
        // pouco depois do último, para dar tempo de ver os ramos voltarem.
        let returning = summary.agents > 0 && self.returning(row, branched, window, cx);
        let live = live || returning;
        if !live && runs.len() == 1 && runs[0].len() == 1 && summary.agents == 0 {
            let step = self.render_step(visible[0], row, summary.first_ts, true, window, cx);
            return div().w_full().py(px(2.)).pl(px(5.)).pr(px(4.)).child(step).into_any_element();
        }
        // Rodando, a lista mostra tudo o que chega; as abas são do bloco terminado.
        let tabs = !live && summary.thoughts > 0 && summary.actions > 0;
        let filter = if tabs {
            self.capsule_filters.get(row).copied()
                .unwrap_or_else(|| capsule_look::default_capsule_filter(appearance::get().thinking_collapsed, summary.thoughts))
        } else { CapsuleFilter::All };
        if filter != CapsuleFilter::All {
            visible.retain(|tool| (self.chat.events[tool.call].kind == "thinking") == (filter == CapsuleFilter::Thoughts));
            runs = step_runs(&self.chat.events, &visible);
        }
        let still = self.in_tab_preview;
        // Ao vivo o clique vale só enquanto roda: no fim o bloco volta à escolha de sempre.
        let toggle_key = if live { format!("{row}#live") } else { row.to_owned() };
        let default_open = live || summary.thoughts > 0 && !appearance::get().thinking_collapsed;
        let open = default_open != self.expanded.contains(&toggle_key);
        let fold_state = fold(format!("{row}-fold"), open, still, window, cx);
        let header = if hosts {
            let done = capsule_look::done_so_far(&self.chat.events, parts, |call| self.agent_failed(call), |tool| self.memory_saved(tool));
            self.work_line_header(row, toggle_key, open, &done, cx)
        } else {
            header_button(format!("steps-{row}"), &self.chat.events, parts, &summary, branched, fold_state.turn, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)))
        };
        let mut sent_inside: HashSet<usize> = HashSet::new();
        let body = fold_state.shown().then(|| {
            let hidden = if runs.len() > RECENT + 2 { runs.len() - RECENT } else { 0 };
            // Os subagentes não ficam atrás de "etapas anteriores", a não ser que o bloco tenha seguido muito além deles.
            let hidden = runs.iter().position(|run| visible[run.clone()].iter().any(|tool| self.branch_open(tool.call)))
                .or_else(|| runs.iter().rposition(|run| steps_branches::is_agent(&self.chat.events[visible[run.start].call])))
                .filter(|at| returning || runs.len() - at <= 2 * RECENT).map_or(hidden, |at| hidden.min(at));
            let settled = !live || still || motion::enter(SharedString::from(format!("{row}-settled")), SETTLE, window, cx) >= 1.;
            let mut rows: Vec<AnyElement> = Vec::new();
            if tabs {
                let toolbar = self.capsule_toolbar(row, filter, &summary, summary.thoughts, cx).pl(px(29.));
                rows.push(fold_state.row(0, toolbar).into_any_element());
            }
            if hidden > 0 {
                let key = format!("{row}#older");
                let older_open = self.expanded.contains(&key);
                let older = fold(format!("{key}-fold"), older_open, still, window, cx);
                let label = if older_open { tr("steps_hide_older") } else { rows::counted("steps_show_older", hidden) };
                let text = StepText { icon: IconName::ListStart, verb: label, strong: String::new(), faint: String::new(), mono: false };
                let node = div().flex_none().size(px(22.)).mt(px(1.)).flex().items_center().justify_center().child(chrome::small_icon(text.icon, 16., theme::faint()));
                let button = step_button(format!("{key}-button"), &text, None, older.turn, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
                rows.push(timeline_step(false, node, div().flex_1().min_w_0().child(button)).into_any_element());
                if older.shown() {
                    let mut old = div().w_full().flex().flex_col().gap(px(8.));
                    for (n, run) in runs[..hidden].iter().enumerate() {
                        let step = self.render_steps_run(&visible[run.clone()], row, None, summary.first_ts, false, &mut sent_inside, window, cx);
                        old = old.child(older.row(n, step));
                    }
                    rows.push(older.wrap(old).into_any_element());
                }
            }
            let recent = &runs[hidden..];
            let order: Vec<bool> = runs.iter().map(|run| &self.chat.events[visible[run.start].call])
                .map(|first| steps_branches::is_agent(first) && conversation::is_script_call(&first.id)).collect();
            // Quantos lotes de script vieram antes: o desenho ao vivo e o da conversa usam a mesma conta e seguem como um só.
            let batches = |at: usize| order[..at].iter().filter(|scripted| **scripted).count();
            for (n, run) in recent.iter().enumerate() {
                let tools = &visible[run.clone()];
                let last = !absorbed && apart.is_empty() && n + 1 == recent.len();
                let (agents, scripted) = (steps_branches::is_agent(&self.chat.events[tools[0].call]), order[hidden + n]);
                let batch = scripted.then(|| batches(hidden + n));
                let step = self.render_steps_run(tools, row, batch, summary.first_ts, last, &mut sent_inside, window, cx);
                let step = fold_state.row(n, step);
                // Os ramos de um script já estavam na tela quando a chamada deles chega.
                let arrived = if live && !still && !scripted {
                    motion::enter(SharedString::from(format!("steps-in-{}", self.chat.events[tools[0].call].id)), STEP_IN, window, cx)
                } else { 1. };
                // Com o bloco já montado, só a etapa que chega abre o lugar dela.
                rows.push(if settled && arrived < 1. && agents { motion::fade_in(step, arrived).into_any_element() } else if settled && arrived < 1. {
                    div().w_full().max_h(px(48. * arrived)).overflow_hidden().child(motion::fade_in(step, arrived)).into_any_element()
                } else { step.into_any_element() });
            }
            if !apart.is_empty() { rows.push(self.render_branch_lines(script_branches(row, batches(runs.len())), &apart, row, !absorbed, window, cx).into_any_element()); }
            if absorbed { rows.push(self.render_live_step(row, cx).into_any_element()); }
            track(rows)
        });
        let mut sent = Vec::new();
        for tool in parts {
            let call = &self.chat.events[tool.call];
            if sent_inside.contains(&tool.call) || !sends_files(call) { continue; }
            let refs = tool_file_refs(call);
            if refs.is_empty() { continue; }
            let (key, ts) = (call.id.clone(), tool.result.and_then(|i| self.chat.events[i].ts).or(call.ts));
            sent.push(div().pl(px(37.)).pt(px(4.)).pb(px(4.)).child(self.render_refs(&format!("{row}-{key}-sent"), refs, ts, cx)));
        }
        div().w_full().flex().flex_col().child(header).children(body.map(|body| fold_state.wrap(body))).children(sent).into_any_element()
    }

    /// Se o bloco segue aberto pelos subagentes: enquanto algum trabalha e um pouco depois do último.
    fn returning(&self, row: &str, working: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = ElementId::Name(format!("{row}-returning").into());
        let (ended, at) = window.with_global_id(key, |id, window| window.with_element_state(id, |state: Option<(bool, Option<Instant>)>, _| {
            let (was, at) = state.unwrap_or((working, None));
            let ended = was && !working;
            let at = if ended { Some(Instant::now()) } else { at.filter(|_| !working) };
            ((ended, at), (working, at))
        }));
        if ended {
            let row = row.to_owned();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(RETURN).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(at) = this.row_of(&row) { this.list_state.remeasure_items(at..at + 1); }
                    this.notify_areas(panes::AreaSet::CONVERSATION, cx);
                });
            }).detach();
        }
        working || at.is_some_and(|at| at.elapsed() < RETURN)
    }

    /// O bloco do turno em curso. Segue sendo à espera de uma permissão, ou com uma página mostrada abaixo dele.
    pub(super) fn steps_group_in_turn(&self) -> Option<usize> {
        if !on() || !self.chat.in_turn() { return None; }
        let items = self.prefix_items();
        let at = items.iter().rposition(|item| !matches!(item, Item::Tasks { .. }))?;
        matches!(&items[at], Item::Group { tools, .. } if tools.last().is_some_and(|tool| self.conversation.nothing_said_after(tool.call))).then_some(at)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_steps_run(&mut self, tools: &[Tool], row: &str, batch: Option<usize>, start: Option<f64>, last: bool, sent: &mut HashSet<usize>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        sent.extend(tools.iter().filter(|t| sends_files(&self.chat.events[t.call])).map(|t| t.call));
        if let Some(branches) = self.render_branches(tools, row, batch, last, window, cx) { return branches; }
        let &[first, .., end] = tools else { return self.render_step(tools[0], row, start, last, window, cx) };
        let events = &self.chat.events;
        let id = events[first.call].id.clone();
        let text = run_text(events, tools);
        let failed = tools.iter().filter(|t| t.result.is_some_and(|i| events[i].is_error == Some(true))).count();
        let running = end.result.is_none() && self.running(end.call);
        let ending = run_ending(events, tools, failed, running);
        let key = format!("{row}#run-{id}");
        let open = self.expanded.contains(&key);
        let fold = fold(format!("{key}-fold"), open, self.in_tab_preview, window, cx);
        // Uma falha no meio não pinta a linha inteira: o contador ao lado já diz.
        let node = step_node(&self.chat.events[end.call], text.icon, false, failed == tools.len(), 1.);
        let line = step_button(format!("steps-run-{id}"), &text, ending, fold.turn, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        let body = fold.shown().then(|| {
            let mut inner = div().w_full().pl(px(4.)).pt(px(6.)).flex().flex_col().gap(px(8.));
            for (n, tool) in tools.iter().enumerate() {
                let step = self.render_step(*tool, row, start, n + 1 == tools.len(), window, cx);
                inner = inner.child(fold.row(n, step));
            }
            inner
        });
        timeline_step(last, node, div().flex_1().min_w_0().flex().flex_col().child(line).children(body.map(|body| fold.wrap(body))))
    }

    /// Uma etapa: a linha e, aberta, o que ela mostra. O pensamento é o de sempre.
    fn render_step(&mut self, tool: Tool, row: &str, start: Option<f64>, last: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let call = &self.chat.events[tool.call];
        if call.kind == "thinking" { return self.render_capsule_step(tool, row, start, last, cx); }
        let key = call.id.clone();
        let result = tool.result.map(|i| &self.chat.events[i]);
        let failed = result.is_some_and(|r| r.is_error == Some(true)) || self.agent_failed(tool.call);
        let running = result.is_none() && self.running(tool.call);
        let text = step_text(call);
        let ending = step_ending(call, result, failed, running);
        let settled = motion::turn(SharedString::from(format!("{key}-mark")), !running, MARK, window, cx);
        let mark = if running || self.in_tab_preview { 1. } else { settled };
        let node = step_node(call, text.icon, self.memory_updated(tool), failed, mark);
        let open = self.expanded.contains(&key);
        let fold = fold(format!("{key}-fold"), open, self.in_tab_preview, window, cx);
        let toggle = key.clone();
        let line = step_button(format!("steps-{key}"), &text, ending, fold.turn, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle.clone(), cx)));
        let sent = sends_files(&self.chat.events[tool.call]).then(|| tool_file_refs(&self.chat.events[tool.call])).filter(|refs| !refs.is_empty()).map(|refs| {
            let ts = tool.result.and_then(|i| self.chat.events[i].ts).or(self.chat.events[tool.call].ts);
            div().pl(px(4.)).pt(px(4.)).child(self.render_refs(&format!("{row}-{key}-sent"), refs, ts, cx))
        });
        let shown_outside = sent.is_some();
        let body = fold.shown().then(|| div().pl(px(4.)).pr(px(20.)).pb(px(4.)).child(self.render_step_body(tool, row, shown_outside, cx)));
        timeline_step(last, node, div().flex_1().min_w_0().flex().flex_col().child(line).children(sent).children(body.map(|body| fold.wrap(body))))
    }

    /// O conteúdo da etapa aberta. Edição e memória abrem como em todo estilo; o resto troca o texto cru pelo organizado,
    /// com o original a um clique.
    fn render_step_body(&mut self, tool: Tool, row: &str, shown_outside: bool, cx: &mut Context<Self>) -> Div {
        let call = &self.chat.events[tool.call];
        let (key, name) = (call.id.clone(), call.tool_name.clone());
        let raw_key = format!("{row}#raw-{key}");
        if editdiff::of(call).is_some() || memory_card::memory_action(name.as_deref()).is_some() { return self.tool_body_inner(tool, row, shown_outside, cx); }
        if self.expanded.contains(&raw_key) {
            let back = quiet(format!("steps-neat-{key}"), IconName::ListChecks, tr("steps_show_neat"), cx)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(raw_key.clone(), cx)));
            return div().flex().flex_col().child(self.tool_body_inner(tool, row, shown_outside, cx)).child(div().flex().ml(px(-7.)).child(back));
        }
        let Some(at) = tool.result else { return self.tool_body_inner(tool, row, shown_outside, cx) };
        let failed = self.chat.events[at].is_error == Some(true);
        let script = is_script(call);
        let mut body = div().w_full().flex().flex_col().gap(px(8.)).pt(px(6.));
        let raw = quiet(format!("steps-raw-{key}"), IconName::Code, tr(if script { "steps_show_code" } else { "steps_show_raw" }), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(raw_key.clone(), cx)));
        let raw = div().flex().ml(px(-7.)).child(raw);
        if conversation::family(name.as_deref()) == Family::Read && !failed {
            let call = &self.chat.events[tool.call];
            let (refs, ts) = (tool_file_refs(call), self.chat.events[at].ts.or(call.ts));
            if files::is_image(editdiff::input_path(call.tool_input.as_ref())) {
                // Nome solto, sem pasta, não vira miniatura.
                if refs.is_empty() { return self.tool_body_inner(tool, row, shown_outside, cx); }
                return body.child(self.render_refs(&format!("{row}-{key}-read"), refs, ts, cx)).child(raw);
            }
            if let Some(read) = self.render_read_body(tool, at, row, cx) { return div().w_full().flex().flex_col().gap(px(8.)).child(read).child(raw); }
        }
        body = body.children(asked(&key, &self.chat.events[tool.call]));
        if let Some(command) = command_of(&self.chat.events[tool.call]) {
            let view = self.text_view(&format!("{key}:command"), row, command, cx);
            body = body.child(chat_text(&view, cx));
        }
        // Só emprestada: uma saída grande seria copiada a cada quadro.
        let output = self.chat.events[at].result.as_deref().unwrap_or_default();
        if let Some(data) = readable::cached(&key, output, name.as_deref() == Some("WebSearch"), failed) {
            body = body.child(data_box(&key, &data).when(failed, |el| el.border_color(theme::danger().alpha(0.35))));
        } else if name.as_deref() == Some("WebFetch") && !failed {
            let page = safe_markdown(conversation::clip(output, DETAIL_MAX).0);
            let view = self.text_view(&format!("{key}:page"), row, page, cx);
            body = body.child(body_box().px(px(12.)).py(px(10.)).child(chat_text(&view, cx).text_size(px(13.))));
        } else if output.trim().is_empty() {
            body = body.child(div().text_size(px(12.5)).text_color(theme::faint()).child(tr("steps_no_output")));
        } else {
            let result_key = format!("{key}:result");
            let detail = self.prepared_detail(&result_key, || output.to_owned());
            body = body.children(desktop_look::exit_code_line(output))
                .child(self.detail(row, &result_key, detail, tr("tool_output"), tr("copy_result"), failed, cx));
        }
        body.child(raw)
    }

    /// O começo do arquivo lido, com o realce da linguagem (Markdown já formatado), e o botão que o abre inteiro no
    /// visualizador do app. `None`: sem caminho ou sem texto, fica o corpo de sempre.
    fn render_read_body(&mut self, tool: Tool, result: usize, row: &str, cx: &mut Context<Self>) -> Option<Div> {
        let call = &self.chat.events[tool.call];
        let (key, path) = (call.id.clone(), editdiff::input_path(call.tool_input.as_ref()).to_owned());
        let full = self.chat.events[result].result.as_deref().unwrap_or_default();
        if path.is_empty() || full.trim().is_empty() { return None; }
        let total = self.result_lines(&self.chat.events[result]);
        let head = full.lines().take(READ_LINES).map(|line| conversation::clip(line, READ_LINE_CHARS).0).collect::<Vec<_>>().join("\n");
        let head = without_numbers(&head);
        let lang = files::file_language(&path);
        let source = if lang == "markdown" { safe_markdown(&head) } else { conversation::fenced_as(&head, lang) };
        let view = self.text_view(&format!("{key}:read"), row, source, cx);
        let more = total.saturating_sub(READ_LINES);
        let open = quiet(format!("steps-open-{key}"), IconName::ExternalLink, tr("steps_open_file"), cx)
            .on_click(cx.listener({ let path = path.clone(); move |this, _, window, cx| this.open_file(path.clone(), None, window, cx) }));
        Some(div().w_full().pt(px(6.)).child(body_box()
            .child(div().flex().items_center().gap(px(8.)).pl(px(12.)).pr(px(4.)).py(px(3.)).border_b_1().border_color(theme::border())
                .child(edits::path_label(&path)).child(open))
            .child(div().px(px(if lang == "markdown" { 12. } else { 0. })).py(px(if lang == "markdown" { 10. } else { 0. })).child(chat_text(&view, cx).text_size(px(13.))))
            .when(more > 0, |el| el.child(div().px(px(12.)).py(px(6.)).border_t_1().border_color(theme::border()).text_size(px(12.)).text_color(theme::faint())
                .child(rows::counted("steps_more_lines", more))))))
    }

    /// A lista de tarefas em cartão: quantas de quantas, a barra e a de agora; aberta, todas.
    pub(super) fn render_steps_tasks(&mut self, row: &str, tasks: &[Task], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let done = tasks.iter().filter(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped)).count();
        let count = tr("steps_tasks_count").replace("{done}", &done.to_string()).replace("{total}", &tasks.len().to_string());
        let now = tasks.iter().find(|t| t.status == TaskStatus::InProgress)
            .map(|t| [&t.active_form, &t.subject].into_iter().find(|text| !text.is_empty()).cloned().unwrap_or_else(|| tr("tasks_untitled")))
            .unwrap_or_else(|| if done == tasks.len() { tr("tasks_all_done") } else { String::new() });
        let key = format!("{row}#open");
        let open = self.expanded.contains(&key);
        let fold = fold(format!("{key}-fold"), open, self.in_tab_preview, window, cx);
        let share = done as f32 / tasks.len().max(1) as f32;
        let color = if tasks.iter().any(|t| t.status == TaskStatus::Failed) { theme::warning() } else if done == tasks.len() { theme::success() } else { theme::accent() };
        let head = Button::new(SharedString::from(format!("{key}-head")))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .w_full().h(px(38.)).px(px(11.)).rounded(px(11.)).toggled(open).accessibility_label(format!("{count}. {now}"))
            .child(div().w_full().min_w_0().flex().items_center().gap(px(10.)).text_size(px(13.))
                .child(tile(IconName::ListChecks, theme::accent(), 22.))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(count))
                .child(div().w(px(40.)).h(px(4.)).flex_none().rounded_full().overflow_hidden().bg(theme::border_strong()).child(div().h_full().w(relative(share)).rounded_full().bg(color)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(theme::muted()).child(now))
                .child(agent_group::chevron(fold.turn)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        let body = fold.shown().then(|| div().w_full().px(px(8.)).py(px(6.)).border_t_1().border_color(theme::border())
            .child(self.render_task_steps_grid(row, tasks, window, cx)));
        div().w_full().my(px(6.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed())
            .child(head).children(body.map(|body| fold.wrap(body))).into_any_element()
    }
}

/// O bloco montado com uma conversa de exemplo, só para olhar. `detail` é a etapa aberta, contada pelas linhas do bloco.
pub(crate) fn sample_block(id: &str, events: &[ChatEvent], open: bool, detail: Option<usize>, window: &mut Window, cx: &App) -> AnyElement {
    let tools: Vec<Tool> = (0..events.len()).filter(|&i| events[i].kind != "tool_result")
        .map(|call| Tool { call, result: events.get(call + 1).filter(|next| next.kind == "tool_result").map(|_| call + 1) }).collect();
    let summary = summarize_capsule(events, &tools, |_| false, |_| false);
    let opening = fold(format!("{id}-fold"), open, false, window, cx);
    let header = header_button(format!("{id}-head"), events, &tools, &summary, false, opening.turn, cx).tab_stop(false);
    let body = opening.shown().then(|| {
        let runs = step_runs(events, &tools);
        let count = runs.len();
        track(runs.into_iter().enumerate().map(|(n, run)| {
            let tool = tools[run.start];
            let (call, result) = (&events[tool.call], tool.result.map(|i| &events[i]));
            let thought = call.kind == "thinking";
            let text = if thought {
                StepText::thought(call.text.as_deref().unwrap_or_default())
            } else if run.len() > 1 { run_text(events, &tools[run.clone()]) } else { step_text(call) };
            let node = if thought { brain_tile().mt(px(1.)) } else { step_node(call, text.icon, false, false, 1.) };
            let ending = if run.len() > 1 { None } else { step_ending(call, result, false, false) };
            let shown = fold(format!("{id}-{n}-fold"), detail == Some(n), false, window, cx);
            let line = step_button(format!("{id}-{n}"), &text, ending, shown.turn, cx).tab_stop(false);
            let data = result.filter(|_| shown.shown()).and_then(|r| readable::read(r.result.as_deref().unwrap_or_default()));
            let body = data.map(|data| shown.wrap(div().pt(px(6.)).pr(px(20.)).child(data_box(&format!("{id}-{n}"), &data))));
            opening.row(n, timeline_step(n + 1 == count, node, div().flex_1().min_w_0().flex().flex_col().child(line).children(body))).into_any_element()
        }).collect())
    });
    div().w_full().px(px(6.)).py(px(4.)).rounded(px(12.)).bg(theme::work_fill()).flex().flex_col().child(header)
        .children(body.map(|body| opening.wrap(body))).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{ChatEvent, StepText, Tool, Work, changed_files, header_title, place, run_text, step_runs, step_text, summarize_capsule, without_numbers};
    use serde_json::json;
    use std::collections::HashMap;

    fn call(id: &str, name: &str, input: serde_json::Value) -> ChatEvent {
        ChatEvent { kind: "tool_use".into(), id: id.into(), tool_name: Some(name.into()), tool_input: input.as_object().cloned(), ..Default::default() }
    }

    fn tools(events: &[ChatEvent]) -> Vec<Tool> { (0..events.len()).map(|call| Tool { call, result: None }).collect() }

    #[test]
    fn a_block_with_thoughts_counts_them_and_keeps_the_time_at_the_end() {
        crate::i18n::english_in_this_thread(false);
        let thought = |id: &str, ts: f64| ChatEvent { kind: "thinking".into(), id: id.into(), text: Some("Vou ler".into()), ts: Some(ts), ..Default::default() };
        let read = |ts: f64| ChatEvent { ts: Some(ts), ..call("c", "Read", json!({"file_path": "/a/b.rs"})) };
        let title = |events: &[ChatEvent]| header_title(&summarize_capsule(events, &tools(events), |_| false, |_| false));
        assert_eq!(title(&[thought("a", 100.), thought("b", 105.), read(139.)]), ("Pensou 2×".into(), Some("39s".into())));
        assert_eq!(title(&[read(100.), read(139.)]), ("Trabalhou por 39s".into(), None));
        let agent = ChatEvent { ts: Some(139.), ..call("d", "Agent", json!({"prompt": "x"})) };
        assert_eq!(title(&[thought("a", 100.), agent]), ("Trabalhou por 39s".into(), None), "com subagentes, o pensamento vai para o resumo");
    }

    #[test]
    fn a_step_never_shows_code_as_its_name() {
        crate::i18n::english_in_this_thread(false);
        let script = step_text(&call("a", "REPL", json!({"code": "const out = await run()"})));
        assert!(!script.name().contains("const"), "{script:?}");
        let codex = step_text(&call("x", "exec_command", json!({"code": "text((await tools.exec_command({cmd:'ls'})).output)"})));
        assert_eq!((codex.verb.as_str(), codex.faint.as_str()), ("Rodou um script", ""));
        let command = step_text(&call("b", "Bash", json!({"command": "cd /repo && cargo check 2>&1 | tail -5"})));
        assert_eq!((command.strong.as_str(), command.faint.as_str(), command.mono), ("", "cargo check", true));
        let described = step_text(&call("c", "Bash", json!({"command": "cargo check", "description": "Confere os tipos"})));
        assert_eq!((described.verb.as_str(), described.strong.as_str()), ("", "Confere os tipos"));
        assert_eq!(step_text(&call("d", "mcp__hangar__browser_open", json!({"url": "https://example.org"}))).strong, "browser open");
    }

    #[test]
    fn reading_a_command_output_counts_with_the_command() {
        crate::i18n::english_in_this_thread(false);
        let saved = json!({"file_path": "/tmp/claude-1000/repo/abc/tasks/b1or6oj16.output"});
        let events = [
            call("1", "Bash", json!({"command": "cd '/a b'; cargo check"})), call("2", "Read", saved.clone()),
            call("3", "Bash", json!({"command": "ls"})), call("4", "Read", json!({"file_path": "/repo/tasks/plan.md"})),
        ];
        assert!(!step_text(&events[1]).name().contains("b1or6oj16"));
        assert_eq!(step_text(&events[0]).faint, "cargo check");
        assert_eq!(step_text(&call("6", "Bash", json!({"command": "cd '/tmp/a;b' && cargo check"}))).faint, "cargo check");
        assert_eq!(step_text(&call("5", "Bash", json!({"command": "(cd \"/a b\" && node teste.js)"}))).faint, "node teste.js");
        let tools = tools(&events);
        assert_eq!(step_runs(&events, &tools), vec![0..3, 3..4]);
        assert_eq!(run_text(&events, &tools[0..3]).strong, "2 comandos");
    }

    #[test]
    fn a_codex_patch_is_an_edit_with_the_names_of_its_files() {
        crate::i18n::english_in_this_thread(false);
        let patch = |id: &str, files: &[&str]| call(id, "apply_patch", json!({"file_path": files, "patch": files.iter()
            .map(|file| format!("*** Update File: {file}\n-a\n+b\n")).collect::<String>()}));
        assert_eq!(step_text(&patch("p1", &["src/a.rs"])), StepText { faint: "src".into(), ..step_text(&call("e", "Edit", json!({"file_path": "a.rs"}))) });
        assert_eq!(step_text(&patch("p2", &["src/a.rs", "src/b.rs"])).strong, "a.rs, b.rs");
        let inside = "text(await tools.apply_patch(`*** Begin Patch\n*** Update File: src/c.rs\n@@\n-a\n+b\n*** End Patch`))";
        assert_eq!(step_text(&call("p6", "apply_patch", json!({"patch": "Café", "code": inside}))).strong, "c.rs");
        let quoted = r#"const patch = "*** Begin Patch\n*** Update File: src/d.rs\n@@\n-a\n+b\n*** End Patch"; text(await tools.apply_patch(patch));"#;
        assert_eq!(step_text(&call("p7", "apply_patch", json!({"code": quoted}))).strong, "d.rs");
        let events = [patch("p3", &["src/a.rs"]), patch("p4", &["src/a.rs"]), patch("p5", &["src/a.rs", "src/b.rs"])];
        assert_eq!(step_runs(&events, &tools(&events)), vec![0..2, 2..3]);
    }

    #[test]
    fn agents_launched_together_are_one_run_and_what_comes_between_splits_them() {
        crate::i18n::english_in_this_thread(false);
        let agent = |id: &str| call(id, "Agent", json!({"description": id, "prompt": id}));
        let events = [agent("a"), agent("b"), call("c", "Read", json!({"file_path": "/a"})), agent("d")];
        let tools = tools(&events);
        assert_eq!(step_runs(&events, &tools), vec![0..2, 2..3, 3..4]);
        assert_eq!(run_text(&events, &tools[0..2]).strong, "2 subagentes");
        let summary = summarize_capsule(&events, &tools, |_| false, |_| false);
        assert_eq!((summary.agents, summary.reads, summary.others), (3, 1, 0));
    }

    #[test]
    fn each_kind_of_work_has_its_color() {
        let kind = |name: &str, input| super::work_kind(&call("a", name, input));
        assert_eq!(kind("Grep", json!({"pattern": "x"})), Work::Look);
        assert_eq!(kind("WebFetch", json!({"url": "https://example.org"})), Work::Web);
        assert_eq!(kind("apply_patch", json!({"file_path": ["a.rs"]})), Work::Edit);
        assert_eq!(kind("Read", json!({"file_path": "/tmp/claude-1000/repo/abc/tasks/b1.output"})), Work::Command);
        assert_eq!(kind("mcp__hangar__send", json!({})), Work::Tool);
    }

    #[test]
    fn each_skill_keeps_its_own_line() {
        let events = ["simplify", "code-review", "verify"].map(|skill| call(skill, "Skill", json!({"skill": skill})));
        assert_eq!(step_runs(&events, &tools(&events)), vec![0..1, 1..2, 2..3]);
    }

    #[test]
    fn a_note_that_arrives_mid_work_does_not_split_the_turn() {
        let edit = |id: &str, path: &str| call(id, "Edit", json!({"file_path": path, "old_string": "a", "new_string": "b"}));
        let note = || ChatEvent { kind: "user_msg".into(), id: "n".into(), text: Some("[de: filha] pronto".into()), ..Default::default() };
        let said = || ChatEvent { kind: "assistant_msg".into(), text: Some("Pronto".into()), ..Default::default() };
        let result = || ChatEvent { kind: "tool_result".into(), ..Default::default() };
        let count = |events: &[ChatEvent]| {
            let paired = (0..events.len()).filter(|&i| events[i].kind == "tool_use").map(|i| (i, i + 1)).collect();
            changed_files(events, &paired, events.len() - 1).len()
        };
        assert_eq!(count(&[edit("t1", "/a"), result(), note(), edit("t2", "/b"), result(), said()]), 2);
        assert_eq!(count(&[edit("t3", "/a"), result(), said(), note(), edit("t4", "/b"), result(), said()]), 1);
    }

    #[test]
    fn a_file_step_splits_the_name_from_its_folders() {
        assert_eq!(place("/home/me/repo/src/app.rs"), ("app.rs".into(), "me/repo/src".into()));
        assert_eq!(place("C:\\repo\\app.rs"), ("app.rs".into(), "C:/repo".into()));
        assert_eq!(place(""), (String::new(), String::new()));
    }

    #[test]
    fn looks_join_from_two_and_commands_from_three() {
        crate::i18n::english_in_this_thread(false);
        let events = [
            call("1", "Read", json!({"file_path": "/a"})), call("2", "Grep", json!({"pattern": "x"})), call("3", "Read", json!({"file_path": "/b"})),
            call("4", "Bash", json!({"command": "ls"})), call("5", "Bash", json!({"command": "pwd"})),
            call("6", "Edit", json!({"file_path": "/a"})), call("7", "Edit", json!({"file_path": "/a"})), call("8", "Edit", json!({"file_path": "/a"})),
            call("9", "Bash", json!({"command": "ls"})), call("10", "Bash", json!({"command": "ls"})), call("11", "Bash", json!({"command": "ls"})),
        ];
        let tools = tools(&events);
        assert_eq!(step_runs(&events, &tools), vec![0..3, 3..4, 4..5, 5..8, 8..11]);
        assert_eq!((run_text(&events, &tools[5..8]).strong.as_str(), run_text(&events, &tools[5..8]).faint.as_str()), ("a", "3 edições"));
        assert_eq!(run_text(&events, &tools[0..3]).strong, "2 arquivos lidos e 1 busca");
        assert_eq!(run_text(&events, &tools[8..11]).strong, "3 comandos");
    }

    #[test]
    fn a_read_file_loses_only_the_numbers_the_tool_added() {
        assert_eq!(without_numbers("     1\tfn main() {\n     2\t}"), "fn main() {\n}");
        assert_eq!(without_numbers("1→a\n2→b"), "a\nb");
        assert_eq!(without_numbers("10 maçãs\n20 peras"), "10 maçãs\n20 peras");
    }

    #[test]
    fn the_turn_lists_each_changed_file_once_and_ignores_what_failed() {
        let edit = |id: &str, path: &str| call(id, "Edit", json!({"file_path": path, "old_string": "a", "new_string": "b\nc"}));
        let result = |error: bool| ChatEvent { kind: "tool_result".into(), is_error: Some(error), ..Default::default() };
        let events = [
            edit("0", "/antes"), result(false), ChatEvent { kind: "user_msg".into(), ..Default::default() },
            edit("1", "/x"), result(false), edit("2", "/x"), result(false), edit("3", "/y"), result(true),
            ChatEvent { kind: "assistant_msg".into(), ..Default::default() },
        ];
        let paired = HashMap::from([(0, 1), (3, 4), (5, 6), (7, 8)]);
        let files = changed_files(&events, &paired, 9);
        assert_eq!(files.iter().map(|f| (f.path.as_str(), f.added, f.removed)).collect::<Vec<_>>(), vec![("/x", 4, 2)]);
    }
}
