//! Contrato genérico `context_cards` para cartões de resumo vivo na aba `Contexto` do painel direito.
//!
//! Serviços externos conectados via canal IPC (ou mods) podem publicar um cartão compacto que mostra
//! o estado atual da tarefa/contexto e linhas clicáveis para abrir os painéis associados.
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, button::{Button, ButtonCustomVariant, ButtonVariants}};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::style::{BadgeIcon, BadgeSpec, Tone, non_empty_str, parse_badge, render_badge, render_badge_icon, tone_colors};
use crate::theme;

/// Linha clicável de um cartão na aba `Contexto`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextCardItem {
    pub label: String,
    pub(super) badge: Option<BadgeSpec>,
    pub detail: Option<String>,
    pub detail_mono: bool,
    pub pane_id: Option<String>,
}

/// Como os itens do cartão aparecem: uma linha cada (`rows`, o padrão) ou uma fileira de chips de mesma largura.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardLayout {
    #[default]
    Rows,
    Chips,
}

/// Um dado curto do cartão ("Frontend", "QA: não"), com o ícone pedido por nome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardFact { pub icon: Option<IconName>, pub text: String }

/// Uma linha de etiquetas do cartão ("Versões" 4.0.21, 4.0.22).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardGroup { pub icon: Option<IconName>, pub label: String, pub values: Vec<String> }

/// O cartão de um ticket como o painel de estado o desenha: o status sai dos itens e os outros viram atalhos.
pub struct Ticket {
    /// Texto, fundo e tinta da pílula.
    pub status: Option<(String, Hsla, Hsla)>,
    pub links: Vec<TicketLink>,
}

pub struct TicketLink { pub label: String, pub value: Option<String>, pub ink: Hsla, pub pane: Option<String> }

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
    /// `ticket`: o painel põe o cartão no lugar do estado do trabalho.
    pub kind: Option<String>,
    /// O tipo do ticket ("Melhoria"), ao lado da chave.
    pub kind_label: Option<String>,
    /// Marca de `assets/integrations` (`jira`).
    pub brand: Option<String>,
    pub facts: Vec<CardFact>,
    pub groups: Vec<CardGroup>,
}

impl ContextCardSpec {
    /// Cartão de ticket: o que o plugin diz, ou o título em forma de chave ("ABC-12") de quem ainda não diz.
    pub fn is_ticket(&self) -> bool { self.kind.as_deref().map_or_else(|| ticket_key(&self.title), |kind| kind == "ticket") }

    /// Os itens como o cartão de ticket os usa. O status é o selo do cartão ou o do item que abre o painel dele.
    pub fn ticket(&self) -> Ticket {
        let pill = |badge: &BadgeSpec| { let (fill, _, ink) = tone_colors(badge.tone); (badge.text.clone(), fill, ink) };
        let own = if self.badge.is_some() { None } else {
            // A ordem de `item_for`: quem aponta o painel vence quem só o herda.
            let with = |test: &dyn Fn(&ContextCardItem) -> bool| self.items.iter().position(|item| item.badge.is_some() && test(item));
            with(&|item| self.open_pane_id.is_none() || item.pane_id == self.open_pane_id).or_else(|| with(&|item| item.pane_id.is_none()))
        };
        Ticket {
            status: self.badge.as_ref().or_else(|| self.items.get(own?)?.badge.as_ref()).map(pill),
            links: self.items.iter().enumerate().filter(|(at, _)| Some(*at) != own).map(|(_, item)| TicketLink {
                label: [Some(item.label.as_str()), item.detail.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "),
                value: item.badge.as_ref().map(|badge| badge.text.clone()),
                ink: item.badge.as_ref().map_or_else(theme::muted, |badge| tone_colors(badge.tone).2),
                pane: item.pane_id.clone().or_else(|| self.open_pane_id.clone()),
            }).collect(),
        }
    }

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
        .map(|arr| arr.iter().filter_map(parse_item).collect())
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
        kind: non_empty_str(card, "kind"), kind_label: non_empty_str(card, "kind_label"), brand: non_empty_str(card, "brand"),
        facts: list(card, "facts").filter_map(|fact| Some(CardFact { icon: fact_icon(fact), text: non_empty_str(fact, "text")? })).collect(),
        groups: list(card, "groups").filter_map(parse_group).collect(),
    })
}

