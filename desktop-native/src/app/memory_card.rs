//! Cartão de leitura das ferramentas de memória do Hangar dentro da conversa: a nota guardada, lida ou esquecida e as
//! achadas na busca, no lugar da entrada e do resultado crus. Resultado com erro ou fora do formato fica na vista crua.
use super::*;
use super::settings::memory_page::{detail::entering, notes::kind_key};
use serde::Deserialize;
use serde_json::Map;
use std::rc::Rc;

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

/// O ícone da ação, como asset; `updated`: o `memory_save` revisou uma nota que já existia (revisão > 1).
pub(crate) fn memory_glyph(action: MemoryAction, updated: bool) -> &'static str {
    match action {
        MemoryAction::Save if updated => crate::GLYPH_MEMORY_UPDATE,
        MemoryAction::Save => crate::GLYPH_MEMORY_SAVE,
        MemoryAction::Read => crate::GLYPH_MEMORY_READ,
        MemoryAction::Search => crate::GLYPH_MEMORY_SEARCH,
        MemoryAction::Forget => crate::GLYPH_MEMORY_FORGET,
    }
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

/// O projeto da nota da camada de projeto, no topo do resultado do `memory_save` e do `memory_read`; o `id` é o mesmo
/// de `/api/memory/places`. Servidor antigo não manda.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct NoteProject {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MemoryView {
    Note { note: MemoryNote, related: Vec<RelatedNote>, project: Option<NoteProject> },
    Search { query: String, notes: Vec<MemoryNote> },
    Forgot { id: String },
}

