//! Contrato genérico `context_cards` para cartões de resumo vivo na aba `Contexto` do painel direito.
//!
//! Serviços externos conectados via canal IPC (ou mods) podem publicar um cartão compacto que mostra
//! o estado atual da tarefa/contexto e linhas clicáveis para abrir os painéis associados.
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{BadgeSpec, non_empty_str, parse_badge, render_badge};
use crate::theme;

/// Linha clicável de um cartão na aba `Contexto`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextCardItem {
    pub id: String,
    pub label: String,
    pub(super) badge: Option<BadgeSpec>,
    pub detail: Option<String>,
    pub detail_mono: bool,
    pub pane_id: Option<String>,
}

/// Cartão compacto publicado por um plugin para a aba `Contexto` do painel direito.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextCardSpec {
    pub plugin: String,
    pub title: String,
    pub mono_title: bool,
    pub subtitle: Option<String>,
    pub(super) badge: Option<BadgeSpec>,
    pub items: Vec<ContextCardItem>,
    pub footer: Option<String>,
    pub open_pane_id: Option<String>,
}

/// Extrai a lista de cartões válidos do campo `context_cards` de um evento `plugin_ui`.
pub(super) fn extract(data: &Value) -> Vec<ContextCardSpec> {
    let Some(entries) = data.get("context_cards").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries.iter().filter_map(parse_entry).collect()
}

fn parse_entry(entry: &Value) -> Option<ContextCardSpec> {
    let plugin = non_empty_str(entry, "plugin")?;
    let card = entry.get("card").filter(|v| v.is_object())?;
    let title = non_empty_str(card, "title")?;
    let mono_title = card.get("mono_title").and_then(Value::as_bool).unwrap_or(false);
    let subtitle = non_empty_str(card, "subtitle");
    let badge = card.get("badge").and_then(parse_badge);
    let footer = non_empty_str(card, "footer");
    let open_pane_id = non_empty_str(card, "open_pane_id");
    let items: Vec<ContextCardItem> = card
        .get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .enumerate()
                .filter_map(|(idx, item)| parse_item(item, idx))
                .collect()
        })
        .unwrap_or_default();
    Some(ContextCardSpec { plugin, title, mono_title, subtitle, badge, items, footer, open_pane_id })
}

fn parse_item(item: &Value, idx: usize) -> Option<ContextCardItem> {
    let label = non_empty_str(item, "label")?;
    let id = non_empty_str(item, "id").unwrap_or_else(|| format!("row-{idx}"));
    let badge = item.get("badge").and_then(parse_badge);
    let detail = non_empty_str(item, "detail");
    let detail_mono = item.get("detail_mono").and_then(Value::as_bool).unwrap_or(false);
    let pane_id = non_empty_str(item, "pane_id");
    Some(ContextCardItem { id, label, badge, detail, detail_mono, pane_id })
}

