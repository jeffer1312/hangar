//! Contrato genérico `hangar:panel:v1:` para painéis estruturados de mods no app nativo.
//!
//! Qualquer mod pode incluir `<Box key="hangar:panel:v1:<json>" display="none" />` na árvore do seu
//! painel. No terminal o marcador é ignorado; no app nativo ele substitui o corpo cru por blocos
//! semânticos nativos (cabeçalho, grid de metadados, seções colapsáveis, listas, threads, estágios,
//! alertas e barra de ações), mantendo toda interação ligada aos `Button` reais da árvore.
//!
//! Ação (bloco `actions`, `action` de item de lista e ações de `alert`) leva `label` e um destino, nesta ordem:
//! `url` (http ou https, aberto no navegador), `copy` (texto copiado para a área de transferência), `pane_id`
//! (troca de aba) ou `button_key` (`Button` real da árvore do mod). `url` de outro esquema sai, e a ação segue pelo
//! outro destino; sem nenhum, ela sai inteira. A pílula de lista (`chips`) aceita `url` ou `button_key`; com `url` recusada ela usa o `button_key` e, sem ele, fica
//! sem clique.
//! Painel publicado pelo canal externo, que não tem `Button` na árvore, só manda `url`/`copy` quando o
//! `registered.server_capabilities` traz `ui.panel.link.v1`.
//! Num cartão (cabeçalho seguido dos blocos dele), `actions` depois de `kv`, `steps` ou `alert` fica dentro do cartão.
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{
    action_click, non_empty_str, parse_action, parse_alert, parse_badge, parse_tone, render_action_button,
    render_alert_banner, render_badge, render_badge_icon, resolve_click, tone_colors, url_click, ActionSpec, AlertSpec, BadgeSpec,
    ButtonIndex, Click, Tone,
};
use super::{children, chrome_chevron, View};
use crate::i18n::tr;
use gpui_kit::component::tooltip::Tooltip;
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
    /// Botões segmentados à direita do título (ex. "Desta PM" | "Todos"); cada um manda o press do seu `button_key`.
    filters: Vec<SectionFilter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SectionFilter {
    label: String,
    button_key: String,
    selected: bool,
}

/// Pílula de um item de lista (ex. um build): texto, selo, tempo e o press do `button_key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ListChip {
    text: String,
    badge: Option<BadgeSpec>,
    meta: Option<String>,
    meta_mono: bool,
    button_key: Option<String>,
    /// Endereço http(s) do registro (ex. o build), aberto no navegador; vence `button_key`.
    url: Option<String>,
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
    /// Com `chips` (mesmo vazio) a linha vira três colunas e os `details` ficam só para o Hangar antigo.
    chips: Option<Vec<ListChip>>,
    /// Texto no lugar das pílulas quando `chips` vem vazio.
    chips_empty: Option<String>,
    /// Linha apagada (ex. acompanhamento concluído).
    dim: bool,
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
/// Largura mínima de um cartão de registro na grade (como `auto-fill minmax(330px, 1fr)`) e o teto de colunas.
const CARD_MIN: f32 = 330.;
const CARD_COLUMNS: usize = 4;
/// Coluna ao lado da leitura: mais estreita que isso, ela fica numa coluna só.
const SIDE_MIN: f32 = 420.;
const GAP: f32 = 18.;
/// Coluna de leitura: de perto de 110 a perto de 140 caracteres por linha na escala da tela grande.
const READING_MIN: f32 = 660.;
const READING_MAX: f32 = 850.;
/// Texto corrido a partir deste tamanho é leitura (descrição), não rótulo.
const READING_CHARS: usize = 280;

/// Como a tela grande arruma os blocos do painel. Os índices são das unidades de `units`.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Arrangement {
    /// Uma coluna, como acima do prompt.
    Single,
    /// O topo na largura toda; embaixo, a leitura à esquerda e o resto numa coluna ao lado.
    Split { lead: Vec<usize>, reading: Vec<usize>, side: Vec<usize> },
    /// Na ordem do painel: unidades na largura toda e grades de cartões (registros puxados por cabeçalho).
    Flow(Vec<Run>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Run {
    Full(usize),
    /// Colunas de cartões, cada cartão na coluna mais curta; coluna vazia guarda o lugar, como no `auto-fill`.
    Cards(Vec<Vec<usize>>),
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
            // Ações logo depois dos campos são desenhadas na mesma faixa deles.
            PanelBlock::Actions(_) if i > 0 && matches!(blocks[i - 1], PanelBlock::Kv(_)) => {
                out.last_mut().expect("os campos abriram a unidade").push(i)
            }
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
        // A trilha tem a mesma altura com qualquer número de etapas.
        PanelBlock::Steps(_) => 2,
        PanelBlock::Text { text, .. } => 1 + text.chars().count() / 90,
        PanelBlock::Thread(_) => 4,
        PanelBlock::Section(sec) => 1 + if sec.open { sec.blocks.iter().map(weight).sum() } else { 0 },
        _ => 1,
    }
}

