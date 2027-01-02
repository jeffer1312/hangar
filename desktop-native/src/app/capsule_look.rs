//! Agrupamento plano de turno: reúne pensamentos e chamadas intercaladas de um turno numa linha limpa sem borda,
//! com cérebro animado apenas ao vivo e rolagem limitada quando aberto.
use super::*;
use crate::conversation::Family;
use std::collections::HashSet;

/// Estado persistido de um container rolável da cápsula (bloco de raciocínio).
pub(super) struct CapsuleScroll {
    pub handle: ScrollHandle,
    pub sig: u64,
    pub row: String,
    /// `true` apenas se este container foi montado na última renderização da `row`; handles de abas trocadas ou
    /// blocos recolhidos ficam inativos para não roubar a roda do mouse.
    pub active: bool,
}

/// Decide se o container rolável está perto o suficiente do fim para acompanhar novo conteúdo automaticamente.
pub(super) fn should_follow_bottom(max_y: f32, offset_y: f32) -> bool {
    max_y <= 1. || max_y + offset_y <= 48.
}

use super::nested_scroll::stop_wheel_when_scrollable;

/// Quantos passos mais recentes ficam visíveis por padrão na lista da cápsula (sem barra de rolagem interna);
/// o restante expande e recolhe no clique.
const RECENT_RUNS: usize = 5;
/// Teto aproximado de 10 linhas para um bloco de raciocínio aberto em 100% (escala com `text_size`).
pub(super) const THOUGHT_MAX_H: f32 = 216.;
/// Tetos fixos de antes dos temas: o pensamento aberto e o ao vivo na timeline mista.
pub(super) const BEFORE_THEMES_THOUGHT_MAX_H: f32 = 384.;
const BEFORE_THEMES_LIVE_THOUGHT_MAX_H: f32 = 240.;
/// Caracteres do fim do pensamento ao vivo na prévia recolhida: cabem nas quatro linhas da coluna.
const LIVE_PREVIEW_CHARS: usize = 320;

/// Tamanho do texto do raciocínio: acompanha a preferência de texto da conversa; antes dos temas, `fixed`.
fn thought_text_size(fixed: f32) -> Pixels {
    if theme::before_themes() { return px(fixed); }
    px((12.5 * appearance::get().text_size as f32 / 100.).clamp(10., 20.))
}

/// Recuo à direita para a barra de rolagem por cima do texto; antes dos temas o texto ia até a borda.
fn scroll_gutter() -> Pixels { px(if theme::before_themes() { 0. } else { 10. }) }

