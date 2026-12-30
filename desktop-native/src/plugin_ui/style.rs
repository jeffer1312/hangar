//! Primitivas visuais e resolução de controles compartilhadas pelos contratos genéricos de faixa
//! (`hangar:strip:v1:`) e painel (`hangar:panel:v1:`).
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use super::{children, control_ref, Control, View};
use crate::app::chrome;
use crate::theme;

pub(super) type Click = Rc<dyn Fn(&mut Window, &mut App)>;

/// Tom semântico compartilhado entre selos, chips e alertas dos contratos genéricos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tone {
    Ok,
    Warn,
    Err,
    Info,
    #[default]
    Neutral,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum BadgeIcon {
    #[default]
    None,
    Dot,
    Check,
    X,
    Spinner,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ActionIcon {
    #[default]
    None,
    External,
    Copy,
    Settings,
    Sparkle,
    Dot,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ActionVariant {
    Primary,
    #[default]
    Ghost,
    Subtle,
}

/// Selo compacto com cor semântica e ícone opcional.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BadgeSpec {
    pub(super) text: String,
    pub(super) tone: Tone,
    pub(super) icon: BadgeIcon,
    pub(super) mono: bool,
    pub(super) pane_id: Option<String>,
    pub(super) button_key: Option<String>,
    pub(super) tooltip: Option<String>,
}

/// Botão de ação: abre uma `url`, copia um texto, dispara a `key` de um `Button` real da árvore ou troca de aba.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ActionSpec {
    pub(super) label: String,
    pub(super) variant: ActionVariant,
    pub(super) icon: ActionIcon,
    pub(super) tone: Option<Tone>,
    pub(super) icon_only: bool,
    pub(super) pane_id: Option<String>,
    pub(super) button_key: Option<String>,
    pub(super) tooltip: Option<String>,
    /// Endereço http(s) aberto no navegador; vence `button_key` e `pane_id`.
    pub(super) url: Option<String>,
    /// Texto copiado para a área de transferência ao clicar.
    pub(super) copy: Option<String>,
}

/// Banner de alerta reutilizável tanto na faixa quanto dentro de um painel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AlertSpec {
    pub(super) tone: Tone,
    pub(super) icon: BadgeIcon,
    pub(super) title: String,
    pub(super) subtitle: Option<String>,
    pub(super) detail: Option<String>,
    pub(super) items: Vec<String>,
    pub(super) items_mono: bool,
    pub(super) actions: Vec<ActionSpec>,
}

/// Botões reais encontrados na subárvore do mod, indexados pela `key` e isolados por `plugin`.
/// Chaves duplicadas (ou subárvore sem `expected_plugin` misturando mais de um mod) viram `None`
/// para nunca acionar o controle de outro mod.
pub(super) struct ButtonIndex<'a> {
    entries: HashMap<String, Option<(&'a Value, Control)>>,
    mixed_plugins: bool,
}

impl<'a> ButtonIndex<'a> {
    pub(super) fn collect(tree: &'a Value, expected_plugin: Option<&str>) -> Self {
        let mut entries = HashMap::new();
        let mut seen_plugin: Option<&'a str> = None;
        let mut mixed_plugins = false;
        walk_buttons(tree, expected_plugin, &mut seen_plugin, &mut mixed_plugins, &mut entries);
        Self { entries, mixed_plugins }
    }

    pub(super) fn control(&self, key: &str) -> Option<&Control> {
        if self.mixed_plugins {
            return None;
        }
        self.entries.get(key)?.as_ref().map(|(_, control)| control)
    }

    pub(super) fn entry(&self, key: &str) -> Option<(&'a Value, &Control)> {
        if self.mixed_plugins {
            return None;
        }
        self.entries.get(key)?.as_ref().map(|(node, control)| (*node, control))
    }
}

pub(super) fn parse_tone(raw: Option<&str>) -> Tone {
    match raw {
        Some("ok" | "success") => Tone::Ok,
        Some("warn" | "warning") => Tone::Warn,
        Some("err" | "error" | "danger") => Tone::Err,
        Some("info" | "accent") => Tone::Info,
        _ => Tone::Neutral,
    }
}

