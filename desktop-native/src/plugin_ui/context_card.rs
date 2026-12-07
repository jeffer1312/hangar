//! Contrato genérico `context_cards` para cartões de resumo vivo na aba `Contexto` do painel direito.
//!
//! Serviços externos conectados via canal IPC (ou mods) podem publicar um cartão compacto que mostra
//! o estado atual da tarefa/contexto e linhas clicáveis para abrir os painéis associados.
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, button::{Button, ButtonCustomVariant, ButtonVariants}};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{BadgeIcon, BadgeSpec, non_empty_str, parse_badge, render_badge, render_badge_wrapping};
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

impl ContextCardItem {
    /// Algo rodando agora (build, revisão, pipeline): o selo traz o spinner.
    fn running(&self) -> bool { self.badge.as_ref().is_some_and(|badge| badge.icon == BadgeIcon::Spinner) }
}

/// Como os itens do cartão aparecem: uma linha cada (`rows`, o padrão) ou uma fileira de chips de mesma largura.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardLayout {
    #[default]
    Rows,
    Chips,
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
    pub layout: CardLayout,
    /// Painéis (`id` de `plugin_panes`) que o expandir abre lado a lado na tela grande, na ordem publicada.
    pub expand_panes: Vec<String>,
    /// `lead.pane_prefix` da linha da faixa acima do prompt que este cartão substitui enquanto existir.
    pub replaces_strip: Option<String>,
}

impl ContextCardSpec {
    /// Painel que o cabeçalho abre no comportamento antigo: o `open_pane_id` ou o primeiro item com painel.
    pub fn header_pane(&self) -> Option<String> {
        self.open_pane_id.clone().or_else(|| self.items.iter().find_map(|item| item.pane_id.clone()))
    }

    /// Os painéis de `expand_panes` que existem agora (`available`), na ordem do cartão. Vazio: o expandir segue o
    /// comportamento antigo.
    pub fn expand_targets(&self, available: &[String]) -> Vec<String> {
        self.expand_panes.iter().filter(|id| available.contains(id)).cloned().collect()
    }

    /// Destino do clique em `pane` (`None`: o ícone de expandir). As abas da tela grande são só as de `expand_panes`:
    /// painel delas abre a aba dele, e outro painel publicado abre acima do prompt. Item sem painel publicado cai na
    /// primeira aba; sem aba publicada, vale o comportamento antigo.
    pub fn open_target(&self, pane: Option<String>, published: &[String]) -> Option<CardOpen> {
        let targets = self.expand_targets(published);
        match pane {
            Some(pane) if targets.contains(&pane) => Some(CardOpen::Expanded(pane)),
            Some(pane) if targets.is_empty() || published.contains(&pane) => Some(CardOpen::Panel(pane)),
            _ => targets.into_iter().next().map(CardOpen::Expanded).or_else(|| self.header_pane().map(CardOpen::Panel)),
        }
    }

    /// O item do cartão que abre o painel `pane`: o que o aponta, ou o que abre o painel do cabeçalho.
    fn item_for(&self, pane: &str) -> Option<&ContextCardItem> {
        self.items.iter().find(|item| item.pane_id.as_deref() == Some(pane))
            .or_else(|| self.items.iter().find(|item| item.pane_id.is_none() && self.open_pane_id.as_deref() == Some(pane)))
    }

    /// O `detail` do chip do painel (`3` em "MR 3"), para o rótulo da aba da tela grande.
    pub fn tab_detail(&self, pane: &str) -> Option<String> { self.item_for(pane)?.detail.clone() }

    /// O selo do chip do painel, desenhado na aba da tela grande.
    pub fn tab_badge(&self, pane: &str) -> Option<AnyElement> {
        let item = self.item_for(pane)?;
        Some(render_badge(format!("plg-xtab-badge-{pane}"), item.badge.as_ref()?, None))
    }
}

