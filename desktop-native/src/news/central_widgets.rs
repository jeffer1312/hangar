//! `central-widgets`: animação da novidade dos widgets declarativos (GitHub, GitLab e Kubernetes) na Central.
use std::time::Instant;
use gpui_kit::*;
use hangar_api::central::{ListItem, StatusTile, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone};
use crate::{
    app::central_parts::{hud_button, hud_card, render_blocks},
    i18n::tr,
    theme,
};

const CYCLE: f32 = 6.0;
const COMPACT_BELOW: f32 = 260.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let reduced = cx.reduce_motion();
    let phase = if reduced {
        0
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let next = if t < 2.0 { 2.0 - t } else if t < 4.0 { 4.0 - t } else { CYCLE - t };
        super::repaint_in(next.max(0.1), window, cx);
        if t < 2.0 { 0 } else if t < 4.0 { 1 } else { 2 }
    };
    let compact = width < px(COMPACT_BELOW);

    if compact {
        let labels = [
            tr("central_widget_github_trending"),
            tr("central_widget_gitlab_activity"),
            tr("central_widget_kubernetes"),
        ];
        return div()
            .id("news-central-widgets")
            .w(width)
            .h(px(74.))
            .p(px(8.))
            .rounded(px(8.))
            .bg(theme::inset())
            .border_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(6.))
            .children(labels.into_iter().enumerate().map(|(i, label)| {
                hud_card((i == phase).then(|| theme::accent().opacity(0.65)), false)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().truncate().font_family(theme::MONO).text_size(px(9.)).text_color(theme::text()).child(label))
            }))
            .into_any_element();
    }

    let gh_snap = WidgetSnapshot {
        id: "news-gh".into(),
        title: tr("central_widget_github_trending"),
        source: "github".into(),
        plugin: false,
        status: WidgetStatus::Ready,
        message: None,
        fetched_at: None,
        ttl_secs: 2700,
        stale: false,
        refresh_error: None,
        blocks: vec![WidgetBlock::List {
            items: vec![
                ListItem {
                    title: "acme/turbo-hud".into(),
                    subtitle: None,
                    badge: Some("+1.4k".into()),
                    meta: Some("Rust".into()),
                    url: None,
                    tone: WidgetTone::Accent,
                },
                ListItem {
                    title: "open/fast-grid".into(),
                    subtitle: None,
                    badge: Some("+620".into()),
                    meta: Some("Go".into()),
                    url: None,
                    tone: WidgetTone::Accent,
                },
            ],
        }],
    };

    let k8s_snap = WidgetSnapshot {
        id: "news-k8s".into(),
        title: tr("central_widget_kubernetes"),
        source: "k8s".into(),
        plugin: false,
        status: WidgetStatus::Ready,
        message: None,
        fetched_at: None,
        ttl_secs: 45,
        stale: false,
        refresh_error: None,
        blocks: vec![WidgetBlock::StatusGrid {
            items: vec![
                StatusTile {
                    label: tr("central_news_k8s_nodes"),
                    value: "4/4".into(),
                    detail: Some(tr("central_news_k8s_ready")),
                    tone: WidgetTone::Ok,
                },
                StatusTile {
                    label: "pods".into(),
                    value: "86/86".into(),
                    detail: Some(tr("central_news_k8s_healthy")),
                    tone: WidgetTone::Ok,
                },
            ],
        }],
    };

    let card = |snap: &WidgetSnapshot, active: bool, key: &str| {
        hud_card(active.then(|| theme::accent().opacity(0.65)), false)
            .flex_1()
            .min_w_0()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .pb(px(5.))
                    .border_b_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().font_family(theme::MONO).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(snap.title.to_uppercase()))
                    .child(hud_button(SharedString::from(format!("news-btn-{key}")), None, Some(snap.source.clone()), active, true)),
            )
            .children(render_blocks(snap, key))
    };

    div()
        .id("news-central-widgets")
        .w_full()
        .p(px(12.))
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border().opacity(0.6))
        .bg(theme::background())
        .flex()
        .gap(px(8.))
        .child(card(&gh_snap, phase != 2, "gh"))
        .child(card(&k8s_snap, phase == 2, "k8s"))
        .into_any_element()
}
