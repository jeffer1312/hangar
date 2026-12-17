//! Cartão de leitura das ferramentas de memória do Hangar dentro da conversa: a nota guardada, lida ou esquecida e as
//! achadas na busca, no lugar da entrada e do resultado crus. Resultado com erro ou fora do formato fica na vista crua.
use super::*;
use crate::motion;
use serde::Deserialize;
use serde_json::Map;

/// Largura máxima de leitura do cartão.
const READING_WIDTH: f32 = 820.;
/// A serifa embutida no app (`assets/fonts/source-serif-4`).
const TITLE_FONT: &str = "Source Serif 4";
/// Teto do "Em uma frase", em caracteres.
const SENTENCE_MAX: usize = 200;
/// Caracteres do corpo que a prévia de duas linhas da busca chega a juntar.
const PREVIEW_CHARS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryAction { Save, Read, Search, Forget }

pub(crate) fn memory_action(name: Option<&str>) -> Option<MemoryAction> {
    Some(match conversation::hangar_tool(name)? {
        "memory_save" => MemoryAction::Save,
        "memory_read" => MemoryAction::Read,
        "memory_search" => MemoryAction::Search,
        "memory_forget" => MemoryAction::Forget,
        _ => return None,
    })
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct MemoryNote {
    pub id: String,
    #[serde(default)]
    pub revision: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub kind: String,
    /// Só nas camadas e na busca; a nota do projeto lida ou guardada vem sem.
    #[serde(default)]
    pub layer: Option<String>,
}

/// Uma das notas parecidas que o `memory_save` devolve em `related`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct RelatedNote {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub layer: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MemoryView {
    Note { note: MemoryNote, related: Vec<RelatedNote> },
    Search { query: String, notes: Vec<MemoryNote> },
    Forgot { id: String },
}