/// A aba de um painel na tela grande, sem clique nem dica: a tela os põe, a miniatura da novidade a mostra como está.
pub fn expanded_tab(pane: &str, name: String, badge: Option<AnyElement>, active: bool, cx: &App) -> Button {
    Button::new(SharedString::from(format!("plugin-expanded-tab-{pane}")))
        .custom(ButtonCustomVariant::new(cx)
            .color(if active { theme::hover() } else { transparent_black() })
            .foreground(if active { theme::text() } else { theme::muted() })
            .hover(theme::hover()).active(theme::hover()))
        .h(px(32.)).px(px(12.)).rounded(px(8.)).toggled(active)
        .child(div().flex().items_center().gap(px(8.)).text_size(px(13.5))
            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .child(name)
            .children(badge))
}

/// Para onde vai o clique no cartão.
#[derive(Debug, PartialEq, Eq)]
pub enum CardOpen {
    /// A tela grande, nesta aba.
    Expanded(String),
    /// O painel acima do prompt.
    Panel(String),
}

/// Os cartões abrem todos os painéis publicados na tela grande: a linha do mod minimizado acima da caixa de texto só
/// repetiria o cartão.
pub fn cards_cover_panes(cards: &[ContextCardSpec], published: &[String]) -> bool {
    !published.is_empty() && published.iter().all(|id| cards.iter().any(|card| card.expand_panes.contains(id)))
}

/// Os `replaces_strip` dos cartões da sessão: as linhas da faixa com esses prefixos cedem o lugar ao cartão.
pub fn replaced_strips(cards: &[ContextCardSpec]) -> Vec<String> {
    cards.iter().filter_map(|card| card.replaces_strip.clone()).collect()
}