/// Distribui as unidades `list` em até `max` colunas que cabem em `width`, cada uma na coluna mais curta.
fn spread(blocks: &[PanelBlock], units: &[Vec<usize>], list: &[usize], cols: usize) -> Vec<Vec<usize>> {
    let cols = cols.max(1);
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); cols];
    let mut heights = vec![0usize; cols];
    for &u in list {
        let shortest = (0..cols).min_by_key(|&c| (heights[c], c)).expect("ao menos uma coluna");
        heights[shortest] += units[u].iter().map(|&i| weight(&blocks[i])).sum::<usize>() + 1;
        columns[shortest].push(u);
    }
    columns
}

/// A leitura cresce com a tela até o teto de caracteres por linha, deixando ao menos uma coluna ao lado.
pub(super) fn reading_width(width: f32) -> f32 { (width - SIDE_MIN - GAP - 10.).clamp(READING_MIN, READING_MAX) }

/// Os blocos de `list` na ordem, cada `kv` com as `actions` que vêm logo depois dele, para a mesma faixa.
pub(super) fn with_trailing_actions(blocks: &[PanelBlock], list: &[usize]) -> Vec<(usize, Option<usize>)> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < list.len() {
        let i = list[k];
        let next = list.get(k + 1).copied()
            .filter(|&j| j == i + 1 && matches!(blocks[i], PanelBlock::Kv(_)) && matches!(blocks[j], PanelBlock::Actions(_)));
        out.push((i, next));
        k += if next.is_some() { 2 } else { 1 };
    }
    out
}

fn card_columns(width: f32) -> usize { (((width + GAP) / (CARD_MIN + GAP)) as usize).clamp(1, CARD_COLUMNS) }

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
    let cols = card_columns(width);
    let cards: Vec<bool> = units.iter().map(|u| starts_with_header(blocks, u)).collect();
    if cols < 2 || !cards.contains(&true) { return Arrangement::Single; }
    let mut runs = Vec::new();
    let mut u = 0;
    while u < units.len() {
        if !cards[u] { runs.push(Run::Full(u)); u += 1; continue; }
        let start = u;
        while u < units.len() && cards[u] { u += 1; }
        runs.push(Run::Cards(spread(blocks, &units, &(start..u).collect::<Vec<_>>(), cols)));
    }
    Arrangement::Flow(runs)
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
        if boxed && starts_with_header(blocks, &units[u]) {
            return render_card(blocks, &units[u], site, &buttons, view, &prefix);
        }
        render_indices(blocks, &units[u], site, &buttons, view, &prefix)
    };
    let column = |list: &[usize], boxed: bool| div().flex().flex_col().gap(px(GAP)).min_w_0()
        .children(list.iter().map(|&u| unit(u, boxed)));
    match arrangement {
        Arrangement::Split { lead, reading, side } => {
            let reading_w = reading_width(width);
            let side_width = width - reading_w - GAP - 10.;
            let side_cols = if side_width >= 2. * SIDE_MIN + GAP { 2 } else { 1 };
            div().w_full().flex().flex_col().gap(px(GAP))
                .children((!lead.is_empty()).then(|| column(&lead, false)))
                .child(div().w_full().flex().flex_row().items_start().gap(px(GAP + 10.))
                    .child(column(&reading, false).flex_shrink_0().w(px(reading_w)).line_height(px(22.)))
                    // O lado fica com o resto da largura: com espaço para dois registros, em duas colunas.
                    .child(div().flex_1().min_w_0().flex().flex_row().items_start().gap(px(GAP))
                        .children(spread(blocks, &units, &side, side_cols).into_iter()
                            .map(|list| column(&list, false).flex_1().flex_basis(px(0.))))))
                .into_any_element()
        }
        Arrangement::Flow(runs) => div().w_full().flex().flex_col().gap(px(GAP))
            .children(runs.into_iter().map(|run| match run {
                Run::Full(u) => unit(u, false),
                Run::Cards(columns) => div().w_full().flex().flex_row().items_start().gap(px(GAP))
                    .children(columns.iter().map(|list| column(list, true).flex_1().flex_basis(px(0.))))
                    .into_any_element(),
            }))
            .into_any_element(),
        Arrangement::Single => unreachable!("tratado acima"),
    }
}

