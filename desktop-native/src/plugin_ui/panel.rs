//! Contrato genérico `hangar:panel:v1:` para painéis estruturados de mods no app nativo.
//!
//! Qualquer mod pode incluir `<Box key="hangar:panel:v1:<json>" display="none" />` na árvore do seu
//! painel. No terminal o marcador é ignorado; no app nativo ele substitui o corpo cru por blocos
//! semânticos nativos (cabeçalho, grid de metadados, seções colapsáveis, listas, threads, estágios,
//! alertas e barra de ações), mantendo toda interação ligada aos `Button` reais da árvore.
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{
    non_empty_str, parse_action, parse_alert, parse_badge, parse_tone, render_action_button,
    render_alert_banner, render_badge, resolve_click, tone_colors, ActionSpec, AlertSpec, BadgeSpec,
    ButtonIndex, Tone,
};
use super::{children, chrome_chevron, View};
use crate::app::chrome;
use crate::theme;

thread_local! {
    /// Escala do desenho do painel: 1 acima do prompt; maior na tela grande do cartão, que tem espaço de leitura.
    static ZOOM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) };
}

/// Medidas do painel passam por aqui: o `px` local cobre o do glob e aplica a escala de `with_zoom`.
fn px(value: f32) -> Pixels { gpui_kit::px(value * ZOOM.get()) }

/// Monta `build` com o painel desenhado na escala `zoom` (texto e espaços juntos), sem mexer nos outros desenhos.
pub fn with_zoom<T>(zoom: f32, build: impl FnOnce() -> T) -> T {
    let before = ZOOM.replace(zoom);
    let out = build();
    ZOOM.set(before);
    out
}

/// Prefixo da `key` de um nó oculto (`display="none"`) que publica o contrato estruturado de painel.
pub(super) const PANEL_META_PREFIX: &str = "hangar:panel:v1:";

const MAX_SECTION_DEPTH: usize = 4;

/// Metadados de aba (título limpo e selo opcional) declarados pelo contrato do painel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TabMeta {
    pub(super) label: Option<String>,
    pub(super) badge: Option<BadgeSpec>,
}