pub(super) fn non_empty_str(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub(super) fn parse_badge(value: &Value) -> Option<BadgeSpec> {
    let text = non_empty_str(value, "text")?;
    Some(BadgeSpec {
        text,
        tone: parse_tone(value.get("tone").and_then(Value::as_str)),
        icon: parse_badge_icon(value.get("icon").and_then(Value::as_str)),
        mono: value.get("mono").and_then(Value::as_bool).unwrap_or(false),
        pane_id: non_empty_str(value, "pane_id"),
        button_key: non_empty_str(value, "button_key"),
        tooltip: non_empty_str(value, "tooltip"),
    })
}

pub(super) fn parse_action(value: &Value) -> Option<ActionSpec> {
    let label = non_empty_str(value, "label")?;
    let icon = parse_action_icon(value.get("icon").and_then(Value::as_str));
    let icon_only = value.get("icon_only").and_then(Value::as_bool).unwrap_or(false) && icon != ActionIcon::None;
    let url = value.get("url").and_then(super::safe_href);
    let copy = value.get("copy").and_then(Value::as_str).filter(|text| !text.trim().is_empty()).map(str::to_owned);
    let (pane_id, button_key) = (non_empty_str(value, "pane_id"), non_empty_str(value, "button_key"));
    // Endereço recusado sai, e a ação segue pelo outro destino; sem nenhum, ela sai inteira: um botão que não faz nada só
    // confunde.
    if url.is_none() && copy.is_none() && pane_id.is_none() && button_key.is_none()
        && value.get("url").is_some_and(|raw| !raw.is_null()) { return None; }
    Some(ActionSpec {
        label,
        variant: parse_action_variant(value.get("variant").and_then(Value::as_str)),
        icon,
        tone: value.get("tone").and_then(Value::as_str).map(|raw| parse_tone(Some(raw))),
        icon_only,
        pane_id,
        button_key,
        tooltip: non_empty_str(value, "tooltip"),
        url,
        // O texto copiado vai como veio: indentação e quebra de linha fazem parte dele.
        copy,
    })
}

pub(super) fn parse_alert(value: &Value) -> Option<AlertSpec> {
    let title = non_empty_str(value, "title")?;
    let items = value.get("items").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default();
    let actions = value.get("actions").and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_action).collect())
        .unwrap_or_default();
    Some(AlertSpec {
        tone: parse_tone(value.get("tone").and_then(Value::as_str)),
        icon: parse_badge_icon(value.get("icon").and_then(Value::as_str)),
        title,
        subtitle: non_empty_str(value, "subtitle"),
        detail: non_empty_str(value, "detail"),
        items,
        items_mono: value.get("items_mono").and_then(Value::as_bool).unwrap_or(false),
        actions,
    })
}

/// Cores (fundo, borda, texto) de um selo semântico adaptadas ao tema claro e escuro.
pub(super) fn tone_colors(tone: Tone) -> (Hsla, Hsla, Hsla) {
    let (bg_alpha, border_alpha) = if theme::is_dark() { (0.16, 0.34) } else { (0.11, 0.28) };
    match tone {
        Tone::Ok => (theme::success().alpha(bg_alpha), theme::success().alpha(border_alpha), theme::success_text()),
        Tone::Warn => (theme::warning().alpha(bg_alpha), theme::warning().alpha(border_alpha), theme::warning_text()),
        Tone::Err => (theme::danger().alpha(bg_alpha), theme::danger().alpha(border_alpha), theme::danger_text()),
        Tone::Info => (theme::accent_dim(), theme::accent().alpha(border_alpha), theme::accent_text()),
        Tone::Neutral => (theme::raised(), theme::border(), theme::muted()),
    }
}