/// O que o cartão mostra a partir do resultado da ferramenta; formato que não bate, `None`.
pub(crate) fn memory_view(action: MemoryAction, input: Option<&Map<String, Value>>, result: &str) -> Option<MemoryView> {
    let value = super::page_card::result_value(result)?;
    match action {
        MemoryAction::Save | MemoryAction::Read => {
            #[derive(Deserialize)]
            struct Out { note: MemoryNote, #[serde(default)] related: Vec<RelatedNote> }
            let Out { note, related } = serde_json::from_value(value).ok()?;
            (!note.id.trim().is_empty()).then_some(MemoryView::Note { note, related })
        }
        MemoryAction::Search => {
            #[derive(Deserialize)]
            struct Out { notes: Vec<MemoryNote> }
            let query = input.and_then(|i| i.get("query")).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
            Some(MemoryView::Search { query, notes: serde_json::from_value::<Out>(value).ok()?.notes })
        }
        MemoryAction::Forget => {
            if value.get("deleted").and_then(Value::as_bool) != Some(true) { return None; }
            let id = value.get("id").and_then(Value::as_str).or_else(|| input?.get("id")?.as_str())?;
            Some(MemoryView::Forgot { id: id.to_owned() })
        }
    }
}

/// `memory_save` que gravou uma nota: conta no resumo fechado do grupo.
pub(super) fn saved_note(call: &ChatEvent, result: Option<&ChatEvent>) -> bool {
    memory_action(call.tool_name.as_deref()) == Some(MemoryAction::Save)
        && result.is_some_and(|r| r.is_error != Some(true)
            && r.result.as_deref().and_then(|text| memory_view(MemoryAction::Save, None, text)).is_some())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryLayer { Project, Personal, Knowledge }

impl MemoryLayer {
    /// A camada pelo campo `layer` do servidor; sem ele, pelo prefixo do id (`pessoal:`, `conhecimento:`).
    pub(crate) fn of(id: &str, layer: Option<&str>) -> Self {
        match layer {
            Some("pessoal") => Self::Personal,
            Some("conhecimento") => Self::Knowledge,
            Some(_) => Self::Project,
            None if id.starts_with("pessoal:") => Self::Personal,
            None if id.starts_with("conhecimento:") => Self::Knowledge,
            None => Self::Project,
        }
    }

    /// Como o servidor escreve a camada.
    pub(crate) fn wire(self) -> &'static str {
        match self { Self::Project => "projeto", Self::Personal => "pessoal", Self::Knowledge => "conhecimento" }
    }

    fn short(self) -> String {
        tr(match self {
            Self::Project => "tool_memory_layer_short_project",
            Self::Personal => "tool_memory_layer_short_personal",
            Self::Knowledge => "tool_memory_layer_short_knowledge",
        })
    }
}

/// O tema da nota de conhecimento: `conhecimento:<tema>/<slug>`.
fn knowledge_topic(id: &str) -> Option<&str> {
    id.strip_prefix("conhecimento:")?.split_once('/').map(|(topic, _)| topic).filter(|topic| !topic.is_empty())
}

/// "Memória do projeto hangar", "Memória pessoal", "Conhecimento · rust".
pub(crate) fn place_line(layer: MemoryLayer, id: &str, project: Option<&str>) -> String {
    match layer {
        MemoryLayer::Project => match project.filter(|p| !p.is_empty()) {
            Some(name) => tr("tool_memory_layer_project").replace("{projeto}", name),
            None => tr("tool_memory_layer_project_bare"),
        },
        MemoryLayer::Personal => tr("tool_memory_layer_personal"),
        MemoryLayer::Knowledge => match knowledge_topic(id) {
            Some(topic) => tr("tool_memory_layer_knowledge").replace("{tema}", topic),
            None => tr("tool_memory_layer_knowledge_bare"),
        },
    }
}

/// O tipo da nota no singular, como a página Memória o escreve.
pub(crate) fn kind_label(kind: &str) -> String {
    tr(match kind {
        "decision" => "memory_page_kind_decision",
        "solution" => "memory_page_kind_solution",
        "summary" => "memory_page_kind_summary",
        _ => "memory_page_kind_note",
    })
}

/// A última pasta do caminho da sessão: o nome do projeto no cartão.
fn folder_name(cwd: &str) -> Option<&str> {
    cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|name| !name.is_empty())
}

/// O primeiro parágrafo de texto do corpo, sem títulos, cercas de código nem tabelas; item de lista vale sozinho.
fn first_paragraph(body: &str) -> String {
    let mut fence = false;
    let mut lines: Vec<&str> = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fence = !fence;
            if lines.is_empty() { continue } else { break }
        }
        if fence { continue; }
        let rule = line.chars().all(|c| matches!(c, '-' | '*' | '_' | '='));
        if line.is_empty() || line.starts_with('#') || line.starts_with('|') || rule {
            if lines.is_empty() { continue } else { break }
        }
        let item = ["- ", "* ", "+ "].iter().any(|m| line.starts_with(m))
            || line.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if item && !lines.is_empty() { break; }
        lines.push(line);
        if item { break; }
    }
    lines.join("\n")
}

fn flatten(markdown: &str) -> String {
    super::capsule_look::strip_markdown_inline(markdown).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Em uma frase": a primeira frase do corpo sem markdown, até `SENTENCE_MAX` caracteres, cortada na palavra.
pub(crate) fn one_sentence(body: &str) -> Option<String> {
    let mut flat = flatten(&first_paragraph(body));
    // O número do item de lista, que o markdown inline não tira ("1. Texto").
    if let Some((n, rest)) = flat.split_once(". ") && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
        flat = rest.to_owned();
    }
    let chars: Vec<char> = flat.chars().collect();
    let end = (0..chars.len())
        .find(|&i| matches!(chars[i], '.' | '!' | '?' | '…') && chars.get(i + 1).is_none_or(|n| n.is_whitespace()))
        .map_or(chars.len(), |i| i + 1);
    let sentence: String = chars[..end].iter().collect();
    let sentence = sentence.trim();
    if sentence.is_empty() { return None; }
    if sentence.chars().count() <= SENTENCE_MAX { return Some(sentence.to_owned()); }
    let cut: String = sentence.chars().take(SENTENCE_MAX).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    Some(format!("{}…", cut.trim_end_matches([',', ';', ':', ' ', '.'])))
}