/// Um cartão a partir da entrada publicada (`{plugin, card}`): a animação da novidade monta o dela assim.
pub fn parse_card(entry: &Value) -> Option<ContextCardSpec> { parse_entry(entry) }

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
    let layout = match card.get("layout").and_then(Value::as_str) {
        Some("chips") => CardLayout::Chips,
        _ => CardLayout::Rows,
    };
    let mut expand_panes: Vec<String> = Vec::new();
    for id in card.get("expand_panes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let id = id.trim();
        if !id.is_empty() && !expand_panes.iter().any(|seen| seen == id) { expand_panes.push(id.to_owned()); }
    }
    let replaces_strip = non_empty_str(card, "replaces_strip");
    Some(ContextCardSpec {
        plugin, title, mono_title, subtitle, badge, items, footer, open_pane_id, layout, expand_panes, replaces_strip,
    })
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
/// Clicar no cabeçalho ou em qualquer item com painel chama `on_open(pane_id)`. Com `expand_panes`, o ícone de expandir
/// do cabeçalho chama `on_open(None)`: quem recebe abre a tela grande sem coluna em destaque.
pub fn render_card(
    spec: &ContextCardSpec,
    id_prefix: &str,
    on_open: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
) -> AnyElement {
    let header = render_header(spec, id_prefix, on_open.clone());
    let rows: Vec<AnyElement> = match spec.layout {
        CardLayout::Rows => spec
            .items
            .iter()
            .enumerate()
            .map(|(idx, item)| render_item(spec, item, idx, id_prefix, on_open.clone()))
            .collect(),
        CardLayout::Chips if spec.items.is_empty() => Vec::new(),
        CardLayout::Chips => vec![render_chips(spec, id_prefix, on_open.clone())],
    };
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
    let expandable = !spec.expand_panes.is_empty();
    let header_pane = if expandable { None } else { spec.header_pane() };
    let header_clickable = expandable || header_pane.is_some();
    let mono_title = spec.mono_title || spec.layout == CardLayout::Chips;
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
                                .when(mono_title, |d| d.font_family(theme::CODE_MONO))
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

/// Fileira de chips de mesma largura: rótulo pequeno em maiúsculas (com o `detail` em mono ao lado) e o selo embaixo,
/// que quebra em mais linhas em vez de cortar.
fn render_chips(
    spec: &ContextCardSpec,
    id_prefix: &str,
    on_open: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
) -> AnyElement {
    let expandable = !spec.expand_panes.is_empty();
    let chips = spec.items.iter().enumerate().map(|(idx, item)| {
        let target = item.pane_id.clone().or_else(|| spec.open_pane_id.clone());
        let clickable = expandable || target.is_some();
        let running = item.running();
        let on_open = on_open.clone();
        div()
            .id(SharedString::from(format!("{id_prefix}-chip-{idx}")))
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .px(px(4.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            // Rodando, a borda leva a cor de informação, como o cartão do build na tela grande; o spinner do selo gira.
            .border_color(if running { theme::accent().alpha(0.6) } else { theme::border() })
            .bg(theme::inset())
            .flex()
            .flex_col()
            .gap(px(5.))
            .when(clickable, |el| {
                el.cursor_pointer()
                    .hover(|d| d.bg(theme::hover()).border_color(theme::accent()))
                    .on_click(move |_, window, cx| on_open(target.clone(), window, cx))
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.))
                    .text_size(px(10.))
                    .line_height(px(13.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::muted())
                            .child(item.label.to_uppercase()),
                    )
                    .when_some(item.detail.as_ref(), |el, detail| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .font_family(theme::CODE_MONO)
                                .text_color(theme::faint())
                                .child(detail.clone()),
                        )
                    }),
            )
            .when_some(item.badge.as_ref(), |el, badge| {
                el.child(render_badge_wrapping(format!("{id_prefix}-chip-{idx}-badge"), badge))
            })
            .into_any_element()
    });
    div()
        .w_full()
        .min_w_0()
        .px(px(8.))
        .pb(px(8.))
        .flex()
        .flex_row()
        .items_stretch()
        .gap(px(4.))
        .children(chips)
        // Cartão com menos itens guarda as vagas que faltam: um chip só fica do tamanho de um entre três, não a linha toda.
        .children((spec.items.len()..CHIP_SLOTS).map(|_| div().flex_1().flex_basis(px(0.)).min_w_0()))
        .into_any_element()
}