/// Resolve o clique de um selo ou ação: abre/foca a aba `pane_id` se o painel já estiver aberto;
/// senão, dispara o `Button` real de `button_key` presente na subárvore do mod.
pub(super) fn resolve_click(
    site: &str,
    pane_id: Option<&str>,
    button_key: Option<&str>,
    buttons: &ButtonIndex<'_>,
    view: &View<'_>,
) -> Option<Click> {
    if let Some(pid) = pane_id
        && view.panes.iter().any(|pane| pane["id"].as_str() == Some(pid))
    {
        let pid_owned = pid.to_owned();
        if view.expanded && view.active.as_deref() == Some(pid) {
            let show = view.show.clone();
            return Some(Rc::new(move |window, cx| show(&pid_owned, window, cx)));
        }
        let toggle = view.toggle.clone();
        return Some(Rc::new(move |window, cx| toggle(&pid_owned, window, cx)));
    }
    let key = button_key?;
    let control = buttons.control(key)?.clone();
    let press = view.press.clone()?;
    let site_owned = site.to_owned();
    Some(Rc::new(move |window, cx| press(&site_owned, &control, window, cx)))
}

/// Clique de uma ação: abre a `url`, copia o `copy` ou, sem eles, segue `pane_id`/`button_key` da árvore do mod.
pub(super) fn action_click(site: &str, act: &ActionSpec, buttons: &ButtonIndex<'_>, view: &View<'_>) -> Option<Click> {
    if let Some(url) = &act.url {
        return Some(url_click(url));
    }
    if let Some(text) = act.copy.clone() {
        return Some(Rc::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))));
    }
    resolve_click(site, act.pane_id.as_deref(), act.button_key.as_deref(), buttons, view)
}

/// Abre no navegador um endereço que já passou pelo `safe_href`.
pub(super) fn url_click(url: &str) -> Click {
    let url = url.to_owned();
    Rc::new(move |_, cx| cx.open_url(&url))
}

pub(super) fn render_badge(id: String, badge: &BadgeSpec, click: Option<Click>) -> AnyElement {
    badge_element(id, badge, click, false)
}

/// Selo que quebra em mais linhas em vez de cortar o texto, para lugar estreito (os chips do cartão de contexto).
pub(super) fn render_badge_wrapping(id: String, badge: &BadgeSpec) -> AnyElement {
    badge_element(id, badge, None, true)
}

fn badge_element(id: String, badge: &BadgeSpec, click: Option<Click>, wrap: bool) -> AnyElement {
    let (bg, border, fg) = tone_colors(badge.tone);
    let icon_el = render_badge_icon(&id, badge.icon, fg);
    let el = div().flex().flex_row().items_center().border_1().border_color(border).bg(bg)
        .line_height(px(14.)).font_weight(FontWeight::MEDIUM).text_color(fg)
        .when(!wrap, |d| d.flex_shrink_0().h(px(20.)).px(px(7.)).gap(px(4.)).rounded_full().text_size(px(11.)))
        // No chip estreito cada pixel conta: menos recuo e letra um pouco menor, para a palavra caber inteira.
        .when(wrap, |d| d.w_full().min_w_0().min_h(px(20.)).px(px(3.)).py(px(2.)).gap(px(2.)).rounded(px(8.)).text_size(px(10.)))
        .when(badge.mono, |d| d.font_family(theme::CODE_MONO))
        .when(!badge.mono, |d| d.font_family(theme::ui_font()))
        .children(icon_el)
        .child(div().when(wrap, |d| d.flex_1().min_w_0().whitespace_normal()).child(badge.text.clone()));

    match (click, badge.tooltip.clone()) {
        (Some(on_click), tip) => {
            let hover_border = match badge.tone {
                Tone::Neutral => theme::accent(),
                _ => fg.alpha(0.6),
            };
            el.id(SharedString::from(id)).cursor_pointer()
                .hover(move |d| d.border_color(hover_border).opacity(0.92))
                .when_some(tip, |d, text| d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)))
                .on_click(move |_, window, cx| on_click(window, cx))
                .into_any_element()
        }
        (None, Some(tip)) => el.id(SharedString::from(id))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .into_any_element(),
        (None, None) => el.into_any_element(),
    }
}

