//! Botões HUD da Central e renderizador declarativo de `WidgetSnapshot` / `WidgetBlock`,
//! compartilhado por widgets prontos e conectores externos.
use super::sparkline;
use crate::app::{chrome, theme};
use crate::i18n::tr;
use chrono::Utc;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use hangar_api::central::{
    ListItem, MeterRow, StatusTile, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone,
};

/// Botão retangular técnico (estilo HUD) usado em toda a Central no lugar das pílulas ovais do kit padrão.
pub(crate) fn hud_button(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: Option<String>,
    active: bool,
    compact: bool,
) -> Stateful<Div> {
    let h = px(if compact { 24. } else { 30. });
    let px_pad = px(if label.is_none() {
        if compact { 6. } else { 8. }
    } else if compact {
        8.
    } else {
        11.
    });
    let icon_size = if compact { 12. } else { 13.5 };
    let bg = if active { theme::accent().opacity(0.18) } else { theme::inset() };
    let hover_bg = if active { theme::accent().opacity(0.26) } else { theme::hover() };
    let border = if active { theme::accent().opacity(0.50) } else { theme::border_strong() };
    let fg = if active { theme::text() } else { theme::muted() };

    div()
        .id(id)
        .h(h)
        .px(px_pad)
        .flex_shrink_0()
        .rounded(px(5.))
        .bg(bg)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(theme::text()))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .font_family(theme::MONO)
        .text_size(px(if compact { 10.5 } else { 11.5 }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when_some(icon, |el, ic| el.child(chrome::small_icon(ic, icon_size, fg)))
        .when_some(label, |el, text| el.child(div().whitespace_nowrap().child(text)))
}

/// Cor do tema correspondente ao tom semântico de um bloco declarativo.
pub(super) fn tone_color(tone: WidgetTone) -> Hsla {
    match tone {
        WidgetTone::Neutral => theme::muted(),
        WidgetTone::Accent => theme::accent(),
        WidgetTone::Ok => theme::success(),
        WidgetTone::Warn => theme::warning(),
        WidgetTone::Bad => theme::danger(),
    }
}

/// Formata o tempo decorrido desde a última leitura do widget.
pub(super) fn fetched_age_label(fetched_at: Option<i64>) -> Option<String> {
    let ts = fetched_at?;
    let diff = Utc::now().timestamp().saturating_sub(ts);
    if diff < 15 {
        Some(tr("central_updated_now"))
    } else if diff < 60 {
        Some(tr("central_updated_sec").replace("{n}", &diff.to_string()))
    } else if diff < 3600 {
        Some(tr("central_updated_min").replace("{n}", &(diff / 60).to_string()))
    } else {
        Some(tr("central_updated_hour").replace("{n}", &(diff / 3600).to_string()))
    }
}

/// Indica se os blocos declarativos trazem conteúdo real para exibir (não vazio).
pub(super) fn has_visible_content(blocks: &[WidgetBlock]) -> bool {
    blocks.iter().any(|block| match block {
        WidgetBlock::MetricSpark { value, secondary, series, footer } => {
            !value.trim().is_empty()
                || secondary.as_deref().is_some_and(|s| !s.trim().is_empty())
                || !series.is_empty()
                || !footer.is_empty()
        }
        WidgetBlock::Meters { items } => !items.is_empty(),
        WidgetBlock::List { items } => !items.is_empty(),
        WidgetBlock::StatusGrid { items } => !items.is_empty(),
        WidgetBlock::Notice { text, .. } => !text.trim().is_empty(),
    })
}

/// Estado vazio explícito quando um widget pronto retorna sem blocos ou só com coleções vazias.
pub(super) fn empty_state() -> AnyElement {
    render_notice(&tr("central_widget_empty"), WidgetTone::Neutral)
}

/// Renderiza os blocos declarativos de um `WidgetSnapshot`.
pub(crate) fn render_blocks(snap: &WidgetSnapshot, widget_key: &str) -> Vec<AnyElement> {
    render_blocks_filtered(snap, widget_key, |_| true, None, None)
}

/// Cópia de endereço: recebe a identidade da linha clicada e a URL que vai para a área de transferência.
pub(super) type CopyCallback = std::sync::Arc<dyn Fn(String, String, &mut Window, &mut App) + Send + Sync>;

/// A coleta do Docker falhou (o servidor põe `—` no contador): lista sem container não quer dizer que não há nenhum.
pub(super) fn docker_unavailable(snap: &WidgetSnapshot) -> bool {
    snap.blocks.iter().any(|block| {
        matches!(block, WidgetBlock::StatusGrid { items }
            if items.iter().any(|tile| tile.label == "Containers" && tile.value == "—"))
    })
}

/// O retrato sem as URLs de loopback, que no servidor de outra máquina apontariam para este computador.
pub(super) fn without_loopback_urls(snap: &WidgetSnapshot) -> WidgetSnapshot {
    let mut out = snap.clone();
    for block in &mut out.blocks {
        if let WidgetBlock::List { items } = block {
            for item in items.iter_mut() {
                if item.url.as_deref().is_some_and(is_loopback_url) {
                    item.url = None;
                }
            }
        }
    }
    out
}

fn is_loopback_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    match parsed.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Renderiza os blocos declarativos com filtro opcional sobre itens de lista e modo de cópia de URL.
pub(super) fn render_blocks_filtered<F>(
    snap: &WidgetSnapshot,
    widget_key: &str,
    mut keep_item: F,
    empty_list_notice: Option<String>,
    copy_mode: Option<(Option<String>, CopyCallback)>,
) -> Vec<AnyElement>
where
    F: FnMut(&ListItem) -> bool,
{
    if snap.status == WidgetStatus::Ready && !has_visible_content(&snap.blocks) {
        return vec![empty_state()];
    }
    let mut out = Vec::new();
    for (idx, block) in snap.blocks.iter().enumerate() {
        match block {
            WidgetBlock::MetricSpark { value, secondary, series, footer } => {
                out.push(render_metric_spark(value, secondary.as_deref(), series, footer));
            }
            WidgetBlock::Meters { items } if !items.is_empty() => out.push(render_meters(items)),
            WidgetBlock::List { items } if !items.is_empty() => {
                let filtered: Vec<&ListItem> = items.iter().filter(|item| keep_item(item)).collect();
                if filtered.is_empty() {
                    if let Some(msg) = &empty_list_notice {
                        out.push(render_notice(msg, WidgetTone::Neutral));
                    }
                } else {
                    out.push(render_list_refs(&filtered, widget_key, idx, copy_mode.as_ref()));
                }
            }
            WidgetBlock::StatusGrid { items } if !items.is_empty() => out.push(render_status_grid(items)),
            WidgetBlock::Notice { text, tone } if !text.trim().is_empty() => out.push(render_notice(text, *tone)),
            _ => {}
        }
    }
    out
}

fn render_metric_spark(value: &str, secondary: Option<&str>, series: &[f64], footer: &[String]) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .font_family(theme::MONO)
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(value.to_owned()),
                )
                .when_some(secondary, |el, sec| {
                    el.child(
                        div()
                            .font_family(theme::MONO)
                            .text_size(px(11.))
                            .text_color(theme::accent_text())
                            .child(sec.to_owned()),
                    )
                }),
        )
        .when(!series.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .h(px(46.))
                    .flex()
                    .flex_col()
                    .child(sparkline::sparkline(series.to_vec(), theme::accent(), 42.)),
            )
        })
        .when(!footer.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .font_family(theme::MONO)
                    .text_size(px(10.))
                    .text_color(theme::faint())
                    .children(footer.iter().cloned().map(|item| div().child(item))),
            )
        })
        .into_any_element()
}