/// Um registro (um build, um MR) como cartão: a borda leva o tom do selo do cabeçalho quando ele pede atenção.
fn render_card(blocks: &[PanelBlock], unit: &[usize], site: &str, buttons: &ButtonIndex<'_>, view: &View<'_>, prefix: &str) -> AnyElement {
    let tone = match &blocks[unit[0]] { PanelBlock::Header(h) => h.badge.as_ref().map(|b| b.tone), _ => None };
    let border = match tone {
        Some(Tone::Err) => theme::danger().alpha(0.6),
        Some(Tone::Warn) => theme::warning().alpha(0.6),
        Some(Tone::Info) => theme::accent().alpha(0.6),
        _ => theme::border(),
    };
    div().w_full().min_w_0().flex().flex_col().gap(px(10.)).p(px(14.)).rounded(px(10.)).border_1().border_color(border).bg(theme::boxed())
        .children(with_trailing_actions(blocks, unit).into_iter().map(|(i, actions)| {
            let id = format!("{prefix}-{i}");
            match (&blocks[i], actions.map(|j| &blocks[j])) {
                (PanelBlock::Header(h), _) => render_card_header(h, site, buttons, view, &id),
                (PanelBlock::Kv(items), Some(PanelBlock::Actions(acts))) => {
                    with_actions(render_facts(items, site, buttons, view, &id).into_any_element(), acts, site, buttons, view, &format!("{prefix}-{}", i + 1))
                        .pt(px(8.)).border_t_1().border_color(theme::border()).into_any_element()
                }
                (PanelBlock::Kv(items), _) => render_facts(items, site, buttons, view, &id)
                    .pt(px(8.)).border_t_1().border_color(theme::border()).into_any_element(),
                (block, _) => render_block(block, site, buttons, view, &id),
            }
        }))
        .into_any_element()
}

/// Cabeçalho do cartão: o nome do registro em negrito com o selo à direita e, embaixo, o tipo em mono.
fn render_card_header(h: &HeaderBlock, site: &str, buttons: &ButtonIndex<'_>, view: &View<'_>, id: &str) -> AnyElement {
    let name = h.id.clone().or_else(|| h.title.clone());
    let title = if h.id.is_some() { h.title.clone() } else { None };
    div().w_full().min_w_0().flex().flex_col().gap(px(3.))
        .child(div().w_full().flex().flex_row().items_start().justify_between().gap(px(8.))
            .children(name.map(|text| div().min_w_0().whitespace_normal().text_size(px(14.)).line_height(px(19.))
                .font_weight(FontWeight::BOLD).text_color(theme::text())
                .when(h.id_mono, |el| el.font_family(theme::CODE_MONO)).child(text)))
            .children(h.badge.as_ref().map(|badge| {
                let click = resolve_click(site, badge.pane_id.as_deref(), badge.button_key.as_deref(), buttons, view);
                render_badge(format!("{id}-hb"), badge, click)
            })))
        .children(h.kind.clone().map(|kind| div().min_w_0().truncate().font_family(theme::CODE_MONO)
            .text_size(px(11.5)).line_height(px(15.)).text_color(theme::muted()).child(kind)))
        .children(title.map(|t| div().pt(px(3.)).min_w_0().whitespace_normal().text_size(px(13.)).line_height(px(18.))
            .font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(t)))
        .children(h.subtitle.clone().map(|sub| div().min_w_0().whitespace_normal().text_size(px(11.5)).line_height(px(16.))
            .text_color(theme::muted()).when(h.subtitle_mono, |el| el.font_family(theme::CODE_MONO)).child(sub)))
        .into_any_element()
}

