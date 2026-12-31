//! Linhas da conversa que dependem da Aparência: chamadas no modo Chips, o bloco da lista de tarefas
//! e o gráfico das tabelas das respostas.
use super::*;
use crate::{conversation::{Family, Task, TaskStatus}, tables::{self, Table}};
use gpui_kit::component::{chart::BarChart, progress::ProgressCircle};

/// Os grupos pequenos nascem abertos no modo Chips, como no web; nos maiores, a pessoa abre.
const CHIPS_OPEN_UP_TO: usize = 5;

pub(super) fn family_icon(family: Family) -> IconName {
    match family {
        Family::Read => IconName::FileText, Family::Search => IconName::Search, Family::Edit => IconName::SquarePen,
        Family::Create => IconName::FilePlus, Family::Run => IconName::SquareTerminal, Family::Other => IconName::Wrench,
    }
}

/// Ícone da chamada: o da ação nas ferramentas de memória (`updated`: o `memory_save` revisou a nota; esquecer na cor de
/// erro), a marca do Hangar nas outras do MCP dele, a da família nas demais.
pub(super) fn tool_icon(name: Option<&str>, updated: bool, size: f32, color: Hsla) -> AnyElement {
    if let Some(action) = memory_card::memory_action(name) {
        let color = if action == memory_card::MemoryAction::Forget { theme::danger() } else { color };
        return chrome::memory_mark(memory_card::memory_glyph(action, updated), size, color).into_any_element();
    }
    if conversation::hangar_tool(name).is_some() { return chrome::hangar_mark(size, color).into_any_element(); }
    chrome::small_icon(family_icon(conversation::family(name)), size, color).into_any_element()
}

pub(super) fn verb(name: Option<&str>) -> String {
    match conversation::family(name) {
        Family::Read => tr("chip_read"), Family::Search => tr("chip_search"), Family::Edit => tr("chip_edit"),
        Family::Create => tr("chip_create"), Family::Run => tr("chip_run"),
        Family::Other => name.map(conversation::tool_display_name).unwrap_or_else(|| tr("tool")),
    }
}

/// Plural de uma contagem pela chave `<key>_1` / `<key>` com `{n}`.
pub(crate) fn counted(key: &str, n: usize) -> String {
    if n == 1 { tr(&format!("{key}_1")) } else { tr(key).replace("{n}", &n.to_string()) }
}

/// O que vai no chip: o nome do arquivo nas ferramentas de arquivo, o resumo da entrada nas demais.
pub(super) fn chip_text(event: &ChatEvent) -> String {
    let summary = conversation::summarize_input(event.tool_name.as_deref(), event.tool_input.as_ref());
    match conversation::family(event.tool_name.as_deref()) {
        Family::Read | Family::Edit | Family::Create => summary.rsplit('/').next().unwrap_or(&summary).to_owned(),
        _ => summary,
    }
}

pub(super) fn chip_box() -> Div {
    div().flex().flex_col().rounded(px(10.)).border_1().border_color(theme::border()).overflow_hidden()
}

/// Fim da linha no modo Chips: rodando, erro, linhas postas e tiradas, ou o desfecho por ferramenta. As linhas do
/// resultado vêm de quem chama, porque a conversa principal as guarda prontas.
pub(super) fn chip_ending(call: &ChatEvent, result: Option<&ChatEvent>, running: bool, lines: impl FnOnce(&ChatEvent) -> usize) -> AnyElement {
    let name = call.tool_name.as_deref();
    let text = |t: String, color: Hsla| div().flex_shrink_0().max_w(px(260.)).truncate().text_size(px(12.5)).text_color(color).child(t);
    let Some(result) = result else {
        return if running { text(tr("chip_running"), theme::accent()).into_any_element() }
            else { text(tr("tool_no_result"), theme::faint()).into_any_element() };
    };
    let raw = result.result.as_deref().unwrap_or("").trim();
    if result.is_error == Some(true) {
        let first = raw.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| conversation::one_line(l, 72)).unwrap_or_else(|| tr("tool_failed"));
        return warning_ending(first);
    }
    if let Some(totals) = super::edits::totals(call) { return totals; }
    let lines = lines(result);
    let outcome = match (raw.is_empty(), conversation::family(name)) {
        (true, _) => tr("chip_done"),
        (false, Family::Run) => format!("{} ({})", tr("chip_done"), counted("chip_lines", lines)),
        (false, Family::Read) => counted("chip_lines_loaded", lines),
        _ => counted("chip_lines_returned", lines),
    };
    // Pronto tem sinal próprio além da cor: o ✓ distingue do "rodando" e do erro.
    div().flex_shrink_0().flex().items_center().gap_1().child(chrome::small_icon(IconName::Check, 13., theme::success()))
        .child(text(outcome, theme::muted())).into_any_element()
}

fn warning_ending(text: String) -> AnyElement {
    div().flex_shrink_0().flex().items_center().gap_1().child(chrome::small_icon(IconName::CircleX, 13., theme::warning()))
        .child(div().flex_shrink_0().max_w(px(260.)).truncate().text_size(px(12.5)).text_color(theme::warning()).child(text))
        .into_any_element()
}

/// Fim da linha de um subagente que acabou em erro de API.
fn failed_ending() -> AnyElement { warning_ending(tr("tool_failed")) }

pub(crate) fn agent_clock() -> Div {
    div().flex_shrink_0().h(px(16.)).flex().items_center().gap(px(4.)).text_size(px(11.)).text_color(theme::muted())
        .child(chrome::small_icon(IconName::Clock, 12., theme::muted()))
}

/// O cartão do subagente sem estado: o tempo, a marca e o fim vêm prontos de quem chama.
#[allow(clippy::too_many_arguments)]
pub(crate) fn agent_card(id: SharedString, name: String, description: String, model: Option<String>, failed: bool,
    timer: Option<AnyElement>, mark: Option<AnyElement>, ending: Option<AnyElement>, cx: &App) -> Button {
    let in_work = !theme::before_themes();
    let tint = if failed { theme::warning() } else { theme::muted() };
    let label = format!("{}: {name} · {description}", super::activity::web("tool_abrir_agente"));
    // Conversa nova: o cartão na largura do conteúdo, ícone solto, o estado antes do modelo e o modelo com o ponto.
    if crate::appearance::conversation_beta() {
        return Button::new(id)
            .custom(ButtonCustomVariant::new(cx).color(if in_work { transparent_black() } else { theme::raised() }).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .max_w_full().h(px(if in_work { 28. } else { 40. })).p_0().rounded(px(if in_work { 8. } else { 10. }))
            .accessibility_label(label)
            .child(div().h_full().min_w_0()
                .map(|el| if in_work { el.pl(px(8.)).pr(px(4.)) } else { el.pl(px(12.)).pr(px(10.)).rounded(px(10.)).border_1().border_color(theme::border()) })
                .flex().items_center().gap(px(10.)).text_size(px(13.))
                .child(chrome::small_icon(IconName::Bot, 16., tint))
                .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(if failed { theme::warning() } else { theme::text() }).child(name))
                .child(div().flex_initial().min_w_0().truncate().text_color(theme::muted()).child(description))
                .when_some(timer, |el, timer| el.child(timer))
                .when_some(mark, |el, mark| el.child(mark))
                .when_some(ending, |el, ending| el.child(ending))
                .when_some(model, |el, model| el.child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::faint()).child(format!("· {model}"))))
                .child(chrome::small_icon(IconName::ExternalLink, 14., theme::faint())));
    }
    Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(if in_work { transparent_black() } else { theme::boxed() }).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .w_full().h(px(if in_work { 28. } else { 38. })).px(px(if in_work { 7. } else { 10. })).rounded(px(9.))
        .when(!in_work, |el| el.border_1().border_color(theme::border()))
        .accessibility_label(label)
        .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.))
            // Ladrilho de 18 com o ícone de 12, como o do Zeron.
            .child(div().size(px(18.)).flex_none().rounded(px(5.)).bg(theme::hover()).flex().items_center().justify_center()
                .child(chrome::small_icon(IconName::Bot, 12., tint)))
            .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).text_color(if failed { theme::warning() } else { theme::text() }).child(name))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(description))
            // O modelo fica no fim e não na descrição: é o que sobra para ler quando a descrição é cortada.
            .when_some(model, |el, model| el.child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::faint()).child(model)))
            .when_some(timer, |el, timer| el.child(timer))
            .when_some(mark, |el, mark| el.child(mark))
            .when_some(ending, |el, ending| el.child(ending))
            .child(chrome::small_icon(IconName::ExternalLink, 14., theme::faint())))
}