pub(super) fn render_action_button(
    id: String,
    action: &ActionSpec,
    compact: bool,
    click: Option<Click>,
) -> AnyElement {
    let height = if compact { px(24.) } else { px(28.) };
    let radius = if compact { px(6.) } else { px(7.) };
    let news = compact && theme::classic() && action.icon == ActionIcon::Sparkle && !action.icon_only;
    let (bg, border, fg, hover_bg, hover_border) = match (action.variant, action.tone) {
        (ActionVariant::Ghost, None | Some(Tone::Info)) if news => (
            transparent_black(), transparent_black(), theme::accent_text(), theme::hover(), transparent_black(),
        ),
        (ActionVariant::Primary, _) => (
            theme::accent(),
            theme::accent(),
            theme::on_accent(),
            theme::accent_press(),
            theme::accent_text(),
        ),
        (ActionVariant::Subtle, _) => (
            transparent_black(),
            transparent_black(),
            theme::muted(),
            theme::hover(),
            transparent_black(),
        ),
        (ActionVariant::Ghost, Some(tone)) => {
            let (bg, border, fg) = tone_colors(tone);
            (bg, border, fg, bg, fg.alpha(0.55))
        }
        (ActionVariant::Ghost, None) => (
            theme::raised(),
            theme::border(),
            theme::text(),
            theme::hover(),
            theme::accent(),
        ),
    };

    let icon_color = if action.icon_only && action.tone.is_none() && action.variant == ActionVariant::Ghost {
        theme::muted()
    } else {
        fg
    };
    let icon_el = render_action_icon(action.icon, icon_color);
    let base = div().flex_shrink_0().flex().flex_row().items_center().justify_center().gap(px(5.))
        .h(height).rounded(radius).border_1().border_color(border).bg(bg)
        .font_family(theme::ui_font()).text_size(px(if compact { 11.5 } else { 12. })).line_height(px(16.))
        .when(news, |d| d.text_size(px(12.5)))
        .font_weight(if action.variant == ActionVariant::Primary { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(fg)
        .when(action.icon_only, |d| d.w(height))
        .when(!action.icon_only, |d| d.px(px(if compact { 8. } else { 10. })))
        .children(icon_el)
        .when(!action.icon_only, |d| d.child(action.label.clone()));

    let tip = action.tooltip.clone().or_else(|| action.icon_only.then(|| action.label.clone()));
    match (click, tip) {
        (Some(on_click), tip) => {
            let is_subtle = action.variant == ActionVariant::Subtle;
            base.id(SharedString::from(id)).cursor_pointer()
                .hover(move |d| {
                    let d = d.bg(hover_bg).border_color(hover_border);
                    if is_subtle { d.text_color(theme::text()) } else { d }
                })
                .when_some(tip, |d, text| d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)))
                .on_click(move |_, window, cx| on_click(window, cx))
                .into_any_element()
        }
        (None, Some(tip_text)) => base.id(SharedString::from(id))
            .tooltip(move |window, cx| Tooltip::new(tip_text.clone()).build(window, cx))
            .into_any_element(),
        (None, None) => base.into_any_element(),
    }
}