/// O que o cartão mostra a partir do resultado da ferramenta; formato que não bate, `None`.
pub(crate) fn memory_view(action: MemoryAction, input: Option<&Map<String, Value>>, result: &str) -> Option<MemoryView> {
    let value = super::page_card::result_value(result)?;
    match action {
        MemoryAction::Save | MemoryAction::Read => {
            #[derive(Deserialize)]
            struct Out { note: MemoryNote, #[serde(default)] related: Vec<RelatedNote>, #[serde(default)] project: Option<Value> }
            let Out { note, related, project } = serde_json::from_value(value).ok()?;
            if note.id.trim().is_empty() { return None; }
            // Projeto fora do formato não derruba o cartão: fica o rótulo pela pasta da sessão, como no servidor antigo.
            let project = project.filter(|_| MemoryLayer::of(&note.id, note.layer.as_deref()) == MemoryLayer::Project)
                .and_then(|p| serde_json::from_value::<NoteProject>(p).ok())
                .filter(|p| !p.id.trim().is_empty());
            Some(MemoryView::Note { note, related, project })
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

/// O cartão já lido: a vista, o "Em uma frase" da nota e as prévias da busca, montados uma vez no `prepare_tools`.
#[derive(Debug)]
pub(crate) struct MemoryCard {
    action: MemoryAction,
    view: MemoryView,
    sentence: Option<String>,
    previews: Vec<String>,
}

impl MemoryCard {
    /// A ferramenta de memória com resultado que se lê. Erro ou formato estranho: `None`, e fica a vista crua.
    pub(crate) fn read(call: &ChatEvent, result: &ChatEvent) -> Option<Self> {
        let action = memory_action(call.tool_name.as_deref())?;
        if result.is_error == Some(true) { return None; }
        let view = memory_view(action, call.tool_input.as_ref(), result.result.as_deref()?)?;
        let sentence = match &view { MemoryView::Note { note, .. } => one_sentence(&note.body), _ => None };
        let previews = match &view { MemoryView::Search { notes, .. } => notes.iter().map(|n| preview(&n.body)).collect(), _ => Vec::new() };
        Some(Self { action, view, sentence, previews })
    }

    /// O tamanho aproximado do texto guardado, para a conta do cache da sessão.
    pub(crate) fn bytes(&self) -> usize {
        let texts = match &self.view {
            MemoryView::Note { note, related, project } => note.body.len() + note.title.len()
                + related.iter().map(|r| r.id.len() + r.title.len()).sum::<usize>() + project.as_ref().map_or(0, |p| p.id.len() + p.label.len()),
            MemoryView::Search { query, notes } => query.len() + notes.iter().map(|n| n.body.len() + n.title.len() + n.id.len()).sum::<usize>(),
            MemoryView::Forgot { id } => id.len(),
        };
        texts + self.sentence.as_ref().map_or(0, String::len) + self.previews.iter().map(String::len).sum::<usize>()
    }

    /// O texto do "Copiar": a nota, as achadas separadas por `---` ou o id esquecido.
    fn copy_text(&self) -> String {
        match &self.view {
            MemoryView::Note { note, .. } => copy_note(note),
            MemoryView::Search { notes, .. } => notes.iter().map(copy_note).collect::<Vec<_>>().join("\n\n---\n\n"),
            MemoryView::Forgot { id } => id.clone(),
        }
    }
}

/// A revisão da nota que o `memory_save` gravou; `None` quando não gravou. Gravada, conta no resumo fechado do grupo.
pub(super) fn saved_revision(call: &ChatEvent, result: Option<&ChatEvent>) -> Option<u64> {
    if memory_action(call.tool_name.as_deref()) != Some(MemoryAction::Save) { return None; }
    let text = result.filter(|r| r.is_error != Some(true))?.result.as_deref()?;
    match memory_view(MemoryAction::Save, None, text)? { MemoryView::Note { note, .. } => Some(note.revision), _ => None }
}

/// O `memory_save` revisou uma nota que já existia: a linha mostra o ícone de atualizar.
pub(super) fn updated_note(call: &ChatEvent, result: Option<&ChatEvent>) -> bool {
    saved_revision(call, result).is_some_and(|revision| revision > 1)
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

/// O cartão lido da chamada, no `prepared`.
pub(super) fn memory_key(call: &str) -> String { format!("{call}:memory") }

/// O sim/não do `memory_save` que gravou, no `prepared`; pela chave do resultado, como as linhas.
pub(super) fn saved_key(result: &str) -> String { format!("{result}:saved") }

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

fn top_line(glyph: &'static str, tag: Div, meta: String, danger: bool) -> Div {
    div().flex().items_center().gap(px(8.))
        .child(chrome::memory_mark(glyph, 15., if danger { theme::danger_text() } else { theme::accent_text() }))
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
        .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent())
            .child(tr("tool_memory_in_one_sentence").to_uppercase()))
        .child(div().text_size(px(14.5)).line_height(relative(1.55)).text_color(theme::text()).whitespace_normal().child(text))
}

fn prose(id: String, body: String, cx: &App) -> Div {
    div().min_w_0().text_size(px(14.5)).line_height(relative(1.65)).text_color(theme::body_text())
        .child(gpui_kit::base::TextView::markdown(SharedString::from(id), body).selectable(true).scrollable(false).on_link_click(super::open_web_link).style(theme::conversation_markdown(cx)))
}

/// Na pele Terminal, o clique no controle não chega ao corpo, que recolheria a ferramenta.
fn control(row: &str, id: &str, el: impl IntoElement) -> AnyElement {
    super::terminal_look::tool_body_control(appearance::get().tool_look, &format!("{row}:{id}"), el)
}

/// Ação do cartão: no Tab e no Enter/Espaço como botão; o foco pelo teclado ganha o sublinhado.
fn link(id: String, label: String, color: Hsla) -> Stateful<Div> {
    div().id(SharedString::from(id)).flex_shrink_0().text_size(px(12.5)).text_color(color).cursor_pointer()
        .focusable().tab_stop(true).role(Role::Button).aria_label(label.clone())
        .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()).underline()).child(label)
}

/// A nota é da máquina da conversa; a página Memória lê a máquina ativa. Sem saber uma das duas, não há o que barrar.
fn note_on_memory_machine(note: Option<&str>, memory: Option<&str>) -> bool {
    match (note, memory) { (Some(note), Some(memory)) => note == memory, _ => true }
}

/// A entrada do item aberto da busca, a mesma da página Memória: o desenho da conversa não recebe a janela.
#[derive(IntoElement)]
struct Reveal { id: SharedString, child: Div }

impl RenderOnce for Reveal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement { entering(self.id, self.child, window, cx) }
}

/// "Copiar texto", que vira "Copiado" por um instante; o texto só é montado no clique.
#[derive(IntoElement)]
struct CopyLink { id: SharedString, card: Rc<MemoryCard> }