/// "ABC-12": letras maiúsculas (e números depois da primeira), hífen e o número.
fn ticket_key(title: &str) -> bool {
    title.split_once('-').is_some_and(|(project, number)| project.len() > 1 && project.starts_with(|c: char| c.is_ascii_uppercase())
        && project.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
}

fn fact_icon(value: &Value) -> Option<IconName> {
    Some(match value.get("icon")?.as_str()? {
        "team" => IconName::UsersRound,
        "person" => IconName::CircleUserRound,
        "clock" => IconName::Clock3,
        "comments" => IconName::MessageSquare,
        "test" => IconName::FlaskConical,
        "tag" => IconName::Tag,
        "build" => IconName::Box,
        _ => return None,
    })
}

fn list<'a>(card: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> { card.get(key).and_then(Value::as_array).into_iter().flatten() }

fn parse_group(group: &Value) -> Option<CardGroup> {
    let values: Vec<String> = list(group, "values").filter_map(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned).collect();
    if values.is_empty() { return None; }
    Some(CardGroup { icon: fact_icon(group), label: non_empty_str(group, "label")?, values })
}

fn parse_item(item: &Value) -> Option<ContextCardItem> {
    let label = non_empty_str(item, "label")?;
    let badge = item.get("badge").and_then(parse_badge);
    let detail = non_empty_str(item, "detail");
    let detail_mono = item.get("detail_mono").and_then(Value::as_bool).unwrap_or(false);
    let pane_id = non_empty_str(item, "pane_id");
    Some(ContextCardItem { label, badge, detail, detail_mono, pane_id })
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
    let key = spec.subtitle.is_some() || spec.mono_title || spec.layout == CardLayout::Chips;
    div()
        .id(SharedString::from(format!("{id_prefix}-hd")))
        .w_full()
        .min_w_0()
        .py(px(4.)).rounded(px(6.))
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
                        .when(key, |el| el.child(Icon::new(IconName::Ticket).size(px(16.)).text_color(theme::accent_text())))
                        .child(
                            div()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal().text_size(px(if key { 13. } else { 20. })).line_height(px(if key { 20. } else { 26. }))
                                .text_color(if key { theme::accent_text() } else { theme::text() })
                                .when(spec.mono_title, |d| d.font_family(theme::CODE_MONO))
                                .child(spec.title.clone()),
                        )
                        .when_some(spec.badge.as_ref(), |el, badge| {
                            el.child(render_badge(format!("{id_prefix}-hd-badge"), badge, None))
                        }),
                )
                .when_some(spec.subtitle.as_ref(), |el, sub| {
                    el.child(div().min_w_0().mt(px(3.)).text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text()).whitespace_normal().child(sub.clone()))
                }),
        )
        .when(header_clickable, |el| {
            el.child(
                div()
                    .flex_shrink_0()
                    .pt(px(2.))
                    .child(Icon::new(IconName::Maximize).size(px(16.)).text_color(theme::faint())),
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

/// Rótulo e detalhe podem quebrar para caber no painel estreito.
fn render_chips(
    spec: &ContextCardSpec,
    id_prefix: &str,
    on_open: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
) -> AnyElement {
    let expandable = !spec.expand_panes.is_empty();
    let chips = spec.items.iter().enumerate().map(|(idx, item)| {
        let target = item.pane_id.clone().or_else(|| spec.open_pane_id.clone());
        let clickable = expandable || target.is_some();
        let on_open = on_open.clone();
        let chip = div()
            .id(SharedString::from(format!("{id_prefix}-chip-{idx}")))
            .flex_1()
            .min_w_0()
            .rounded(px(6.))
            .flex()
            .flex_col()
            .when(clickable, |el| {
                el.cursor_pointer()
                    .hover(|d| d.bg(theme::hover()).border_color(theme::accent()))
                    .on_click(move |_, window, cx| on_open(target.clone(), window, cx))
            });
        let label = div().w_full().min_w_0().flex().flex_wrap().items_baseline().gap_x(px(5.))
            .text_size(px(12.)).line_height(px(16.)).text_color(theme::faint())
            .child(div().min_w_0().whitespace_normal().child(item.label.clone()))
            .when_some(item.detail.as_ref(), |el, text| el.child(div().min_w_0().whitespace_normal()
                .when(item.detail_mono, |d| d.font_family(theme::CODE_MONO)).child(text.clone())));
        chip.flex_basis(px(128.)).gap(px(4.)).child(label)
            .when_some(item.badge.as_ref(), |el, badge| el.child(chip_badge(format!("{id_prefix}-chip-{idx}-badge"), badge)))
    });
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .items_stretch()
        .mt(px(13.)).flex_wrap().gap(px(14.))
        .children(chips)
        .into_any_element()
}

fn chip_badge(id: String, badge: &BadgeSpec) -> AnyElement {
    let fg = tone_colors(badge.tone).2;
    let icon = match stage_progress(badge) {
        Some((current, total)) => Some(div().flex().items_center().flex_shrink_0().gap(px(3.))
            .children((1..=total).map(|step| div().size(px(7.)).rounded(px(1.5))
                .bg(if step < current { theme::success() } else { theme::border_strong() })
                .when(step == current, |el| el.border_1().border_color(theme::accent_focus()).bg(theme::accent_dim()))))
            .into_any_element()),
        None => render_badge_icon(&id, badge.icon, fg),
    };
    div().id(SharedString::from(id)).min_w_0().flex().items_center().gap(px(6.))
        .text_size(px(13.5)).line_height(px(20.)).text_color(fg)
        .font_weight(if badge.tone == Tone::Info { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .when(badge.mono, |el| el.font_family(theme::CODE_MONO))
        .children(icon)
        .child(div().min_w_0().flex_1().whitespace_normal().child(badge.text.clone()))
        .when_some(badge.tooltip.clone(), |el, tip| el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
        .into_any_element()
}

// Uma fração sozinha também pode ser uma contagem ou uma data. Sem etapa explícita, vale o selo do plugin.
fn stage_progress(badge: &BadgeSpec) -> Option<(u8, u8)> {
    if !matches!(badge.tone, Tone::Info | Tone::Neutral) || !matches!(badge.icon, BadgeIcon::Spinner | BadgeIcon::None) {
        return None;
    }
    let mut words = badge.text.split_whitespace();
    let name = words.next()?;
    let current = words.next()?.parse::<u8>().ok()?;
    let of = words.next()?;
    let total = words.next()?.parse::<u8>().ok()?;
    let stage = (name.eq_ignore_ascii_case("etapa") && of == "de")
        || ((name.eq_ignore_ascii_case("stage") || name.eq_ignore_ascii_case("step")) && of == "of");
    (stage && words.next().is_none() && (1..=total).contains(&current) && total <= 6).then_some((current, total))
}

fn render_footer(footer: &str) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .py(px(6.))
        .border_t_1()
        .border_color(theme::border())
        .text_size(px(11.))
        .text_color(theme::faint())
        .whitespace_normal()
        .child(footer.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use serde_json::json;

    #[test]
    fn only_an_explicit_stage_can_replace_the_running_icon() {
        let progress = |text: &str, icon: &str, tone: &str| {
            let badge = parse_badge(&json!({"text": text, "icon": icon, "tone": tone})).expect("selo com texto");
            stage_progress(&badge)
        };
        assert_eq!(progress("Etapa 3 de 5", "spinner", "info"), Some((3, 5)));
        assert_eq!(progress("Stage 1 of 4", "", "neutral"), Some((1, 4)));
        for text in ["3/5", "Tests 2/4", "Etapa 0 de 3", "Etapa 4 de 3", "Stage 2 of 4 failed", "Etapa 3"] {
            assert_eq!(progress(text, "spinner", "info"), None, "{text}");
        }
        assert_eq!(progress("Etapa 2 de 4", "x", "err"), None);
        assert_eq!(progress("Etapa 2 de 4", "check", "info"), None);
    }

    #[test]
    fn no_task_and_multiple_tasks_keep_their_own_pane_targets() {
        assert!(extract(&json!({})).is_empty());
        let cards = extract(&json!({"context_cards": [
            {"plugin": "one", "card": {"title": "one", "open_pane_id": "first"}},
            {"plugin": "two", "card": {"title": "two", "layout": "chips", "expand_panes": ["second"]}}
        ]}));
        assert_eq!(cards.len(), 2);
        let available = ["first".to_owned(), "second".to_owned()];
        assert_eq!(cards[0].open_target(None, &available), Some(CardOpen::Panel("first".into())));
        assert_eq!(cards[1].open_target(None, &available), Some(CardOpen::Expanded("second".into())));
    }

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
    fn chips_keep_the_plugin_status_icon() {
        let icon = |icon: Value| {
            let cards = extract(&json!({"context_cards": [{"plugin": "demo", "card": {"title": "PM", "layout": "chips",
                "items": [{"label": "Jenkins", "detail": "#240", "badge": {"text": "Testes 2/4", "tone": "info", "icon": icon}}]}}]}));
            cards[0].items[0].badge.as_ref().unwrap().icon
        };
        assert_eq!(icon(json!("spinner")), BadgeIcon::Spinner);
        assert_eq!(icon(json!("loading")), BadgeIcon::Spinner);
        assert_eq!(icon(json!("check")), BadgeIcon::Check);
        assert_eq!(icon(Value::Null), BadgeIcon::None);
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

    #[test]
    fn a_ticket_is_told_by_the_kind_or_by_the_key_in_the_title() {
        let card = |card: Value| parse_card(&json!({"plugin": "p", "card": card})).expect("cartão");
        assert!(card(json!({"title": "ABC-12"})).is_ticket(), "plugin que ainda não manda o tipo");
        assert!(card(json!({"title": "Entrega", "kind": "ticket"})).is_ticket());
        assert!(!card(json!({"title": "ABC-12", "kind": "build"})).is_ticket());
        for title in ["Entrega", "pm-1", "PM-", "PM-12a", "P-1"] { assert!(!card(json!({"title": title})).is_ticket(), "{title}"); }
    }

    #[test]
    fn a_ticket_takes_its_status_from_its_own_item_and_the_rest_become_links() {
        let card = parse_card(&json!({"plugin": "p", "card": {"title": "ABC-1", "open_pane_id": "pm", "brand": "jira", "kind_label": "Melhoria", "items": [
            {"label": "Help", "pane_id": "pm", "badge": {"text": "Em desenvolvimento"}},
            {"label": "MR", "detail": "49", "pane_id": "mr", "badge": {"text": "Falhou", "tone": "err"}},
            {"label": "Jenkins"}],
            "facts": [{"icon": "team", "text": "Web"}, {"icon": "inventado", "text": "QA: não"}, {"icon": "clock"}],
            "groups": [{"icon": "tag", "label": "Versões", "values": ["4.0.21", " "]}, {"label": "Builds", "values": []}]}})).expect("cartão");
        let ticket = card.ticket();
        assert_eq!(ticket.status.map(|(text, ..)| text).as_deref(), Some("Em desenvolvimento"));
        assert_eq!(ticket.links.iter().map(|l| (l.label.as_str(), l.value.as_deref(), l.pane.as_deref())).collect::<Vec<_>>(),
            [("MR 49", Some("Falhou"), Some("mr")), ("Jenkins", None, Some("pm"))]);
        let status = |items: serde_json::Value| parse_card(&json!({"plugin": "p", "card": {"title": "ABC-1", "open_pane_id": "pm", "items": items}})).expect("cartão")
            .ticket().status.map(|(text, ..)| text);
        let (heir, own) = (json!({"label": "A", "badge": {"text": "Herdado"}}), json!({"label": "B", "pane_id": "pm", "badge": {"text": "Próprio"}}));
        assert_eq!(status(json!([heir])).as_deref(), Some("Herdado"));
        assert_eq!(status(json!([heir, own])).as_deref(), Some("Próprio"), "quem aponta o painel vence quem só o herda");
        assert_eq!(card.facts, [CardFact { icon: Some(IconName::UsersRound), text: "Web".into() }, CardFact { icon: None, text: "QA: não".into() }]);
        assert_eq!(card.groups, [CardGroup { icon: Some(IconName::Tag), label: "Versões".into(), values: vec!["4.0.21".into()] }], "linha sem etiqueta sai");
    }
}