pub(super) fn render_alert_banner(
    id_prefix: &str,
    alert: &AlertSpec,
    buttons: &ButtonIndex<'_>,
    site: &str,
    view: &View<'_>,
) -> AnyElement {
    let (bg, border, accent_fg) = match alert.tone {
        Tone::Err => theme::alert_surface(theme::Alert::Danger),
        Tone::Warn => theme::alert_surface(theme::Alert::Warning),
        Tone::Info => theme::alert_surface(theme::Alert::Info),
        Tone::Ok => tone_colors(Tone::Ok),
        Tone::Neutral => (theme::raised(), theme::border(), theme::muted()),
    };
    let leading = match alert.icon {
        BadgeIcon::Spinner => Some(
            chrome::Spinner::new(
                SharedString::from(format!("{id_prefix}-spin")),
                IconName::LoaderCircle,
                px(15.),
                accent_fg,
            ).into_any_element(),
        ),
        BadgeIcon::Check => Some(Icon::new(IconName::Check).size(px(15.)).text_color(accent_fg).into_any_element()),
        BadgeIcon::X => Some(Icon::new(IconName::Close).size(px(15.)).text_color(accent_fg).into_any_element()),
        BadgeIcon::Dot => Some(div().size(px(7.)).rounded_full().flex_shrink_0().bg(accent_fg).into_any_element()),
        BadgeIcon::None => match alert.tone {
            Tone::Ok => Some(Icon::new(IconName::Check).size(px(15.)).text_color(accent_fg).into_any_element()),
            Tone::Neutral => None,
            Tone::Err | Tone::Warn | Tone::Info => {
                Some(Icon::new(IconName::CircleAlert).size(px(15.)).text_color(accent_fg).into_any_element())
            }
        },
    };

    let copy = div().flex_grow(1.).flex_basis(px(180.)).min_w_0().max_w_full().flex().flex_col().gap(px(2.))
        .child(div().text_size(px(12.5)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text()).whitespace_normal().child(alert.title.clone()))
        .when_some(alert.subtitle.clone(), |d, sub| {
            d.child(div().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted())
                .whitespace_normal().child(sub))
        })
        .when_some(alert.detail.clone(), |d, det| {
            d.child(div().text_size(px(11.5)).line_height(px(16.)).font_family(theme::CODE_MONO)
                .text_color(theme::muted()).whitespace_normal().child(det))
        })
        .when(!alert.items.is_empty(), |d| {
            d.child(div().flex().flex_col().gap(px(2.)).pt(px(2.)).children(alert.items.iter().map(|item| {
                div().text_size(px(11.5)).line_height(px(16.)).text_color(accent_fg).whitespace_normal()
                    .when(alert.items_mono, |el| el.font_family(theme::CODE_MONO))
                    .child(item.clone())
            })))
        });

    let actions = (!alert.actions.is_empty()).then(|| {
        div().flex_shrink_0().max_w_full().flex().flex_row().flex_wrap().items_center().gap(px(6.))
            .children(alert.actions.iter().enumerate().map(|(i, act)| {
                render_action_button(format!("{id_prefix}-act-{i}"), act, false, action_click(site, act, buttons, view))
            }))
    });

    div().w_full().min_w_0().flex().flex_row().flex_wrap().items_center().gap(px(10.))
        .px(px(11.)).py(px(9.)).rounded(px(9.)).border_1().border_color(border).bg(bg)
        .when_some(leading, |d, icon| d.child(div().flex_shrink_0().flex().items_center().child(icon)))
        .child(copy)
        .children(actions)
        .into_any_element()
}

fn parse_badge_icon(raw: Option<&str>) -> BadgeIcon {
    match raw {
        Some("dot") => BadgeIcon::Dot,
        Some("check") => BadgeIcon::Check,
        Some("x" | "close") => BadgeIcon::X,
        Some("spinner" | "loading") => BadgeIcon::Spinner,
        _ => BadgeIcon::None,
    }
}

fn parse_action_icon(raw: Option<&str>) -> ActionIcon {
    match raw {
        Some("external" | "link") => ActionIcon::External,
        Some("copy") => ActionIcon::Copy,
        Some("settings" | "gear") => ActionIcon::Settings,
        Some("sparkle" | "sparkles" | "news") => ActionIcon::Sparkle,
        Some("dot") => ActionIcon::Dot,
        _ => ActionIcon::None,
    }
}

fn parse_action_variant(raw: Option<&str>) -> ActionVariant {
    match raw {
        Some("primary") => ActionVariant::Primary,
        Some("subtle") => ActionVariant::Subtle,
        _ => ActionVariant::Ghost,
    }
}

pub(super) fn render_badge_icon(id: &str, icon: BadgeIcon, fg: Hsla) -> Option<AnyElement> {
    match icon {
        BadgeIcon::None => None,
        BadgeIcon::Dot => Some(div().size(px(5.5)).rounded_full().flex_shrink_0().bg(fg).into_any_element()),
        BadgeIcon::Check => Some(Icon::new(IconName::Check).size(px(11.)).text_color(fg).into_any_element()),
        BadgeIcon::X => Some(Icon::new(IconName::Close).size(px(11.)).text_color(fg).into_any_element()),
        BadgeIcon::Spinner => Some(
            chrome::Spinner::new(SharedString::from(format!("{id}-sp")), IconName::LoaderCircle, px(11.), fg)
                .into_any_element(),
        ),
    }
}