/// Uma chamada no modo Chips: linha da tabela com verbo, resumo em mono e desfecho à direita. Quem chama liga o clique;
/// `label` troca o rótulo acessível quando o clique faz outra coisa que abrir.
pub(super) fn chip_button(id: String, call: &ChatEvent, ending: AnyElement, open: bool, label: Option<String>, cx: &App) -> Button {
    let verb = verb(call.tool_name.as_deref());
    let chip = chip_text(call);
    let label = label.unwrap_or_else(|| format!("{verb} {chip}"));
    // O Agent abre a conversa noutro lugar, não expande aqui.
    let trailing = if super::activity::agent_request(call).is_some() { IconName::ExternalLink }
        else if open { IconName::ChevronDown } else { IconName::ChevronRight };
    Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .w_full().h(px(34.)).px(px(12.)).rounded(px(0.))
        .toggled(open).accessibility_label(label)
        .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.5))
            // Tabela do mock: verbo numa coluna, o resumo em mono, o desfecho alinhado à direita.
            // Coluna mínima, não fixa: nome de ferramenta sem verbo (ToolSearch, MCP) empurra o resumo.
            .child(div().min_w(px(64.)).flex_shrink_0().text_color(theme::muted()).child(verb))
            .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).text_size(px(12.5)).child(chip))
            .child(ending)
            .child(chrome::small_icon(trailing, 14., theme::faint())))
}

/// Grupo pequeno nasce aberto nos Chips; o clique inverte.
pub(super) fn chip_group_open(tools: usize, toggled: bool) -> bool { (tools <= CHIPS_OPEN_UP_TO) != toggled }

/// Resumo do grupo pela contagem por família, com a primeira letra maiúscula: "Rodou 2 comandos · leu 1 arquivo".
pub(super) fn family_title(events: &[ChatEvent], tools: &[Tool]) -> String {
    let text = conversation::family_counts(events, tools).into_iter().map(|(family, n)| counted(match family {
        Family::Read => "chip_title_read", Family::Search => "chip_title_search", Family::Edit => "chip_title_edit",
        Family::Create => "chip_title_create", Family::Run => "chip_title_run", Family::Other => "chip_title_other",
    }, n)).collect::<Vec<_>>().join(" · ");
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// "1 falhou" / "N falharam".
pub(super) fn failed_count(n: usize) -> String { counted("tools_failed", n) }

/// Cabeçalho do grupo nos Chips, no botão de abrir de quem chama: título pela contagem por família, chamadas, rodando
/// e erros.
/// `failed` diz se a chamada falhou além do resultado marcado como erro (o Agent cujo subagente falhou); `last_updated`, se
/// a última chamada é um `memory_save` que revisou a nota.
pub(super) fn chip_group_header(button: Button, events: &[ChatEvent], tools: &[Tool], running: bool, last_updated: bool,
    failed: impl Fn(usize) -> bool) -> Button {
    let title = family_title(events, tools);
    let errors = tools.iter().filter(|t| t.result.is_some_and(|i| events[i].is_error == Some(true)) || failed(t.call)).count();
    let last = tools.last().and_then(|t| events[t.call].tool_name.as_deref());
    let calls = counted("chip_calls", tools.len());
    button.accessibility_label(format!("{title} · {calls}"))
        .child(tool_icon(last, last_updated, 14., if errors > 0 { theme::warning() } else { theme::muted() }))
        .child(div().min_w_0().truncate().text_color(if errors > 0 { theme::warning() } else { theme::text() }).child(title))
        .child(div().flex_shrink_0().text_color(theme::faint()).child(format!("· {calls}")))
        .child(div().flex_1())
        .when(running, |el| el.child(div().flex_shrink_0().text_color(theme::accent()).child(tr("chip_running"))))
        .when(errors > 0, |el| el.child(div().flex_shrink_0().text_color(theme::warning()).child(tr("tools_errors").replace("{n}", &errors.to_string()))))
}

// Árvore, nas medidas do Zeron: o tronco sai do centro do chevron do cabeçalho (botão small: 8 de recuo + ícone de 14),
// curva de raio 6 até o fim do ramo, onde começa a linha de 32.
const TREE_TRUNK: f32 = 14.5;
const TREE_BRANCH_END: f32 = 30.;
const TREE_LINE: f32 = 32.;
/// Do fim do ramo até o rótulo: recuo do botão, ícone de 14 e o vão de 8. O texto sob a linha começa ali.
const TREE_TEXT: f32 = 26.;
const TREE_ICON: f32 = 14.;
const TREE_HOVER: &str = "tree-line";
/// Teto da altura de uma linha que entra ou dobra: a linha e as três linhas do raciocínio ao vivo. Passado o tempo, o
/// teto sai e a linha fica com a altura que tiver.
pub(super) const TREE_PART_MAX: f32 = TREE_LINE + 66.;

/// Título do grupo da Árvore: o raciocínio primeiro, depois a contagem por família ("Raciocínio · fez 1 busca").
pub(super) fn tree_title(events: &[ChatEvent], parts: &[Tool]) -> String {
    let calls: Vec<Tool> = parts.iter().copied().filter(|t| events[t.call].kind != "thinking").collect();
    let thought = match parts.len() - calls.len() { 0 => None, 1 => Some(tr("thinking")), n => Some(tr("tree_thoughts").replace("{n}", &n.to_string())) };
    let counts = (!calls.is_empty()).then(|| family_title(events, &calls));
    match (thought, counts) {
        // A contagem vem com maiúscula; depois do raciocínio volta à minúscula da chave.
        (Some(thought), Some(counts)) => {
            let mut chars = counts.chars();
            format!("{thought} · {}", chars.next().map(|c| c.to_lowercase().chain(chars).collect::<String>()).unwrap_or_default())
        }
        (thought, counts) => thought.or(counts).unwrap_or_default(),
    }
}

/// Cabeçalho do grupo da Árvore no botão de abrir de quem chama: tudo apagado, a falha dentro do título e, rodando, a
/// marca de quem chama.
/// O título do cabeçalho da Árvore com a falha dentro.
pub(super) fn tree_header_title(title: String, failed: usize) -> String {
    if failed > 0 { format!("{title} · {}", failed_count(failed)) } else { title }
}

/// `shimmer`: o título já montado com o brilho (grupo rodando), no lugar do texto parado.
pub(super) fn tree_header(button: Button, title: String, failed: usize, running: Option<AnyElement>, shimmer: Option<AnyElement>) -> Button {
    let title = tree_header_title(title, failed);
    button.accessibility_label(title.clone())
        .child(shimmer.unwrap_or_else(|| div().min_w_0().truncate().text_color(theme::muted()).child(title).into_any_element()))
        .children(running)
        .child(div().flex_1())
}

/// Uma linha da árvore: ícone, rótulo e detalhe, tudo apagado; o hover só acende o rótulo e a falha pinta a linha.
/// O fim fica para o tamanho da edição. Quem chama liga o clique.
fn tree_line(id: String, icon: impl FnOnce(f32, Hsla) -> AnyElement, label: String, detail: String, ending: Option<AnyElement>, failed: bool, cx: &App) -> Button {
    let color = if failed { theme::warning() } else { theme::muted() };
    let id = SharedString::from(id);
    Button::new(id.clone())
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(color).hover(transparent_black()).active(transparent_black()))
        .w_full().h(px(TREE_LINE)).px(px(4.))
        .accessibility_label(format!("{label} {detail}"))
        .child(div().group(TREE_HOVER).w_full().h_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.))
            .child(icon(TREE_ICON, color))
            // Com id: a cor do texto é resolvida no layout, e o hover do grupo precisa de estado estável.
            .child(div().id(SharedString::from(format!("{id}-label"))).flex_shrink_0().text_color(color)
                .when(!failed, |el| el.group_hover(TREE_HOVER, |s| s.text_color(theme::text()))).child(label))
            .child(div().flex_1().min_w_0().truncate().text_color(color).child(detail))
            .children(ending))
}