impl RenderOnce for CopyLink {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state(self.id.clone(), cx, |_, _| (false, 0u64));
        let done = copied.read(cx).0;
        let card = self.card;
        let (label, color) = if done { (tr("tool_memory_copied"), theme::accent_text()) } else { (tr("tool_memory_copy"), theme::muted()) };
        link(self.id.to_string(), label, color).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(card.copy_text()));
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
    /// O cartão da ferramenta de memória, lido no `prepare_tools`; faltando, lê aqui sem guardar.
    pub(super) fn memory_reading(&self, tool: Tool) -> Option<Rc<MemoryCard>> {
        let call = &self.chat.events[tool.call];
        memory_action(call.tool_name.as_deref())?;
        let result = &self.chat.events[tool.result?];
        match self.prepared.get(&memory_key(&call.id)) {
            Some(Prepared::Memory(card)) => card.clone(),
            _ => MemoryCard::read(call, result).map(Rc::new),
        }
    }

    /// A revisão que o `memory_save` gravou, conferida no `prepare_tools`; faltando, confere aqui sem guardar.
    fn memory_saved_revision(&self, tool: Tool) -> Option<u64> {
        let call = &self.chat.events[tool.call];
        if memory_action(call.tool_name.as_deref()) != Some(MemoryAction::Save) { return None; }
        let result = &self.chat.events[tool.result?];
        match self.prepared.get(&saved_key(&result.id)) {
            Some(Prepared::Saved(revision)) => *revision,
            _ => saved_revision(call, Some(result)),
        }
    }

    /// `memory_save` que gravou.
    pub(super) fn memory_saved(&self, tool: Tool) -> bool { self.memory_saved_revision(tool).is_some() }

    /// `memory_save` que revisou uma nota que já existia.
    pub(super) fn memory_updated(&self, tool: Tool) -> bool { self.memory_saved_revision(tool).is_some_and(|revision| revision > 1) }

    /// "Ver como cartão" em cima da vista crua de uma ferramenta de memória.
    pub(super) fn memory_card_link(&self, row: &str, call: &str, cx: &mut Context<Self>) -> Div {
        let key = raw_key(row, call);
        let card = link(format!("memory-card-{call}"), tr("tool_memory_card"), theme::muted())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        div().flex().child(control(row, &format!("memory-card-{call}"), card))
    }

    /// `project`: o id do projeto que o resultado trouxe; sem ele, a página acha o projeto pela pasta da sessão.
    fn memory_open(&self, id: String, label: String, layer: MemoryLayer, note: String, project: Option<String>, color: Hsla, cx: &mut Context<Self>) -> Stateful<Div> {
        let cwd = self.selected.as_ref().and_then(|s| s.cwd.clone());
        let machine = self.session_server();
        link(id, label, color).on_click(cx.listener(move |this, _, window, cx| {
            // Abrir na máquina ativa mostraria uma homônima dela ou "não encontrada" no lugar da nota da conversa.
            if !note_on_memory_machine(machine.as_deref(), this.server.as_deref()) {
                window.push_notification(Notification::warning(tr("tool_memory_note_other_machine")), cx);
                return;
            }
            this.memory_open_note(layer, note.clone(), project.clone(), cwd.clone(), window, cx);
        }))
    }

    /// O cartão de leitura no lugar da entrada e do resultado crus.
    pub(super) fn render_memory_card(&mut self, tool: Tool, row: &str, card: Rc<MemoryCard>, cx: &mut Context<Self>) -> Div {
        let call = self.chat.events[tool.call].id.clone();
        let ts = tool.result.and_then(|i| self.chat.events[i].ts).or(self.chat.events[tool.call].ts);
        let folder = self.selected.as_ref().and_then(|s| s.cwd.as_deref()).map(crate::composer::basename).filter(|name| !name.is_empty());
        let glyph = memory_glyph(card.action, matches!(&card.view, MemoryView::Note { note, .. } if note.revision > 1));
        let (frame_el, open) = match &card.view {
            MemoryView::Note { note, related, project } => {
                let layer = MemoryLayer::of(&note.id, note.layer.as_deref());
                let project_id = project.as_ref().map(|p| p.id.clone());
                let verb = match card.action {
                    MemoryAction::Read => "tool_memory_did_read",
                    _ if note.revision > 1 => "tool_memory_did_update",
                    _ => "tool_memory_did_save",
                };
                let label = project.as_ref().map(|p| p.label.as_str()).filter(|l| !l.trim().is_empty()).or(folder);
                let meta = format!("{} · {}", place_line(layer, &note.id, label), did(verb, ts));
                let related_el = (!related.is_empty()).then(|| {
                    let links: Vec<AnyElement> = related.iter().enumerate().map(|(n, r)| {
                        let layer = MemoryLayer::of(&r.id, r.layer.as_deref());
                        // As parecidas do projeto são do mesmo projeto da nota guardada.
                        let project = project_id.clone().filter(|_| layer == MemoryLayer::Project);
                        let id = format!("memory-related-{call}-{n}");
                        let el = self.memory_open(id.clone(), r.title.clone(), layer, r.id.clone(), project, theme::body_text(), cx).underline();
                        control(row, &id, el)
                    }).collect();
                    div().mt(px(4.)).pt(px(9.)).border_t_1().border_color(theme::border()).flex().flex_wrap().items_center()
                        .gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
                        .child(tr("tool_memory_linked")).children(links)
                });
                let frame_el = frame()
                    .child(top_line(glyph, tag(tr(kind_key(&note.kind)), false), meta, false))
                    .child(title(note.title.clone()))
                    .children(card.sentence.clone().map(sentence_box))
                    .when(!note.body.trim().is_empty(), |el| el.child(prose(format!("memory-card-body-{call}"), note.body.clone(), cx).mt(px(14.))))
                    .children(related_el);
                let id = format!("memory-open-{call}");
                let open = self.memory_open(id.clone(), tr("tool_memory_open"), layer, note.id.clone(), project_id, theme::muted(), cx);
                (frame_el, Some(control(row, &id, open)))
            }
            MemoryView::Search { query, notes } => {
                let meta = format!("{} · {}", rows::counted("tool_memory_found", notes.len()), did("tool_memory_did_search", ts));
                let heading = if query.is_empty() { tr("tool_memory_search_all") } else { query.clone() };
                let items: Vec<Div> = notes.iter().zip(&card.previews).enumerate()
                    .map(|(n, (note, preview))| self.memory_search_item(row, &call, n, note, preview, cx)).collect();
                let frame_el = frame().child(top_line(glyph, tag(tr("tool_memory_search_tag"), false), meta, false)).child(title(heading))
                    .when(items.is_empty(), |el| el.child(div().mt(px(10.)).text_size(px(14.)).text_color(theme::muted()).child(tr("tool_memory_search_empty"))))
                    .when(!items.is_empty(), |el| el.child(div().mt(px(10.)).flex().flex_col().children(items)));
                (frame_el, None)
            }
            MemoryView::Forgot { id } => {
                let layer = MemoryLayer::of(id, None);
                let meta = format!("{} · {}", place_line(layer, id, folder), did("tool_memory_did_forget", ts));
                let frame_el = frame()
                    .child(top_line(glyph, tag(tr("tool_memory_forgot"), true), meta, true))
                    .child(title(id.clone()))
                    .child(div().mt(px(8.)).text_size(px(14.)).text_color(theme::muted()).whitespace_normal().child(tr("tool_memory_forgot_note")));
                (frame_el, None)
            }
        };
        let raw = raw_key(row, &call);
        let (copy_id, raw_id) = (format!("memory-copy-{call}"), format!("memory-raw-{call}"));
        let raw_link = link(raw_id.clone(), tr("tool_memory_raw"), theme::faint())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(raw.clone(), cx)));
        let links = div().flex().items_center().gap(px(18.)).px(px(2.))
            .children(open)
            .child(control(row, &copy_id, CopyLink { id: SharedString::from(copy_id.clone()), card }))
            .child(div().flex_1())
            .child(control(row, &raw_id, raw_link));
        div().w_full().max_w(px(READING_WIDTH)).pt(px(4.)).pb(px(8.)).flex().flex_col().gap(px(9.)).child(frame_el).child(links)
    }

    /// Uma nota achada na busca: título, camada · tipo · versão e o começo do texto; aberta, o corpo inteiro.
    fn memory_search_item(&self, row: &str, call: &str, n: usize, note: &MemoryNote, preview: &str, cx: &mut Context<Self>) -> Div {
        let key = item_key(row, call, n);
        let open = self.expanded.contains(&key);
        let layer = MemoryLayer::of(&note.id, note.layer.as_deref());
        let mut meta = vec![layer.short(), tr(kind_key(&note.kind))];
        if note.revision > 0 { meta.push(tr("tool_memory_version").replace("{n}", &note.revision.to_string())); }
        let has_body = !note.body.trim().is_empty();
        let head_id = format!("memory-item-{call}-{n}");
        let head = div().id(SharedString::from(head_id.clone())).py(px(10.)).flex().items_start().gap(px(10.)).cursor_pointer()
            .focusable().tab_stop(true).role(Role::Button).aria_expanded(open).aria_label(note.title.clone())
            .focus_visible(|s| s.bg(theme::hover()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(note.title.clone()))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(meta.join(" · ")))
                .when(!open && has_body, |el| el.child(div().mt(px(2.)).text_size(px(13.5)).line_height(relative(1.5))
                    .text_color(theme::muted()).line_clamp(2).text_ellipsis().child(preview.to_owned()))))
            .child(div().pt(px(3.)).child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        let body = open.then(|| {
            let id = format!("memory-open-{call}-{n}");
            let link = control(row, &id, self.memory_open(id.clone(), tr("tool_memory_open"), layer, note.id.clone(), None, theme::muted(), cx));
            Reveal {
                id: SharedString::from(format!("memory-reveal-{call}-{n}")),
                child: div().pb(px(12.)).flex().flex_col().gap(px(8.))
                    .when(has_body, |el| el.child(prose(format!("memory-item-body-{call}-{n}"), note.body.clone(), cx)))
                    .child(div().flex().child(link)),
            }
        });
        div().border_t_1().border_color(theme::border()).flex().flex_col().child(control(row, &head_id, head)).children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatEvent, Map, MemoryAction, MemoryCard, MemoryLayer, MemoryNote, MemoryView, NoteProject, SENTENCE_MAX, Value, memory_action, memory_view,
        memory_glyph, note_on_memory_machine, one_sentence, place_line, saved_revision, updated_note};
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
        let Some(MemoryView::Note { note, related, project }) = memory_view(MemoryAction::Save, None, saved) else { panic!("nota") };
        assert_eq!(project, None, "servidor antigo não manda o projeto");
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
    fn memory_view_takes_the_project_of_a_project_note_from_the_result() {
        let project = |text: &str| match memory_view(MemoryAction::Read, None, text) {
            Some(MemoryView::Note { project, .. }) => project,
            other => panic!("nota: {other:?}"),
        };
        let hangar = Some(NoteProject { id: "p1".into(), label: "hangar".into() });
        assert_eq!(project(r#"{"note": {"id": "decisions/x", "title": "T"}, "project": {"id": "p1", "label": "hangar"}}"#), hangar);
        assert_eq!(project(r#"{"note": {"id": "pessoal:x", "title": "T", "layer": "pessoal"}, "project": {"id": "p1", "label": "hangar"}}"#), None,
            "nota pessoal não é de projeto");
        // Projeto fora do formato: o cartão continua, com o rótulo de antes.
        assert_eq!(project(r#"{"note": {"id": "decisions/x", "title": "T"}, "project": "hangar"}"#), None);
        assert_eq!(project(r#"{"note": {"id": "decisions/x", "title": "T"}, "project": {"id": " ", "label": "x"}}"#), None);
    }

    #[test]
    fn structured_content_wins_only_when_it_brings_what_the_card_reads() {
        let text = r#"{"note": {"id": "do-texto", "title": "T"}}"#;
        let call = |structured: Value| json!({"content": [{"type": "text", "text": text}], "structuredContent": structured}).to_string();
        let id = |result: &str| match memory_view(MemoryAction::Save, None, result) {
            Some(MemoryView::Note { note, .. }) => note.id,
            other => panic!("nota: {other:?}"),
        };
        assert_eq!(id(&call(json!({"note": {"id": "estruturado", "title": "T"}}))), "estruturado");
        assert_eq!(id(&call(json!({}))), "do-texto", "vazio: os blocos de texto");
        assert_eq!(id(&call(json!({"result": "ok"}))), "do-texto", "outro formato: os blocos de texto");
        let only_structured = json!({"content": [], "structuredContent": {"notes": []}}).to_string();
        assert_eq!(memory_view(MemoryAction::Search, None, &only_structured), Some(MemoryView::Search { query: String::new(), notes: vec![] }));
        let forgot = json!({"content": [{"type": "text", "text": "apagada"}], "structuredContent": {"deleted": true, "id": "pessoal:x"}}).to_string();
        assert_eq!(memory_view(MemoryAction::Forget, None, &forgot), Some(MemoryView::Forgot { id: "pessoal:x".into() }));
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
    fn saved_revision_counts_only_a_save_that_wrote() {
        let call = ChatEvent { kind: "tool_use".into(), id: "c".into(), tool_name: Some("mcp__hangar__memory_save".into()), ..Default::default() };
        let ok = ChatEvent { kind: "tool_result".into(), id: "r".into(), result: Some(r#"{"note": {"id": "n", "title": "T"}}"#.into()), ..Default::default() };
        assert_eq!(saved_revision(&call, Some(&ok)), Some(0));
        assert_eq!(saved_revision(&call, None), None);
        assert_eq!(saved_revision(&call, Some(&ChatEvent { is_error: Some(true), ..ok.clone() })), None);
        assert_eq!(saved_revision(&call, Some(&ChatEvent { result: Some("erro".into()), ..ok.clone() })), None);
        let first = ChatEvent { result: Some(r#"{"note": {"id": "n", "revision": 1, "title": "T"}}"#.into()), ..ok.clone() };
        let revised = ChatEvent { result: Some(r#"{"note": {"id": "n", "revision": 3, "title": "T"}}"#.into()), ..ok.clone() };
        assert!(!updated_note(&call, Some(&first)));
        assert!(updated_note(&call, Some(&revised)));
        let read = ChatEvent { tool_name: Some("mcp__hangar__memory_read".into()), ..call };
        assert_eq!(saved_revision(&read, Some(&ok)), None);
        assert!(!updated_note(&read, Some(&revised)), "só o memory_save atualiza");
    }

    #[test]
    fn a_note_from_another_machine_does_not_open_in_the_active_memory() {
        assert!(note_on_memory_machine(Some("http://a:8765/"), Some("http://a:8765/")));
        assert!(!note_on_memory_machine(Some("http://b:8765/"), Some("http://a:8765/")), "conversa de B com A ativa");
        assert!(note_on_memory_machine(None, Some("http://a:8765/")));
        assert!(note_on_memory_machine(Some("http://b:8765/"), None));
    }

    #[test]
    fn memory_glyph_is_one_icon_per_action_and_update_only_for_a_revised_save() {
        assert_eq!(memory_glyph(MemoryAction::Save, false), crate::GLYPH_MEMORY_SAVE);
        assert_eq!(memory_glyph(MemoryAction::Save, true), crate::GLYPH_MEMORY_UPDATE);
        assert_eq!(memory_glyph(MemoryAction::Read, true), crate::GLYPH_MEMORY_READ);
        assert_eq!(memory_glyph(MemoryAction::Search, false), crate::GLYPH_MEMORY_SEARCH);
        assert_eq!(memory_glyph(MemoryAction::Forget, false), crate::GLYPH_MEMORY_FORGET);
    }

    #[test]
    fn memory_card_reads_once_with_sentence_previews_and_copy_text() {
        let call = ChatEvent { kind: "tool_use".into(), id: "c".into(), tool_name: Some("mcp__hangar__memory_search".into()),
            tool_input: Some(input(json!({"query": "x"}))), ..Default::default() };
        let found = r#"{"notes": [{"id": "a", "title": "A", "body": "**Um** texto."}, {"id": "b", "title": "B", "body": "Outro."}]}"#;
        let result = ChatEvent { kind: "tool_result".into(), id: "r".into(), result: Some(found.into()), ..Default::default() };
        let card = MemoryCard::read(&call, &result).unwrap();
        assert_eq!(card.previews, vec!["Um texto.", "Outro."]);
        assert_eq!(card.copy_text(), "# A\n\n**Um** texto.\n\n---\n\n# B\n\nOutro.");
        assert!(MemoryCard::read(&call, &ChatEvent { is_error: Some(true), ..result.clone() }).is_none());

        let read = ChatEvent { tool_name: Some("mcp__hangar__memory_read".into()), tool_input: None, ..call };
        let note = ChatEvent { result: Some(r#"{"note": {"id": "n", "title": "T", "body": "Primeira. Segunda."}}"#.into()), ..result };
        let card = MemoryCard::read(&read, &note).unwrap();
        assert_eq!((card.action, card.sentence.as_deref()), (MemoryAction::Read, Some("Primeira.")));
        assert!(card.previews.is_empty());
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
    }
}
