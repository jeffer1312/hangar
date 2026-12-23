//! Contrato genérico `hangar:strip:v1:` para a faixa de mods acima do prompt.
//!
//! Um mod pode incluir `<Box key="hangar:strip:v1:<json>" display="none" />` como filho direto do
//! seu `Box` na faixa. No terminal o nó oculto não produz saída; no app nativo ele substitui o
//! desenho cru de terminal por chips, grupos de selos e banners nativos, reutilizando os `Button`
//! reais da subárvore para todo clique.
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{
    action_click, non_empty_str, parse_action, parse_alert, parse_badge, render_action_button, render_alert_banner,
    render_badge, resolve_click, ActionSpec, AlertSpec, BadgeSpec, ButtonIndex,
};
use super::{captured_pane, children, chrome_chevron, plain, text_of, View, BAND_SITE};
use crate::theme;

/// Prefixo da `key` de um nó oculto (`display="none"`) que publica o contrato estruturado de faixa.
pub(super) const STRIP_META_PREFIX: &str = "hangar:strip:v1:";

/// Botão principal da faixa (normalmente o abridor/minimizador do conjunto de painéis do mod).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LeadSpec {
    pub(super) label: String,
    pub(super) mono: bool,
    pub(super) button_key: Option<String>,
    pub(super) pane_prefix: Option<String>,
    pub(super) tooltip: Option<String>,
}

/// Grupo nomeado de selos (ex.: nome de um repositório seguido dos seus estados).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StripGroup {
    pub(super) label: String,
    pub(super) badges: Vec<BadgeSpec>,
}

/// Descrição estruturada de uma linha ou banner de alerta na faixa acima do prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StripSpec {
    pub(super) lead: Option<LeadSpec>,
    pub(super) groups: Vec<StripGroup>,
    pub(super) badges: Vec<BadgeSpec>,
    pub(super) note: Option<String>,
    pub(super) actions: Vec<ActionSpec>,
    pub(super) alert: Option<AlertSpec>,
}

impl StripSpec {
    fn has_row_content(&self) -> bool {
        self.lead.is_some()
            || !self.groups.is_empty()
            || !self.badges.is_empty()
            || self.note.is_some()
            || !self.actions.is_empty()
    }

    /// Só botões, sem nada à esquerda: na ponta direita, a barra larga parecia uma caixa vazia.
    pub(super) fn only_actions(&self) -> bool {
        !self.actions.is_empty() && self.lead.is_none() && self.groups.is_empty() && self.badges.is_empty() && self.note.is_none()
    }

    fn is_empty(&self) -> bool {
        !self.has_row_content() && self.alert.is_none()
    }
}

/// A linha cede ao cartão de contexto que a substitui (`replaces_strip` igual ao `lead.pane_prefix` dela): somem o
/// abridor, os grupos, os selos e a nota, e ficam o alerta e as ações com rótulo. Sem nada disso, a linha some (`None`).
pub(super) fn yield_to_cards(spec: StripSpec, replaced: &[String]) -> Option<StripSpec> {
    let prefix = spec.lead.as_ref().and_then(|lead| lead.pane_prefix.as_deref());
    if !prefix.is_some_and(|prefix| replaced.iter().any(|r| r == prefix)) { return Some(spec); }
    let kept = StripSpec {
        lead: None,
        groups: Vec::new(),
        badges: Vec::new(),
        note: None,
        actions: spec.actions.into_iter().filter(|action| !action.icon_only).collect(),
        alert: spec.alert,
    };
    (!kept.is_empty()).then_some(kept)
}

/// Lê o primeiro marcador `hangar:strip:v1:` filho direto de um `Box` visível que pertença a um
/// único mod (recusa wrapper que envolve `{next}` com nó `engine`, evitando engolir outros mods).
pub(super) fn parse_direct(host: &Value) -> Option<StripSpec> {
    if host["type"] != "Box" || host["props"]["display"] == "none" {
        return None;
    }
    // Roda em todo Box da faixa a cada quadro: a subárvore só é percorrida quando há marcador.
    let spec = children(host).iter().find_map(parse_marker)?;
    (!contains_engine(host)).then_some(spec)
}

