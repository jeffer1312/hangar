//! O cartão "Mapa da memória": a prévia do lugar com mais notas, girando devagar. O clique abre a página nele.
use super::super::memory_map::{counts_line, view::MapLook};
use super::*;

impl Hangar {
    pub(super) fn render_central_memory_map(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let preview = self.memory_map_preview(cx);
        let place = preview.as_ref().ok().and_then(|found| found.as_ref()).map(|(place, _)| place.id.clone());
        let header = widget_header_draggable(
            "memory-map",
            tr("memory_map_title"),
            tr("central_source_native"),
            false,
            place.map(|id| {
                hud_button("central-memory-map-open", None, Some(tr("memory_map_open")), false, true)
                    .on_click(cx.listener(move |this, _, window, cx| this.open_memory_map(Some(id.clone()), window, cx)))
                    .into_any_element()
            }),
            cx,
        );
        let note = |text: String| div().text_xs().text_color(theme::muted()).whitespace_normal().child(text);
        let body = match preview {
            Err(error) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(note(error))
                .child(
                    hud_button("central-memory-map-retry", Some(IconName::RefreshCw), Some(tr("retry")), false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.retry_memory_map(cx))),
                ),
            Ok(None) => note(tr("memory_map_empty")),
            Ok(Some((_, None))) => note(tr("loading")),
            Ok(Some((place, Some(graph)))) => {
                let counts = format!("{} · {}", place.name(), counts_line(&place, graph.links.len()));
                let look = MapLook { graph, paused: appearance::get().central_motion_paused };
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("central-memory-map-preview")
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .child(div().absolute().inset_0().child(self.memory_map_slot("central-memory-map", look)))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_memory_map(Some(place.id.clone()), window, cx))),
                    )
                    .child(
                        div()
                            .pt(px(6.))
                            .border_t_1()
                            .border_color(theme::border())
                            .truncate()
                            .font_family(theme::MONO)
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(counts),
                    )
            }
        };
        // O cartão enche a caixa do lugar dele; a âncora mede esta.
        popup::anchor(div().relative().size_full(), crate::tour::anchors::CENTRAL_MEMORY_MAP)
            .child(widget_shell(false).child(header).child(body))
            .into_any_element()
    }
}
