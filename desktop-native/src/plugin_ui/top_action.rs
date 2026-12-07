//! Botão fixo do topo da tela grande do cartão (`top_action` no contrato `hangar:panel:v1`): cada painel pode
//! declarar um, e a tela grande junta os dos painéis dela, na ordem das abas, à direita das abas.
//!
//! `"top_action": {"label": "Help", "url": "https://…"}` abre direto. Com `items` (`label`, `meta`, `meta_mono`,
//! `badge` igual ao dos itens de lista, `url`), um item abre direto e dois ou mais abrem um menu. Sem endereço
//! aproveitável o botão fica apagado, com `empty_hint` como dica. Só http/https passam (`safe_href`): item com
//! endereço recusado sai do menu. Painel publicado pelo canal externo só manda o campo quando o
//! `registered.server_capabilities` traz `ui.panel.top_action.v1`.
use gpui_kit::assets::IconName;
use gpui_kit::component::{Disableable, Icon, button::{Button, ButtonCustomVariant, ButtonVariants}};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{non_empty_str, parse_badge, render_badge, BadgeSpec};
use crate::theme;

/// O botão que um painel pede no topo da tela grande.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopAction {
    pub label: String,
    pub open: TopOpen,
}

/// O que o clique faz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopOpen {
    Url(String),
    /// Um item só: abre direto, e a dica diz qual é.
    One(TopItem),
    Menu(Vec<TopItem>),
    /// Apagado, com a dica do porquê (ex. "Nenhum MR da branch").
    Off(Option<String>),
}

/// Uma linha do menu: rótulo, detalhe, selo e o endereço aberto no clique.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopItem {
    label: String,
    meta: Option<String>,
    meta_mono: bool,
    badge: Option<BadgeSpec>,
    pub url: String,
}

impl TopItem {
    /// Rótulo e detalhe numa linha, para a dica do botão que abre direto.
    pub fn title(&self) -> String {
        match &self.meta { Some(meta) => format!("{} · {meta}", self.label), None => self.label.clone() }
    }

    /// Linha do menu: rótulo, detalhe e, à direita, o selo, como num item de lista do painel.
    pub fn row(&self, id: &str) -> AnyElement {
        div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(12.5))
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(self.label.clone()))
            .when_some(self.meta.clone(), |el, meta| el.child(div().min_w_0().truncate().text_color(theme::muted())
                .when(self.meta_mono, |el| el.font_family(theme::CODE_MONO)).child(meta)))
            .when_some(self.badge.as_ref(), |el, badge| el.child(div().ml_auto().flex_shrink_0()
                .child(render_badge(format!("{id}-badge"), badge, None))))
            .into_any_element()
    }
}

/// Um botão da barra: de qual painel ele vem e se é o da aba à vista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopButton {
    pub pane: String,
    pub action: TopAction,
    pub active: bool,
}

impl TopButton {
    /// O botão sem ação: a tela grande põe o clique, a dica e o menu; a miniatura da novidade o mostra como está.
    pub fn face(&self, cx: &App) -> Button {
        let menu = matches!(self.action.open, TopOpen::Menu(_));
        Button::new(SharedString::from(format!("plugin-expanded-top-{}", self.pane)))
            .custom(ButtonCustomVariant::new(cx)
                .color(if self.active { theme::accent_dim() } else { theme::raised() })
                .foreground(if self.active { theme::accent_text() } else { theme::text() })
                .hover(theme::hover()).active(theme::hover()))
            .flex_shrink_0().h(px(30.)).px(px(10.)).rounded(px(8.)).border_1()
            .border_color(if self.active { theme::accent() } else { theme::border() })
            .disabled(matches!(self.action.open, TopOpen::Off(_)))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD)
                .child(Icon::new(IconName::ExternalLink).size(px(13.)).text_color(theme::accent()))
                .child(self.action.label.clone())
                .when(menu, |el| el.child(Icon::new(IconName::ChevronDown).size(px(12.)).text_color(theme::muted()))))
    }
}

/// O `top_action` declarado no contrato do painel; `None` sem ele ou sem `label`.
pub(super) fn parse(tree: &Value) -> Option<TopAction> {
    /// Só o campo do botão: roda a cada quadro da tela grande, e o resto do contrato (dezenas de KB) não vira `Value`.
    #[derive(serde::Deserialize)]
    struct Contract { top_action: Option<Value> }
    let contract: Contract = serde_json::from_str(super::panel::find_marker_json(tree)?).ok()?;
    let raw = &contract.top_action?;
    let label = non_empty_str(raw, "label")?;
    let open = match raw.get("url").and_then(super::safe_href) {
        Some(url) => TopOpen::Url(url),
        None => {
            let mut items: Vec<TopItem> = raw.get("items").and_then(Value::as_array)
                .map(|items| items.iter().filter_map(parse_item).collect()).unwrap_or_default();
            match items.len() {
                0 => TopOpen::Off(non_empty_str(raw, "empty_hint")),
                1 => TopOpen::One(items.remove(0)),
                _ => TopOpen::Menu(items),
            }
        }
    };
    Some(TopAction { label, open })
}