/// Conteúdo estruturado de um painel de mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PanelSpec {
    pub(super) tab: TabMeta,
    pub(super) blocks: Vec<PanelBlock>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PanelBlock {
    Header(HeaderBlock),
    Kv(Vec<KvItem>),
    Section(SectionBlock),
    List(Vec<ListItem>),
    Text { text: String, muted: bool },
    Thread(ThreadBlock),
    Steps(Vec<StepItem>),
    Alert(AlertSpec),
    Actions(Vec<ActionSpec>),
    Divider,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HeaderBlock {
    id: Option<String>,
    id_mono: bool,
    kind: Option<String>,
    badge: Option<BadgeSpec>,
    title: Option<String>,
    subtitle: Option<String>,
    subtitle_mono: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct KvItem {
    label: String,
    value: Option<String>,
    mono: bool,
    badge: Option<BadgeSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SectionBlock {
    title: String,
    open: bool,
    button_key: Option<String>,
    pub(super) blocks: Vec<PanelBlock>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ListItem {
    prefix: Option<String>,
    prefix_tone: Tone,
    title: String,
    meta: Option<String>,
    meta_mono: bool,
    badge: Option<BadgeSpec>,
    details: Vec<String>,
    error: Option<String>,
    action: Option<ActionSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ThreadReply {
    author: String,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ThreadBlock {
    title: String,
    title_mono: bool,
    meta: Option<String>,
    open: bool,
    button_key: Option<String>,
    summary: Option<String>,
    body: Option<String>,
    replies: Vec<ThreadReply>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepState {
    Ok,
    Running,
    Failed,
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StepItem {
    label: String,
    state: StepState,
    duration: Option<String>,
}

/// Extrai o contrato estruturado de um painel; devolve `None` sem marcador ou com JSON inválido.
pub(super) fn parse(tree: &Value) -> Option<PanelSpec> {
    let raw = find_marker_json(tree)?;
    let parsed: Value = serde_json::from_str(raw).ok()?;
    if !parsed.is_object() {
        return None;
    }
    let tab = TabMeta {
        label: non_empty_str(&parsed, "tab_label"),
        badge: parsed.get("tab_badge").and_then(parse_badge),
    };
    let blocks: Vec<PanelBlock> = parsed.get("blocks").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| parse_block(v, 0)).collect())
        .unwrap_or_default();
    if blocks.is_empty() {
        return None;
    }
    Some(PanelSpec { tab, blocks })
}

/// Lê somente o rótulo e o selo de aba declarados pelo painel (para a barra de abas).
pub(super) fn tab_meta(tree: &Value) -> Option<TabMeta> {
    let raw = find_marker_json(tree)?;
    let parsed: Value = serde_json::from_str(raw).ok()?;
    if !parsed.is_object() {
        return None;
    }
    let label = non_empty_str(&parsed, "tab_label");
    let badge = parsed.get("tab_badge").and_then(parse_badge);
    (label.is_some() || badge.is_some()).then_some(TabMeta { label, badge })
}

/// Renderiza o selo compacto de aba quando o painel declarou `tab_badge`.
pub(super) fn render_tab_badge(badge: &BadgeSpec) -> AnyElement {
    let (bg, border, fg) = tone_colors(badge.tone);
    div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded_full().border_1().border_color(border).bg(bg)
        .font_family(theme::CODE_MONO).text_size(px(10.5)).line_height(px(14.)).font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(badge.text.clone())
        .into_any_element()
}

/// Renderiza o corpo nativo do painel estruturado, restringindo cliques aos `Button` do próprio mod.
pub(super) fn render(spec: &PanelSpec, site: &str, tree: &Value, plugin: Option<&str>, view: &View<'_>) -> AnyElement {
    let expected = plugin.filter(|p| !p.is_empty())
        .or_else(|| tree["part"]["plugin"].as_str().filter(|p| !p.is_empty()));
    let buttons = ButtonIndex::collect(tree, expected);
    let prefix = format!("plg-p-{site}");
    render_blocks(&spec.blocks, site, &buttons, view, &prefix)
}

/// Largura a partir da qual a tela grande põe a leitura ao lado do resto, e a de uma coluna de registros.
const SPLIT_MIN: f32 = 1100.;
const CARD_MIN: f32 = 480.;
const GAP: f32 = 18.;
/// Coluna de leitura: perto de 80 caracteres por linha na escala da tela grande.
const READING_WIDTH: f32 = 660.;
/// Texto corrido a partir deste tamanho é leitura (descrição), não rótulo.
const READING_CHARS: usize = 280;

/// Como a tela grande arruma os blocos do painel. Os índices são das unidades de `units`.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Arrangement {
    /// Uma coluna, como acima do prompt.
    Single,
    /// O topo na largura toda; embaixo, a leitura à esquerda e o resto numa coluna ao lado.
    Split { lead: Vec<usize>, reading: Vec<usize>, side: Vec<usize> },
    /// Registros distribuídos em colunas, cada um na coluna mais curta.
    Columns(Vec<Vec<usize>>),
}

/// Agrupa os blocos em unidades: um cabeçalho junta o que vem depois dele até o próximo cabeçalho, seção ou divisor
/// (um MR, um build); cada seção é uma unidade sozinha; o divisor só separa. Cada unidade guarda os índices dos blocos.
pub(super) fn units(blocks: &[PanelBlock]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut open = false;
    for (i, block) in blocks.iter().enumerate() {
        match block {
            PanelBlock::Divider => open = false,
            PanelBlock::Section(_) => { out.push(vec![i]); open = false; }
            PanelBlock::Header(_) => { out.push(vec![i]); open = true; }
            _ if open => out.last_mut().expect("unidade aberta").push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

fn is_reading(block: &PanelBlock) -> bool {
    match block {
        PanelBlock::Text { text, muted: false } => text.chars().count() >= READING_CHARS,
        PanelBlock::Section(sec) => sec.blocks.iter().any(is_reading),
        _ => false,
    }
}

fn starts_with_header(blocks: &[PanelBlock], unit: &[usize]) -> bool { matches!(blocks[unit[0]], PanelBlock::Header(_)) }

/// Peso aproximado da altura de uma unidade, para pôr cada registro na coluna mais curta.
fn weight(block: &PanelBlock) -> usize {
    match block {
        PanelBlock::Header(_) => 2,
        PanelBlock::Kv(items) => 2 + items.len() / 3,
        PanelBlock::List(items) => 1 + items.len() * 2,
        PanelBlock::Steps(items) => items.len(),
        PanelBlock::Text { text, .. } => 1 + text.chars().count() / 90,
        PanelBlock::Thread(_) => 4,
        PanelBlock::Section(sec) => 1 + if sec.open { sec.blocks.iter().map(weight).sum() } else { 0 },
        _ => 1,
    }
}

/// Distribui as unidades `list` em até `max` colunas que cabem em `width`, cada uma na coluna mais curta.
fn spread(blocks: &[PanelBlock], units: &[Vec<usize>], list: &[usize], width: f32, max: usize) -> Vec<Vec<usize>> {
    let cols = (((width + GAP) / (CARD_MIN + GAP)) as usize).clamp(1, max).min(list.len().max(1));
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); cols];
    let mut heights = vec![0usize; cols];
    for &u in list {
        let shortest = (0..cols).min_by_key(|&c| (heights[c], c)).expect("ao menos uma coluna");
        heights[shortest] += units[u].iter().map(|&i| weight(&blocks[i])).sum::<usize>() + 1;
        columns[shortest].push(u);
    }
    columns
}

/// Decide o desenho pela largura disponível (em pixels da tela, antes da escala) e pelos tipos de bloco: com texto
/// corrido longo e largura, leitura ao lado do resto; sem ele, registros em colunas; estreito, uma coluna.
pub(super) fn arrange(blocks: &[PanelBlock], width: f32) -> Arrangement {
    let units = units(blocks);
    let reading: Vec<usize> = (0..units.len()).filter(|&u| units[u].iter().any(|&i| is_reading(&blocks[i]))).collect();
    if !reading.is_empty() {
        if width < SPLIT_MIN { return Arrangement::Single; }
        // O topo é o que vem antes da primeira seção: a identidade do item (cabeçalho e campos).
        let first_section = units.iter().position(|u| matches!(blocks[u[0]], PanelBlock::Section(_))).unwrap_or(units.len());
        let lead: Vec<usize> = (0..first_section).filter(|u| !reading.contains(u)).collect();
        // Ações soltas vêm primeiro na coluna ao lado, à vista sem rolar a leitura.
        let (mut side, rest): (Vec<usize>, Vec<usize>) = (first_section..units.len()).filter(|u| !reading.contains(u))
            .partition(|&u| units[u].iter().all(|&i| matches!(blocks[i], PanelBlock::Actions(_))));
        side.extend(rest);
        return Arrangement::Split { lead, reading, side };
    }
    let all: Vec<usize> = (0..units.len()).collect();
    let columns = spread(blocks, &units, &all, width, 3);
    if columns.len() < 2 { return Arrangement::Single; }
    Arrangement::Columns(columns)
}

/// O painel na tela grande: o mesmo desenho dos blocos, arrumado pela largura `width` (pixels da tela). Os ids dos
/// blocos são os do desenho em uma coluna, então rolagem, foco e cliques seguem o mesmo bloco ao mudar a largura.
pub(super) fn render_wide(spec: &PanelSpec, site: &str, tree: &Value, plugin: Option<&str>, view: &View<'_>, width: f32) -> AnyElement {
    let arrangement = arrange(&spec.blocks, width);
    if arrangement == Arrangement::Single { return render(spec, site, tree, plugin, view); }
    let expected = plugin.filter(|p| !p.is_empty())
        .or_else(|| tree["part"]["plugin"].as_str().filter(|p| !p.is_empty()));
    let buttons = ButtonIndex::collect(tree, expected);
    let prefix = format!("plg-p-{site}");
    let blocks = &spec.blocks;
    let units = units(blocks);
    let unit = |u: usize, boxed: bool| -> AnyElement {
        let inner = div().w_full().min_w_0().flex().flex_col().gap(px(10.))
            .children(units[u].iter().map(|&i| render_block(&blocks[i], site, &buttons, view, &format!("{prefix}-{i}"))));
        // Registro puxado por cabeçalho (um MR, um build) ganha moldura própria; seção já tem a dela.
        if boxed && starts_with_header(blocks, &units[u]) {
            inner.p(px(14.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::boxed()).into_any_element()
        } else { inner.into_any_element() }
    };
    let column = |list: &[usize], boxed: bool| div().flex().flex_col().gap(px(GAP)).min_w_0()
        .children(list.iter().map(|&u| unit(u, boxed)));
    match arrangement {
        Arrangement::Split { lead, reading, side } => div().w_full().flex().flex_col().gap(px(GAP))
            .children((!lead.is_empty()).then(|| column(&lead, false)))
            .child(div().w_full().flex().flex_row().items_start().gap(px(GAP + 10.))
                .child(column(&reading, false).flex_shrink_0().w(px(READING_WIDTH)).line_height(px(22.)))
                // O lado fica com o resto da largura: com espaço para dois registros, em duas colunas.
                .child(div().flex_1().min_w_0().flex().flex_row().items_start().gap(px(GAP))
                    .children(spread(blocks, &units, &side, width - READING_WIDTH - GAP - 10., 2).into_iter()
                        .map(|list| column(&list, false).flex_1().flex_basis(px(0.))))))
            .into_any_element(),
        Arrangement::Columns(columns) => div().w_full().flex().flex_row().items_start().gap(px(GAP))
            .children(columns.iter().map(|list| column(list, true).flex_1().flex_basis(px(0.))))
            .into_any_element(),
        Arrangement::Single => unreachable!("tratado acima"),
    }
}

fn find_marker_json(node: &Value) -> Option<&str> {
    if !node.is_object() {
        return None;
    }
    if node["type"] == "Box" && node["props"]["display"] == "none" {
        return node["props"]["key"].as_str()?.strip_prefix(PANEL_META_PREFIX);
    }
    if node["props"]["display"] == "none" {
        return None;
    }
    for child in children(node) {
        if let Some(found) = find_marker_json(child) {
            return Some(found);
        }
    }
    None
}

fn parse_block(value: &Value, depth: usize) -> Option<PanelBlock> {
    if depth > MAX_SECTION_DEPTH {
        return None;
    }
    match value.get("type").and_then(Value::as_str)? {
        "header" => {
            let block = HeaderBlock {
                id: non_empty_str(value, "id"),
                id_mono: value.get("id_mono").and_then(Value::as_bool).unwrap_or(false),
                kind: non_empty_str(value, "kind"),
                badge: value.get("badge").and_then(parse_badge),
                title: non_empty_str(value, "title"),
                subtitle: non_empty_str(value, "subtitle"),
                subtitle_mono: value.get("subtitle_mono").and_then(Value::as_bool).unwrap_or(false),
            };
            let has_any = block.id.is_some() || block.kind.is_some() || block.badge.is_some()
                || block.title.is_some() || block.subtitle.is_some();
            has_any.then_some(PanelBlock::Header(block))
        }
        "kv" => {
            let items: Vec<KvItem> = value.get("items").and_then(Value::as_array)?
                .iter().filter_map(parse_kv_item).collect();
            (!items.is_empty()).then_some(PanelBlock::Kv(items))
        }
        "section" => {
            let title = non_empty_str(value, "title")?;
            let open = value.get("open").and_then(Value::as_bool).unwrap_or(false);
            let button_key = non_empty_str(value, "button_key");
            let blocks = value.get("blocks").and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|v| parse_block(v, depth + 1)).collect())
                .unwrap_or_default();
            Some(PanelBlock::Section(SectionBlock { title, open, button_key, blocks }))
        }
        "list" => {
            let items: Vec<ListItem> = value.get("items").and_then(Value::as_array)?
                .iter().filter_map(parse_list_item).collect();
            (!items.is_empty()).then_some(PanelBlock::List(items))
        }
        "text" => {
            let text = non_empty_str(value, "text")?;
            let muted = value.get("muted").and_then(Value::as_bool).unwrap_or(false);
            Some(PanelBlock::Text { text, muted })
        }
        "thread" => {
            let title = non_empty_str(value, "title")?;
            let replies = value.get("replies").and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(parse_reply).collect())
                .unwrap_or_default();
            Some(PanelBlock::Thread(ThreadBlock {
                title,
                title_mono: value.get("title_mono").and_then(Value::as_bool).unwrap_or(false),
                meta: non_empty_str(value, "meta"),
                open: value.get("open").and_then(Value::as_bool).unwrap_or(true),
                button_key: non_empty_str(value, "button_key"),
                summary: non_empty_str(value, "summary"),
                body: non_empty_str(value, "body"),
                replies,
            }))
        }
        "steps" => {
            let items: Vec<StepItem> = value.get("items").and_then(Value::as_array)?
                .iter().filter_map(parse_step_item).collect();
            (!items.is_empty()).then_some(PanelBlock::Steps(items))
        }
        "alert" => parse_alert(value).map(PanelBlock::Alert),
        "actions" => {
            let items: Vec<ActionSpec> = value.get("items").and_then(Value::as_array)?
                .iter().filter_map(parse_action).collect();
            (!items.is_empty()).then_some(PanelBlock::Actions(items))
        }
        "divider" => Some(PanelBlock::Divider),
        _ => None,
    }
}

fn parse_kv_item(value: &Value) -> Option<KvItem> {
    let label = non_empty_str(value, "label")?;
    let val = non_empty_str(value, "value");
    let badge = value.get("badge").and_then(parse_badge);
    if val.is_none() && badge.is_none() {
        return None;
    }
    Some(KvItem {
        label,
        value: val,
        mono: value.get("mono").and_then(Value::as_bool).unwrap_or(false),
        badge,
    })
}

fn parse_list_item(value: &Value) -> Option<ListItem> {
    let title = non_empty_str(value, "title")?;
    let details = value.get("details").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default();
    Some(ListItem {
        prefix: non_empty_str(value, "prefix"),
        prefix_tone: parse_tone(value.get("prefix_tone").and_then(Value::as_str)),
        title,
        meta: non_empty_str(value, "meta"),
        meta_mono: value.get("meta_mono").and_then(Value::as_bool).unwrap_or(false),
        badge: value.get("badge").and_then(parse_badge),
        details,
        error: non_empty_str(value, "error"),
        action: value.get("action").and_then(parse_action),
    })
}

fn parse_reply(value: &Value) -> Option<ThreadReply> {
    let author = non_empty_str(value, "author")?;
    let text = non_empty_str(value, "text")?;
    Some(ThreadReply { author, text })
}

fn parse_step_item(value: &Value) -> Option<StepItem> {
    let label = non_empty_str(value, "label")?;
    let state = match value.get("state").and_then(Value::as_str) {
        Some("ok" | "success" | "done") => StepState::Ok,
        Some("running" | "in_progress") => StepState::Running,
        Some("failed" | "error") => StepState::Failed,
        _ => StepState::Pending,
    };
    Some(StepItem {
        label,
        state,
        duration: non_empty_str(value, "duration"),
    })
}

fn render_blocks(
    blocks: &[PanelBlock],
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    prefix: &str,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.)).w_full().min_w_0()
        .children(blocks.iter().enumerate().map(|(i, block)| {
            render_block(block, site, buttons, view, &format!("{prefix}-{i}"))
        }))
        .into_any_element()
}

fn render_block(
    block: &PanelBlock,
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    id: &str,
) -> AnyElement {
    match block {
        PanelBlock::Header(h) => render_header(h, site, buttons, view, id),
        PanelBlock::Kv(items) => render_kv(items, site, buttons, view, id),
        PanelBlock::Section(sec) => render_section(sec, site, buttons, view, id),
        PanelBlock::List(items) => render_list(items, site, buttons, view, id),
        PanelBlock::Text { text, muted } => div().w_full().min_w_0().whitespace_normal()
            .text_size(px(12.5)).line_height(px(19.))
            .text_color(if *muted { theme::muted() } else { theme::body_text() })
            .child(text.clone())
            .into_any_element(),
        PanelBlock::Thread(th) => render_thread(th, site, buttons, view, id),
        PanelBlock::Steps(items) => render_steps(items, id),
        PanelBlock::Alert(alert) => render_alert_banner(id, alert, buttons, site, view),
        PanelBlock::Actions(items) => div().w_full().flex().flex_row().flex_wrap().items_center().gap(px(6.)).pt(px(2.))
            .children(items.iter().enumerate().map(|(i, act)| {
                let click = resolve_click(site, act.pane_id.as_deref(), act.button_key.as_deref(), buttons, view);
                render_action_button(format!("{id}-act-{i}"), act, false, click)
            }))
            .into_any_element(),
        PanelBlock::Divider => div().w_full().h(px(1.)).bg(theme::border()).my(px(2.)).into_any_element(),
    }
}

fn render_header(
    h: &HeaderBlock,
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    id: &str,
) -> AnyElement {
    let has_kicker = h.id.is_some() || h.kind.is_some() || h.badge.is_some();
    let kicker = has_kicker.then(|| {
        div().flex().flex_row().flex_wrap().items_center().gap(px(8.))
            .when_some(h.id.clone(), |d, text| {
                d.child(div().text_size(px(12.5)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .when(h.id_mono, |el| el.font_family(theme::CODE_MONO))
                    .child(text))
            })
            .when_some(h.kind.clone(), |d, text| {
                d.child(div().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted()).child(text))
            })
            .when_some(h.badge.as_ref(), |d, badge| {
                let click = resolve_click(site, badge.pane_id.as_deref(), badge.button_key.as_deref(), buttons, view);
                d.child(render_badge(format!("{id}-hb"), badge, click))
            })
    });

    div().w_full().min_w_0().flex().flex_col().gap(px(4.))
        .children(kicker)
        .when_some(h.title.clone(), |d, title| {
            d.child(div().w_full().min_w_0().whitespace_normal().text_size(px(14.)).line_height(px(20.))
                .font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        })
        .when_some(h.subtitle.clone(), |d, sub| {
            d.child(div().w_full().min_w_0().whitespace_normal().text_size(px(11.5)).line_height(px(16.))
                .text_color(theme::muted())
                .when(h.subtitle_mono, |el| el.font_family(theme::CODE_MONO))
                .child(sub))
        })
        .into_any_element()
}

fn render_kv(
    items: &[KvItem],
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    id: &str,
) -> AnyElement {
    div().w_full().min_w_0().flex().flex_row().flex_wrap().gap_x(px(16.)).gap_y(px(8.))
        .px(px(12.)).py(px(10.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::boxed())
        .children(items.iter().enumerate().map(|(i, item)| {
            div().flex_1().min_w(px(120.)).flex().flex_col().gap(px(3.))
                .child(div().text_size(px(11.)).line_height(px(14.)).text_color(theme::muted()).child(item.label.clone()))
                .child(div().flex().flex_row().flex_wrap().items_center().gap(px(5.)).min_w_0()
                    .when_some(item.badge.as_ref(), |d, b| {
                        let click = resolve_click(site, b.pane_id.as_deref(), b.button_key.as_deref(), buttons, view);
                        d.child(render_badge(format!("{id}-kvb-{i}"), b, click))
                    })
                    .when_some(item.value.clone(), |d, val| {
                        d.child(div().min_w_0().whitespace_normal().text_size(px(12.5)).line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM).text_color(theme::text())
                            .when(item.mono, |el| el.font_family(theme::CODE_MONO))
                            .child(val))
                    }))
        }))
        .into_any_element()
}

fn render_section(
    sec: &SectionBlock,
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    id: &str,
) -> AnyElement {
    let click = resolve_click(site, None, sec.button_key.as_deref(), buttons, view);
    let head = div().w_full().flex().flex_row().items_center().gap(px(6.))
        .px(px(11.)).py(px(8.))
        .text_size(px(12.5)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
        .child(chrome_chevron(sec.open, theme::muted()))
        .child(div().min_w_0().truncate().child(sec.title.clone()));

    let header_el = match click {
        Some(on_click) => head.id(SharedString::from(format!("{id}-hd"))).cursor_pointer()
            .hover(|d| d.bg(theme::hover()))
            .on_click(move |_, window, cx| on_click(window, cx))
            .into_any_element(),
        None => head.into_any_element(),
    };

    let body_el = (sec.open && !sec.blocks.is_empty()).then(|| {
        div().w_full().min_w_0().px(px(11.)).py(px(9.)).border_t_1().border_color(theme::border())
            .child(render_blocks(&sec.blocks, site, buttons, view, &format!("{id}-bd")))
    });

    div().w_full().min_w_0().flex().flex_col().rounded(px(9.)).border_1()
        .border_color(theme::border()).bg(theme::boxed()).overflow_hidden()
        .child(header_el)
        .children(body_el)
        .into_any_element()
}

fn render_list(
    items: &[ListItem],
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    id: &str,
) -> AnyElement {
    div().w_full().min_w_0().flex().flex_col().gap(px(6.))
        .children(items.iter().enumerate().map(|(i, item)| {
            let prefix_el = item.prefix.as_ref().map(|p| {
                let (_, _, fg) = tone_colors(item.prefix_tone);
                div().flex_shrink_0().font_family(theme::CODE_MONO).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg).child(p.clone())
            });
            let title_row = div().flex().flex_row().flex_wrap().items_center().gap(px(6.)).min_w_0()
                .children(prefix_el)
                .child(div().min_w_0().whitespace_normal().text_size(px(12.5)).line_height(px(17.))
                    .font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(item.title.clone()));
            let left = div().flex_grow(1.).flex_basis(px(160.)).min_w_0().max_w_full().flex().flex_col().gap(px(2.))
                .child(title_row)
                .when_some(item.meta.clone(), |d, meta| {
                    d.child(div().min_w_0().whitespace_normal().text_size(px(11.5)).line_height(px(15.))
                        .text_color(theme::muted())
                        .when(item.meta_mono, |el| el.font_family(theme::CODE_MONO))
                        .child(meta))
                });
            let right = (item.badge.is_some() || item.action.is_some()).then(|| {
                div().flex_shrink_0().max_w_full().flex().flex_row().flex_wrap().items_center().gap(px(6.))
                    .when_some(item.badge.as_ref(), |d, b| {
                        let click = resolve_click(site, b.pane_id.as_deref(), b.button_key.as_deref(), buttons, view);
                        d.child(render_badge(format!("{id}-lb-{i}"), b, click))
                    })
                    .when_some(item.action.as_ref(), |d, act| {
                        let click = resolve_click(site, act.pane_id.as_deref(), act.button_key.as_deref(), buttons, view);
                        d.child(render_action_button(format!("{id}-la-{i}"), act, true, click))
                    })
            });

            div().w_full().min_w_0().flex().flex_col().gap(px(4.))
                .px(px(9.)).py(px(7.)).rounded(px(7.)).border_1().border_color(theme::border()).bg(theme::raised())
                .child(div().w_full().min_w_0().flex().flex_row().flex_wrap().items_center().justify_between().gap(px(8.))
                    .child(left)
                    .children(right))
                .children(item.details.iter().map(|det| {
                    div().min_w_0().pl(px(8.)).border_l_2().border_color(theme::border_strong())
                        .font_family(theme::CODE_MONO).text_size(px(11.5)).line_height(px(16.))
                        .text_color(theme::muted()).whitespace_normal().child(det.clone())
                }))
                .when_some(item.error.clone(), |d, err| {
                    d.child(div().min_w_0().text_size(px(11.5)).line_height(px(16.))
                        .text_color(theme::danger_text()).whitespace_normal().child(err))
                })
        }))
        .into_any_element()
}

fn render_thread(
    th: &ThreadBlock,
    site: &str,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
    id: &str,
) -> AnyElement {
    let click = resolve_click(site, None, th.button_key.as_deref(), buttons, view);
    let title_color = if click.is_some() { theme::accent_text() } else { theme::text() };
    let head = div().min_w_0().flex().flex_row().items_center().justify_between().gap(px(8.))
        .child(div().flex_1().min_w_0().flex().flex_row().items_center().gap(px(5.))
            .when(click.is_some(), |d| d.child(chrome_chevron(th.open, theme::muted())))
            .child(div().min_w_0().truncate().text_size(px(12.)).line_height(px(17.))
                .font_weight(FontWeight::SEMIBOLD).text_color(title_color)
                .when(th.title_mono, |el| el.font_family(theme::CODE_MONO))
                .child(th.title.clone())))
        .when_some(th.meta.clone(), |d, meta| {
            d.child(div().flex_shrink_0().text_size(px(11.5)).line_height(px(15.)).text_color(theme::muted()).child(meta))
        });

    let head_el = match click {
        Some(on_click) => head.id(SharedString::from(format!("{id}-th"))).cursor_pointer()
            .rounded(px(5.)).px(px(4.)).py(px(2.)).mx(px(-4.)).my(px(-2.))
            .hover(|d| d.bg(theme::hover()))
            .on_click(move |_, window, cx| on_click(window, cx))
            .into_any_element(),
        None => head.into_any_element(),
    };

    let mut card = div().w_full().min_w_0().flex().flex_col().gap(px(6.))
        .px(px(10.)).py(px(8.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::raised())
        .child(head_el);

    if !th.open {
        if let Some(summary) = th.summary.clone() {
            card = card.child(div().min_w_0().truncate().text_size(px(12.)).line_height(px(17.))
                .text_color(theme::muted()).child(summary));
        }
        return card.into_any_element();
    }

    if let Some(body) = th.body.clone() {
        card = card.child(div().min_w_0().whitespace_normal().text_size(px(12.5)).line_height(px(18.))
            .text_color(theme::body_text()).child(body));
    }

    for reply in &th.replies {
        card = card.child(div().min_w_0().ml(px(6.)).pl(px(9.)).border_l_2().border_color(theme::border_strong())
            .flex().flex_col().gap(px(2.))
            .child(div().text_size(px(11.5)).line_height(px(15.)).font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text()).child(reply.author.clone()))
            .child(div().min_w_0().whitespace_normal().text_size(px(12.)).line_height(px(17.))
                .text_color(theme::muted()).child(reply.text.clone())));
    }

    card.into_any_element()
}

fn render_steps(items: &[StepItem], id: &str) -> AnyElement {
    div().w_full().min_w_0().flex().flex_col().gap(px(4.))
        .children(items.iter().enumerate().map(|(i, step)| {
            let (bg, border, icon_el, label_color, bold) = match step.state {
                StepState::Ok => (
                    theme::raised(),
                    theme::border(),
                    Icon::new(IconName::Check).size(px(12.)).text_color(theme::success_text()).into_any_element(),
                    theme::text(),
                    false,
                ),
                StepState::Running => (
                    theme::accent_dim(),
                    theme::accent().alpha(0.4),
                    chrome::Spinner::new(
                        SharedString::from(format!("{id}-st-{i}")),
                        IconName::LoaderCircle,
                        px(12.),
                        theme::accent_text(),
                    ).into_any_element(),
                    theme::text(),
                    true,
                ),
                StepState::Failed => (
                    theme::danger().alpha(if theme::is_dark() { 0.16 } else { 0.10 }),
                    theme::danger().alpha(0.4),
                    Icon::new(IconName::Close).size(px(12.)).text_color(theme::danger_text()).into_any_element(),
                    theme::text(),
                    true,
                ),
                StepState::Pending => (
                    theme::raised(),
                    theme::border(),
                    div().size(px(6.)).rounded_full().bg(theme::faint()).into_any_element(),
                    theme::muted(),
                    false,
                ),
            };
            div().w_full().min_w_0().flex().flex_row().items_center().justify_between().gap(px(8.))
                .px(px(9.)).py(px(6.)).rounded(px(6.)).border_1().border_color(border).bg(bg)
                .child(div().flex_1().min_w_0().flex().flex_row().items_center().gap(px(7.))
                    .child(div().flex_shrink_0().flex().items_center().child(icon_el))
                    .child(div().min_w_0().truncate().text_size(px(12.)).line_height(px(16.))
                        .text_color(label_color)
                        .when(bold, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(step.label.clone())))
                .when_some(step.duration.clone(), |d, dur| {
                    d.child(div().flex_shrink_0().font_family(theme::CODE_MONO).text_size(px(11.5))
                        .line_height(px(15.)).text_color(theme::muted()).child(dur))
                })
        }))
        .into_any_element()
}