/// Linha de chamada da árvore: ícone da família, verbo e o resumo do chip. `updated`: `memory_save` que revisou a nota.
pub(super) fn tree_call_line(id: String, call: &ChatEvent, updated: bool, ending: Option<AnyElement>, failed: bool, cx: &App) -> Button {
    let name = call.tool_name.as_deref();
    tree_line(id, |size, color| tool_icon(name, updated, size, color), verb(name), chip_text(call), ending, failed, cx)
}

/// Linha de raciocínio da árvore; o texto vai embaixo, pelo `tree_row`.
pub(super) fn tree_thought_line(id: String, cx: &App) -> Button {
    tree_line(id, |size, color| chrome::small_icon(IconName::Brain, size, color).into_any_element(), tr("thinking"), String::new(), None, false, cx)
}

/// Raciocínio ainda chegando, fechado sob a linha: texto corrido cortado em três linhas.
pub(super) fn thought_preview(text: &str) -> AnyElement {
    // Três linhas cabem em bem menos que 120 palavras; o resto nem é juntado.
    let flat = text.split_whitespace().take(120).collect::<Vec<_>>().join(" ");
    // Sem o `text_ellipsis` a gpui não corta a terceira linha: ela passa da coluna.
    div().text_size(px(13.)).line_height(px(20.)).text_color(theme::muted()).line_clamp(3).text_ellipsis().child(flat).into_any_element()
}

/// Linha pendurada no tronco: a curva até ela e, fora a última, o tronco seguindo até a próxima. `below` (texto do
/// raciocínio, entrada e resultado) fica alinhado ao rótulo.
pub(super) fn tree_row(last: bool, line: Button, below: Option<AnyElement>) -> Div { tree_row_drawn(last, line, below, (1., 1., 1.)) }

/// O `tree_row` com o traço pela metade enquanto a linha chega: `(tronco até ela, ramo, tronco seguindo)`, de 0 a 1.
pub(super) fn tree_row_drawn(last: bool, line: Button, below: Option<AnyElement>, (incoming, branch, onward): (f32, f32, f32)) -> Div {
    // A borda comum some no fundo; a forte fica perto do traço do Zeron.
    let stroke = theme::border_strong();
    let elbow = TREE_BRANCH_END - TREE_TRUNK;
    div().relative().pl(px(TREE_BRANCH_END))
        .when(!last && onward > 0., |el| el.child(div().absolute().top_0().h(relative(onward)).left(px(TREE_TRUNK)).w(px(1.)).bg(stroke)))
        // Primeiro o tronco desce até a altura da linha; depois a curva sai para o lado.
        .when(branch <= 0. && incoming > 0., |el| el.child(div().absolute().top_0().left(px(TREE_TRUNK)).w(px(1.))
            .h(px(TREE_LINE / 2. * incoming)).bg(stroke)))
        .when(branch > 0., |el| el.child(div().absolute().top_0().left(px(TREE_TRUNK)).w(px((elbow * branch).max(6.))).h(px(TREE_LINE / 2.))
            .border_l_1().border_b_1().border_color(stroke).rounded_bl(px(6.))))
        .child(line)
        .when_some(below, |el, below| el.child(div().pl(px(TREE_TEXT)).pb(px(6.)).child(below)))
}

/// As linhas do grupo aberto numa tabela com borda.
pub(super) fn chip_table(rows: Vec<AnyElement>) -> Div { ruled(chip_box(), rows) }

/// A caixa das chamadas dentro do bloco de trabalho, que já tem o fundo dele: sem borda. No visual de antes, a de Chips.
pub(super) fn call_box() -> Div { if theme::before_themes() { chip_box() } else { div().flex().flex_col().rounded(px(8.)).overflow_hidden() } }

pub(super) fn ruled(frame: Div, rows: Vec<AnyElement>) -> Div {
    frame.children(rows.into_iter().enumerate().map(|(n, row)| div().when(n > 0, |el| el.border_t_1().border_color(theme::border())).child(row)))
}

impl Hangar {
    /// Uma chamada no modo Chips da conversa principal.
    fn render_chip(&mut self, tool: Tool, row: &str, cx: &mut Context<Self>) -> AnyElement {
        let events = &self.chat.events;
        let call = &events[tool.call];
        let key = call.id.clone();
        let open = self.expanded.contains(&key);
        let running = self.running(tool.call);
        let ending = chip_ending(call, tool.result.map(|i| &events[i]), running, |result| self.result_lines(result));
        let toggle_key = key.clone();
        let button = chip_button(format!("chip-{key}"), call, ending, open, None, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        let body = open.then(|| self.tool_body(tool, row, cx).px(px(12.)));
        div().flex().flex_col().child(button).children(body).into_any_element()
    }

    /// Chamada solta nos Chips: a mesma linha da tabela do grupo, numa caixa de uma linha. Forma única para toda chamada.
    pub(super) fn render_single_chip(&mut self, tool: Tool, row: &str, cx: &mut Context<Self>) -> AnyElement {
        if let Some(card) = self.render_agent_card(tool, cx) { return card; }
        let line = self.render_chip(tool, row, cx);
        chip_box().child(line).into_any_element()
    }

    /// Cartão do subagente, igual nos três visuais e nunca dentro de grupo: ladrilho do ícone, tipo, descrição, o
    /// modelo e a duração à direita e, no fim, a marca enquanto roda ou o aviso de falha. O cartão inteiro abre a conversa
    /// dele na aba Atividade. `None` quando a chamada não é Agent. A página publicada (`html_render`) passa por aqui
    /// pelo mesmo motivo: troca a linha nos três visuais.
    pub(super) fn render_agent_card(&mut self, tool: Tool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(page) = self.tool_page(tool) { let row = self.chat.events[tool.call].id.clone(); return Some(self.render_page_card(row, page, cx)); }
        if let Some(failure) = self.render_page_failure(tool) { return Some(failure); }
        let call = &self.chat.events[tool.call];
        let request = super::activity::agent_request(call)?;
        let key = call.id.clone();
        let input = |field: &str| call.tool_input.as_ref().and_then(|i| i.get(field)).and_then(Value::as_str)
            .map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let name = input("subagent_type").or_else(|| input("agent_type")).unwrap_or_else(|| conversation::tool_display_name("Agent"));
        let description = request.1.clone();
        let model = self.agent_card_model(tool.call, input("model"));
        let failed = tool.result.is_some_and(|i| self.chat.events[i].is_error == Some(true)) || self.agent_failed(tool.call);
        let run = self.effective_agent(tool.call);
        let state_note = (!failed).then(|| self.codex_agent_state_note(tool.call)).flatten();
        // Parado esperando o próprio trabalho de fundo: nem relógio nem marca de execução.
        let waiting = !failed && run.as_ref().is_some_and(|agent| agent.waiting);
        let running = !failed && !waiting && run.as_ref().is_some_and(|agent| agent.running);
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.;
        let duration = run.as_ref().filter(|agent| !waiting && state_note.is_none() && (!failed || !agent.running)).and_then(|agent| agent.elapsed(now));
        let timer = if waiting {
            Some(div().flex_shrink_0().h(px(16.)).flex().items_center().gap(px(4.)).text_size(px(11.)).text_color(theme::muted())
                .child(chrome::small_icon(IconName::Hourglass, 12., theme::muted()))
                .child(super::activity::web("tool_agente_esperando")).into_any_element())
        } else { duration.and_then(|elapsed| {
            let clock = agent_clock();
            if running {
                let since = Instant::now().checked_sub(elapsed)?;
                Some(clock.child(tr("agent_running_for"))
                    .child(self.elapsed_slot(super::panes::Area::Conversation, format!("agent-elapsed-{key}"), since, None)).into_any_element())
            } else if crate::appearance::conversation_beta() && !failed {
                // Conversa nova: "✓ Concluído em 20 s" no verde do passo terminado.
                Some(div().flex_shrink_0().flex().items_center().gap(px(4.)).text_size(px(12.5)).text_color(theme::success())
                    .child(chrome::small_icon(IconName::Check, 14., theme::success()))
                    .child(tr("beta_agent_done_in").replace("{time}", &chrome::format_ago(elapsed))).into_any_element())
            } else {
                let label = if failed { tr("agent_failed_after") } else { tr("agent_finished_in") };
                Some(clock.child(label.replace("{time}", &chrome::format_elapsed(elapsed))).into_any_element())
            }
        }).or_else(|| state_note.map(|note| div().flex_shrink_0().text_size(px(11.)).text_color(theme::muted()).child(note).into_any_element())
            .or_else(|| run.as_ref().filter(|_| !failed).map(|_| {
            div().flex_shrink_0().text_size(px(11.)).text_color(theme::muted())
                .child(if running { tr("tool_running") } else { super::activity::web("atividade_sub_concluido") }).into_any_element()
        }))) };
        let mark = running.then(|| self.working_mark_slot(super::panes::Area::Conversation, format!("agent-{key}"), 12., theme::accent()));
        let ending = failed.then(|| if duration.is_some() { chrome::small_icon(IconName::CircleX, 13., theme::warning()).into_any_element() } else { failed_ending() });
        let card = agent_card(SharedString::from(format!("agent-card-{key}")), name, description, model, failed, timer, mark, ending, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_agent(request.clone(), cx)));
        // Conversa nova: o cartão tem a largura do conteúdo e fica encostado à esquerda da coluna.
        if crate::appearance::conversation_beta() { return Some(div().w_full().flex().child(card).into_any_element()); }
        Some(card.into_any_element())
    }