/// Renderiza um cartão compacto na aba `Contexto` do painel direito.
/// Clicar no cabeçalho ou em qualquer linha com `pane_id` chama `on_open(pane_id)`.
pub fn render_card(
    spec: &ContextCardSpec,
    id_prefix: &str,
    on_open: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
) -> AnyElement {
    let header = render_header(spec, id_prefix, on_open.clone());
    let rows: Vec<AnyElement> = spec
        .items
        .iter()
        .enumerate()
        .map(|(idx, item)| render_item(spec, item, idx, id_prefix, on_open.clone()))
        .collect();
    div()
        .id(SharedString::from(id_prefix.to_owned()))
        .w_full()
        .min_w_0()
        .rounded(px(8.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .children(rows)
        .when_some(spec.footer.as_ref(), |el, footer| el.child(render_footer(footer)))
        .into_any_element()
}

fn render_header(
    spec: &ContextCardSpec,
    id_prefix: &str,
    on_open: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
) -> AnyElement {
    let header_pane = spec.open_pane_id.clone()
        .or_else(|| spec.items.iter().find_map(|item| item.pane_id.clone()));
    let header_clickable = header_pane.is_some();
    div()
        .id(SharedString::from(format!("{id_prefix}-hd")))
        .w_full()
        .min_w_0()
        .px(px(10.))
        .py(px(8.))
        .flex()
        .items_start()
        .justify_between()
        .gap(px(8.))
        .when(header_clickable, |el| {
            let target = header_pane.clone();
            el.cursor_pointer()
                .hover(|d| d.bg(theme::hover()))
                .on_click(move |_, window, cx| on_open(target.clone(), window, cx))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .when(spec.mono_title, |d| d.font_family(theme::CODE_MONO))
                                .child(spec.title.clone()),
                        )
                        .when_some(spec.badge.as_ref(), |el, badge| {
                            el.child(render_badge(format!("{id_prefix}-hd-badge"), badge, None))
                        }),
                )
                .when_some(spec.subtitle.as_ref(), |el, sub| {
                    el.child(div().min_w_0().truncate().text_xs().text_color(theme::muted()).child(sub.clone()))
                }),
        )
        .when(header_clickable, |el| {
            el.child(
                div()
                    .flex_shrink_0()
                    .pt(px(2.))
                    .child(Icon::new(IconName::Maximize).size(px(12.)).text_color(theme::faint())),
            )
        })
        .into_any_element()
}

fn render_item(
    spec: &ContextCardSpec,
    item: &ContextCardItem,
    idx: usize,
    id_prefix: &str,
    on_open: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
) -> AnyElement {
    let pane_target = item.pane_id.clone().or_else(|| spec.open_pane_id.clone());
    let clickable = pane_target.is_some();
    div()
        .id(SharedString::from(format!("{id_prefix}-item-{idx}")))
        .w_full()
        .min_w_0()
        .px(px(10.))
        .py(px(6.))
        .border_t_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .when(clickable, |el| {
            el.cursor_pointer()
                .hover(|d| d.bg(theme::hover()))
                .on_click(move |_, window, cx| on_open(pane_target.clone(), window, cx))
        })
        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme::text()).child(item.label.clone()))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .when_some(item.detail.as_ref(), |el, detail| {
                    el.child(
                        div()
                            .min_w_0()
                            .max_w(px(140.))
                            .truncate()
                            .text_xs()
                            .text_color(theme::muted())
                            .when(item.detail_mono, |d| d.font_family(theme::CODE_MONO))
                            .child(detail.clone()),
                    )
                })
                .when_some(item.badge.as_ref(), |el, badge| {
                    el.child(div().flex_shrink_0().child(render_badge(format!("{id_prefix}-item-{idx}-badge"), badge, None)))
                }),
        )
        .into_any_element()
}

fn render_footer(footer: &str) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .px(px(10.))
        .py(px(6.))
        .border_t_1()
        .border_color(theme::border())
        .text_size(px(11.))
        .text_color(theme::faint())
        .truncate()
        .child(footer.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use serde_json::json;

    #[test]
    fn extract_parses_valid_context_cards_and_skips_malformed() {
        let payload = json!({
            "context_cards": [
                {
                    "plugin": "demo",
                    "card": {
                        "title": "ITEM-42",
                        "mono_title": true,
                        "subtitle": "Ajuste no painel",
                        "badge": {"text": "Em andamento", "tone": "info"},
                        "open_pane_id": "demo-main",
                        "items": [
                            {"id": "a", "label": "Detalhes", "badge": {"text": "OK", "tone": "ok"}, "pane_id": "demo-a"},
                            {"label": "Pipeline", "detail": "2/4", "detail_mono": true}
                        ],
                        "footer": "Atualizado agora"
                    }
                },
                {"plugin": "", "card": {"title": "Sem plugin"}},
                {"plugin": "demo", "card": {}}
            ]
        });
        let cards = extract(&payload);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].plugin, "demo");
        assert_eq!(cards[0].title, "ITEM-42");
        assert!(cards[0].mono_title);
        assert_eq!(cards[0].items.len(), 2);
        assert_eq!(cards[0].items[0].pane_id.as_deref(), Some("demo-a"));
        assert_eq!(cards[0].items[1].id, "row-1");
        assert!(cards[0].items[1].detail_mono);
        assert_eq!(cards[0].footer.as_deref(), Some("Atualizado agora"));
    }
}
