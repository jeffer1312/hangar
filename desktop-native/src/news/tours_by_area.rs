//! `tours-por-area`: o "?" da barra de cima pulsa com o balão "Novo no tour" e, na segunda metade do ciclo, abre o
//! menu com a visão geral e os tours por área.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::StyledExt, prelude::FluentBuilder, *};
use crate::{app::{self, chrome}, i18n::tr, motion, theme, tour::{self, balloon, steps::TourId}};

const CYCLE: f32 = 6.;
/// O menu abre na metade do ciclo, como o clique no "?".
const MENU_AT: f32 = 3.;
const BUTTON: f32 = 28.;

/// O menu está aberto no instante `t` do ciclo.
fn menu_open(t: f32) -> bool { t >= MENU_AT }

/// Um ícone da barra, sem clique.
fn icon(name: IconName) -> Div {
    div().size(px(BUTTON)).flex().items_center().justify_center().child(chrome::small_icon(name, 16., theme::muted()))
}

/// Uma linha do menu de tours: o nome e o que diz embaixo.
fn row(which: TourId, sub: String, off: bool) -> Div {
    div().flex().flex_col().px(px(8.)).py(px(5.)).rounded(px(7.))
        .child(div().text_size(px(13.)).text_color(if off { theme::faint() } else { theme::text() }).child(tr(which.title_key())))
        .child(div().text_size(px(11.5)).text_color(theme::faint()).child(sub))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: o balão parado apontando o "?", sem pulso nem menu.
    let (menu, wave) = if cx.reduce_motion() { (false, None) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        motion::request_frame(window, cx);
        (menu_open(t), Some(motion::pulse_wave((t / motion::PULSE.as_secs_f32()).fract())))
    };
    let pad = 14.;
    let inner = f32::from(width) - 2. * pad;
    let ring = theme::accent();
    let tours = div().relative().child(icon(IconName::CircleQuestionMark))
        .child(canvas(|_, _, _| (), move |b, _, window, _| balloon::paint_spotlight(b, b, 0., ring, wave.filter(|_| !menu), window))
            .absolute().inset_0());
    let bar = div().flex().items_center().justify_end().gap(px(6.))
        .child(icon(IconName::Clock)).child(icon(IconName::GitBranch)).child(icon(IconName::ChartColumn))
        .child(tours).child(icon(IconName::Settings));

    // O "?" é o penúltimo ícone: a seta do balão e o canto do menu ficam embaixo dele.
    let center = inner - BUTTON * 1.5 - 6.;
    let card_width = inner.min(300.);
    let left = (center - card_width / 2.).clamp(0., inner - card_width);
    let arrow_x = (center - left - balloon::ARROW_W / 2.).clamp(16., card_width - 16. - balloon::ARROW_W);
    let surface = tour::Surface { kind: tour::Kind::Tour, id: "news-tours".into(), anchor: tour::anchors::TOPBAR_TOURS.into(),
        title: tr("tour_tours_title"), body: tr("tour_tours_body"), progress: Some((1, 1)), celebrating: None, fresh: true, can_back: false };
    let bubble = div().relative().ml(px(left)).w(px(card_width)).p(px(16.)).rounded(px(14.))
        .bg(balloon::fill_color()).border_1().border_color(balloon::border_color())
        .child(div().flex().flex_col().gap(px(10.)).child(balloon::header(&surface))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(balloon::text_color()).whitespace_normal()
                .child(surface.title.clone()))
            .child(div().text_size(px(13.)).line_height(relative(1.45)).text_color(balloon::muted_color()).whitespace_normal()
                .child(surface.body.clone())))
        .child(balloon::arrow(true).absolute().left(px(arrow_x)).top(px(-balloon::ARROW_H)));
    let steps = |n| tour::steps::steps_label(n);
    // As mesmas partes do menu de verdade (`sidebar::menu_style`).
    let menu_card = div().ml(px(left)).w(px(card_width)).refine_style(&app::menu_surface_look())
        .child(div().flex().flex_col().refine_style(&app::menu_list_look())
        .child(div().px(px(8.)).pt(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(tr("tours_menu_title")))
        .child(row(TourId::Overview, format!("{} · {}", steps(4), tr("tours_seen")), false))
        .child(row(TourId::List, steps(4), false))
        .child(row(TourId::Conversation, tr("tours_need_open"), true))
        .child(row(TourId::Shortcuts, steps(5), false)));

    div().id("news-tours-by-area").w(width).p(px(pad)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().gap(px(14.)).child(bar)
        // O menu, mais alto, reserva o lugar dos dois: o cartão não muda de altura a cada ciclo.
        .child(div().relative().child(menu_card.when(!menu, |el| el.invisible()))
            .when(!menu, |el| el.child(bubble.absolute().top_0().left_0())))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_balloon_comes_first_then_the_menu() {
        assert!(!menu_open(0.) && !menu_open(MENU_AT - 0.01));
        assert!(menu_open(MENU_AT) && menu_open(CYCLE - 0.01));
        assert!(MENU_AT >= 2.5, "o balão fica tempo bastante para ser lido");
    }
}