/// Renderiza a faixa estruturada nativa preservando os cliques dos `Button` reais da subárvore.
pub(super) fn render(spec: &StripSpec, host: &Value, view: &View<'_>, id_prefix: &str) -> AnyElement {
    let buttons = ButtonIndex::collect(host, host["part"]["plugin"].as_str().filter(|p| !p.is_empty()));
    let alert_el = spec.alert.as_ref().map(|alert| {
        render_alert_banner(&format!("{id_prefix}-alert"), alert, &buttons, BAND_SITE, view)
    });
    let row_el = spec.has_row_content().then(|| render_row(spec, &buttons, view, id_prefix));

    match (alert_el, row_el) {
        (Some(alert), Some(row)) => div().w_full().min_w_0().flex().flex_col().gap(px(8.))
            .child(alert)
            .child(row)
            .into_any_element(),
        (Some(alert), None) => alert,
        (None, Some(row)) => row,
        (None, None) => div().into_any_element(),
    }
}

fn contains_engine(node: &Value) -> bool {
    if !node.is_object() {
        return false;
    }
    if node["type"] == "engine" {
        return true;
    }
    if node["props"]["display"] == "none" {
        return false;
    }
    children(node).iter().any(contains_engine)
}

fn parse_marker(node: &Value) -> Option<StripSpec> {
    if node["type"] != "Box" || node["props"]["display"] != "none" {
        return None;
    }
    let raw = node["props"]["key"].as_str()?.strip_prefix(STRIP_META_PREFIX)?;
    let parsed: Value = serde_json::from_str(raw).ok()?;
    if !parsed.is_object() {
        return None;
    }
    let lead = parsed.get("lead").and_then(parse_lead);
    let groups = parsed.get("groups").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_group).collect())
        .unwrap_or_default();
    let badges = parsed.get("badges").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_badge).collect())
        .unwrap_or_default();
    let note = non_empty_str(&parsed, "note");
    let actions = parsed.get("actions").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_action).collect())
        .unwrap_or_default();
    let alert = parsed.get("alert").and_then(parse_alert);

    let spec = StripSpec { lead, groups, badges, note, actions, alert };
    (!spec.is_empty()).then_some(spec)
}

fn parse_lead(value: &Value) -> Option<LeadSpec> {
    let label = non_empty_str(value, "label")?;
    Some(LeadSpec {
        label,
        mono: value.get("mono").and_then(Value::as_bool).unwrap_or(false),
        button_key: non_empty_str(value, "button_key"),
        pane_prefix: non_empty_str(value, "pane_prefix"),
        tooltip: non_empty_str(value, "tooltip"),
    })
}

fn parse_group(value: &Value) -> Option<StripGroup> {
    let label = non_empty_str(value, "label")?;
    let badges = value.get("badges").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_badge).collect())
        .unwrap_or_default();
    Some(StripGroup { label, badges })
}

fn render_row(spec: &StripSpec, buttons: &ButtonIndex<'_>, view: &View<'_>, id_prefix: &str) -> AnyElement {
    let mut main = div().flex().flex_row().flex_wrap().items_center().gap(px(5.))
        .flex_grow(1.).flex_basis(px(160.)).min_w_0().max_w_full();

    if let Some(lead) = &spec.lead {
        main = main.child(render_lead(lead, buttons, view, id_prefix));
    }

    for (gi, group) in spec.groups.iter().enumerate() {
        let pill = div().min_w_0().max_w_full().flex().flex_row().flex_wrap().items_center().gap(px(4.))
            .pl(px(7.)).pr(px(4.)).py(px(2.)).rounded(px(6.)).border_1()
            .border_color(theme::border()).bg(theme::inset())
            .child(div().text_size(px(11.5)).line_height(px(15.)).font_weight(FontWeight::MEDIUM)
                .text_color(theme::muted()).child(group.label.clone()))
            .children(group.badges.iter().enumerate().map(|(bi, badge)| {
                let click = resolve_click(BAND_SITE, badge.pane_id.as_deref(), badge.button_key.as_deref(), buttons, view);
                render_badge(format!("{id_prefix}-g{gi}-b{bi}"), badge, click)
            }));
        main = main.child(pill);
    }

    for (bi, badge) in spec.badges.iter().enumerate() {
        let click = resolve_click(BAND_SITE, badge.pane_id.as_deref(), badge.button_key.as_deref(), buttons, view);
        main = main.child(render_badge(format!("{id_prefix}-b{bi}"), badge, click));
    }

    if let Some(note) = &spec.note {
        main = main.child(div().min_w_0().whitespace_normal().text_size(px(11.5)).line_height(px(16.))
            .text_color(theme::faint()).child(note.clone()));
    }

    let actions = (!spec.actions.is_empty()).then(|| {
        div().flex_shrink_0().max_w_full().when(!spec.only_actions(), |el| el.ml_auto()).flex().flex_row().flex_wrap().items_center().gap(px(5.))
            .children(spec.actions.iter().enumerate().map(|(ai, act)| {
                render_action_button(format!("{id_prefix}-a{ai}"), act, true, action_click(BAND_SITE, act, buttons, view))
            }))
    });

    div().w_full().min_w_0().flex().flex_row().flex_wrap().items_center().justify_between().gap(px(6.))
        .children((!spec.only_actions()).then_some(main))
        .children(actions)
        .into_any_element()
}