/// Altura máxima de 10 linhas do bloco de raciocínio, escalada junto com `text_size` e `line_height`; antes dos
/// temas, `fixed`.
fn thought_max_height(fixed: f32) -> f32 {
    if theme::before_themes() { return fixed; }
    let a = appearance::get();
    let line = (12.5 * a.text_size as f32 / 100.).clamp(10., 20.) * 1.6 * (a.line_height as f32 / 100.);
    (line * 10. + 16.).clamp(160., 360.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CapsuleFilter {
    All,
    Actions,
    Thoughts,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct CapsuleSummary {
    pub thoughts: usize,
    pub actions: usize,
    pub reads: usize,
    pub searches: usize,
    pub edits: usize,
    pub commands: usize,
    pub others: usize,
    /// Subagentes chamados; só o estilo Etapas os põe no grupo.
    pub agents: usize,
    pub failed: usize,
    /// `memory_save` que gravou: o resumo fechado conta à parte, na cor de destaque.
    pub memories: usize,
    pub duration: Option<Duration>,
    pub first_ts: Option<f64>,
}

/// `ToolSearch` confirmado com sucesso fica fora do resumo e da lista; pendente ou com falha permanece visível.
pub(super) fn is_hidden_tool(
    events: &[ChatEvent],
    tool: Tool,
    failed_call: impl Fn(usize) -> bool,
) -> bool {
    let ev = &events[tool.call];
    if ev.tool_name.as_deref() != Some("ToolSearch") { return false; }
    tool.result.is_some_and(|r| events[r].is_error != Some(true)) && !failed_call(tool.call)
}

/// Caminho bruto de leitura para deduplicar sem a normalização de espaços de `summarize_input`.
fn raw_read_path(ev: &ChatEvent) -> Option<&str> {
    let map = ev.tool_input.as_ref()?;
    ["file_path", "path", "filepath", "notebook_path"]
        .into_iter()
        .filter_map(|key| map.get(key).and_then(serde_json::Value::as_str))
        .find(|value| !value.is_empty())
}

/// Conta pensamentos, famílias de ações, falhas e duração total de um turno agrupado.
pub(super) fn summarize_capsule(
    events: &[ChatEvent],
    parts: &[Tool],
    failed_call: impl Fn(usize) -> bool,
    saved_memory: impl Fn(Tool) -> bool,
) -> CapsuleSummary {
    let (mut thoughts, mut actions, mut searches, mut edits, mut commands, mut others, mut failed) = (0, 0, 0, 0, 0, 0, 0);
    let (mut memories, mut agents) = (0, 0);
    let mut read_files: HashSet<&str> = HashSet::new();
    let mut pathless_reads = 0usize;
    let mut first_ts: Option<f64> = None;
    let mut last_ts: Option<f64> = None;
    let mut track_ts = |ts: Option<f64>| {
        if let Some(ts) = ts.filter(|t| t.is_finite() && *t > 0.) {
            first_ts = Some(first_ts.map_or(ts, |cur| cur.min(ts)));
            last_ts = Some(last_ts.map_or(ts, |cur| cur.max(ts)));
        }
    };

    for &tool in parts {
        let ev = &events[tool.call];
        track_ts(ev.ts);
        if let Some(res) = tool.result { track_ts(events[res].ts); }
        if ev.kind == "thinking" {
            if ev.text.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                thoughts += 1;
            }
            continue;
        }
        if is_hidden_tool(events, tool, &failed_call) { continue; }
        actions += 1;
        let is_err = tool.result.is_some_and(|r| events[r].is_error == Some(true)) || failed_call(tool.call);
        if is_err { failed += 1; }
        if !is_err && saved_memory(tool) { memories += 1; }
        match conversation::family(ev.tool_name.as_deref()) {
            Family::Read => match raw_read_path(ev) {
                Some(path) => { read_files.insert(path); }
                None => pathless_reads += 1,
            },
            Family::Search => searches += 1,
            Family::Edit | Family::Create => edits += 1,
            Family::Run => commands += 1,
            Family::Other if conversation::is_agent_call(ev.tool_name.as_deref()) => agents += 1,
            Family::Other => others += 1,
        }
    }

    let idle = idle_between_turns(events, parts);
    let reads = read_files.len() + pathless_reads;
    let duration = first_ts.zip(last_ts).and_then(|(a, b)| {
        let secs = (b - a - idle).round();
        (secs >= 1.).then(|| Duration::from_secs(secs as u64))
    });
    CapsuleSummary { thoughts, actions, reads, searches, edits, commands, others, agents, failed, memories, duration, first_ts }
}

/// O que o grupo já fez, para a linha ao vivo: a chamada em curso já aparece nela como a ação de agora.
pub(super) fn done_so_far(events: &[ChatEvent], parts: &[Tool], failed_call: impl Fn(usize) -> bool, saved_memory: impl Fn(Tool) -> bool) -> Vec<String> {
    let answered: Vec<Tool> = parts.iter().copied().filter(|tool| tool.result.is_some()).collect();
    let summary = summarize_capsule(events, &answered, failed_call, saved_memory);
    capsule_meta_items(&summary).into_iter().chain(capsule_memory_item(&summary)).collect()
}

/// O tempo entre a resposta de um turno e a mensagem que abriu o seguinte, dentro do grupo.
fn idle_between_turns(events: &[ChatEvent], parts: &[Tool]) -> f64 {
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else { return 0. };
    let (mut replied, mut asked) = (None, false);
    let mut idle = 0.;
    for event in &events[first.call..=last.call.max(first.call)] {
        // Recado de outra sessão vem sem horário: vale o do primeiro evento depois dele.
        asked |= event.kind == "user_msg";
        if asked && let Some(to) = event.ts {
            if let Some(from) = replied.take() { idle += f64::max(to - from, 0.); }
            asked = false;
        }
        match event.kind.as_str() {
            "assistant_msg" => replied = event.ts.or(replied),
            "tool_use" | "thinking" => (replied, asked) = (None, false),
            _ => {}
        }
    }
    idle
}

/// Rótulos curtos das ações na linha de cabeçalho ("3 arquivos", "2 buscas", "4 comandos").
pub(super) fn capsule_meta_items(s: &CapsuleSummary) -> Vec<String> {
    let mut out = Vec::new();
    if s.reads > 0 { out.push(rows::counted("capsule_files", s.reads)); }
    if s.searches > 0 { out.push(rows::counted("capsule_searches", s.searches)); }
    if s.edits > 0 { out.push(rows::counted("capsule_edits", s.edits)); }
    if s.commands > 0 { out.push(rows::counted("capsule_commands", s.commands)); }
    if s.others > 0 { out.push(rows::counted("capsule_actions", s.others)); }
    if s.agents > 0 { out.push(chrome::subagents_label(s.agents)); }
    out
}

/// "1 memória guardada" / "N memórias guardadas", fora dos rótulos comuns porque sai na cor de destaque.
pub(super) fn capsule_memory_item(s: &CapsuleSummary) -> Option<String> {
    (s.memories > 0).then(|| rows::counted("tool_memory_saved", s.memories))
}

/// Título principal: "Pensou N×" ou o primeiro contador de ação. Vale também ao vivo: o que acontece agora e há quanto
/// tempo é da linha de trabalho, e repetido aqui aparecia duas vezes.
pub(super) fn capsule_headline(s: &CapsuleSummary) -> String {
    if s.thoughts > 0 {
        return rows::counted("capsule_thought_times", s.thoughts);
    }
    capsule_meta_items(s).into_iter().next().unwrap_or_else(|| tr("beta_thinking_label"))
}

/// Extrai um título limpo da primeira linha de um bloco de pensamento (ex.: `**Heading**` ou `# Heading`) sem chamar LLM.
/// Quando o texto é um parágrafo corrido único, devolve `(None, texto_limpo)`.
pub(super) fn split_thought_headline(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return (None, String::new()); }
    let mut lines = trimmed.lines();
    let first = lines.next().unwrap_or("").trim();
    let rest: String = lines.collect::<Vec<_>>().join("\n").trim().to_owned();

    let stripped_bold = first.strip_prefix("**").and_then(|s| s.strip_suffix("**"))
        .map(str::trim).filter(|s| !s.is_empty());
    let stripped_heading = first.trim_start_matches('#').trim();
    let is_markdown_heading = first.starts_with('#') && !stripped_heading.is_empty();

    if let Some(title) = stripped_bold {
        return (Some(title.to_owned()), rest);
    }
    if is_markdown_heading {
        return (Some(stripped_heading.to_owned()), rest);
    }
    if !rest.is_empty() && first.chars().count() <= 96 && !first.ends_with('.') {
        let clean = first.trim_end_matches(':').trim();
        if !clean.is_empty() {
            return (Some(clean.to_owned()), rest);
        }
    }
    (None, trimmed.to_owned())
}

/// Remove delimitadores Markdown crus do trecho inicial para a prévia textual recolhida.
pub(super) fn strip_markdown_inline(input: &str) -> String {
    // Limita o scan à janela útil da prévia (evita percorrer blocos gigantes em cada quadro).
    let end = input.char_indices().nth(1200).map_or(input.len(), |(i, _)| i);
    let slice = &input[..end];
    let mut out = String::with_capacity(slice.len());
    for raw_line in slice.lines() {
        let mut line = raw_line.trim();
        if line.starts_with("```") || line.starts_with("~~~") { continue; }
        line = line.trim_start_matches('#').trim_start();
        line = line.trim_start_matches('>').trim_start();
        for prefix in ["- ", "* ", "+ "] {
            if let Some(rest) = line.strip_prefix(prefix) { line = rest; break; }
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            // Links Markdown `[rótulo](url)` viram apenas `rótulo`.
            if chars[i] == '[' || (chars[i] == '!' && chars.get(i + 1) == Some(&'[')) {
                let start = if chars[i] == '!' { i + 2 } else { i + 1 };
                if let Some(close_br) = chars[start..].iter().position(|&c| c == ']').map(|p| start + p) {
                    if chars.get(close_br + 1) == Some(&'(') {
                        if let Some(close_par) = chars[close_br + 2..].iter().position(|&c| c == ')').map(|p| close_br + 2 + p) {
                            for &c in &chars[start..close_br] {
                                if c != '`' { out.push(c); }
                            }
                            i = close_par + 1;
                            continue;
                        }
                    }
                }
            }
            match chars[i] {
                '`' => { i += 1; }
                '*' if chars.get(i + 1) == Some(&'*') => { i += 2; }
                '~' if chars.get(i + 1) == Some(&'~') => { i += 2; }
                '_' if chars.get(i + 1) == Some(&'_') => { i += 2; }
                c => { out.push(c); i += 1; }
            }
        }
        out.push(' ');
    }
    out
}

/// Texto plano de prévia sem delimitadores Markdown (para linha única truncada ou prévia recolhida).
fn flat_preview(text: &str) -> String {
    strip_markdown_inline(text).split_whitespace().take(120).collect::<Vec<_>>().join(" ")
}

/// Prévia do pensamento ao vivo: o fim do texto, que é o que está sendo escrito agora. Trecho cortado não tem título.
fn live_preview(text: &str) -> (Option<String>, String) {
    let Some((start, _)) = text.char_indices().rev().nth(LIVE_PREVIEW_CHARS) else {
        let (title, body) = split_thought_headline(text);
        let preview = flat_preview(if body.is_empty() { text } else { &body });
        return (title, preview);
    };
    let flat = strip_markdown_inline(&text[start..]);
    let words: Vec<&str> = flat.split_whitespace().collect();
    // A primeira palavra do recorte pode ter vindo pela metade; sozinha (caminho, código), fica.
    let words = if words.len() > 1 { &words[1..] } else { &words[..] };
    (None, if words.is_empty() { String::new() } else { format!("…{}", words.join(" ")) })
}

/// Deslocamento relativo do passo na timeline ("00:04", "01:12"), a partir do primeiro timestamp do bloco.
pub(super) fn format_step_offset(start_ts: Option<f64>, ts: Option<f64>) -> Option<String> {
    let (start, ts) = (start_ts?, ts?);
    if !start.is_finite() || !ts.is_finite() || ts < start { return None; }
    let secs = (ts - start).round() as u64;
    Some(format!("{:02}:{:02}", secs / 60, secs % 60))
}

/// Junta todos os pensamentos não vazios do grupo (mais o texto ao vivo absorvido, se houver) para "Copiar raciocínio".
pub(super) fn collect_reasoning_with_live(events: &[ChatEvent], parts: &[Tool], live: Option<&str>) -> String {
    let mut chunks: Vec<&str> = parts.iter()
        .map(|t| &events[t.call])
        .filter(|e| e.kind == "thinking")
        .filter_map(|e| e.text.as_deref())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if let Some(live) = live.map(str::trim).filter(|t| !t.is_empty()) {
        chunks.push(live);
    }
    chunks.join("\n\n")
}

/// Se o bloco (ou um pensamento dentro dele) nasce aberto ou fechado, combinando a preferência `thinking_collapsed`
/// com o clique da pessoa.
pub(super) fn capsule_is_open(toggled: bool) -> bool {
    (!appearance::get().thinking_collapsed) ^ toggled
}

/// Aba com que o bloco nasce enquanto a pessoa não escolhe outra: com o pensamento aberto por padrão, mostra só os
/// pensamentos (quando há algum); recolhido, mostra tudo.
pub(super) fn default_capsule_filter(thinking_collapsed: bool, thoughts: usize) -> CapsuleFilter {
    if !thinking_collapsed && thoughts > 0 { CapsuleFilter::Thoughts } else { CapsuleFilter::All }
}

/// Botão "Copiar raciocínio" com confirmação temporária; resolve o texto só no clique para evitar alocar a cada frame.
#[derive(IntoElement)]
struct CopyReasoningButton {
    id: SharedString,
    hangar: Entity<Hangar>,
    row: String,
}

impl RenderOnce for CopyReasoningButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state(self.id.clone(), cx, |_, _| (false, 0u64));
        let done = copied.read(cx).0;
        let hangar = self.hangar;
        let row = self.row;
        Button::new(self.id)
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .h(px(24.)).px(px(8.)).rounded(px(6.))
            .accessibility_label(tr("capsule_copy_reasoning"))
            .child(div().flex().items_center().gap(px(5.)).text_size(px(11.8))
                .text_color(if done { theme::accent_text() } else { theme::muted() })
                .child(chrome::small_icon(if done { IconName::Check } else { IconName::Copy }, 13.,
                    if done { theme::accent_text() } else { theme::muted() }))
                .child(tr(if done { "capsule_copied" } else { "capsule_copy_reasoning" })))
            .on_click(move |_, _, cx| {
                let payload = hangar.update(cx, |this, cx| this.capsule_reasoning(&row, cx));
                if payload.is_empty() { return; }
                cx.write_to_clipboard(ClipboardItem::new_string(payload));
                let epoch = copied.update(cx, |state, cx| {
                    state.0 = true;
                    state.1 = state.1.wrapping_add(1);
                    cx.notify();
                    state.1
                });
                let copied = copied.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_millis(1500)).await;
                    let _ = copied.update(cx, |state, cx| {
                        if state.1 == epoch { state.0 = false; cx.notify(); }
                    });
                }).detach();
            })
    }
}