/// Campos do registro numa linha compacta de fatos, sem a caixa própria: o cartão já é a caixa.
fn render_facts(items: &[KvItem], site: &str, buttons: &ButtonIndex<'_>, view: &View<'_>, id: &str) -> Div {
    div().w_full().min_w_0().flex().flex_row().flex_wrap().gap_x(px(16.)).gap_y(px(6.))
        .children(items.iter().enumerate().map(|(i, item)| {
            div().min_w_0().flex().flex_row().flex_wrap().items_center().gap(px(6.))
                .child(div().text_size(px(11.)).line_height(px(14.)).text_color(theme::muted()).child(item.label.clone()))
                .when_some(item.badge.as_ref(), |d, b| {
                    let click = resolve_click(site, b.pane_id.as_deref(), b.button_key.as_deref(), buttons, view);
                    d.child(render_badge(format!("{id}-kvb-{i}"), b, click))
                })
                .when_some(item.value.clone(), |d, val| {
                    d.child(div().min_w_0().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text()).when(item.mono, |el| el.font_family(theme::CODE_MONO)).child(val))
                })
        }))
}

/// O JSON do contrato no nó oculto do marcador, sem ler as subárvores escondidas.
pub(super) fn find_marker_json(node: &Value) -> Option<&str> {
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
            let filters = value.get("filters").and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(parse_filter).collect())
                .unwrap_or_default();
            Some(PanelBlock::Section(SectionBlock { title, open, button_key, blocks, filters }))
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
        chips: value.get("chips").and_then(Value::as_array).map(|arr| arr.iter().filter_map(parse_list_chip).collect()),
        chips_empty: non_empty_str(value, "chips_empty"),
        dim: value.get("dim").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn parse_list_chip(value: &Value) -> Option<ListChip> {
    Some(ListChip {
        text: non_empty_str(value, "text")?,
        badge: value.get("badge").and_then(parse_badge),
        meta: non_empty_str(value, "meta"),
        meta_mono: value.get("meta_mono").and_then(Value::as_bool).unwrap_or(false),
        button_key: non_empty_str(value, "button_key"),
        url: value.get("url").and_then(super::safe_href),
    })
}