/// O começo do texto da nota para a prévia de duas linhas da busca.
fn preview(body: &str) -> String {
    let end = body.char_indices().nth(PREVIEW_CHARS * 2).map_or(body.len(), |(i, _)| i);
    flatten(&body[..end]).chars().take(PREVIEW_CHARS).collect()
}

/// "guardou há 5 min"; sem hora, só o verbo.
fn did(key: &str, ts: Option<f64>) -> String {
    let when = ts.map(|ts| super::side::ago(super::side::now_seconds() - ts)).unwrap_or_default();
    tr(key).replace("{quando}", &when).trim().to_owned()
}

pub(super) fn raw_key(row: &str, call: &str) -> String { format!("{row}#memory-raw-{call}") }

fn item_key(row: &str, call: &str, n: usize) -> String { format!("{row}#memory-item-{call}-{n}") }

fn copy_note(note: &MemoryNote) -> String { format!("# {}\n\n{}", note.title, note.body.trim()) }

fn frame() -> Div {
    div().w_full().flex().flex_col().px(px(20.)).pt(px(16.)).pb(px(12.)).rounded(px(14.))
        .bg(theme::raised()).border_1().border_color(theme::border())
}

fn tag(label: String, danger: bool) -> Div {
    let (ink, base) = if danger { (theme::danger_text(), theme::danger()) } else { (theme::accent_text(), theme::accent()) };
    div().flex_shrink_0().px(px(9.)).py(px(2.)).rounded_full().bg(base.opacity(0.15))
        .text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(ink).child(label)
}

fn top_line(tag: Div, meta: String, danger: bool) -> Div {
    div().flex().items_center().gap(px(8.))
        .child(chrome::MemoryMark::icon(15., if danger { theme::danger_text() } else { theme::accent_text() }))
        .child(tag)
        .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(meta))
}

fn title(text: String) -> Div {
    div().mt(px(9.)).font_family(TITLE_FONT).text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.25))
        .text_color(theme::text()).whitespace_normal().child(text)
}

fn sentence_box(text: String) -> Div {
    div().mt(px(12.)).px(px(13.)).py(px(9.)).border_l_2().border_color(theme::accent()).bg(theme::accent().opacity(0.08))
        .rounded_tr(px(9.)).rounded_br(px(9.)).flex().flex_col().gap(px(2.))
        .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text())
            .child(tr("tool_memory_in_one_sentence").to_uppercase()))
        .child(div().text_size(px(14.5)).line_height(relative(1.55)).text_color(theme::text()).whitespace_normal().child(text))
}

fn prose(id: String, body: String, cx: &App) -> Div {
    div().min_w_0().text_size(px(14.5)).line_height(relative(1.65)).text_color(theme::body_text())
        .child(gpui_kit::base::TextView::markdown(SharedString::from(id), body).selectable(true).scrollable(false).style(theme::conversation_markdown(cx)))
}

fn link(id: String, label: String, color: Hsla) -> Stateful<Div> {
    div().id(SharedString::from(id)).flex_shrink_0().text_size(px(12.5)).text_color(color).cursor_pointer()
        .hover(|s| s.text_color(theme::text())).child(label)
}

/// Entrada curta do que abre (o item da busca), parada com movimento reduzido.
#[derive(IntoElement)]
struct Reveal { id: SharedString, child: AnyElement }

impl RenderOnce for Reveal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = motion::enter(self.id, motion::PAGE_TOGGLE, window, cx);
        div().relative().opacity(t).when(!cx.reduce_motion(), |el| el.top(px(-4. * (1. - t)))).child(self.child)
    }
}