/// Tipo de uma ação para juntar as seguidas: a família e, nas ferramentas sem família, o nome da ferramenta.
pub(super) type ActionKind = (Family, Option<String>);

pub(super) fn action_kind(ev: &ChatEvent) -> Option<ActionKind> {
    // Subagente fica na linha dele: agrupado, o andamento de cada um sumiria dentro da linha fechada.
    if ev.kind == "thinking" || conversation::is_agent_call(ev.tool_name.as_deref()) { return None; }
    let family = conversation::family(ev.tool_name.as_deref());
    Some((family, (family == Family::Other).then(|| ev.tool_name.clone().unwrap_or_default())))
}

/// Trechos da lista em ordem: ações seguidas do mesmo tipo viram um trecho só; pensamento (`None`) fica sozinho.
pub(super) fn action_runs<K: PartialEq>(kinds: &[Option<K>]) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < kinds.len() {
        let mut end = start + 1;
        if let Some(kind) = &kinds[start] {
            while end < kinds.len() && kinds[end].as_ref() == Some(kind) { end += 1; }
        }
        runs.push(start..end);
        start = end;
    }
    runs
}

/// Rótulo da linha que junta `n` ações do mesmo tipo: "Rodou 3 comandos", "Leu 2 arquivos"; nas outras
/// ferramentas, o nome dela com a contagem.
pub(super) fn run_label(family: Family, tool: Option<&str>, n: usize) -> String {
    let key = match family {
        Family::Read => "chip_title_read", Family::Search => "chip_title_search", Family::Edit => "chip_title_edit",
        Family::Create => "chip_title_create", Family::Run => "chip_title_run",
        Family::Other => return format!("{} ×{n}", rows::verb(tool)),
    };
    super::controls::capitalized(&rows::counted(key, n))
}

/// Linha de ferramenta ou pensamento na timeline contínua (sem caixas aninhadas).
pub(super) fn timeline_step(last: bool, node: Div, content: Div) -> Div {
    div().relative().flex().items_start().gap(px(10.))
        .when(!last, |el| el.child(div().absolute().left(px(10.5)).top(px(24.)).bottom(px(-8.)).w(px(1.)).bg(theme::border_strong())))
        .child(node)
        .child(content)
}

pub(super) fn thought_node() -> Div {
    if steps_look::on() { return steps_look::tile(IconName::Brain, theme::work(theme::Work::Think), 22.).mt(px(1.)); }
    if theme::before_themes() {
        return div().flex_none().size(px(22.)).mt(px(1.)).rounded_full().bg(theme::accent().alpha(0.15))
            .flex().items_center().justify_center()
            .child(chrome::small_icon(IconName::Brain, 13., theme::accent_text()));
    }
    div().flex_none().size(px(22.)).mt(px(1.)).rounded_full().bg(theme::raised())
        .border_1().border_color(theme::border())
        .flex().items_center().justify_center()
        .child(chrome::small_icon(IconName::Brain, 13., theme::muted()))
}

/// `updated`: `memory_save` que revisou a nota. Esquecer uma nota pinta o nó na cor de erro, como o ícone.
fn tool_node(name: Option<&str>, updated: bool, failed: bool) -> Div {
    let forget = super::memory_card::memory_action(name) == Some(super::memory_card::MemoryAction::Forget);
    let color = if failed || forget { theme::danger() } else { theme::success() };
    div().flex_none().size(px(22.)).mt(px(1.)).rounded_full().bg(color.alpha(0.14))
        .flex().items_center().justify_center()
        .child(rows::tool_icon(name, updated, 12., color))
}

impl Hangar {
    /// Marca todas as entradas de `row` como inativas antes de renderizar a cápsula; cada container efetivamente
    /// montado neste quadro volta a ficar ativo em `capsule_scroll_handle`.
    pub(super) fn deactivate_capsule_scrolls(&mut self, row: &str) {
        for entry in self.capsule_scrolls.values_mut() {
            if entry.row == row {
                entry.active = false;
            }
        }
    }

    /// Devolve o `ScrollHandle` persistido de um bloco rolável da cápsula. Quando `follow_bottom` é verdadeiro,
    /// nasce nas últimas linhas e acompanha o crescimento enquanto a pessoa estiver perto do fim (se ela rolar
    /// para cima, respeita a posição dela).
    fn capsule_scroll_handle(&mut self, key: &str, row: &str, content_sig: u64, follow_bottom: bool) -> ScrollHandle {
        if let Some(entry) = self.capsule_scrolls.get_mut(key) {
            if entry.row != row { entry.row = row.to_owned(); }
            entry.active = true;
            if follow_bottom && content_sig != entry.sig {
                let near_bottom = should_follow_bottom(f32::from(entry.handle.max_offset().y), f32::from(entry.handle.offset().y));
                if near_bottom {
                    entry.handle.scroll_to_bottom();
                }
                entry.sig = content_sig;
            }
            return entry.handle.clone();
        }
        let handle = ScrollHandle::new();
        if follow_bottom {
            handle.scroll_to_bottom();
        }
        self.capsule_scrolls.insert(key.to_owned(), CapsuleScroll {
            handle: handle.clone(),
            sig: content_sig,
            row: row.to_owned(),
            active: true,
        });
        handle
    }

    /// Quando o cursor está sobre uma caixa rolável interna da cápsula (bloco de raciocínio) atualmente visível na
    /// conversa e que ainda tem folga na direção da roda, deixa o evento seguir para ela em vez de rolar a conversa.
    pub(super) fn capsule_scroll_handles_wheel(&self, pos: Point<Pixels>, lines_y: f32) -> bool {
        let viewport = self.list_state.viewport_bounds();
        if !viewport.contains(&pos) { return false; }
        self.capsule_scrolls.values().any(|entry| {
            if !entry.active { return false; }
            let Some(ix) = self.row_of(&entry.row) else { return false };
            let Some(item_bounds) = self.list_state.bounds_for_item(ix) else { return false };
            let rect = entry.handle.bounds().intersect(&item_bounds).intersect(&viewport);
            rect.size.height > px(0.)
                && rect.size.width > px(0.)
                && rect.contains(&pos)
                && super::follow::inner_can_scroll(f32::from(entry.handle.max_offset().y), f32::from(entry.handle.offset().y), lines_y)
        })
    }

    /// Atualiza o filtro interno de um bloco aberto (despachando para a prévia de busca/aba se for dela).
    pub(super) fn set_capsule_filter(&mut self, row: String, filter: CapsuleFilter, cx: &mut Context<Self>) {
        if self.set_capsule_filter_in_search_preview(row.clone(), filter, cx) { return; }
        if self.set_capsule_filter_in_tab_preview(row.clone(), filter, cx) { return; }
        self.set_capsule_filter_here(row, filter, cx);
    }

    pub(super) fn set_capsule_filter_here(&mut self, row: String, filter: CapsuleFilter, cx: &mut Context<Self>) {
        if self.capsule_filters.get(&row) == Some(&filter) { return; }
        self.capsule_filters.insert(row.clone(), filter);
        self.refresh_group_anchors();
        if let Some(ix) = self.row_of(&row) { self.list_state.remeasure_items(ix..ix + 1); }
        cx.notify();
    }

    /// Monta o texto completo do raciocínio sob demanda no clique de "Copiar raciocínio".
    pub(super) fn capsule_reasoning(&mut self, row: &str, cx: &mut Context<Self>) -> String {
        if let Some(text) = self.capsule_reasoning_in_search_preview(row, cx) { return text; }
        if let Some(text) = self.capsule_reasoning_in_tab_preview(row, cx) { return text; }
        self.capsule_reasoning_here(row)
    }