fn parse_filter(value: &Value) -> Option<SectionFilter> {
    Some(SectionFilter {
        label: non_empty_str(value, "label")?,
        button_key: non_empty_str(value, "button_key")?,
        selected: value.get("selected").and_then(Value::as_bool).unwrap_or(false),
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
    render_indices(blocks, &(0..blocks.len()).collect::<Vec<_>>(), site, buttons, view, prefix)
}

/// Os blocos `list` em coluna; um `kv` seguido de `actions` vira uma faixa só, com os botões no fim dela.
fn render_indices(blocks: &[PanelBlock], list: &[usize], site: &str, buttons: &ButtonIndex<'_>, view: &View<'_>, prefix: &str) -> AnyElement {
    div().flex().flex_col().gap(px(10.)).w_full().min_w_0()
        .children(with_trailing_actions(blocks, list).into_iter().map(|(i, actions)| {
            let id = format!("{prefix}-{i}");
            match (&blocks[i], actions.map(|j| &blocks[j])) {
                (PanelBlock::Kv(items), Some(PanelBlock::Actions(acts))) => {
                    with_actions(render_kv_fields(items, site, buttons, view, &id, false).into_any_element(), acts, site, buttons, view, &format!("{prefix}-{}", i + 1))
                        .px(px(12.)).py(px(10.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::boxed())
                        .into_any_element()
                }
                (block, _) => render_block(block, site, buttons, view, &id),
            }
        }))
        .into_any_element()
}

/// Campos à esquerda e os botões no fim da mesma faixa; sem espaço, os botões descem para a linha de baixo.
fn with_actions(fields: AnyElement, acts: &[ActionSpec], site: &str, buttons: &ButtonIndex<'_>, view: &View<'_>, id: &str) -> Div {
    div().w_full().min_w_0().flex().flex_row().flex_wrap().items_center().gap_x(px(16.)).gap_y(px(8.))
        .child(div().flex_1().min_w_0().child(fields))
        .child(div().min_w_0().ml_auto().flex().flex_row().flex_wrap().items_center().gap(px(6.))
            .children(acts.iter().enumerate().map(|(k, act)| {
                render_action_button(format!("{id}-act-{k}"), act, false, action_click(site, act, buttons, view))
            })))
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
        PanelBlock::Steps(items) => render_steps(items, view, id),
        PanelBlock::Alert(alert) => render_alert_banner(id, alert, buttons, site, view),
        PanelBlock::Actions(items) => div().w_full().flex().flex_row().flex_wrap().items_center().gap(px(6.)).pt(px(2.))
            .children(items.iter().enumerate().map(|(i, act)| {
                render_action_button(format!("{id}-act-{i}"), act, false, action_click(site, act, buttons, view))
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
    render_kv_fields(items, site, buttons, view, id, true)
        .px(px(12.)).py(px(10.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::boxed())
        .into_any_element()
}

/// Os campos do `kv`. `spread`: dividem a largura toda em colunas iguais; sem ele (há botões na faixa), ficam juntos
/// à esquerda com o espaçamento normal.
fn render_kv_fields(items: &[KvItem], site: &str, buttons: &ButtonIndex<'_>, view: &View<'_>, id: &str, spread: bool) -> Div {
    div().w_full().min_w_0().flex().flex_row().flex_wrap().gap_x(px(if spread { 16. } else { 28. })).gap_y(px(8.))
        .children(items.iter().enumerate().map(|(i, item)| {
            div().when(spread, |d| d.flex_1().min_w(px(120.))).min_w_0().flex().flex_col().gap(px(3.))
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

    let toggle_el = match click {
        Some(on_click) => head.flex_1().id(SharedString::from(format!("{id}-hd"))).cursor_pointer()
            .hover(|d| d.bg(theme::hover()))
            .on_click(move |_, window, cx| on_click(window, cx))
            .into_any_element(),
        None => head.flex_1().into_any_element(),
    };
    // Os filtros ficam fora da área que abre e fecha a seção.
    let filters = (!sec.filters.is_empty()).then(|| {
        div().flex_shrink_0().mr(px(8.)).flex().flex_row().items_center().gap(px(2.)).p(px(2.))
            .rounded(px(7.)).border_1().border_color(theme::border())
            .children(sec.filters.iter().enumerate().map(|(i, f)| {
                let click = resolve_click(site, None, Some(&f.button_key), buttons, view);
                let el = div().id(SharedString::from(format!("{id}-flt-{i}"))).h(px(22.)).px(px(9.)).flex().items_center()
                    .rounded(px(5.)).text_size(px(11.5)).line_height(px(15.))
                    .when(f.selected, |d| d.bg(theme::accent_dim()).text_color(theme::accent_text()).font_weight(FontWeight::SEMIBOLD))
                    .when(!f.selected, |d| d.text_color(theme::muted()))
                    .child(f.label.clone());
                match click {
                    Some(on_click) if !f.selected => el.cursor_pointer().hover(|d| d.bg(theme::hover()).text_color(theme::text()))
                        .on_click(move |_, window, cx| on_click(window, cx)).into_any_element(),
                    _ => el.into_any_element(),
                }
            }))
    });
    let header_el = div().w_full().flex().flex_row().items_center().child(toggle_el).children(filters);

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
                        d.child(render_action_button(format!("{id}-la-{i}"), act, true, action_click(site, act, buttons, view)))
                    })
            });

            let row = div().w_full().min_w_0().flex().flex_col().gap(px(4.))
                .px(px(9.)).py(px(7.)).rounded(px(7.)).border_1().border_color(theme::border()).bg(theme::raised())
                .when(item.dim, |d| d.opacity(0.55));
            if let Some(chips) = &item.chips {
                // Três colunas de proporção fixa: as linhas da lista se alinham entre si.
                let middle = div().flex_grow(1.).flex_basis(px(180.)).min_w_0().flex().flex_row().flex_wrap().items_center().gap(px(5.))
                    .when(chips.is_empty(), |d| d.child(div().text_size(px(11.5)).text_color(theme::faint())
                        .child(item.chips_empty.clone().unwrap_or_else(|| tr("plugin_list_no_chips")))))
                    .children(chips.iter().enumerate().map(|(c, chip)| {
                        let click = chip.url.as_deref().map(url_click)
                            .or_else(|| resolve_click(site, None, chip.button_key.as_deref(), buttons, view));
                        render_list_chip(format!("{id}-lc-{i}-{c}"), chip, click)
                    }));
                return row.child(div().w_full().min_w_0().flex().flex_row().flex_wrap().items_center().gap(px(10.))
                        .child(left.flex_grow(0.).w(relative(0.36)).min_w(px(160.)))
                        .child(middle)
                        .children(right))
                    .when_some(item.error.clone(), |d, err| {
                        d.child(div().min_w_0().text_size(px(11.5)).line_height(px(16.))
                            .text_color(theme::danger_text()).whitespace_normal().child(err))
                    });
            }
            row.child(div().w_full().min_w_0().flex().flex_row().flex_wrap().items_center().justify_between().gap(px(8.))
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

/// Pílula de um item: o texto em mono, o selo no tom dele e o tempo; clicável quando o mod deu `url` ou `button_key`.
fn render_list_chip(id: String, chip: &ListChip, click: Option<Click>) -> AnyElement {
    let tone = chip.badge.as_ref().map_or(Tone::Neutral, |b| b.tone);
    let (bg, border, fg) = tone_colors(tone);
    let el = div().id(SharedString::from(id.clone())).h(px(22.)).px(px(8.)).flex().flex_row().items_center().gap(px(6.))
        .rounded_full().border_1().border_color(border).bg(bg).text_size(px(11.)).line_height(px(14.))
        .child(div().font_family(theme::CODE_MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(chip.text.clone()))
        .children(chip.badge.as_ref().map(|b| div().flex().flex_row().items_center().gap(px(3.)).text_color(fg)
            .children(render_badge_icon(&id, b.icon, fg)).child(b.text.clone())))
        .children(chip.meta.clone().map(|m| div().text_color(theme::muted()).when(chip.meta_mono, |d| d.font_family(theme::CODE_MONO)).child(m)));
    match click {
        Some(on_click) => el.cursor_pointer().hover(move |d| d.border_color(fg.alpha(0.7)))
            .on_click(move |_, window, cx| on_click(window, cx)).into_any_element(),
        None => el.into_any_element(),
    }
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

/// Resumo da trilha: a etapa que falhou, a que roda agora ou quantas terminaram.
pub(super) fn steps_summary(items: &[StepItem]) -> (String, Option<String>) {
    if let Some(step) = items.iter().find(|s| s.state == StepState::Failed) {
        return (tr("plugin_steps_stopped_at"), Some(step.label.clone()));
    }
    if let Some(step) = items.iter().find(|s| s.state == StepState::Running) {
        return (tr("plugin_steps_now_at"), Some(step.label.clone()));
    }
    let done = items.iter().filter(|s| s.state == StepState::Ok).count();
    let text = match (done, items.len()) {
        (1, 1) => tr("plugin_steps_done_one"),
        (d, t) if d == t => tr("plugin_steps_done").replace("{n}", &d.to_string()),
        (d, t) => tr("plugin_steps_partial").replace("{done}", &d.to_string()).replace("{total}", &t.to_string()),
    };
    (text, None)
}

/// Etapas como trilha horizontal, um segmento por etapa (nome no hover), e a legenda; o link "etapas" abre a lista.
fn render_steps(items: &[StepItem], view: &View<'_>, id: &str) -> AnyElement {
    let open = view.open_steps.contains(id);
    let segments = div().w_full().flex().flex_row().gap(px(3.))
        .children(items.iter().enumerate().map(|(i, step)| {
            let color = match step.state {
                StepState::Ok => theme::success(),
                StepState::Running => theme::accent(),
                StepState::Failed => theme::danger(),
                StepState::Pending => theme::faint().alpha(0.5),
            };
            let bar = if step.state == StepState::Running && !view.still {
                chrome::PulseBar::new(SharedString::from(format!("{id}-pulse-{i}")), color).into_any_element()
            } else { div().w_full().h(px(6.)).rounded(px(3.)).bg(color).into_any_element() };
            let tip = match &step.duration { Some(d) => format!("{} · {d}", step.label), None => step.label.clone() };
            // A faixa de toque é mais alta que a barra: 6 px era pouco para o hover achar.
            div().id(SharedString::from(format!("{id}-seg-{i}"))).flex_1().min_w(px(6.)).h(px(14.)).flex().items_center()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(bar)
        }));
    let (lead, step) = steps_summary(items);
    let failed = items.iter().any(|s| s.state == StepState::Failed);
    let legend = div().w_full().flex().flex_row().items_center().justify_between().gap(px(8.))
        .text_size(px(11.5)).line_height(px(15.))
        .child(div().flex_1().min_w_0().flex().flex_row().gap(px(4.)).overflow_hidden().text_color(theme::muted())
            .child(div().flex_shrink_0().child(lead))
            .children(step.map(|label| div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
                .text_color(if failed { theme::danger_text() } else { theme::text() }).child(label))))
        .children(view.toggle_steps.clone().map(|toggle| {
            let key = id.to_owned();
            div().id(SharedString::from(format!("{id}-toggle"))).flex_shrink_0().flex().flex_row().items_center().gap(px(3.))
                .cursor_pointer().text_color(theme::accent_text()).hover(|d| d.opacity(0.8))
                .child(tr("plugin_steps_toggle"))
                .child(chrome_chevron(open, theme::accent_text()))
                .on_click(move |_, window, cx| toggle(&key, !open, window, cx))
        }));
    div().w_full().min_w_0().flex().flex_col().gap(px(4.))
        .child(segments)
        .child(legend)
        .children(open.then(|| div().pt(px(4.)).child(render_steps_list(items, id))))
        .into_any_element()
}

fn render_steps_list(items: &[StepItem], id: &str) -> AnyElement {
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

#[cfg(test)]
mod tests {
    // Sem `super::*`: ele traz o `test` do gpui por cima do atributo padrão.
    use super::{
        arrange, parse_block, parse_list_item, parse_step_item, reading_width, steps_summary, units, with_trailing_actions,
        Arrangement, PanelBlock, Run, SectionFilter, StepItem, Tone,
    };
    use serde_json::{json, Value};

    #[test]
    fn actions_right_after_the_fields_share_their_strip() {
        let blocks: Vec<PanelBlock> = [
            json!({"type": "header", "id": "PM-1", "title": "Título"}),
            json!({"type": "kv", "items": [{"label": "Responsável", "value": "Ana"}, {"label": "Versão", "value": "1.2"}]}),
            json!({"type": "actions", "items": [{"label": "Abrir no help", "button_key": "abrir"}]}),
            json!({"type": "divider"}),
            json!({"type": "kv", "items": [{"label": "Solto", "value": "x"}]}),
            json!({"type": "actions", "items": [{"label": "Copiar link", "button_key": "copiar"}]}),
            json!({"type": "text", "text": "fim"}),
            json!({"type": "actions", "items": [{"label": "Outra", "button_key": "outra"}]}),
        ].iter().map(|v| parse_block(v, 0).expect("bloco válido")).collect();
        // Fora de um cabeçalho, as ações depois dos campos entram na unidade deles; depois de texto, não.
        assert_eq!(units(&blocks), vec![vec![0, 1, 2], vec![4, 5], vec![6], vec![7]]);
        let all: Vec<usize> = (0..blocks.len()).collect();
        assert_eq!(with_trailing_actions(&blocks, &all),
            vec![(0, None), (1, Some(2)), (3, None), (4, Some(5)), (6, None), (7, None)]);
        // Só o vizinho imediato: com o bloco do meio fora da lista, nada se junta.
        assert_eq!(with_trailing_actions(&blocks, &[1, 5]), vec![(1, None), (5, None)]);
    }

    #[test]
    fn a_build_card_keeps_its_actions_below_the_steps_and_the_alert() {
        let blocks: Vec<PanelBlock> = [
            json!({"type": "header", "id": "pdesk#240", "badge": {"text": "falhou", "tone": "err"}}),
            json!({"type": "steps", "items": [{"label": "Build", "state": "ok"}, {"label": "Testes", "state": "failed"}]}),
            json!({"type": "alert", "tone": "err", "title": "Testes falharam"}),
            json!({"type": "actions", "items": [{"label": "Abrir build", "url": "https://jenkins.exemplo/job/240"}]}),
            json!({"type": "header", "id": "pdesk#241"}),
            json!({"type": "steps", "items": [{"label": "Build", "state": "running"}]}),
            json!({"type": "actions", "items": [
                {"label": "Abrir build", "url": "https://jenkins.exemplo/job/241"},
                {"label": "Copiar link", "copy": "https://jenkins.exemplo/job/241"},
            ]}),
        ].iter().map(|v| parse_block(v, 0).expect("bloco válido")).collect();
        // Cada cabeçalho leva a trilha, o alerta e os botões que vêm depois dele: um cartão por build.
        assert_eq!(units(&blocks), vec![vec![0, 1, 2, 3], vec![4, 5, 6]]);
        let PanelBlock::Actions(acts) = &blocks[6] else { panic!("ações esperadas") };
        assert_eq!(acts.len(), 2);
        // Na tela larga, cada unidade vira um cartão próprio na grade.
        assert_eq!(arrange(&blocks, 1400.), Arrangement::Flow(vec![Run::Cards(vec![vec![0], vec![1], vec![], vec![]])]));
    }

    #[test]
    fn a_list_chip_and_a_list_action_open_only_a_safe_url() {
        let item = parse_list_item(&json!({"title": "Push · pserver", "chips": [
            {"text": "pdesk#240", "url": "https://jenkins.exemplo/job/240"},
            {"text": "pdesk#241", "url": "javascript:alert(1)"},
        ], "action": {"label": "Abrir", "url": "file:///etc/passwd"}})).expect("item válido");
        let chips = item.chips.expect("pílulas presentes");
        // A pílula com endereço recusado continua à vista, só sem clique.
        assert_eq!(chips.iter().map(|c| (c.text.as_str(), c.url.as_deref())).collect::<Vec<_>>(),
            [("pdesk#240", Some("https://jenkins.exemplo/job/240")), ("pdesk#241", None)]);
        assert_eq!(item.action, None);
    }

    #[test]
    fn the_reading_column_grows_with_the_screen_up_to_its_cap() {
        assert_eq!(reading_width(1100.), 660.);
        assert_eq!(reading_width(1200.), 1200. - 420. - 18. - 10.);
        assert_eq!(reading_width(2400.), 850.);
    }

    #[test]
    fn list_chips_dim_and_section_filters_are_read_and_old_panels_stay_as_they_were() {
        // Texto cru: o `json!` deste tamanho passa do limite de recursão das macros.
        let raw: Value = serde_json::from_str(r#"{ "type": "section", "title": "Acompanhamentos", "filters": [
                { "label": "Desta PM", "button_key": "pm-acomp-pm", "selected": true },
                { "label": "Todos", "button_key": "pm-acomp-todos" },
                { "label": "Sem botão" }
            ], "blocks": [{ "type": "list", "items": [
                { "title": "Push · pserver", "details": ["pdesk#240"], "dim": true, "chips": [
                    { "text": "pdesk#240", "badge": { "text": "ok", "tone": "ok" }, "meta": "5m 17s", "meta_mono": true, "button_key": "b-240" },
                    { "badge": { "text": "sem texto" } }
                ] },
                { "title": "Sem build", "chips": [], "chips_empty": "sem build ainda" },
                { "title": "Antigo", "details": ["linha"] }
            ] }] }"#).expect("JSON do teste");
        let section = parse_block(&raw, 0);
        let Some(PanelBlock::Section(sec)) = section else { panic!("seção esperada") };
        assert_eq!(sec.filters, vec![
            SectionFilter { label: "Desta PM".into(), button_key: "pm-acomp-pm".into(), selected: true },
            SectionFilter { label: "Todos".into(), button_key: "pm-acomp-todos".into(), selected: false },
        ]);
        let PanelBlock::List(items) = &sec.blocks[0] else { panic!("lista esperada") };
        let chips = items[0].chips.as_ref().expect("pílulas presentes");
        assert_eq!(chips.len(), 1, "pílula sem texto fica de fora");
        assert_eq!(chips[0].text, "pdesk#240");
        assert_eq!(chips[0].badge.as_ref().map(|b| b.tone), Some(Tone::Ok));
        assert_eq!((chips[0].meta.as_deref(), chips[0].meta_mono, chips[0].button_key.as_deref()), (Some("5m 17s"), true, Some("b-240")));
        assert!(items[0].dim);
        assert_eq!(items[1].chips.as_deref(), Some(&[][..]), "lista vazia é diferente de ausente");
        assert_eq!(items[1].chips_empty.as_deref(), Some("sem build ainda"));
        assert_eq!((items[2].chips.is_none(), items[2].dim, items[2].details.len()), (true, false, 1));
    }

    #[test]
    fn steps_summary_names_the_failed_then_the_running_step_or_counts_the_done() {
        let steps = |states: &[(&str, &str)]| -> Vec<StepItem> {
            states.iter().filter_map(|(l, s)| parse_step_item(&json!({ "label": l, "state": s }))).collect()
        };
        let summary = |items: &[StepItem]| steps_summary(items).1;
        assert_eq!(summary(&steps(&[("Build", "ok"), ("Testes", "failed"), ("Deploy", "running")])), Some("Testes".into()));
        assert_eq!(summary(&steps(&[("Build", "ok"), ("Testes", "running"), ("Deploy", "pending")])), Some("Testes".into()));
        let (text, step) = steps_summary(&steps(&[("Build", "ok"), ("Deploy", "ok")]));
        assert_eq!(step, None);
        assert!(text.contains('2'), "conta as etapas concluídas: {text}");
        let (text, _) = steps_summary(&steps(&[("Build", "ok"), ("Deploy", "pending")]));
        assert!(text.contains('1') && text.contains('2'), "parcial diz quantas de quantas: {text}");
    }
}
