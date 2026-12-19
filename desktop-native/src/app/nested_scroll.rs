//! Área com rolagem dentro de outra que rola: a roda fica na de dentro enquanto ela tem para onde ir.
use super::*;

/// Impede que a rolagem (roda ou trackpad) vaze para o container pai ou para a conversa enquanto este container
/// interno ainda tem folga na direção pedida. Ao chegar no topo ou no fim, deixa seguir para o pai.
pub(super) fn stop_wheel_when_scrollable(el: Stateful<Div>, handle: ScrollHandle) -> Stateful<Div> {
    el.on_scroll(move |event, window, cx| {
        let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
        // Em gesto puramente horizontal (`dy == 0`), deixa passar para descendentes com rolagem horizontal.
        // Nos demais casos, como o container usa só `overflow_y_scroll()`, `paint_scroll_listener` já somou `dy`
        // ao `offset.y` (mesmo em gestos diagonais) antes do clamp no layout.
        if dy == 0. { return; }
        let prev_y = f32::from(handle.offset().y) - dy;
        if super::follow::inner_can_scroll(f32::from(handle.max_offset().y), prev_y, dy) {
            cx.stop_propagation();
        }
    })
}

#[cfg(test)]
mod wheel_tests {
    use gpui::{
        Context, IntoElement, Modifiers, Pixels, Render, ScrollDelta, ScrollEvent, ScrollHandle, TestAppContext, TouchPhase,
        VisualTestContext, Window, div, point, prelude::*, px, size,
    };

    struct Nested { outer: ScrollHandle, inner: ScrollHandle }

    impl Render for Nested {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().id("outer").size_full().overflow_y_scroll().track_scroll(&self.outer)
                .child(div().h(px(100.)))
                .child(super::stop_wheel_when_scrollable(
                    div().id("inner").debug_selector(|| "inner".into()).h(px(200.)).overflow_y_scroll().track_scroll(&self.inner)
                        .child(div().h(px(600.))),
                    self.inner.clone()))
                .child(div().h(px(800.)))
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    // A lista muda de lugar quando a página rola: a posição é relida a cada volta.
    fn wheel(cx: &mut VisualTestContext, dy: f32) {
        let position = cx.debug_bounds("inner").expect("a lista está na tela").center();
        cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::default(), touch_phase: TouchPhase::Moved, ..Default::default() });
        draw(cx);
    }

    fn offsets(outer: &ScrollHandle, inner: &ScrollHandle) -> (Pixels, Pixels) {
        (inner.offset().y, outer.offset().y)
    }

    #[gpui::test]
    fn wheel_over_an_inner_list_scrolls_it_before_the_page(cx: &mut TestAppContext) {
        let (outer, inner) = (ScrollHandle::new(), ScrollHandle::new());
        let (_, cx) = cx.add_window_view(|_, _| Nested { outer: outer.clone(), inner: inner.clone() });
        cx.simulate_resize(size(px(400.), px(500.)));
        draw(cx);
        wheel(cx, -150.);
        assert_eq!(offsets(&outer, &inner), (px(-150.), px(0.)), "a lista rola e a página fica");
        wheel(cx, -250.);
        assert_eq!(offsets(&outer, &inner), (px(-400.), px(0.)), "a lista chega ao fim sem mexer a página");
        wheel(cx, -100.);
        assert_eq!(inner.offset().y, px(-400.));
        assert!(outer.offset().y < px(0.), "no fim da lista, a roda passa para a página");
        let page = outer.offset().y;
        wheel(cx, 50.);
        assert_eq!(offsets(&outer, &inner), (px(-350.), page), "subindo, a lista volta primeiro");
    }
}