    pub(super) fn capsule_reasoning_here(&self, row: &str) -> String {
        let Some(Item::Group { tools, .. }) = self.conversation.items.iter()
            .find(|item| matches!(item, Item::Group { id, .. } if id == row)) else {
            return String::new();
        };
        let live = tools.last().is_some_and(|t| self.running(t.call));
        let is_last_group = self.live_group_at()
            .is_some_and(|at| matches!(&self.prefix_items()[at], Item::Group { id, .. } if id == row));
        let absorbed_live = live && is_last_group && !self.chat.live_thinking.trim().is_empty();
        collect_reasoning_with_live(&self.chat.events, tools, absorbed_live.then_some(self.chat.live_thinking.as_str()))
    }

    /// A linha ao vivo como cabeçalho do trecho em curso: o clique abre os passos. Quando o agente fala ou termina, o
    /// mesmo lugar volta a ser o resumo.
    pub(super) fn work_line_header(&self, row: &str, toggle_key: String, open: bool, done: &[String], cx: &mut Context<Self>) -> Button {
        // O tempo ao vivo é pintado fora da linha e precisa de uma largura reservada.
        let (line, action, clock_slot) = self.work_line(done);
        Button::new(SharedString::from(format!("work-line-{row}")))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                .hover(theme::hover()).active(theme::hover()))
            .w_full().h_auto().pl(px(if theme::before_themes() { 4. } else { WORK_LINE_INSET })).pr(px(4.)).py(px(0.)).rounded(px(8.)).toggled(open)
            .accessibility_label(done.iter().fold(action, |label, item| format!("{label} · {item}")))
            .child(div().w_full().flex().items_center().gap(px(10.))
                .child(line.min_w_0().when(clock_slot || !appearance::conversation_beta() || !theme::before_themes(), |el| el.flex_1()))
                .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::muted())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)))
    }

    /// Bloco plano ao vivo isolado (`LIVE_THINKING` antes de existir grupo no turno): clicável para alternar entre
    /// prévia recolhida e texto completo rolável (`THOUGHT_MAX_H`).
    pub(super) fn render_live_capsule(&mut self, live_slice: &str, cx: &mut Context<Self>) -> AnyElement {
        self.deactivate_capsule_scrolls(LIVE_THINKING);
        let open = capsule_is_open(self.expanded.contains(LIVE_THINKING));
        let header = if self.work_line_host() == Some(LIVE_THINKING) {
            self.work_line_header(LIVE_THINKING, LIVE_THINKING.to_owned(), open, &[], cx)
        } else {
            let working = self.chat.state.state == "working";
            let pulse_slot = (working && !self.in_tab_preview)
                .then(|| self.brain_pulse_slot(panes::Area::Conversation, "live-thinking-brain", 15.));
            Button::new(SharedString::from("capsule-live-only"))
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                    .hover(theme::hover()).active(theme::hover()))
                .w_full().h_auto().px(px(4.)).py(px(5.)).rounded(px(8.)).toggled(open)
                .accessibility_label(tr("beta_thinking_label"))
                .child(div().w_full().flex().items_center().justify_between().gap(px(10.))
                    .child(div().flex_1().min_w_0().flex().items_center().gap(px(9.))
                        .child(chrome::brain_badge(24., 15., pulse_slot))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
                            .child(tr("beta_thinking_label"))))
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::muted())))
                .on_click(cx.listener(|this, _, _, cx| this.toggle(LIVE_THINKING.to_owned(), cx)))
        };

        let body: Option<AnyElement> = if open {
            let view = self.text_view(LIVE_THINKING, LIVE_THINKING, safe_markdown(live_slice), cx);
            // O tamanho do pensamento inteiro, não o do recorte: passado o recorte, ele cresce sem mudar de tamanho.
            let live_len = self.chat.live_thinking.len() as u64;
            let handle = self.capsule_scroll_handle("live-only", LIVE_THINKING, live_len, true);
            Some(div().relative().pl(px(37.)).pr(px(4.))
                .child(stop_wheel_when_scrollable(
                    div().id("capsule-live-only-scroll").pr(scroll_gutter()).pt(px(2.)).pb(px(6.))
                        .max_h(px(thought_max_height(BEFORE_THEMES_THOUGHT_MAX_H))).overflow_y_scroll().track_scroll(&handle)
                        .child(chat_text(&view, cx).text_size(thought_text_size(13.)).text_color(theme::text())),
                    handle.clone(),
                ))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&handle).id("capsule-live-only-sb").mode(ScrollbarMode::Scrolling)))
                .into_any_element())
        } else {
            let (headline, preview) = live_preview(live_slice);
            (headline.is_some() || !preview.is_empty()).then(|| {
                div().pl(px(28.)).pr(px(4.)).pb(px(4.)).flex().flex_col().gap(px(3.))
                    .when_some(headline, |el, title| el.child(div().text_size(px(12.6)).font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text()).truncate().child(title)))
                    .when(!preview.is_empty(), |el| el.child(div().text_size(px(12.75)).line_height(px(18.))
                        .text_color(theme::muted()).line_clamp(4).text_ellipsis().child(preview)))
                    .into_any_element()
            })
        };

        div().w_full().flex().flex_col().child(header).children(body).into_any_element()
    }

    /// Bloco plano de turno: uma linha fechada com cérebro de alto contraste, prévia recolhida ao vivo, abertura
    /// direta quando só tem pensamentos, ou lista com teto de altura quando há ferramentas.
    pub(super) fn render_capsule_group(&mut self, row: &str, parts: &[Tool], cx: &mut Context<Self>) -> AnyElement {
        self.deactivate_capsule_scrolls(row);
        let summary = summarize_capsule(&self.chat.events, parts, |call| self.agent_failed(call), |tool| self.memory_saved(tool));
        let open = capsule_is_open(self.expanded.contains(row));
        let is_last_group = self.live_group_at()
            .is_some_and(|at| matches!(&self.prefix_items()[at], Item::Group { id, .. } if id == row));
        // Com um cartão depois dele (o Computer Use), o trecho já respondido acabou: quem está vivo é o cartão.
        let live = parts.last().is_some_and(|t| self.running(t.call)
            && (is_last_group || t.result.is_none() && self.chat.events[t.call].kind == "tool_use"));
        let absorbed_live = live && is_last_group && !self.chat.live_thinking.trim().is_empty();
        // Só o pensamento gravado abre as abas (`has_both`): contar o ao vivo esconderia as ações sem aba para voltar.
        let filter = self.capsule_filters.get(row).copied()
            .unwrap_or_else(|| default_capsule_filter(appearance::get().thinking_collapsed, summary.thoughts));
        let hosts_work_line = self.work_line_host() == Some(row);
        let headline = capsule_headline(&summary);
        let meta_items = capsule_meta_items(&summary);
        let memory_item = capsule_memory_item(&summary);
        let done = if hosts_work_line { done_so_far(&self.chat.events, parts, |call| self.agent_failed(call), |tool| self.memory_saved(tool)) } else { Vec::new() };
        let skip_first_meta = summary.thoughts == 0 && !meta_items.is_empty();
        let shown_meta: Vec<String> = meta_items.into_iter().skip(usize::from(skip_first_meta)).collect();

        // Anima o cérebro APENAS enquanto trabalha ao vivo e fora da prévia de aba; parado fica estático.
        let pulse_slot = (live && !hosts_work_line && !self.in_tab_preview)
            .then(|| self.brain_pulse_slot(panes::Area::Conversation, format!("capsule-brain-{row}"), 15.));
        let toggle_key = row.to_owned();
        let a11y_label = shown_meta.iter().chain(&memory_item).fold(headline.clone(), |label, item| format!("{label} · {item}"));
        // No bloco de trabalho o resumo recua para a resposta aparecer; o que falhou segue em vermelho.
        let block = !theme::before_themes();
        let headline_el = div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
            .text_color(if block { theme::muted() } else if theme::classic() { theme::body_text() } else { theme::text() })
            .child(headline);
        let clock = summary.duration.filter(|_| !live).map(chrome::format_elapsed);
        let clock_el = (block || clock.is_some()).then(|| div().font_family(theme::CODE_MONO).text_size(px(11.5))
            .text_color(if block { theme::faint() } else { theme::muted() })
            .when(block, |el| el.min_w(px(agent_group::TIME_W)).text_right())
            .children(clock));

        let spread = block || !appearance::conversation_beta();
        let header = if hosts_work_line { self.work_line_header(row, row.to_owned(), open, &done, cx) } else { Button::new(SharedString::from(format!("capsule-{row}")))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                .hover(theme::hover()).active(theme::hover()))
            .w_full().h_auto().px(px(4.)).py(px(if block { 2. } else { 5. })).rounded(px(8.)).toggled(open)
            .accessibility_label(a11y_label)
            .child(div().w_full().flex().items_center().gap(px(if spread { 10. } else { 16. }))
                .when(spread, |el| el.justify_between())
                .child(div().min_w_0().when(spread, |el| el.flex_1()).flex().items_center().gap(px(8.)).overflow_hidden()
                    .child(if steps_look::on() && pulse_slot.is_none() { steps_look::tile(IconName::Brain, theme::work(theme::Work::Think), 22.) } else { chrome::brain_badge(24., 15., pulse_slot) })
                    .child(headline_el)
                    .when(!shown_meta.is_empty(), |el| {
                        el.child(div().min_w_0().truncate().text_size(px(12.)).text_color(if block { theme::faint() } else { theme::muted() })
                            .child(if block { shown_meta.join(" · ") } else { format!("· {}", shown_meta.join(" · ")) }))
                    })
                    .when_some(memory_item, |el, item| el.child(div().flex_shrink_0().flex().gap(px(4.)).text_size(px(12.))
                        .child(div().text_color(theme::muted()).child("·"))
                        .child(div().text_color(theme::accent_text()).child(item)))))
                .child(div().flex_none().flex().items_center().gap(px(8.))
                    .when(summary.failed > 0 && !live, |el| {
                        el.child(div().flex_shrink_0().when(!block, |el| el.px(px(6.)).py(px(1.)).rounded(px(5.)).bg(theme::danger().alpha(0.12)))
                            .text_size(px(if block { 12. } else { 11.5 })).text_color(theme::danger()).child(rows::failed_count(summary.failed)))
                    })
                    .children(clock_el)
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::muted()))))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx))) };

        // Prévia de 4 linhas do pensamento que chega, fechado (some ao abrir para nunca duplicar).
        let live_strip: Option<Div> = (!open && absorbed_live).then(|| live_preview(&self.chat.live_thinking)).map(|(title, preview)| {
            div().pl(px(28.)).pr(px(4.)).pb(px(4.)).flex().flex_col().gap(px(5.))
                .when_some(title, |el, title| el.child(div().text_size(px(12.6)).font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text()).truncate().child(title)))
                .when(!preview.is_empty(), |el| el.child(div().text_size(px(12.75)).line_height(px(18.)).text_color(theme::muted())
                    .line_clamp(4).text_ellipsis().child(preview)))
        });

        // Corpo expandido: abertura direta quando só tem pensamentos, ou lista plana sem rolagem interna no turno misto.
        let mut shown_sent_calls: HashSet<usize> = HashSet::new();
        let body: Option<Div> = open.then(|| {
            if summary.actions == 0 {
                return self.render_thoughts_only_body(row, parts, absorbed_live, cx);
            }
            let visible: Vec<Tool> = parts.iter().copied().filter(|&t| {
                let ev = &self.chat.events[t.call];
                if ev.kind == "thinking" {
                    let non_empty = ev.text.as_deref().is_some_and(|s| !s.trim().is_empty());
                    non_empty && matches!(filter, CapsuleFilter::All | CapsuleFilter::Thoughts)
                } else {
                    !is_hidden_tool(&self.chat.events, t, |call| self.agent_failed(call))
                        && matches!(filter, CapsuleFilter::All | CapsuleFilter::Actions)
                }
            }).collect();

            let thought_count = summary.thoughts + usize::from(absorbed_live);
            let toolbar = self.capsule_toolbar(row, filter, &summary, thought_count, cx).pl(px(34.)).pr(px(4.));

            let show_live_step = absorbed_live && matches!(filter, CapsuleFilter::All | CapsuleFilter::Thoughts);
            // Ações seguidas do mesmo tipo numa linha só: a que chega depois só muda a contagem e o alvo da linha.
            // Sem caixa com barra de rolagem na lista: exibe os passos mais recentes e expande/recolhe todos no clique.
            let kinds: Vec<Option<ActionKind>> = visible.iter().map(|t| action_kind(&self.chat.events[t.call])).collect();
            let runs = action_runs(&kinds);
            let hidden = runs.len().saturating_sub(RECENT_RUNS);
            let expand_all_key = format!("{row}#all-steps-{filter:?}");
            let show_all = self.expanded.contains(&expand_all_key);
            let shown_runs = if hidden > 0 && !show_all { &runs[hidden..] } else { &runs[..] };
            let shown_len = shown_runs.len();
            let has_tail_live = show_live_step;

            let mut steps = div().id(SharedString::from(format!("capsule-list-{row}-{filter:?}")))
                .pl(px(5.)).pr(px(4.)).pt(px(2.)).pb(px(4.))
                .flex().flex_col().gap(px(8.));

            if hidden > 0 {
                let toggle_label = if show_all {
                    tr("capsule_hide_older")
                } else if hidden == 1 {
                    tr("capsule_show_older_1")
                } else {
                    tr("capsule_show_older").replace("{n}", &hidden.to_string())
                };
                let toggle_key = expand_all_key.clone();
                let more_btn = Button::new(SharedString::from(format!("capsule-more-{row}-{filter:?}")))
                    .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                        .hover(theme::hover()).active(theme::hover()))
                    .w_full().h(px(24.)).px(px(6.)).rounded(px(6.)).justify_start().toggled(show_all)
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(12.))
                        .child(chrome::small_icon(if show_all { IconName::ChevronUp } else { IconName::ChevronDown }, 12., theme::muted()))
                        .child(toggle_label))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
                steps = steps.child(div().pl(px(29.)).child(more_btn));
            }

            for (idx, run) in shown_runs.iter().enumerate() {
                let last = !has_tail_live && idx + 1 == shown_len;
                let step = if run.len() == 1 {
                    let t = visible[run.start];
                    if sends_files(&self.chat.events[t.call]) {
                        shown_sent_calls.insert(t.call);
                    }
                    self.render_capsule_step(t, row, summary.first_ts, last, cx)
                } else {
                    let first_id = &self.chat.events[visible[run.start].call].id;
                    if self.expanded.contains(&format!("{row}#run-{first_id}")) {
                        for t in &visible[run.clone()] {
                            if sends_files(&self.chat.events[t.call]) {
                                shown_sent_calls.insert(t.call);
                            }
                        }
                    }
                    self.render_capsule_run(&visible[run.clone()], row, summary.first_ts, last, cx)
                };
                steps = steps.child(step);
            }
            if show_live_step {
                steps = steps.child(self.render_live_step(row, cx));
            }

            div().pt(px(4.)).pb(px(4.)).flex().flex_col().gap(px(8.))
                .when(thought_count > 0, |el| el.child(toolbar))
                .child(steps)
        });

        // Arquivos enviados ao usuário (`SendUserFile`) seguem à vista sempre que o passo correspondente não está visível.
        let mut sent_outside: Vec<AnyElement> = Vec::new();
        for t in parts {
            if shown_sent_calls.contains(&t.call) { continue; }
            let call = &self.chat.events[t.call];
            if !sends_files(call) { continue; }
            let refs = tool_file_refs(call);
            if refs.is_empty() { continue; }
            let key = call.id.clone();
            let ts = t.result.and_then(|i| self.chat.events[i].ts).or(call.ts);
            sent_outside.push(div().pl(px(37.)).pt(px(4.))
                .child(self.render_refs(&format!("{row}-{key}-sent"), refs, ts, cx)).into_any_element());
        }

        div().w_full().flex().flex_col()
            .child(header)
            .children(live_strip)
            .children(body)
            .children(sent_outside)
            .into_any_element()
    }

    /// As abas (com pensamento e ação no mesmo bloco) e o "Copiar raciocínio" do bloco aberto.
    pub(super) fn capsule_toolbar(&self, row: &str, filter: CapsuleFilter, summary: &CapsuleSummary, thought_count: usize, cx: &mut Context<Self>) -> Div {
        let mut toolbar = div().flex().items_center().justify_between().gap(px(8.)).flex_wrap();
        if summary.thoughts > 0 && summary.actions > 0 {
            let total = thought_count + summary.actions;
            let tabs = [
                (CapsuleFilter::All, tr("capsule_tab_all"), total),
                (CapsuleFilter::Actions, tr("capsule_tab_actions"), summary.actions),
                (CapsuleFilter::Thoughts, tr("capsule_tab_thoughts"), thought_count),
            ];
            let mut tab_bar = div().flex().items_center().gap(px(4.));
            for (tab_filter, label, count) in tabs {
                let active = filter == tab_filter;
                let row_key = row.to_owned();
                tab_bar = tab_bar.child(Button::new(SharedString::from(format!("capsule-tab-{row}-{tab_filter:?}")))
                    .custom(ButtonCustomVariant::new(cx)
                        .color(if active { theme::hover() } else { transparent_black() })
                        .foreground(if active { theme::text() } else { theme::muted() })
                        .hover(theme::hover()).active(theme::hover()))
                    .h(px(24.)).px(px(9.)).rounded(px(6.)).toggled(active)
                    .child(div().flex().items_center().gap(px(5.)).text_size(px(12.))
                        .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .child(label)
                        .child(div().font_family(theme::CODE_MONO).text_size(px(11.)).text_color(theme::faint())
                            .child(count.to_string())))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_capsule_filter(row_key.clone(), tab_filter, cx))));
            }
            toolbar = toolbar.child(tab_bar);
        } else {
            toolbar = toolbar.child(div());
        }

        if thought_count > 0 {
            toolbar = toolbar.child(CopyReasoningButton {
                id: SharedString::from(format!("capsule-copy-{row}")),
                hangar: cx.entity(),
                row: row.to_owned(),
            });
        }
        toolbar
    }

    /// O pensamento que chega agora, como o último passo do trecho.
    pub(super) fn render_live_step(&mut self, row: &str, cx: &mut Context<Self>) -> Div {
        let live_slice = {
            let text = &self.chat.live_thinking;
            let start = text.char_indices().rev().nth(LIVE_THINKING_TAIL).map(|(i, _)| i).unwrap_or(0);
            text[start..].to_owned()
        };
        let view = self.text_view(&format!("{row}:live-thought"), row, safe_markdown(&live_slice), cx);
        let live_len = self.chat.live_thinking.len() as u64;
        let live_handle = self.capsule_scroll_handle(&format!("live-step:{row}"), row, live_len, true);
        let live_title = div().min_w_0().truncate().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).text_color(theme::muted())
            .child(tr("beta_thinking_label"));
        let content = div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
            .child(live_title)
            .child(div().relative()
                .child(stop_wheel_when_scrollable(
                    div().id(SharedString::from(format!("capsule-live-step-{row}")))
                        .pr(scroll_gutter()).max_h(px(thought_max_height(BEFORE_THEMES_LIVE_THOUGHT_MAX_H))).overflow_y_scroll().track_scroll(&live_handle)
                        .child(chat_text(&view, cx).text_size(thought_text_size(12.8)).text_color(theme::text())),
                    live_handle.clone(),
                ))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&live_handle)
                    .id(SharedString::from(format!("capsule-live-step-sb-{row}"))).mode(ScrollbarMode::Scrolling))));
        timeline_step(true, thought_node(), content)
    }

    /// Grupo só de pensamentos (sem ferramentas): abre direto em `theme::text()` rolável (~10 últimas linhas).
    fn render_thoughts_only_body(&mut self, row: &str, parts: &[Tool], absorbed_live: bool, cx: &mut Context<Self>) -> Div {
        let mut total_len = 0usize;
        let mut views = Vec::new();
        for tool in parts {
            let ev = &self.chat.events[tool.call];
            if ev.kind != "thinking" { continue; }
            let raw = ev.text.as_deref().unwrap_or("").trim().to_owned();
            if raw.is_empty() { continue; }
            total_len += raw.len();
            let key = format!("{}:thought", ev.id);
            views.push(self.text_view(&key, row, safe_markdown(&raw), cx));
        }
        if absorbed_live {
            let live_slice = {
                let text = &self.chat.live_thinking;
                let start = text.char_indices().rev().nth(LIVE_THINKING_TAIL).map(|(i, _)| i).unwrap_or(0);
                text[start..].to_owned()
            };
            total_len += self.chat.live_thinking.len();
            views.push(self.text_view(&format!("{row}:live-thought"), row, safe_markdown(&live_slice), cx));
        }
        let has_any = !views.is_empty();
        let handle = self.capsule_scroll_handle(&format!("trace:{row}"), row, total_len as u64, true);
        let text_size = thought_text_size(13.);
        let mut trace = stop_wheel_when_scrollable(
            div().id(SharedString::from(format!("capsule-trace-{row}")))
                .pr(scroll_gutter()).pt(px(2.)).pb(px(6.))
                .max_h(px(thought_max_height(BEFORE_THEMES_THOUGHT_MAX_H))).overflow_y_scroll().track_scroll(&handle)
                .flex().flex_col().gap(px(10.)),
            handle.clone(),
        );
        for view in views {
            trace = trace.child(chat_text(&view, cx).text_size(text_size).text_color(theme::text()));
        }
        let trace_box = div().relative().pl(px(37.)).pr(px(4.))
            .child(trace)
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&handle)
                .id(SharedString::from(format!("capsule-trace-sb-{row}"))).mode(ScrollbarMode::Scrolling)));
        div().flex().flex_col().gap(px(4.))
            .child(trace_box)
            .when(has_any, |el| {
                el.child(div().pl(px(33.)).flex().child(CopyReasoningButton {
                    id: SharedString::from(format!("capsule-copy-{row}")),
                    hangar: cx.entity(),
                    row: row.to_owned(),
                }))
            })
    }

    /// Várias ações seguidas do mesmo tipo: uma linha com a contagem e o alvo da última; aberta, mostra cada uma. A chave
    /// de abrir é a da primeira ação, que não muda enquanto o grupo cresce.
    fn render_capsule_run(&mut self, tools: &[Tool], row: &str, start_ts: Option<f64>, last: bool, cx: &mut Context<Self>) -> Div {
        let first = &self.chat.events[tools[0].call];
        let first_id = first.id.clone();
        let first_name = first.tool_name.clone();
        let first_updated = self.memory_updated(tools[0]);
        let family = conversation::family(first.tool_name.as_deref());
        let label = run_label(family, first.tool_name.as_deref(), tools.len());
        let last_ev = &self.chat.events[tools[tools.len() - 1].call];
        let target = rows::chip_text(last_ev);
        let step_ts = format_step_offset(start_ts, last_ev.ts);
        let failed = tools.iter().any(|t| t.result.is_some_and(|r| self.chat.events[r].is_error == Some(true)) || self.agent_failed(t.call));
        let key = format!("{row}#run-{first_id}");
        let open = self.expanded.contains(&key);
        let a11y = if target.is_empty() { label.clone() } else { format!("{label} · {target}") };

        let line = Button::new(SharedString::from(format!("capsule-run-{first_id}")))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                .hover(theme::hover()).active(theme::hover()))
            .w_full().h_auto().px(px(4.)).py(px(2.)).rounded(px(6.)).justify_start().toggled(open)
            .accessibility_label(a11y)
            .child(div().w_full().flex().items_center().justify_between().gap(px(8.))
                .child(div().flex_1().min_w_0().flex().items_baseline().gap(px(7.))
                    .child(div().flex_none().text_size(px(12.8)).font_weight(FontWeight::MEDIUM)
                        .text_color(if failed { theme::danger() } else { theme::text() }).child(label))
                    .when(!target.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate()
                        .font_family(theme::CODE_MONO).text_size(px(11.5)).text_color(theme::muted()).child(target))))
                .child(div().flex_none().flex().items_center().gap(px(6.))
                    .when_some(step_ts, |el, ts| el.child(div().font_family(theme::CODE_MONO)
                        .text_size(px(11.)).text_color(theme::faint()).child(ts)))
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::faint()))))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));

        let detail = open.then(|| {
            let count = tools.len();
            let mut inner = div().pl(px(4.)).pt(px(4.)).flex().flex_col().gap(px(8.));
            for (idx, tool) in tools.iter().enumerate() {
                inner = inner.child(self.render_capsule_step(*tool, row, start_ts, idx + 1 == count, cx));
            }
            inner
        });
        let content = div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(line).children(detail);
        timeline_step(last, tool_node(first_name.as_deref(), first_updated, failed), content)
    }

    pub(super) fn render_capsule_step(&mut self, tool: Tool, row: &str, start_ts: Option<f64>, last: bool, cx: &mut Context<Self>) -> Div {
        let ev = &self.chat.events[tool.call];
        let step_ts = format_step_offset(start_ts, ev.ts);
        if ev.kind == "thinking" {
            let id = ev.id.clone();
            let raw = ev.text.clone().unwrap_or_default();
            let (title, _) = split_thought_headline(&raw);
            let collapsed_label = title.clone().unwrap_or_else(|| flat_preview(&raw));
            let expand_key = format!("{row}#thought-{id}");
            let expanded = capsule_is_open(self.expanded.contains(&expand_key));
            let toggle_key = expand_key.clone();
            let display_title = if expanded { title.unwrap_or_else(|| tr("thinking")) } else { collapsed_label };

            let line = Button::new(SharedString::from(format!("capsule-expand-{id}")))
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                    .hover(theme::hover()).active(theme::hover()))
                .w_full().h_auto().px(px(4.)).py(px(2.)).rounded(px(6.)).justify_start().toggled(expanded)
                .child(div().w_full().flex().items_center().justify_between().gap(px(8.))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.8))
                        .font_weight(if expanded { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .text_color(if expanded { theme::text() } else { theme::muted() })
                        .child(display_title))
                    .child(div().flex_none().flex().items_center().gap(px(6.))
                        .when_some(step_ts, |el, ts| el.child(div().font_family(theme::CODE_MONO)
                            .text_size(px(11.)).text_color(theme::faint()).child(ts)))
                        .child(chrome::small_icon(if expanded { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::faint()))))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));

            // Renderiza o Markdown original intacto para preservar cercas de código ou títulos no início do bloco.
            let detail = expanded.then(|| {
                let view = self.text_view(&format!("{id}:thought"), row, safe_markdown(&raw), cx);
                let handle = self.capsule_scroll_handle(&format!("thought:{row}:{id}"), row, raw.len() as u64, true);
                div().relative().pl(px(4.))
                    .child(stop_wheel_when_scrollable(
                        div().id(SharedString::from(format!("capsule-thought-scroll-{id}")))
                            .pr(scroll_gutter()).pt(px(2.)).pb(px(4.))
                            .max_h(px(thought_max_height(BEFORE_THEMES_THOUGHT_MAX_H))).overflow_y_scroll().track_scroll(&handle)
                            .child(chat_text(&view, cx).text_size(thought_text_size(12.8)).text_color(theme::text())),
                        handle.clone(),
                    ))
                    .child(div().absolute().inset_0().child(Scrollbar::vertical(&handle)
                        .id(SharedString::from(format!("capsule-thought-sb-{row}-{id}"))).mode(ScrollbarMode::Scrolling)))
            });

            let content = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(line).children(detail);
            return timeline_step(last, thought_node(), content);
        }

        // Passo de ferramenta na timeline (1 linha compacta truncada, abre `tool_body` no clique).
        let key = ev.id.clone();
        let tool_name = ev.tool_name.clone();
        let verb = rows::verb(ev.tool_name.as_deref());
        let target = rows::chip_text(ev);
        let failed = tool.result.is_some_and(|r| self.chat.events[r].is_error == Some(true)) || self.agent_failed(tool.call);
        let open = self.expanded.contains(&key);
        let toggle_key = key.clone();
        let a11y = if target.is_empty() { verb.clone() } else { format!("{verb} {target}") };

        let line = Button::new(SharedString::from(format!("capsule-tool-{key}")))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                .hover(theme::hover()).active(theme::hover()))
            .w_full().h_auto().px(px(4.)).py(px(2.)).rounded(px(6.)).justify_start().toggled(open)
            .accessibility_label(a11y)
            .child(div().w_full().flex().items_center().justify_between().gap(px(8.))
                .child(div().flex_1().min_w_0().flex().items_baseline().gap(px(7.))
                    .child(div().flex_none().text_size(px(12.8)).font_weight(FontWeight::MEDIUM)
                        .text_color(if failed { theme::danger() } else { theme::text() }).child(verb))
                    .when(!target.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate()
                        .font_family(theme::CODE_MONO).text_size(px(11.5)).text_color(theme::muted()).child(target))))
                .child(div().flex_none().flex().items_center().gap(px(6.))
                    .when_some(step_ts, |el, ts| el.child(div().font_family(theme::CODE_MONO)
                        .text_size(px(11.)).text_color(theme::faint()).child(ts)))
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::faint()))))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));

        let sent = {
            let call = &self.chat.events[tool.call];
            if sends_files(call) {
                let refs = tool_file_refs(call);
                if refs.is_empty() { None } else {
                    let ts = tool.result.and_then(|i| self.chat.events[i].ts).or(call.ts);
                    Some(div().pl(px(4.)).pt(px(2.)).child(self.render_refs(&format!("{row}-{key}-sent"), refs, ts, cx)))
                }
            } else { None }
        };
        let refs_shown_outside = sent.is_some();
        let detail = open.then(|| div().pl(px(4.)).child(self.tool_body_inner(tool, row, refs_shown_outside, cx)));
        let content = div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(line).children(sent).children(detail);
        timeline_step(last, tool_node(tool_name.as_deref(), self.memory_updated(tool), failed), content)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CapsuleFilter, default_capsule_filter,
        ChatEvent, Tool, action_kind, action_runs, run_label, capsule_headline, capsule_meta_items, collect_reasoning_with_live,
        format_step_offset, live_preview, split_thought_headline, summarize_capsule,
    };
    use serde_json::json;

    fn thought(id: &str, text: &str, ts: f64) -> ChatEvent {
        ChatEvent { kind: "thinking".into(), id: id.into(), text: Some(text.into()), ts: Some(ts), ..Default::default() }
    }

    fn call(id: &str, name: &str, input: serde_json::Value, ts: f64) -> ChatEvent {
        ChatEvent {
            kind: "tool_use".into(), id: id.into(), tool_name: Some(name.into()),
            tool_input: input.as_object().cloned(), ts: Some(ts), ..Default::default()
        }
    }

    fn res(id: &str, error: bool, ts: f64) -> ChatEvent {
        ChatEvent { kind: "tool_result".into(), id: id.into(), is_error: Some(error), ts: Some(ts), ..Default::default() }
    }

    #[test]
    fn open_thinking_starts_on_the_thoughts_tab() {
        assert_eq!(default_capsule_filter(false, 2), CapsuleFilter::Thoughts);
        assert_eq!(default_capsule_filter(false, 0), CapsuleFilter::All, "sem pensamento, a aba Pensamentos viria vazia");
        assert_eq!(default_capsule_filter(true, 2), CapsuleFilter::All);
    }

    #[test]
    fn consecutive_actions_of_the_same_kind_share_one_run() {
        let events = [
            call("c1", "Bash", json!({"command": "ls"}), 1.0),
            call("c2", "Bash", json!({"command": "pwd"}), 2.0),
            call("c3", "PowerShell", json!({"command": "dir"}), 3.0),
            call("c4", "Read", json!({"file_path": "/a.rs"}), 4.0),
            thought("t1", "pensando", 5.0),
            call("c5", "Read", json!({"file_path": "/b.rs"}), 6.0),
            call("c6", "mcp__x__a", json!({}), 7.0),
            call("c7", "mcp__x__b", json!({}), 8.0),
            call("c8", "mcp__x__b", json!({}), 9.0),
        ];
        let kinds: Vec<_> = events.iter().map(action_kind).collect();
        // Rodou ×3 (Bash e PowerShell são a mesma família), Leu, pensamento, Leu, uma ferramenta e outra ×2.
        assert_eq!(action_runs(&kinds), vec![0..3, 3..4, 4..5, 5..6, 6..7, 7..9]);
        // Ação sozinha e lista vazia continuam como antes.
        assert_eq!(action_runs::<u8>(&[None, None]), vec![0..1, 1..2]);
        assert!(action_runs::<u8>(&[]).is_empty());
    }

    #[test]
    fn run_label_counts_the_kind_with_the_verb_up_front() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(run_label(crate::conversation::Family::Run, Some("Bash"), 3), "Rodou 3 comandos");
        assert_eq!(run_label(crate::conversation::Family::Read, Some("Read"), 2), "Leu 2 arquivos");
        crate::i18n::english_in_this_thread(true);
        assert_eq!(run_label(crate::conversation::Family::Run, Some("Bash"), 3), "Ran 3 commands");
        crate::i18n::english_in_this_thread(false);
    }

    #[test]
    fn summarize_capsule_counts_distinct_reads_thoughts_errors_and_duration() {
        crate::i18n::english_in_this_thread(false);
        let events = vec![
            call("c1", "Read", json!({"file_path": "/a/x.rs"}), 100.0),
            res("r1", false, 102.0),
            call("c2", "Read", json!({"file_path": "/a/x.rs"}), 103.0),
            res("r2", false, 104.0),
            thought("t1", "**Checking grouping**\n\nDetails here.", 105.0),
            call("c3", "Bash", json!({"command": "cargo test"}), 110.0),
            res("r3", true, 125.0),
            thought("t2", "Second reasoning step", 138.0),
        ];
        let parts = vec![
            Tool { call: 0, result: Some(1) },
            Tool { call: 2, result: Some(3) },
            Tool { call: 4, result: None },
            Tool { call: 5, result: Some(6) },
            Tool { call: 7, result: None },
        ];
        let s = summarize_capsule(&events, &parts, |_| false, |_| false);
        assert_eq!((s.thoughts, s.actions, s.reads, s.commands, s.failed), (2, 3, 1, 1, 1));
        assert_eq!(s.duration.map(|d| d.as_secs()), Some(38));
        assert_eq!(capsule_headline(&s), "Pensou 2×");
        assert_eq!(capsule_meta_items(&s), vec!["1 arquivo", "1 comando"]);

        let all_one = super::CapsuleSummary {
            thoughts: 1, actions: 5, reads: 1, searches: 1, edits: 1, commands: 1, others: 1,
            agents: 0, failed: 0, memories: 0, duration: None, first_ts: None,
        };
        assert_eq!(capsule_headline(&all_one), "Pensou 1×");
        // Só o pensamento chegando: o título diz o que há ali, e não repete o "Pensando" da linha de trabalho.
        let empty = super::CapsuleSummary { thoughts: 0, actions: 0, reads: 0, searches: 0, edits: 0, commands: 0, others: 0, ..all_one };
        assert_eq!(capsule_headline(&empty), "Pensamento");
        let all_one = super::CapsuleSummary { thoughts: 1, actions: 5, reads: 1, searches: 1, edits: 1, commands: 1, others: 1, ..empty };
        assert_eq!(capsule_meta_items(&all_one), vec!["1 arquivo", "1 busca", "1 edição", "1 comando", "1 ação"]);
        crate::i18n::english_in_this_thread(true);
        assert_eq!(capsule_headline(&all_one), "Thought 1×");
        assert_eq!(capsule_meta_items(&all_one), vec!["1 file", "1 search", "1 edit", "1 command", "1 action"]);
        crate::i18n::english_in_this_thread(false);
    }

    #[test]
    fn a_group_across_hidden_turns_does_not_count_the_wait_between_them() {
        let message = |kind: &str, ts: f64| ChatEvent { kind: kind.into(), ts: Some(ts), ..call("m", "x", json!({}), ts) };
        let events = vec![
            call("c1", "Bash", json!({"command": "ls"}), 100.0), res("r1", false, 102.0),
            message("assistant_msg", 103.0), message("user_msg", 7303.0),
            call("c2", "Bash", json!({"command": "ls"}), 7304.0), res("r2", false, 7306.0),
        ];
        let parts = [Tool { call: 0, result: Some(1) }, Tool { call: 4, result: Some(5) }];
        let s = summarize_capsule(&events, &parts, |_| false, |_| false);
        assert_eq!(s.duration.map(|d| d.as_secs()), Some(6));
    }

    #[test]
    fn split_thought_headline_extracts_bold_heading_and_preserves_plain_paragraphs() {
        let (title, body) = split_thought_headline("**Mapping turn groups**\n\nIn `incremental.rs`, tools fold.");
        assert_eq!(title.as_deref(), Some("Mapping turn groups"));
        assert_eq!(body, "In `incremental.rs`, tools fold.");

        let (title, body) = split_thought_headline("## Root cause\nMissing lock on cache.");
        assert_eq!(title.as_deref(), Some("Root cause"));
        assert_eq!(body, "Missing lock on cache.");

        let (title, body) = split_thought_headline("A single plain paragraph without any heading line.");
        assert_eq!(title, None);
        assert_eq!(body, "A single plain paragraph without any heading line.");
    }

    #[test]
    fn live_preview_follows_the_end_of_a_long_thought() {
        let (title, preview) = live_preview("**Reading the queue**\nThe lock is held.");
        assert_eq!(title.as_deref(), Some("Reading the queue"));
        assert_eq!(preview, "The lock is held.");

        let long = format!("**Old heading**\n{} newest words here", "earlier text ".repeat(60));
        let (title, preview) = live_preview(&long);
        assert_eq!(title, None);
        assert!(preview.starts_with('…'));
        assert!(preview.ends_with("newest words here"));
        assert!(!preview.contains("Old heading"));
    }

    #[test]
    fn format_step_offset_and_collect_reasoning_ignore_empty_and_out_of_order() {
        assert_eq!(format_step_offset(Some(100.0), Some(104.0)).as_deref(), Some("00:04"));
        assert_eq!(format_step_offset(Some(100.0), Some(172.0)).as_deref(), Some("01:12"));
        assert_eq!(format_step_offset(Some(100.0), Some(90.0)), None);

        let events = vec![
            thought("t1", "First thought", 1.0),
            thought("t2", "   ", 2.0),
            call("c1", "Read", json!({"file_path": "/a"}), 3.0),
            thought("t3", "Second thought", 4.0),
        ];
        let parts = vec![
            Tool { call: 0, result: None },
            Tool { call: 1, result: None },
            Tool { call: 2, result: None },
            Tool { call: 3, result: None },
        ];
        assert_eq!(collect_reasoning_with_live(&events, &parts, None), "First thought\n\nSecond thought");
    }

    #[test]
    fn summarize_capsule_keeps_failed_tool_search_and_deduplicates_raw_paths() {
        let events = vec![
            call("c1", "Read", json!({"file_path": "/tmp/a b.rs"}), 1.0),
            res("r1", false, 2.0),
            call("c2", "Read", json!({"file_path": "/tmp/a  b.rs"}), 3.0),
            res("r2", false, 4.0),
            call("c3", "ToolSearch", json!({"query": "ok"}), 5.0),
            res("r3", false, 6.0),
            call("c4", "ToolSearch", json!({"query": "boom"}), 7.0),
            res("r4", true, 8.0),
            call("c5", "ToolSearch", json!({"query": "pending"}), 9.0),
        ];
        let parts = vec![
            Tool { call: 0, result: Some(1) },
            Tool { call: 2, result: Some(3) },
            Tool { call: 4, result: Some(5) },
            Tool { call: 6, result: Some(7) },
            Tool { call: 8, result: None },
        ];
        let s = summarize_capsule(&events, &parts, |_| false, |_| false);
        assert_eq!(s.reads, 2, "caminhos com quantidade diferente de espaços são arquivos distintos");
        assert_eq!((s.actions, s.failed), (4, 1), "ToolSearch com sucesso fica oculto; pendente e com falha entram");
        assert!(super::is_hidden_tool(&events, parts[2], |_| false));
        assert!(!super::is_hidden_tool(&events, parts[3], |_| false));
        crate::i18n::english_in_this_thread(false);
        assert_eq!(super::done_so_far(&events, &parts[..1], |_| false, |_| false), vec!["1 arquivo"]);
        assert!(super::done_so_far(&events, &[Tool { call: 0, result: None }], |_| false, |_| false).is_empty(), "a chamada em curso não conta como feita");
        let s = summarize_capsule(&events, &parts, |_| false, |_| true);
        assert_eq!(s.memories, 3, "só a gravação sem falha conta: a busca oculta e a que falhou ficam de fora");
        assert!(!super::is_hidden_tool(&events, parts[4], |_| false));
        assert_eq!(
            super::flat_preview("**Plano**\n\nConsultar `config.rs` e **validar** [o doc](https://x.dev)."),
            "Plano Consultar config.rs e validar o doc."
        );
    }

    #[test]
    fn should_follow_bottom_tracks_overflow_and_respects_user_scrolling_up() {
        // Sem overflow: acompanha para já nascer no fim quando estourar o limite.
        assert!(super::should_follow_bottom(0., 0.));
        // No fim ou perto dele: continua acompanhando.
        assert!(super::should_follow_bottom(300., -300.));
        assert!(super::should_follow_bottom(300., -260.));
        // Pessoa rolou para cima para ler os primeiros pensamentos: respeita a posição dela.
        assert!(!super::should_follow_bottom(300., -200.));
        assert!(!super::should_follow_bottom(300., 0.));
    }
}