/// Vagas mínimas da fileira de chips.
const CHIP_SLOTS: usize = 3;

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
    fn cards_cover_the_panes_only_when_every_published_pane_opens_in_the_big_screen() {
        let cards = extract(&json!({"context_cards": [{"plugin": "pm", "card": {"title": "PM", "expand_panes": ["pm-pm", "pm-jenkins"]}}]}));
        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        assert!(cards_cover_panes(&cards, &ids(&["pm-jenkins"])));
        assert!(cards_cover_panes(&cards, &ids(&["pm-pm", "pm-jenkins"])));
        assert!(!cards_cover_panes(&cards, &ids(&["pm-jenkins", "pm-comparacao"])), "painel fora do cartão: a linha fica");
        assert!(!cards_cover_panes(&cards, &[]), "sem painel não há linha a esconder");
        assert!(!cards_cover_panes(&[], &ids(&["pm-jenkins"])), "sem cartão a linha fica");
    }

    #[test]
    fn open_target_keeps_the_clicked_pane() {
        let card = extract(&json!({"context_cards": [{"plugin": "pm", "card": {"title": "PM", "open_pane_id": "pm-pm",
            "expand_panes": ["pm-pm", "pm-mr"]}}]})).remove(0);
        let published = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let all = published(&["pm-pm", "pm-mr", "pm-jenkins"]);
        let open = |pane: Option<&str>, ids: &[String]| card.open_target(pane.map(str::to_owned), ids);
        assert_eq!(open(Some("pm-mr"), &all), Some(CardOpen::Expanded("pm-mr".into())));
        assert_eq!(open(Some("pm-jenkins"), &all), Some(CardOpen::Panel("pm-jenkins".into())), "fora das abas: acima do prompt");
        assert_eq!(open(Some("pm-sumiu"), &all), Some(CardOpen::Expanded("pm-pm".into())), "item sem painel publicado: primeira aba");
        assert_eq!(open(None, &all), Some(CardOpen::Expanded("pm-pm".into())));
        let none_yet = published(&["pm-jenkins"]);
        assert_eq!(open(None, &none_yet), Some(CardOpen::Panel("pm-pm".into())), "sem aba publicada: o cabeçalho de antes");
        assert_eq!(open(Some("pm-jenkins"), &none_yet), Some(CardOpen::Panel("pm-jenkins".into())));
    }

    #[test]
    fn a_chip_is_running_only_with_the_spinner_badge() {
        let card = |icon: Value| extract(&json!({"context_cards": [{"plugin": "demo", "card": {"title": "PM", "layout": "chips",
            "items": [{"label": "Jenkins", "detail": "#240", "badge": {"text": "Testes 2/4", "tone": "info", "icon": icon}}]}}]}));
        assert!(card(json!("spinner")).remove(0).items[0].running());
        assert!(card(json!("loading")).remove(0).items[0].running(), "o sinônimo do contrato também");
        assert!(!card(json!("check")).remove(0).items[0].running());
        assert!(!card(Value::Null).remove(0).items[0].running());
    }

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

    #[test]
    fn extract_reads_chips_layout_expand_panes_and_replaced_strip() {
        let payload = json!({
            "context_cards": [{
                "plugin": "pmedico",
                "card": {
                    "title": "PM-20465",
                    "layout": "chips",
                    "expand_panes": ["pm-pm", "", "pm-mr", "pm-pm", 7, "pm-jenkins"],
                    "replaces_strip": "pm-",
                    "items": [
                        {"id": "mr", "label": "MR", "detail": "3", "badge": {"text": "2 threads", "tone": "warn"}, "pane_id": "pm-mr"}
                    ]
                }
            }]
        });
        let cards = extract(&payload);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].layout, CardLayout::Chips);
        assert_eq!(cards[0].expand_panes, ["pm-pm", "pm-mr", "pm-jenkins"]);
        assert_eq!(cards[0].replaces_strip.as_deref(), Some("pm-"));
        assert_eq!(cards[0].items[0].detail.as_deref(), Some("3"));
        assert_eq!(cards[0].items[0].badge.as_ref().map(|b| b.text.as_str()), Some("2 threads"));
        assert_eq!(replaced_strips(&cards), ["pm-"]);
    }

    #[test]
    fn card_without_new_fields_keeps_the_old_behavior() {
        let payload = json!({
            "context_cards": [{
                "plugin": "demo",
                "card": {"title": "T", "layout": "outro", "items": [{"label": "A", "pane_id": "demo-a"}]}
            }]
        });
        let cards = extract(&payload);
        assert_eq!(cards[0].layout, CardLayout::Rows);
        assert!(cards[0].expand_panes.is_empty());
        assert_eq!(cards[0].replaces_strip, None);
        assert_eq!(cards[0].header_pane().as_deref(), Some("demo-a"));
        assert!(replaced_strips(&cards).is_empty());
    }

    #[test]
    fn expand_targets_keep_only_published_panes_in_card_order() {
        let payload = json!({
            "context_cards": [{
                "plugin": "pmedico",
                "card": {"title": "T", "expand_panes": ["pm-pm", "pm-mr", "pm-jenkins"]}
            }]
        });
        let card = &extract(&payload)[0];
        let available = ["pm-jenkins".to_owned(), "outro".to_owned(), "pm-pm".to_owned()];
        assert_eq!(card.expand_targets(&available), ["pm-pm", "pm-jenkins"]);
        assert!(card.expand_targets(&["outro".to_owned()]).is_empty());
    }
}