    /// Grupo no modo Chips: título pela contagem por família e as chamadas numa tabela com borda.
    pub(super) fn render_chip_group(&mut self, row: &str, tools: &[Tool], cx: &mut Context<Self>) -> AnyElement {
        let running = tools.iter().any(|t| t.result.is_none() && self.running(t.call));
        let open = chip_group_open(tools.len(), self.expanded.contains(row));
        let toggle_key = row.to_owned();
        let last_updated = tools.last().is_some_and(|&tool| self.memory_updated(tool));
        let header = chip_group_header(self.disclosure(row, open), &self.chat.events, tools, running, last_updated, |call| self.agent_failed(call))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        let rows: Vec<AnyElement> = if open { tools.iter().map(|&tool| self.render_chip(tool, row, cx)).collect() } else { Vec::new() };
        div().flex().flex_col().gap_1().child(header).when(open, |el| el.child(chip_table(rows))).into_any_element()
    }

    /// Grupo da Árvore: título e as linhas no tronco. Nasce fechado, também na cauda do turno, e só o clique abre: aberto
    /// pelo estado do turno, ele reabria sozinho depois de fechado.
    pub(super) fn render_tree_group(&mut self, row: &str, parts: &[Tool], cx: &mut Context<Self>) -> AnyElement {
        let events = &self.chat.events;
        let calls = parts.iter().filter(|t| events[t.call].kind != "thinking");
        let failed = calls.clone().filter(|t| t.result.is_some_and(|i| events[i].is_error == Some(true))).count();
        let running = calls.clone().any(|t| t.result.is_none() && self.running(t.call));
        // Texto fecha grupo no `build`: a primeira parte "roda" enquanto nenhuma mensagem veio depois e a sessão trabalha.
        let live = parts.last().is_some_and(|t| self.running(t.call));
        let open = self.expanded.contains(row);
        let toggle_key = row.to_owned();
        let mark = running.then(|| self.working_mark_slot(super::panes::Area::Conversation, format!("tree-{row}"), 12., theme::accent()));
        // Rodando, o título brilha fora da conversa guardada, como a marca.
        let shimmer = running.then(|| self.shimmer_slot(super::panes::Area::Conversation, format!("tree-title-{row}"),
            tree_header_title(tree_title(events, parts), failed)));
        let header = tree_header(self.disclosure(row, open), tree_title(events, parts), failed, mark, shimmer)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        // Aberto ou fechado por clique ou pelo fim do turno, o grupo dobra; o primeiro quadro (histórico) só marca.
        let fold = self.tree_folds.entry(row.to_owned()).or_insert((open, None));
        if fold.0 != open { *fold = (open, Some(Instant::now())); }
        let folding = fold.1.map(|at| motion::TOOL_FOLD.raw(at)).filter(|raw| *raw < 1. && !cx.reduce_motion());
        if folding.is_none() { fold.1 = None; }
        let lines: Vec<AnyElement> = if open || folding.is_some() {
            parts.iter().enumerate().map(|(n, &tool)| self.render_tree_part(tool, row, parts.get(n + 1).copied(), n > 0, live, cx)).collect()
        } else { Vec::new() };
        let group = div().flex().flex_col().child(header);
        match folding {
            Some(raw) => {
                self.tree_motion = true;
                let t = motion::TOOL_FOLD.ease(raw);
                let shown = if open { t } else { 1. - t };
                let tall = TREE_LINE * parts.len() as f32 + (TREE_PART_MAX - TREE_LINE);
                group.child(div().flex().flex_col().max_h(px(tall * shown)).overflow_hidden().children(lines)).into_any_element()
            }
            None => group.children(lines).into_any_element(),
        }
    }