/// Item sem rótulo ou sem endereço aceito sai do menu: uma linha que não abre nada só confunde.
fn parse_item(value: &Value) -> Option<TopItem> {
    Some(TopItem {
        label: non_empty_str(value, "label")?,
        meta: non_empty_str(value, "meta"),
        meta_mono: value.get("meta_mono").and_then(Value::as_bool).unwrap_or(false),
        badge: value.get("badge").and_then(parse_badge),
        url: value.get("url").and_then(super::safe_href)?,
    })
}

/// A barra da tela grande: um botão por painel que declarou `top_action`, na ordem das abas.
pub fn top_bar<'a>(panes: impl IntoIterator<Item = &'a Value>, active: &str) -> Vec<TopButton> {
    panes.into_iter().filter_map(|pane| {
        let id = pane["id"].as_str()?;
        Some(TopButton { pane: id.to_owned(), action: parse(&pane["tree"])?, active: id == active })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::{parse, top_bar, TopOpen};
    use crate::plugin_ui::panel::PANEL_META_PREFIX;
    use serde_json::{json, Value};

    fn tree(contract: Value) -> Value {
        json!({ "type": "Box", "children": [
            { "type": "Box", "props": { "key": format!("{PANEL_META_PREFIX}{contract}"), "display": "none" } }
        ] })
    }

    fn pane(id: &str, contract: Value) -> Value { json!({ "id": id, "tree": tree(contract) }) }

    #[test]
    fn a_url_opens_directly() {
        let action = parse(&tree(json!({ "blocks": [], "top_action": { "label": "Help", "url": "https://help.exemplo/pm/PM-1" } })))
            .expect("botão declarado");
        assert_eq!(action.label, "Help");
        assert_eq!(action.open, TopOpen::Url("https://help.exemplo/pm/PM-1".to_owned()));
    }

    #[test]
    fn one_item_opens_directly_and_two_open_a_menu_without_the_refused_ones() {
        let one = parse(&tree(json!({ "top_action": { "label": "MRs", "items": [
            { "label": "!412", "meta": "promedico", "url": "https://gitlab.exemplo/mr/412" },
            { "label": "!9", "url": "javascript:alert(1)" },
        ] } }))).expect("botão declarado");
        let TopOpen::One(item) = one.open else { panic!("item único esperado, veio {:?}", one.open) };
        assert_eq!((item.url.as_str(), item.title().as_str()), ("https://gitlab.exemplo/mr/412", "!412 · promedico"));

        let many = parse(&tree(json!({ "top_action": { "label": "MRs", "items": [
            { "label": "!412", "meta": "promedico", "meta_mono": true, "badge": { "text": "2 threads", "tone": "warn" },
              "url": "https://gitlab.exemplo/mr/412" },
            { "label": "!88", "meta": "pserver", "url": "https://gitlab.exemplo/mr/88" },
            { "label": "!7", "url": "file:///etc/passwd" },
            { "label": "!8" },
        ] } }))).expect("botão declarado");
        let TopOpen::Menu(items) = many.open else { panic!("menu esperado, veio {:?}", many.open) };
        assert_eq!(items.iter().map(|i| i.url.as_str()).collect::<Vec<_>>(),
            ["https://gitlab.exemplo/mr/412", "https://gitlab.exemplo/mr/88"]);
    }

    #[test]
    fn without_an_address_the_button_is_off_with_the_hint() {
        let empty = parse(&tree(json!({ "top_action": { "label": "MRs", "items": [], "empty_hint": "Nenhum MR da branch" } })))
            .expect("botão declarado");
        assert_eq!(empty.open, TopOpen::Off(Some("Nenhum MR da branch".to_owned())));
        let refused = parse(&tree(json!({ "top_action": { "label": "Help", "url": "javascript:alert(1)" } }))).expect("botão declarado");
        assert_eq!(refused.open, TopOpen::Off(None));
        assert_eq!(parse(&tree(json!({ "top_action": { "label": "Jenkins" } }))).map(|a| a.open), Some(TopOpen::Off(None)));
    }

    #[test]
    fn no_label_or_no_field_means_no_button() {
        assert_eq!(parse(&tree(json!({ "top_action": { "url": "https://help.exemplo" } }))), None);
        assert_eq!(parse(&tree(json!({ "blocks": [{ "type": "text", "text": "oi" }] }))), None);
        assert_eq!(parse(&json!({ "type": "Box" })), None);
    }

    #[test]
    fn the_bar_follows_the_tabs_skips_panes_without_a_button_and_marks_the_active_one() {
        let panes = [
            pane("pm", json!({ "top_action": { "label": "Help", "url": "https://help.exemplo/pm/PM-1" } })),
            pane("notas", json!({ "blocks": [] })),
            pane("mr", json!({ "top_action": { "label": "MRs", "items": [] } })),
            pane("jenkins", json!({ "top_action": { "label": "Jenkins", "url": "https://jenkins.exemplo/job/x" } })),
        ];
        let bar = top_bar(&panes, "mr");
        assert_eq!(bar.iter().map(|b| (b.pane.as_str(), b.action.label.as_str(), b.active)).collect::<Vec<_>>(),
            [("pm", "Help", false), ("mr", "MRs", true), ("jenkins", "Jenkins", false)]);
    }
}