fn render_meters(items: &[MeterRow]) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(items.iter().map(|row| {
            let color = tone_color(row.tone);
            let fill = row.pct.unwrap_or(0.).clamp(0., 100.) as f32 / 100.;
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .gap(px(8.))
                        .font_family(theme::MONO)
                        .child(div().min_w_0().truncate().text_xs().text_color(theme::text()).child(row.label.clone()))
                        .child(div().flex_shrink_0().text_xs().font_weight(FontWeight::MEDIUM).text_color(color).child(row.value.clone())),
                )
                .when(row.pct.is_some(), |el| {
                    el.child(
                        div()
                            .w_full()
                            .h(px(5.))
                            .rounded_full()
                            .bg(theme::border().opacity(0.65))
                            .overflow_hidden()
                            .child(div().h_full().rounded_full().bg(color).w(relative(fill))),
                    )
                })
                .when_some(row.detail.as_ref(), |el, d| {
                    el.child(div().font_family(theme::MONO).text_size(px(10.)).text_color(theme::faint()).child(d.clone()))
                })
        }))
        .into_any_element()
}

fn safe_external_url(raw: &str) -> Option<String> {
    if raw.len() > 2048 || raw.chars().any(char::is_control) {
        return None;
    }
    let parsed = reqwest::Url::parse(raw).ok()?;
    (matches!(parsed.scheme(), "http" | "https") && parsed.host().is_some()).then(|| parsed.to_string())
}