    /// Uma linha do grupo da Árvore: raciocínio (inteiro ao abrir; fechado, as três primeiras linhas só enquanto chega)
    /// ou chamada (entrada e resultado). Parte que acabou de chegar cresce e sobe no lugar.
    fn render_tree_part(&mut self, tool: Tool, row: &str, next: Option<Tool>, after: bool, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let last = next.is_none();
        // O traço desta linha chegando e o da próxima, que puxa o tronco que sai daqui.
        let still = cx.reduce_motion();
        let drawing = |id: &str| self.part_arrived.get(id).map(|at| motion::TOOL_CONNECTOR.raw(*at)).filter(|raw| *raw < 1. && !still);
        let own = drawing(&self.chat.events[tool.call].id);
        let onward = next.and_then(|next| drawing(&self.chat.events[next.call].id)).map(|raw| motion::TOOL_CONNECTOR.ease(raw));
        let (incoming, branch) = own.map_or((1., 1.), |raw| motion::connector_parts(motion::TOOL_CONNECTOR.ease(raw), after));
        let draw = (incoming, branch, motion::connector_continuation(onward));
        let events = &self.chat.events;
        let event = &events[tool.call];
        let key = event.id.clone();
        let open = self.expanded.contains(&key);
        let toggle_key = key.clone();
        let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle(toggle_key.clone(), cx));
        let part = if event.kind == "thinking" {
            let text = event.text.clone().unwrap_or_default();
            let below = if open {
                let view = self.text_view(&format!("{key}:thought"), row, safe_markdown(&text), cx);
                Some(chat_text(&view, cx).text_color(theme::muted()).into_any_element())
            } else { (live && last).then(|| thought_preview(&text)) };
            tree_row_drawn(last, tree_thought_line(format!("tree-{key}"), cx).on_click(toggle), below, draw)
        } else {
            let failed = tool.result.is_some_and(|i| events[i].is_error == Some(true));
            // Estado não vai na linha: a falha pinta, o "rodando" é a marca do cabeçalho. Só a edição diz o tamanho.
            let ending = if failed { None } else { super::edits::totals(event) };
            let line = tree_call_line(format!("tree-{key}"), event, self.memory_updated(tool), ending, failed, cx).on_click(toggle);
            let body = open.then(|| self.tool_body(tool, row, cx).into_any_element());
            tree_row_drawn(last, line, body, draw)
        };
        if own.is_some() || onward.is_some() { self.tree_motion = true; }
        let entering = self.part_arrived.get(&key).map(|at| motion::TOOL_REVEAL.raw(*at)).filter(|raw| *raw < 1. && !cx.reduce_motion());
        match entering {
            Some(raw) => {
                self.tree_motion = true;
                let t = motion::TOOL_REVEAL.ease(raw);
                div().max_h(px(TREE_PART_MAX * t)).overflow_hidden().child(motion::fade_in(part, t)).into_any_element()
            }
            // O traço dura mais que a entrada: a chegada só sai quando ele também acabou.
            None => { if own.is_none() { self.part_arrived.remove(&key); } part.into_any_element() }
        }
    }

    /// Lista de tarefas do agente, no lugar das chamadas TaskCreate/TaskUpdate: anel de progresso, quanto falta
    /// e os passos. O passo em andamento mostra o que o agente diz que está fazendo.
    pub(super) fn render_tasks(&mut self, row: &str, tasks: &[Task], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.render_tasks_card(row, None, None, false, tasks, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tasks_card(&mut self, row: &str, title: Option<&str>, note: Option<(&str, bool)>, status_error: bool,
        tasks: &[Task], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let done = tasks.iter().filter(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped)).count();
        let left = tasks.len() - done;
        let count_label = if left == 0 { tr("tasks_all_done") } else { counted("tasks_left", left) };
        let minimized_key = format!("{row}#min");
        let minimized = self.expanded.contains(&minimized_key);
        let toggle_min = minimized_key.clone();
        let ring_color = if status_error || tasks.iter().any(|t| t.status == TaskStatus::Failed) { theme::warning() }
            else if left == 0 { theme::success() } else { theme::accent() };
        let heading = match title {
            Some(title) => div().flex_1().min_w_0().flex().items_center().gap(px(8.))
                .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title.to_owned()))
                .child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).child(format!("· {count_label}")))
                .when_some(note, |el, (note, alert)| el.child(div().min_w_0().truncate().text_size(px(12.5))
                    .text_color(if alert { theme::warning() } else { theme::muted() }).child(format!("· {note}"))))
                .into_any_element(),
            None => div().flex_1().min_w_0().flex().items_center().gap(px(8.))
                .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(count_label))
                .when_some(note, |el, (note, alert)| el.child(div().min_w_0().truncate().text_size(px(12.5))
                    .text_color(if alert { theme::warning() } else { theme::muted() }).child(format!("· {note}"))))
                .into_any_element(),
        };
        let header = div().flex().items_center().gap(px(10.))
            .child(steps_progress_ring(format!("{row}-ring"), 16., ring_color, done, tasks.len()))
            .child(heading)
            .child(Button::new(SharedString::from(format!("{row}-minimize"))).ghost().xsmall()
                .icon(chrome::small_icon(if minimized { IconName::ChevronDown } else { IconName::Minus }, 14., theme::muted()))
                .tooltip(tr(if minimized { "tasks_expand" } else { "tasks_minimize" }))
                .accessibility_label(tr(if minimized { "tasks_expand" } else { "tasks_minimize" }))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_min.clone(), cx))));
        let body = (!minimized && !tasks.is_empty()).then(|| self.render_task_steps_grid(row, tasks, window, cx));
        // Ocupa toda a largura da coluna da conversa como uma mensagem normal, dividindo os passos em colunas.
        div().w_full().my(px(6.)).flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(12.))
            .border_1().border_color(theme::border()).bg(theme::boxed())
            .child(header)
            .children(body)
            .into_any_element()
    }

    /// Grid responsivo de passos de uma lista de tarefas, reutilizado no cartão da conversa e na gaveta do rodapé.
    pub(super) fn render_task_steps_grid(&mut self, row: &str, tasks: &[Task], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let steps: Vec<AnyElement> = tasks.iter().map(|task| {
            // Identidade pela chave da tarefa, nunca pela posição: uma tarefa que sai não passa o estado aberto para a vizinha.
            // Prefixo `step:` evita colisão com `{row}#min` caso um mod use `"id": "min"`.
            let key = format!("{row}#step:{}", task.key);
            let open = self.expanded.contains(&key);
            let glyph = task_glyph(format!("{key}-spin"), task.status, 14.);
            let active = task.status == TaskStatus::InProgress;
            let subject = if task.subject.is_empty() { tr("tasks_untitled") } else { task.subject.clone() };
            let shown = if active && !task.active_form.is_empty() { task.active_form.clone() } else { subject.clone() };
            let has_description = !task.description.is_empty();
            let state = task_state_label(task.status);
            let toggle = key.clone();
            div().flex().flex_col()
                .child(Button::new(SharedString::from(format!("{row}-step-{}", task.key)))
                    .custom(ButtonCustomVariant::new(cx).color(if active { theme::accent_dim() } else { transparent_black() })
                        .foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                    .w_full().h(px(28.)).px(px(6.)).rounded(px(6.)).when(active, |el| el.bg(theme::accent_dim()))
                    .accessibility_label(format!("{subject}: {state}"))
                    .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.))
                        .child(glyph)
                        .child(div().flex_1().min_w_0().truncate()
                            .text_color(task_title_color(task.status))
                            .when(task.status == TaskStatus::Skipped, |el| el.line_through())
                            .child(shown)))
                    .when(has_description, |el| el.on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle.clone(), cx)))))
                .when(open && has_description, |el| el.child(div().pl(px(28.)).pr(px(6.)).pb(px(4.)).text_size(px(12.5))
                    .text_color(theme::muted()).whitespace_normal().child(task.description.clone())))
                .into_any_element()
        }).collect();
        let cols = task_columns(self.task_list_width(window), steps.len());
        task_grid(steps, cols)
    }

    /// Resposta com tabela numérica: o texto em trechos e, em cada tabela, o botão Gráfico/Tabela e, com o
    /// gráfico aberto e mais de uma coluna numérica, a escolha da coluna.
    pub(super) fn render_charted(&mut self, id: &str, markdown: &str, tables: &[Table], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lines: Vec<&str> = markdown.lines().collect();
        // Começo de cada linha na fonte: a citação de um trecho volta à posição dele na resposta inteira.
        let starts: Vec<usize> = std::iter::once(0).chain(markdown.match_indices('\n').map(|(at, _)| at + 1)).collect();
        // O pedaço é recortado da fonte, não remontado das linhas: com CRLF, `lines()` tira o `\r` e o pedaço deixaria
        // de ser um trecho da fonte (a citação não acharia onde ele começa).
        let piece = |from: usize, to: usize| line_piece(markdown, &starts, from, to).to_owned();
        let mut out = Vec::new();
        let mut cursor = 0;
        let decimal = tr("decimal").chars().next().unwrap_or(',');
        let text = |this: &mut Hangar, key: String, first: usize, source: String, out: &mut Vec<AnyElement>, cx: &mut Context<Hangar>| {
            if source.trim().is_empty() { return; }
            let extensions = this.answer_extensions(&key, cx);
            let view = this.text_view_with_extensions(&key, id, source, extensions.clone(), cx);
            if let Some(rich) = this.rich.get_mut(&key) { rich.offset = starts.get(first).copied(); }
            out.push(chat_text_runnable(&view, cx, Some(cx.weak_entity()), &key)
                .markdown_extensions(extensions).into_any_element());
        };
        for (n, table) in tables.iter().enumerate() {
            text(self, format!("{id}#s{n}"), cursor, piece(cursor, table.start), &mut out, cx);
            cursor = table.end;
            let key = format!("{id}#t{n}");
            let chart = self.expanded.contains(&key);
            let column = self.table_column.get(&key).copied().unwrap_or(0).min(table.columns.len() - 1);
            let toggle = key.clone();
            let toolbar = div().flex().flex_wrap().items_center().gap(px(6.))
                .child(Button::new(SharedString::from(format!("{key}-toggle"))).outline().xsmall()
                    .icon(chrome::small_icon(if chart { IconName::Table } else { IconName::ChartColumn }, 13., theme::muted()))
                    .label(tr(if chart { "table_show_table" } else { "table_show_chart" }))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle.clone(), cx))))
                .when(chart && table.columns.len() > 1, |el| el.children(table.columns.iter().enumerate().map(|(c, col)| {
                    let key = key.clone();
                    let on = c == column;
                    Button::new(SharedString::from(format!("{key}-col-{c}")))
                        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                            .foreground(if on { theme::accent_text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
                        .xsmall().rounded(px(6.)).selected(on).label(col.title.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.table_column.insert(key.clone(), c);
                            this.toggle_redraw(&key, cx);
                        }))
                })));
            out.push(toolbar.into_any_element());
            if chart {
                let values = &table.columns[column].values;
                // A banda do gráfico é chave: rótulo repetido ganha o número da linha para não fundir barras.
                let mut seen = HashSet::new();
                let data: Vec<(String, f64)> = table.labels.iter().zip(values).enumerate()
                    .map(|(r, (label, &v))| (if seen.insert(label.clone()) { label.clone() } else { format!("{label} ({})", r + 1) }, v)).collect();
                let accent = theme::accent();
                let percent = table.columns[column].percent;
                // Sem `id`: a dica de passar o mouse do kit escreve o valor cru (46900000, 35 sem "%"); o valor com
                // a unidade da coluna fica no rótulo de cada barra.
                out.push(div().h(px(200.)).w_full().px(px(12.)).pt(px(14.)).pb(px(8.)).rounded(px(10.)).border_1().border_color(theme::border())
                    .child(BarChart::new(data)
                        .band(|d: &(String, f64)| d.0.clone()).value(|d: &(String, f64)| d.1)
                        .label(move |d: &(String, f64)| tables::short(d.1, decimal, percent))
                        .fill(move |_, _, _, _| accent).corner_radii(Corners::all(px(4.))))
                    .into_any_element());
            } else {
                text(self, key.clone(), table.start, piece(table.start, table.end), &mut out, cx);
            }
        }
        text(self, format!("{id}#tail"), cursor.min(lines.len()), piece(cursor.min(lines.len()), lines.len()), &mut out, cx);
        out
    }

    /// Uma linha por pergunta com opções em letras, presa ao fim da resposta; nada quando ela não tem perguntas.
    pub(super) fn render_lettered(&mut self, id: &str, text: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let questions = crate::lettered_questions::parse(text);
        if questions.is_empty() { return None; }
        let picks = picks_for(&self.lettered_picks, self.selected_key(), id);
        let send = self.lettered_send(id, &questions.iter().map(|q| q.number).collect::<Vec<_>>(), &picks, cx);
        let lines = questions.into_iter().map(|question| {
            let number = question.number;
            lettered_line(number, question.letters.into_iter().map(|letter| {
                let message = id.to_owned();
                lettered_button(id, number, letter, crate::lettered_questions::is_picked(&picks, number, letter), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_letter(message.clone(), number, letter, window, cx)))
            }))
        });
        Some(div().flex().flex_col().gap(px(4.)).children(lines).children(send).into_any_element())
    }

    /// Só a resposta atual recebe controles.
    pub(super) fn render_lettered_inline(&mut self, id: &str, markdown: &str, can_reply: bool, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let mut local = crate::lettered_questions::InlineCache::default();
        let cache = match self.prepared.get_mut(id) {
            Some(Prepared::Message { letters, .. }) => letters,
            _ => &mut local,
        };
        let (groups, changed) = cache.groups(markdown, can_reply);
        let groups = groups?;
        let picks = picks_for(&self.lettered_picks, self.selected_key(), id);
        let mut numbers = Vec::new();
        let mut out = Vec::new();
        let prefix = format!("{id}#q");
        let first_tick = self.render_tick;
        let mut n = 0;
        let mut text = |range: std::ops::Range<usize>, cx: &mut Context<Self>| {
            let key = format!("{prefix}{n}");
            n += 1;
            let offset = range.start;
            let source = markdown[range].trim_end().to_owned();
            let extensions = self.answer_extensions(&key, cx);
            let view = self.text_view_with_extensions(&key, id, source, extensions.clone(), cx);
            // Mesmo texto em duas opções: a citação precisa do deslocamento exato de cada uma.
            if let Some(rich) = self.rich.get_mut(&key) { rich.offset = Some(offset); }
            chat_text_runnable(&view, cx, Some(cx.weak_entity()), &key).markdown_extensions(extensions)
        };
        for group in groups.iter() {
            if !markdown[group.markdown.clone()].trim().is_empty() {
                out.push(text(group.markdown.clone(), cx).into_any_element());
            }
            if let Some(layout) = &group.layout {
                let style = theme::conversation_markdown(cx);
                out.push(lettered_prompt(layout, style, |range| text(range, cx)).into_any_element());
            }
            if let Some(question) = &group.answer {
                let number = question.number;
                numbers.push(number);
                // Logo abaixo da pergunta o número já está à vista: a linha leva só as letras.
                out.push(lettered_line(None, question.letters.iter().map(|&letter| {
                    let message = id.to_owned();
                    lettered_button(id, number, letter, crate::lettered_questions::is_picked(&picks, number, letter), cx)
                        .on_click(cx.listener(move |this, _, window, cx| this.pick_letter(message.clone(), number, letter, window, cx)))
                })).into_any_element());
            }
        }
        // Ao trocar de turno, a citação não pode encontrar a vista anterior.
        if changed {
            self.rich.retain(|key, rich| rich.row != id || rich.touched > first_tick || (key != id && !key.starts_with(&prefix)));
        }
        if can_reply { out.extend(self.lettered_send(id, &numbers, &picks, cx)); }
        Some(out)
    }

    /// "Enviar respostas" no fim da resposta, só com todas as perguntas marcadas e texto no composer: manda o que está
    /// nele pelo mesmo Enviar dele.
    /// Sem prévia do rascunho: o composer logo abaixo já mostra o que sai, e a linha não muda de altura ao digitar.
    fn lettered_send(&mut self, id: &str, numbers: &[Option<u8>], picks: &crate::lettered_questions::LetteredPicks, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !crate::lettered_questions::all_picked(numbers, picks) { return None; }
        // Rascunho apagado: o botão mandaria nada.
        self.lettered_send_empty = self.composer.read(cx).value().trim().is_empty();
        if self.lettered_send_empty { return None; }
        let button = Button::new(SharedString::from(format!("lettered-send-{id}"))).primary().small().label(tr("lettered_send"))
            .on_click(cx.listener(|this, _, window, cx| this.submit(false, false, window, cx)));
        Some(div().flex().items_center().pt(px(2.)).child(button).into_any_element())
    }

    /// Marca ou desmarca a letra e leva a resposta ao composer: no lugar da que a pergunta já tinha, senão no fim do texto.
    fn pick_letter(&mut self, message: String, number: Option<u8>, letter: char, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return; };
        let draft = self.composer.read(cx).value().to_string();
        for step in self.lettered_picks.entry(key).or_default().pick(&message, number, letter, &draft) {
            self.set_composer_at_end(step, window, cx);
            self.follow_dictation(cx);
        }
        // O `set_value` não emite `Change`: quem depende do rascunho é avisado aqui.
        self.composer_event(&InputEvent::Change, window, cx);
        self.toggle_redraw(&format!("{message}#lettered"), cx);
    }

    /// Mudança dentro de uma linha que não abre nem fecha nada (a coluna do gráfico): só remede e redesenha.
    fn toggle_redraw(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(row) = self.row_ids.iter().position(|id| key.strip_prefix(id.as_str()).is_some_and(|rest| rest.starts_with('#'))) {
            self.list_state.remeasure_items(row..row + 1);
        }
        cx.notify();
    }
}