fn render_lead(lead: &LeadSpec, buttons: &ButtonIndex<'_>, view: &View<'_>, id_prefix: &str) -> AnyElement {
    let matched_pane = find_lead_pane(lead, buttons, view);
    let expanded = matched_pane.and_then(|p| p["id"].as_str())
        .is_some_and(|site| view.expanded && view.active.as_deref() == Some(site));
    let chevron = chrome_chevron(expanded, if expanded { theme::accent_text() } else { theme::muted() });
    let base = div().flex_shrink_0().flex().flex_row().items_center().gap(px(4.))
        .h(px(24.)).px(px(8.)).rounded(px(6.)).border_1()
        .text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD)
        .when(lead.mono, |d| d.font_family(theme::CODE_MONO))
        .when(!lead.mono, |d| d.font_family(theme::ui_font()))
        .when(expanded, |d| d.bg(theme::accent_dim()).border_color(theme::accent().alpha(0.45)).text_color(theme::accent_text()))
        .when(!expanded, |d| d.bg(theme::raised()).border_color(theme::border()).text_color(theme::text()))
        .child(chevron)
        .child(lead.label.clone());

    let tip = lead.tooltip.clone().unwrap_or_else(|| lead.label.clone());
    if let Some(site) = matched_pane.and_then(|p| p["id"].as_str()).map(str::to_owned) {
        let toggle = view.toggle.clone();
        base.id(SharedString::from(format!("{id_prefix}-lead-{site}"))).cursor_pointer()
            .focusable().tab_stop(true).role(Role::Button)
            .hover(|d| d.bg(theme::hover()).border_color(theme::accent()))
            .focus_visible(|d| d.border_color(theme::accent()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(move |_, window, cx| toggle(&site, window, cx))
            .into_any_element()
    } else if let Some(key) = lead.button_key.as_deref()
        && let Some(control) = buttons.control(key).cloned()
        && let Some(press) = view.press.clone()
    {
        base.id(SharedString::from(format!("{id_prefix}-lead-btn-{key}"))).cursor_pointer()
            .focusable().tab_stop(true).role(Role::Button)
            .hover(|d| d.bg(theme::hover()).border_color(theme::accent()))
            .focus_visible(|d| d.border_color(theme::accent()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(move |_, window, cx| press(BAND_SITE, &control, window, cx))
            .into_any_element()
    } else {
        base.into_any_element()
    }
}

fn find_lead_pane<'a>(lead: &LeadSpec, buttons: &ButtonIndex<'a>, view: &'a View<'a>) -> Option<&'a Value> {
    if let Some(key) = lead.button_key.as_deref()
        && let Some((btn_node, _)) = buttons.entry(key)
    {
        let label = Some(text_of(&btn_node["props"]["label"])).filter(|s| !s.is_empty())
            .unwrap_or_else(|| plain(btn_node));
        if let Some(pane) = captured_pane(btn_node, &label, view.panes, view.active.as_deref()) {
            return Some(pane);
        }
    }
    let prefix = lead.pane_prefix.as_deref()?;
    let mut members = view.panes.iter()
        .filter(|pane| pane["id"].as_str().is_some_and(|id| id.starts_with(prefix) && id.len() > prefix.len()));
    members.clone().find(|pane| pane["id"].as_str() == view.active.as_deref()).or_else(|| members.next())
}