fn render_list_refs(
    items: &[&ListItem],
    widget_key: &str,
    block_idx: usize,
    copy_mode: Option<&(Option<String>, CopyCallback)>,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.))
        .children(items.iter().enumerate().map(|(row_idx, item)| {
            let badge_color = tone_color(item.tone);
            let safe_url = item.url.as_deref().and_then(safe_external_url);
            let clickable = safe_url.is_some();
            // A mesma URL pode estar num container e na porta dele: a confirmação segue a linha, não o endereço.
            let row_id = safe_url.as_deref().map(|u| format!("{}\u{1f}{u}", item.title));
            let copied_here = row_id.is_some()
                && copy_mode.and_then(|(copied, _)| copied.as_deref()) == row_id.as_deref();
            let copy_cb = copy_mode.map(|(_, cb)| cb.clone());
            div()
                .id(SharedString::from(format!("central-list-{widget_key}-{block_idx}-{row_idx}")))
                .px(px(6.))
                .py(px(7.))
                .rounded(px(5.))
                .when(copied_here, |el| el.bg(theme::inset()))
                .border_b_1()
                .border_color(if copied_here { theme::success().opacity(0.6) } else { theme::border() })
                .when(clickable, |el| el.cursor_pointer().hover(|s| s.bg(theme::hover()).border_color(theme::border_strong())))
                .when_some(safe_url, |el, url| {
                    let row = row_id.clone().unwrap_or_default();
                    el.on_click(move |_, window, cx| {
                        if let Some(cb) = &copy_cb {
                            cb(row.clone(), url.clone(), window, cx);
                        } else {
                            cx.open_url(&url);
                        }
                    })
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child(item.title.clone()),
                        )
                        .when(item.subtitle.is_some() || item.meta.is_some() || copied_here, |el| {
                            let meta_text = if copied_here {
                                Some(tr("central_copied"))
                            } else {
                                item.meta.clone()
                            };
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .font_family(theme::MONO)
                                    .text_size(px(11.))
                                    .text_color(theme::faint())
                                    .when_some(meta_text, |row, m| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(if copied_here { theme::success() } else { theme::muted() })
                                                .child(m),
                                        )
                                    })
                                    .when_some(item.subtitle.as_ref(), |row, sub| {
                                        row.child(div().min_w_0().truncate().child(sub.clone()))
                                    }),
                            )
                        }),
                )
                .when_some(item.badge.as_ref(), |el, badge| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(badge_color.opacity(0.14))
                            .border_1()
                            .border_color(badge_color.opacity(0.38))
                            .font_family(theme::MONO)
                            .text_size(px(10.5))
                            .text_color(if item.tone == WidgetTone::Neutral { theme::muted() } else { badge_color })
                            .whitespace_nowrap()
                            .child(badge.clone()),
                    )
                })
        }))
        .into_any_element()
}

fn render_status_grid(items: &[StatusTile]) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .children(items.iter().map(|tile| {
            let color = tone_color(tile.tone);
            div()
                .flex_1()
                .min_w(px(92.))
                .px(px(9.))
                .py(px(7.))
                .rounded(px(5.))
                .bg(theme::inset())
                .border_1()
                .border_color(theme::border())
                .flex()
                .flex_col()
                .gap(px(3.))
                .font_family(theme::MONO)
                .child(div().min_w_0().truncate().text_size(px(9.5)).text_color(theme::faint()).child(tile.label.clone()))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(color).child(tile.value.clone()))
                .when_some(tile.detail.as_ref(), |el, d| {
                    el.child(div().text_size(px(9.5)).text_color(theme::muted()).child(d.clone()))
                })
        }))
        .into_any_element()
}

fn render_notice(text: &str, tone: WidgetTone) -> AnyElement {
    let color = tone_color(tone);
    div()
        .w_full()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(5.))
        .bg(theme::inset())
        .border_1()
        .border_color(if tone == WidgetTone::Neutral { theme::border() } else { color.opacity(0.35) })
        .text_xs()
        .text_color(if tone == WidgetTone::Neutral { theme::muted() } else { color })
        .whitespace_normal()
        .child(text.to_owned())
        .into_any_element()
}

/// Estado resumido quando o widget está carregando, indisponível ou com erro.
/// Só a falha de um pedido manual ganha caixa de aviso; o resto é texto discreto.
pub(super) fn status_fallback(snap: &WidgetSnapshot, manual_error: bool) -> Option<AnyElement> {
    let message = snap
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match snap.status {
        WidgetStatus::Ready => None,
        WidgetStatus::Loading => Some(div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element()),
        // Indisponível (sem VPN, sem CLI) e falha de leitura automática são passageiros: texto discreto,
        // sem caixa de aviso. A caixa fica para o pedido manual que falhou.
        WidgetStatus::Error if manual_error => Some(render_notice(
            &message.map_or_else(|| tr("central_widget_error"), str::to_owned),
            WidgetTone::Warn,
        )),
        WidgetStatus::Unavailable | WidgetStatus::Error => Some(
            div()
                .text_xs()
                .text_color(theme::muted())
                .whitespace_normal()
                .child(message.map_or_else(
                    || {
                        tr(if snap.status == WidgetStatus::Error {
                            "central_widget_error"
                        } else {
                            "central_widget_unavailable"
                        })
                    },
                    str::to_owned,
                ))
                .into_any_element(),
        ),
    }
}