fn picks_for(sessions: &HashMap<SessionKey, crate::lettered_questions::Picks>, selected: Option<SessionKey>, message: &str)
    -> crate::lettered_questions::LetteredPicks {
    selected.and_then(|key| sessions.get(&key)).filter(|p| p.message == message)
        .map(|p| p.picks.clone()).unwrap_or_default()
}

fn lettered_prompt(layout: &hangar_api::lettered::Presentation, style: gpui_kit::base::TextViewStyle,
    mut text: impl FnMut(std::ops::Range<usize>) -> gpui_kit::base::TextView) -> Div {
    let appearance = appearance::get();
    let scale = appearance.text_size as f32 / 100.;
    // As alternativas são texto da resposta, no tamanho e na entrelinha dela; o enunciado é o título, um pouco maior.
    let (size, line) = scaled_metrics(false);
    let prompt = text(layout.prompt.clone()).font_weight(FontWeight::SEMIBOLD).text_size(px(1.21 * size))
        .line_height(relative(1.4 * appearance.line_height as f32 / 100.))
        .style(style.clone().with_list_marker_width(Some(px(26. * scale)))
            .with_list_style(StyleRefinement::default().text_color(theme::text()).font_weight(FontWeight::MEDIUM).pr(px(7. * scale))));
    let options = layout.options.iter().map(|option| {
        let (ink, fill) = if option.recommendation.is_some() { (theme::accent_text(), theme::accent_dim()) }
            else { (theme::muted(), theme::boxed()) };
        let letter = div().flex().items_center().justify_center().flex_shrink_0().rounded(px(6.)).bg(fill)
            .w(px(24. * scale)).min_h(px(24. * scale))
            .child(text(option.letter.clone()).style(style.clone().with_foreground(ink)).font_weight(FontWeight::SEMIBOLD).text_size(px(13. * scale)));
        let title = text(option.title.clone()).font_weight(FontWeight::SEMIBOLD).min_w_0().max_w_full();
        let tag = option.recommendation.clone().map(|range| {
            div().rounded(px(5.)).bg(fill).px(px(7. * scale)).py(px(2. * scale))
                .child(text(range).style(style.clone().with_foreground(ink)).font_weight(FontWeight::MEDIUM).text_size(px(12. * scale)))
        });
        let explanation = (!option.explanation.is_empty()).then(|| {
            div().relative().pl(px(9. * scale)).min_w_0().max_w_full()
                .child(div().absolute().left_0().top(px(size * line / 2. - 1.5 * scale)).size(px(3. * scale)).rounded_full().bg(theme::faint()))
                .child(text(option.explanation.clone()).style(style.clone().with_foreground(theme::muted())))
        });
        div().flex().items_start().gap(px(12. * scale)).child(letter)
            .child(div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_x(px(7. * scale))
                .text_size(px(size)).line_height(relative(line))
                .child(title).children(tag).children(explanation))
    });
    div().flex().flex_col().gap(px(14. * scale)).child(prompt)
        .child(div().flex().flex_col().gap(px(11. * scale)).children(options))
}