fn render_action_icon(icon: ActionIcon, fg: Hsla) -> Option<AnyElement> {
    match icon {
        ActionIcon::None => None,
        ActionIcon::External => Some(Icon::new(IconName::ExternalLink).size(px(12.)).text_color(fg).into_any_element()),
        ActionIcon::Copy => Some(Icon::new(IconName::Copy).size(px(12.)).text_color(fg).into_any_element()),
        ActionIcon::Settings => Some(Icon::new(IconName::Settings).size(px(13.)).text_color(fg).into_any_element()),
        ActionIcon::Sparkle => Some(Icon::new(IconName::Sparkles).size(px(12.)).text_color(fg).into_any_element()),
        ActionIcon::Dot => Some(div().size(px(5.5)).rounded_full().flex_shrink_0().bg(fg).into_any_element()),
    }
}

fn walk_buttons<'a>(
    node: &'a Value,
    expected_plugin: Option<&str>,
    seen_plugin: &mut Option<&'a str>,
    mixed_plugins: &mut bool,
    out: &mut HashMap<String, Option<(&'a Value, Control)>>,
) {
    if !node.is_object() || node["props"]["display"] == "none" {
        return;
    }
    if let Some((plugin, key)) = control_ref(node, "Button") {
        if expected_plugin.is_none_or(|expected| expected == plugin) {
            if expected_plugin.is_none() {
                match *seen_plugin {
                    None => *seen_plugin = Some(plugin),
                    Some(first) if first != plugin => *mixed_plugins = true,
                    Some(_) => {}
                }
            }
            let control = Control { plugin: plugin.to_owned(), key: key.to_owned() };
            out.entry(key.to_owned())
                .and_modify(|slot| *slot = None)
                .or_insert(Some((node, control)));
        }
    }
    for child in children(node) {
        walk_buttons(child, expected_plugin, seen_plugin, mixed_plugins, out);
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_action, parse_alert};
    use serde_json::json;

    #[test]
    fn an_action_opens_a_safe_url_or_copies_text() {
        let open = parse_action(&json!({"label": "Abrir", "url": "https://help.exemplo/PM-1"})).expect("ação com url");
        assert_eq!((open.url.as_deref(), open.copy.as_deref()), (Some("https://help.exemplo/PM-1"), None));
        let copy = parse_action(&json!({"label": "Copiar link", "copy": "https://help.exemplo/PM-1"})).expect("ação de copiar");
        assert_eq!((copy.url.as_deref(), copy.copy.as_deref()), (None, Some("https://help.exemplo/PM-1")));
        let old = parse_action(&json!({"label": "Abrir", "button_key": "abrir"})).expect("ação antiga");
        assert_eq!((old.url, old.copy, old.button_key.as_deref()), (None, None, Some("abrir")));
    }

    #[test]
    fn a_refused_url_falls_back_to_the_other_destination_or_drops_the_action() {
        for url in [json!("javascript:alert(1)"), json!("file:///etc/passwd"), json!(""), json!(42)] {
            let kept = parse_action(&json!({"label": "Abrir", "url": url, "button_key": "abrir"})).expect("ação com button_key");
            assert_eq!((kept.url, kept.button_key.as_deref()), (None, Some("abrir")), "url {url}");
            assert_eq!(parse_action(&json!({"label": "Abrir", "url": url})), None, "url {url}");
        }
        let alert = parse_alert(&json!({"title": "Build falhou", "actions": [
            {"label": "Ruim", "url": "javascript:alert(1)"},
            {"label": "Abrir build", "url": "http://jenkins.exemplo/job/1"},
        ]})).expect("alerta");
        assert_eq!(alert.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Abrir build"]);
    }
}
