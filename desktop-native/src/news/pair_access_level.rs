//! `pair-access-level`: o dono abre o selo do colega no alto da conversa, escolhe "Acesso completo" e o selo muda; depois o
//! pedido de acesso completo do colega chega numa faixa com Recusar e Permitir.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{api::PairLevel, app::{self, chrome}, theme};

const CYCLE: f32 = 7.;
/// A escolha abre, o ponteiro para em "Acesso completo", o clique fecha a escolha e, por fim, chega o pedido do colega.
const OPEN: f32 = 1.;
const HOVER: f32 = 2.;
const PICK: f32 = 3.;
const REQUEST: f32 = 4.4;
/// O ponteiro chega ao selo um pouco antes de abrir.
const POINT: f32 = 0.5;
const STAGE_HEIGHT: f32 = 340.;
const HEADER_HEIGHT: f32 = 44.;
const POPOVER_WIDTH: f32 = 340.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só o selo.
const COMPACT_BELOW: f32 = 240.;
const SAMPLE_OWNER: &str = "Ana Souza";
const SAMPLE_SESSION: &str = "checkout-web";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointer { Chip, Full }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { open: bool, full: bool, band: bool, pointer: Option<Pointer> }

fn frame(t: f32) -> Frame {
    let pointer = if (POINT..HOVER).contains(&t) { Some(Pointer::Chip) } else if (HOVER..PICK).contains(&t) { Some(Pointer::Full) } else { None };
    Frame { open: (OPEN..PICK).contains(&t), full: (PICK..REQUEST).contains(&t), band: t >= REQUEST, pointer }
}

fn until_next_step(t: f32) -> f32 {
    [POINT, OPEN, HOVER, PICK, REQUEST, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a escolha aberta, o ponteiro em "Acesso completo" e o pedido na faixa.
    let f = if cx.reduce_motion() { Frame { open: true, full: false, band: true, pointer: Some(Pointer::Full) } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);
    let chip = app::pair_level_chip("news", SAMPLE_OWNER, Some(app::person_photo(None, SAMPLE_OWNER, 16.)), f.full, f.open).tab_stop(false);
    let pointer = |left: f32, top: f32| chrome::small_icon(IconName::MousePointerClick, 16., theme::text()).absolute().left(px(left)).top(px(top));
    let header = div().h(px(HEADER_HEIGHT)).flex_shrink_0().px(px(12.)).flex().items_center().gap(px(8.)).bg(theme::chrome())
        .border_b_1().border_color(theme::border().alpha(0.08))
        .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(SAMPLE_SESSION))
        .child(div().relative().child(chip).when(f.pointer == Some(Pointer::Chip), |el| el.child(pointer(60., 12.))));
    if compact {
        return div().id("news-pair-access").w(width).rounded(px(9.)).overflow_hidden().text_color(theme::text()).child(header)
            .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll()).into_any_element();
    }
    let popover = f.open.then(|| {
        let body = app::pair_level_popover(SAMPLE_OWNER, SAMPLE_SESSION, f.full,
            |level, _, el| el.when(f.pointer == Some(Pointer::Full) && level == PairLevel::Full, |el| el.bg(theme::hover())),
            |undo| undo.tab_stop(false));
        div().absolute().top(px(HEADER_HEIGHT + 4.)).right(px(12.)).w(px(POPOVER_WIDTH)).child(chrome::popover(body.into_any_element(), false))
            .when(f.pointer == Some(Pointer::Full), |el| el.child(pointer(150., 112.)))
    });
    let band = f.band.then(|| div().absolute().left_0().right_0().bottom_0()
        .child(app::pair_request_band(SAMPLE_OWNER, SAMPLE_SESSION, |b| b.tab_stop(false), |b| b.tab_stop(false))));
    div().id("news-pair-access").relative().w(width).h(px(STAGE_HEIGHT)).p(px(8.))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(div().relative().size_full().rounded(px(8.)).overflow_hidden().bg(theme::background()).flex().flex_col()
            .child(header).children(band).children(popover))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_owner_picks_full_access_then_the_request_arrives() {
        assert_eq!(frame(0.2), Frame { open: false, full: false, band: false, pointer: None });
        assert_eq!(frame(1.5), Frame { open: true, full: false, band: false, pointer: Some(Pointer::Chip) });
        assert_eq!(frame(2.5), Frame { open: true, full: false, band: false, pointer: Some(Pointer::Full) });
        assert_eq!(frame(3.5), Frame { open: false, full: true, band: false, pointer: None });
        assert_eq!(frame(5.), Frame { open: false, full: false, band: true, pointer: None });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        assert!((until_next_step(3.5) - 0.9).abs() < 1e-4);
        assert!((until_next_step(5.) - 2.).abs() < 1e-4);
    }
}