fn prominent_letters() -> bool { appearance::get().answer_buttons == appearance::AnswerButtons::Prominent }

/// Uma linha de letras: o número da pergunta e os botões dela, e no Destacado o "Responder:" antes deles. A conversa e
/// a miniatura das novidades desenham a mesma.
pub(crate) fn lettered_line(number: Option<u8>, buttons: impl IntoIterator<Item = Button>) -> Div {
    div().flex().flex_wrap().items_center().gap(px(6.))
        .when_some(number, |el, n| el.child(div().min_w(px(18.)).text_sm().text_color(theme::muted()).child(format!("{n}."))))
        .when(prominent_letters(), |el| el.child(div().text_sm().text_color(theme::muted()).child(tr("lettered_reply"))))
        .children(buttons)
}

struct LetterColors {
    fill: Hsla,
    ink: Hsla,
    hover: Hsla,
    border: Hsla,
    pressed: (Hsla, Hsla),
}

fn letter_colors(prominent: bool, on: bool) -> LetterColors {
    let (fill, ink, hover, border) = if on {
        let accent = theme::accent();
        (accent, theme::letter_ink(accent), accent, theme::accent_focus())
    } else if prominent {
        (theme::accent_dim(), theme::accent_text(), theme::selected_row(), theme::accent_focus())
    } else {
        (theme::boxed(), theme::text(), theme::hover(), theme::border_strong())
    };
    let press = theme::accent_press();
    LetterColors { fill, ink, hover, border, pressed: (press, theme::letter_ink(press)) }
}

/// O botão de uma letra, sem o clique: `on` é a escolhida.
pub(crate) fn lettered_button(message: &str, number: Option<u8>, letter: char, on: bool, cx: &App) -> Button {
    let choice = format!("{}{letter}", number.map(|n| n.to_string()).unwrap_or_default());
    let id = SharedString::from(format!("lettered-{message}-{choice}"));
    let label = tr("lettered_answer").replace("{choice}", &choice);
    let prominent = prominent_letters();
    let colors = letter_colors(prominent, on);
    // O kit dilui a cor em repouso e usa a cor ativa na seleção.
    let button = Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(colors.fill).foreground(colors.ink).hover(colors.hover).active(colors.fill))
        .bg(colors.fill).border_color(colors.border)
        .active(|style| style.bg(colors.pressed.0).text_color(colors.pressed.1))
        .small().border_1().selected(on).label(letter.to_string()).accessibility_label(label);
    if prominent {
        button.h(px(30.)).min_w(px(36.)).rounded(px(8.)).font_weight(FontWeight::SEMIBOLD)
    } else {
        button.min_w(px(32.)).rounded(px(6.))
    }
}

/// As linhas `from..to` recortadas da fonte, sem o terminador da última (`\n` ou `\r\n`). `starts` é o começo de
/// cada linha na fonte.
fn line_piece<'a>(markdown: &'a str, starts: &[usize], from: usize, to: usize) -> &'a str {
    let start = starts.get(from).copied().unwrap_or(markdown.len()).min(markdown.len());
    // Linha 0 até a linha 0 é vazio: sem o `saturating_sub`, o `at - 1` estouraria.
    let end = starts.get(to).map_or(markdown.len(), |&at| at.saturating_sub(1)).max(start).min(markdown.len());
    let slice = &markdown[start..end];
    slice.strip_suffix('\r').unwrap_or(slice)
}

/// Anel de progresso da lista de passos: em 0% desenha o contorno em contraste legível (a trilha padrão de 20% some no escuro).
pub(crate) fn steps_progress_ring(id: impl Into<SharedString>, size: f32, color: Hsla, done: usize, total: usize) -> AnyElement {
    let id: SharedString = id.into();
    if done == 0 && !theme::before_themes() {
        // O contorno leva o mesmo papel e rótulo do anel, para o leitor de tela continuar dizendo "0/N".
        return div().id(id).role(Role::ProgressIndicator).aria_label(format!("{done}/{total}"))
            .flex_shrink_0().size(px(size)).rounded_full().border_2().border_color(color.opacity(0.68)).into_any_element();
    }
    ProgressCircle::new(id).size(px(size)).color(color)
        .value(100. * done as f32 / total.max(1) as f32)
        .accessibility_label(format!("{done}/{total}"))
        .into_any_element()
}

/// Ícone do passo pelo estado; o em andamento gira, parado quando o sistema pede movimento reduzido.
pub(crate) fn task_glyph(spin_id: String, status: TaskStatus, size: f32) -> AnyElement {
    match status {
        TaskStatus::Pending => chrome::small_icon(IconName::CircleDashed, size, theme::faint()).into_any_element(),
        TaskStatus::InProgress => chrome::Spinner::new(SharedString::from(spin_id), IconName::LoaderCircle, px(size), theme::accent()).into_any_element(),
        TaskStatus::Completed => chrome::small_icon(IconName::CircleCheck, size, theme::success()).into_any_element(),
        TaskStatus::Skipped => chrome::small_icon(IconName::Minus, size, theme::faint()).into_any_element(),
        TaskStatus::Failed => chrome::small_icon(IconName::CircleX, size, theme::warning()).into_any_element(),
    }
}