/// "Copiar texto", que vira "Copiado" por um instante.
#[derive(IntoElement)]
struct CopyLink { id: SharedString, text: String }

impl RenderOnce for CopyLink {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state(self.id.clone(), cx, |_, _| (false, 0u64));
        let done = copied.read(cx).0;
        let text = self.text;
        let (label, color) = if done { (tr("tool_memory_copied"), theme::accent_text()) } else { (tr("tool_memory_copy"), theme::muted()) };
        link(self.id.to_string(), label, color).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            let epoch = copied.update(cx, |state, cx| {
                *state = (true, state.1.wrapping_add(1));
                cx.notify();
                state.1
            });
            let copied = copied.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_millis(1500)).await;
                let _ = copied.update(cx, |state, cx| if state.1 == epoch { state.0 = false; cx.notify(); });
            }).detach();
        })
    }
}

impl Hangar {
    /// A ferramenta de memória com resultado que se lê: a ação e o que mostrar. Erro ou formato estranho: `None`.
    pub(super) fn memory_reading(&self, tool: Tool) -> Option<(MemoryAction, MemoryView)> {
        let call = &self.chat.events[tool.call];
        let action = memory_action(call.tool_name.as_deref())?;
        let result = &self.chat.events[tool.result?];
        if result.is_error == Some(true) { return None; }
        Some((action, memory_view(action, call.tool_input.as_ref(), result.result.as_deref()?)?))
    }