pub(crate) fn task_title_color(status: TaskStatus) -> Hsla {
    match status {
        TaskStatus::Completed | TaskStatus::Skipped => theme::muted(),
        TaskStatus::InProgress => theme::accent_text(),
        TaskStatus::Failed => theme::warning(),
        TaskStatus::Pending => theme::text(),
    }
}

/// O estado do passo como o leitor de tela o diz.
pub(crate) fn task_state_label(status: TaskStatus) -> String {
    tr(match status {
        TaskStatus::Pending => "tasks_pending",
        TaskStatus::InProgress => "tasks_in_progress",
        TaskStatus::Completed => "tasks_completed",
        TaskStatus::Skipped => "tasks_skipped",
        TaskStatus::Failed => "tasks_failed",
    })
}

/// Os passos em `cols` colunas; a última linha completa com células vazias para as colunas não esticarem.
pub(crate) fn task_grid(cells: Vec<AnyElement>, cols: usize) -> AnyElement {
    let column = div().w_full().flex().flex_col().gap(px(2.));
    if cols <= 1 {
        column.children(cells).into_any_element()
    } else {
        let mut iter = cells.into_iter();
        let mut lines = Vec::new();
        loop {
            let chunk: Vec<AnyElement> = iter.by_ref().take(cols).collect();
            if chunk.is_empty() { break; }
            let pad = cols - chunk.len();
            lines.push(div().w_full().flex().items_start().gap(px(8.))
                .children(chunk.into_iter().map(|cell| div().flex_1().min_w_0().child(cell)))
                .children((0..pad).map(|_| div().flex_1().min_w_0())));
        }
        column.children(lines).into_any_element()
    }
}

/// Quantas colunas de passos cabem na largura útil da conversa sem espremer os títulos.
pub(crate) fn task_columns(available_width: f32, count: usize) -> usize {
    if count <= 1 || available_width < 560. { 1 }
    else if count == 2 || available_width < 880. { 2 }
    else { 3 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lettered_buttons_follow_the_current_palette_and_preference() {
        use crate::appearance::{AnswerButtons, Appearance, with_test_appearance};
        use crate::theme;
        use hangar_themes::color::contrast;
        let rgb = |color: super::Hsla| u32::from(color.to_rgb()) >> 8;
        for palette in hangar_themes::builtin::all() {
            let mut appearance = crate::themes::applied(palette, Appearance::default());
            for (preference, prominent) in [(AnswerButtons::Subtle, false), (AnswerButtons::Prominent, true)] {
                appearance.answer_buttons = preference;
                with_test_appearance(appearance, || {
                    assert_eq!(super::prominent_letters(), prominent);
                    let idle = super::letter_colors(prominent, false);
                    let expected = if prominent { (theme::accent_dim(), theme::accent_text()) } else { (theme::boxed(), theme::text()) };
                    assert_eq!((idle.fill, idle.ink), expected, "{}", palette.id);
                    let picked = super::letter_colors(prominent, true);
                    assert_eq!(picked.fill, theme::accent(), "{}", palette.id);
                    for (fill, ink) in [(picked.fill, picked.ink), picked.pressed] {
                        assert!(contrast(rgb(ink), rgb(fill)) >= 4.5, "{}", palette.id);
                    }
                });
            }
        }
    }

    #[test]
    fn lettered_buttons_keep_contrast_with_a_custom_accent_matching_the_background() {
        use crate::appearance::{Appearance, Hex, Swatch, ThemeMode, with_test_appearance};
        use crate::theme;
        use hangar_themes::color::contrast;
        let rgb = |color: super::Hsla| u32::from(color.to_rgb()) >> 8;
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for accent in [0x111114, 0xfdfcfc, 0x777777, 0xffff00] {
                let mut appearance = Appearance { theme: mode, ..Appearance::default() };
                appearance.colors_mut(mode == ThemeMode::Dark).accent = Swatch::Custom(Hex(accent));
                with_test_appearance(appearance, || {
                    for prominent in [false, true] {
                        for on in [false, true] {
                            let colors = super::letter_colors(prominent, on);
                            if on {
                                assert_eq!((colors.fill, colors.ink), (theme::accent(), theme::on_accent()));
                            } else if prominent {
                                assert_eq!((colors.fill, colors.ink), (theme::accent_dim(), theme::accent_text()));
                            }
                            for (fill, ink) in [(colors.fill, colors.ink), (colors.hover, colors.ink), colors.pressed] {
                                assert!(contrast(rgb(ink), rgb(fill)) >= 4.5, "{accent:06x} prominent={prominent} on={on}");
                            }
                        }
                    }
                });
            }
        }
    }

    #[test]
    fn lettered_choices_are_scoped_to_the_selected_session_and_message() {
        use crate::lettered_questions::{Picks, compose};
        let session = |file: &str| super::SessionKey { server: "s".into(), name: "map".into(), jsonl: file.into() };
        let mut selected = Picks::default();
        selected.pick("q", None, 'A', "Sim.");
        selected.pick("q", None, 'C', "Sim. A");
        let sessions = super::HashMap::from([(session("first"), selected)]);
        assert!(super::picks_for(&sessions, Some(session("second")), "q").is_empty());
        assert!(super::picks_for(&sessions, Some(session("first")), "next").is_empty());
        assert_eq!(compose(&super::picks_for(&sessions, Some(session("first")), "q")), "AC");
    }

    #[test]
    fn lettered_quotes_locate_the_second_occurrence_after_markup_and_copy_keeps_the_original() {
        use crate::api::dto::{ChatEvent, ChatEventExt};
        use crate::{context_refs, lettered_questions};
        let text = "Região <antiga>.\r\n\r\n1. Onde?\r\n- **A) Ler `área`** (Recomendado) — [Mapa](https://example.org)\r\n- **B) Ler `área`**";
        let event = ChatEvent { kind: "assistant_msg".into(), text: Some(text.into()), ..Default::default() };
        let super::Prepared::Message { markdown, map, .. } = super::prepare_message(&event, &Default::default()) else { panic!() };
        assert!(markdown.contains("&lt;antiga>"));
        let groups = lettered_questions::inline_groups(&markdown, false).unwrap();
        let options = &groups[0].layout.as_ref().unwrap().options;
        assert_eq!(&markdown[options[0].explanation.clone()], "[Mapa](https://example.org)");
        let title = options[1].title.clone();
        let start = title.start + "Ler `".len();
        let quote = context_refs::quote_from("m", text, map.to_source(start..start + "área".len())).unwrap();
        assert_eq!(quote.text, "`área`");
        assert_eq!(context_refs::locate(text, &quote).unwrap().start, text.rfind("`área`").unwrap());
        assert_eq!(event.body(), text);
    }

    #[test]
    fn task_columns_scales_with_width_and_step_count() {
        assert_eq!(super::task_columns(360., 9), 1);
        assert_eq!(super::task_columns(559., 9), 1);
        assert_eq!(super::task_columns(560., 1), 1);
        assert_eq!(super::task_columns(560., 2), 2);
        assert_eq!(super::task_columns(720., 9), 2);
        assert_eq!(super::task_columns(880., 2), 2);
        assert_eq!(super::task_columns(880., 9), 3);
        assert_eq!(super::task_columns(1200., 9), 3);
    }

    #[test]
    fn line_piece_drops_the_line_terminator() {
        for md in ["a\nb\nc\n", "a\r\nb\r\nc\r\n"] {
            let starts: Vec<usize> = std::iter::once(0).chain(md.match_indices('\n').map(|(at, _)| at + 1)).collect();
            assert_eq!(super::line_piece(md, &starts, 0, 0), "");
            assert_eq!(super::line_piece(md, &starts, 0, 2), if md.contains('\r') { "a\r\nb" } else { "a\nb" });
            assert_eq!(super::line_piece(md, &starts, 2, 3), "c");
            assert_eq!(super::line_piece(md, &starts, 1, 9), &md[starts[1]..]);
        }
    }
}