    /// "Ver como cartão" em cima da vista crua de uma ferramenta de memória.
    pub(super) fn memory_card_link(&self, row: &str, call: &str, cx: &mut Context<Self>) -> Div {
        let key = raw_key(row, call);
        div().flex().child(link(format!("memory-card-{call}"), tr("tool_memory_card"), theme::muted())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx))))
    }

    fn memory_open(&self, id: String, label: String, layer: MemoryLayer, note: String, color: Hsla, cx: &mut Context<Self>) -> Stateful<Div> {
        let cwd = self.selected.as_ref().and_then(|s| s.cwd.clone());
        link(id, label, color)
            .on_click(cx.listener(move |this, _, window, cx| this.memory_open_note(layer.wire(), note.clone(), cwd.clone(), window, cx)))
    }

    /// O cartão de leitura no lugar da entrada e do resultado crus.
    pub(super) fn render_memory_card(&mut self, tool: Tool, row: &str, action: MemoryAction, view: MemoryView, cx: &mut Context<Self>) -> Div {
        let call = self.chat.events[tool.call].id.clone();
        let ts = tool.result.and_then(|i| self.chat.events[i].ts).or(self.chat.events[tool.call].ts);
        let project = self.selected.as_ref().and_then(|s| s.cwd.as_deref()).and_then(folder_name).map(str::to_owned);
        let (card, open, copy) = match view {
            MemoryView::Note { note, related } => {
                let layer = MemoryLayer::of(&note.id, note.layer.as_deref());
                let verb = match action {
                    MemoryAction::Read => "tool_memory_did_read",
                    _ if note.revision > 1 => "tool_memory_did_update",
                    _ => "tool_memory_did_save",
                };
                let meta = format!("{} · {}", place_line(layer, &note.id, project.as_deref()), did(verb, ts));
                let related_el = (!related.is_empty()).then(|| {
                    let links: Vec<Stateful<Div>> = related.into_iter().enumerate().map(|(n, r)| {
                        let layer = MemoryLayer::of(&r.id, r.layer.as_deref());
                        self.memory_open(format!("memory-related-{call}-{n}"), r.title, layer, r.id, theme::body_text(), cx).underline()
                    }).collect();
                    div().mt(px(4.)).pt(px(9.)).border_t_1().border_color(theme::border()).flex().flex_wrap().items_center()
                        .gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
                        .child(tr("tool_memory_linked")).children(links)
                });
                let card = frame()
                    .child(top_line(tag(kind_label(&note.kind), false), meta, false))
                    .child(title(note.title.clone()))
                    .children(one_sentence(&note.body).map(sentence_box))
                    .when(!note.body.trim().is_empty(), |el| el.child(prose(format!("memory-card-body-{call}"), note.body.clone(), cx).mt(px(14.))))
                    .children(related_el);
                let open = self.memory_open(format!("memory-open-{call}"), tr("tool_memory_open"), layer, note.id.clone(), theme::muted(), cx);
                (card, Some(open), copy_note(&note))
            }
            MemoryView::Search { query, notes } => {
                let meta = format!("{} · {}", rows::counted("tool_memory_found", notes.len()), did("tool_memory_did_search", ts));
                let heading = if query.is_empty() { tr("tool_memory_search_all") } else { query };
                let copy = notes.iter().map(copy_note).collect::<Vec<_>>().join("\n\n---\n\n");
                let empty = notes.is_empty();
                let items: Vec<Div> = notes.into_iter().enumerate().map(|(n, note)| self.memory_search_item(row, &call, n, note, cx)).collect();
                let card = frame().child(top_line(tag(tr("tool_memory_search_tag"), false), meta, false)).child(title(heading))
                    .when(empty, |el| el.child(div().mt(px(10.)).text_size(px(14.)).text_color(theme::muted()).child(tr("tool_memory_search_empty"))))
                    .when(!empty, |el| el.child(div().mt(px(10.)).flex().flex_col().children(items)));
                (card, None, copy)
            }
            MemoryView::Forgot { id } => {
                let layer = MemoryLayer::of(&id, None);
                let meta = format!("{} · {}", place_line(layer, &id, project.as_deref()), did("tool_memory_did_forget", ts));
                let card = frame()
                    .child(top_line(tag(tr("tool_memory_forgot"), true), meta, true))
                    .child(title(id.clone()))
                    .child(div().mt(px(8.)).text_size(px(14.)).text_color(theme::muted()).whitespace_normal().child(tr("tool_memory_forgot_note")));
                (card, None, id)
            }
        };
        let raw = raw_key(row, &call);
        let links = div().flex().items_center().gap(px(18.)).px(px(2.))
            .children(open)
            .child(CopyLink { id: SharedString::from(format!("memory-copy-{call}")), text: copy })
            .child(div().flex_1())
            .child(link(format!("memory-raw-{call}"), tr("tool_memory_raw"), theme::faint())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(raw.clone(), cx))));
        div().w_full().max_w(px(READING_WIDTH)).pt(px(4.)).pb(px(8.)).flex().flex_col().gap(px(9.)).child(card).child(links)
    }

    /// Uma nota achada na busca: título, camada · tipo · versão e o começo do texto; aberta, o corpo inteiro.
    fn memory_search_item(&self, row: &str, call: &str, n: usize, note: MemoryNote, cx: &mut Context<Self>) -> Div {
        let key = item_key(row, call, n);
        let open = self.expanded.contains(&key);
        let layer = MemoryLayer::of(&note.id, note.layer.as_deref());
        let mut meta = vec![layer.short(), kind_label(&note.kind)];
        if note.revision > 0 { meta.push(tr("tool_memory_version").replace("{n}", &note.revision.to_string())); }
        let has_body = !note.body.trim().is_empty();
        let head = div().id(SharedString::from(format!("memory-item-{call}-{n}"))).py(px(10.)).flex().items_start().gap(px(10.)).cursor_pointer()
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(note.title.clone()))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(meta.join(" · ")))
                .when(!open && has_body, |el| el.child(div().mt(px(2.)).text_size(px(13.5)).line_height(relative(1.5))
                    .text_color(theme::muted()).line_clamp(2).text_ellipsis().child(preview(&note.body)))))
            .child(div().pt(px(3.)).child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        let body = open.then(|| {
            let link = self.memory_open(format!("memory-open-{call}-{n}"), tr("tool_memory_open"), layer, note.id.clone(), theme::muted(), cx);
            Reveal {
                id: SharedString::from(format!("memory-reveal-{call}-{n}")),
                child: div().pb(px(12.)).flex().flex_col().gap(px(8.))
                    .when(has_body, |el| el.child(prose(format!("memory-item-body-{call}-{n}"), note.body.clone(), cx)))
                    .child(div().flex().child(link)).into_any_element(),
            }
        });
        div().border_t_1().border_color(theme::border()).flex().flex_col().child(head).children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatEvent, Map, MemoryAction, MemoryLayer, MemoryNote, MemoryView, SENTENCE_MAX, Value, folder_name, memory_action, memory_view,
        one_sentence, place_line, saved_note};
    use serde_json::json;

    fn input(value: Value) -> Map<String, Value> { value.as_object().cloned().unwrap() }

    #[test]
    fn memory_action_reads_the_four_tools_from_any_hangar_prefix() {
        assert_eq!(memory_action(Some("mcp__hangar__memory_save")), Some(MemoryAction::Save));
        assert_eq!(memory_action(Some("hangar.memory_read")), Some(MemoryAction::Read));
        assert_eq!(memory_action(Some("hangar/memory_search")), Some(MemoryAction::Search));
        assert_eq!(memory_action(Some("mcp__hangar__memory_forget")), Some(MemoryAction::Forget));
        for name in ["mcp__hangar__html_render", "mcp__other__memory_save", "memory_save", "Read"] {
            assert_eq!(memory_action(Some(name)), None, "{name}");
        }
    }

    #[test]
    fn memory_view_reads_save_search_and_forget_results() {
        let saved = concat!(r#"{"note": {"id": "decisions/cartao", "revision": 1, "title": "Cartão", "body": "Texto.", "kind": "decision","#,
            r#""evidence": null, "pinned": false, "validity": "current", "updated_at": "2026-12-17T00:00:00Z", "links": [], "backlinks": []},"#,
            r#""related": [{"id": "pessoal:x", "title": "X", "layer": "pessoal", "link": "../x.md"}]}"#);
        let Some(MemoryView::Note { note, related }) = memory_view(MemoryAction::Save, None, saved) else { panic!("nota") };
        assert_eq!((note.title.as_str(), note.kind.as_str(), related.len()), ("Cartão", "decision", 1));
        // MCP em blocos de texto e o CallToolResult inteiro do Codex.
        let blocks = json!([{"type": "text", "text": saved}]).to_string();
        assert!(memory_view(MemoryAction::Save, None, &blocks).is_some());
        let codex = json!({"content": [{"type": "text", "text": saved}], "structuredContent": {}}).to_string();
        assert!(memory_view(MemoryAction::Read, None, &codex).is_some());

        let found = r#"{"notes": [{"id": "a", "revision": 2, "title": "A", "body": "b", "kind": "note", "layer": "projeto", "snippet": ""}]}"#;
        let query = input(json!({"query": " cartão "}));
        assert_eq!(memory_view(MemoryAction::Search, Some(&query), found),
            Some(MemoryView::Search { query: "cartão".into(), notes: vec![MemoryNote { id: "a".into(), revision: 2, title: "A".into(),
                body: "b".into(), kind: "note".into(), layer: Some("projeto".into()) }] }));

        let forget_input = input(json!({"id": "notes/velha", "expected_revision": 3}));
        assert_eq!(memory_view(MemoryAction::Forget, Some(&forget_input), r#"{"deleted": true}"#), Some(MemoryView::Forgot { id: "notes/velha".into() }));
        assert_eq!(memory_view(MemoryAction::Forget, None, r#"{"deleted": true, "id": "pessoal:x"}"#), Some(MemoryView::Forgot { id: "pessoal:x".into() }));
    }

    #[test]
    fn memory_view_falls_back_when_the_result_does_not_match() {
        assert_eq!(memory_view(MemoryAction::Save, None, "erro_conflito: revisão mudou"), None);
        assert_eq!(memory_view(MemoryAction::Save, None, r#"{"notes": []}"#), None);
        assert_eq!(memory_view(MemoryAction::Read, None, r#"{"note": {"id": " ", "title": "t"}}"#), None);
        assert_eq!(memory_view(MemoryAction::Search, None, r#"{"note": {}}"#), None);
        assert_eq!(memory_view(MemoryAction::Forget, None, r#"{"deleted": false, "id": "x"}"#), None);
        assert_eq!(memory_view(MemoryAction::Forget, None, r#"{"deleted": true}"#), None, "sem id na resposta nem na entrada");
    }

    #[test]
    fn saved_note_counts_only_a_save_that_wrote() {
        let call = ChatEvent { kind: "tool_use".into(), id: "c".into(), tool_name: Some("mcp__hangar__memory_save".into()), ..Default::default() };
        let ok = ChatEvent { kind: "tool_result".into(), id: "r".into(), result: Some(r#"{"note": {"id": "n", "title": "T"}}"#.into()), ..Default::default() };
        assert!(saved_note(&call, Some(&ok)));
        assert!(!saved_note(&call, None));
        assert!(!saved_note(&call, Some(&ChatEvent { is_error: Some(true), ..ok.clone() })));
        assert!(!saved_note(&call, Some(&ChatEvent { result: Some("erro".into()), ..ok.clone() })));
        let read = ChatEvent { tool_name: Some("mcp__hangar__memory_read".into()), ..call };
        assert!(!saved_note(&read, Some(&ok)));
    }

    #[test]
    fn one_sentence_takes_the_first_sentence_without_markdown() {
        assert_eq!(one_sentence("# Título\n\nChamadas de **memória** aparecem [amigáveis](x). Segunda frase.").as_deref(),
            Some("Chamadas de memória aparecem amigáveis."));
        assert_eq!(one_sentence("```rust\nlet a = 1;\n```\nUsa `cargo test` sempre").as_deref(), Some("Usa cargo test sempre"));
        assert_eq!(one_sentence("- Primeiro item.\n- Segundo item.").as_deref(), Some("Primeiro item."));
        assert_eq!(one_sentence("1. Passo um, depois o resto\n2. Passo dois").as_deref(), Some("Passo um, depois o resto"));
        assert_eq!(one_sentence("Versão 1.2 do app saiu hoje. Mais.").as_deref(), Some("Versão 1.2 do app saiu hoje."));
        assert_eq!(one_sentence("  \n# Só título\n"), None);
        let long = format!("{} fim.", "palavra ".repeat(60));
        let cut = one_sentence(&long).unwrap();
        assert!(cut.ends_with('…') && cut.chars().count() <= SENTENCE_MAX + 1, "{cut}");
        assert!(!cut.contains("palavr…"), "corta na palavra: {cut}");
    }

    #[test]
    fn layer_and_place_line_follow_the_server_layer_and_the_id() {
        assert_eq!(MemoryLayer::of("decisions/x", None), MemoryLayer::Project);
        assert_eq!(MemoryLayer::of("decisions/x", Some("projeto")), MemoryLayer::Project);
        assert_eq!(MemoryLayer::of("pessoal:x", None), MemoryLayer::Personal);
        assert_eq!(MemoryLayer::of("x", Some("conhecimento")), MemoryLayer::Knowledge);
        assert!(place_line(MemoryLayer::Project, "x", Some("hangar")).contains("hangar"));
        assert_ne!(place_line(MemoryLayer::Project, "x", None), place_line(MemoryLayer::Project, "x", Some("hangar")));
        assert!(place_line(MemoryLayer::Knowledge, "conhecimento:rust/erros", None).contains("rust"));
        assert!(!place_line(MemoryLayer::Knowledge, "conhecimento:", None).contains('·'));
        assert_eq!(folder_name("/home/j/hangar/"), Some("hangar"));
        assert_eq!(folder_name("C:\\src\\app"), Some("app"));
    }
}
