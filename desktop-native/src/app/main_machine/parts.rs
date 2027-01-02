//! Peças do diálogo do palco, iguais na máquina principal e nos apps de fora.
use super::*;

/// O brilho do alto do diálogo, em duas faixas: sobe até o meio do palco e apaga embaixo dele.
pub(in crate::app) fn backlight(squeeze: f32, shown: f32) -> [Div; 2] {
    let accent = theme::accent();
    let light = |top: f32, height: f32, from: f32, to: f32| div().absolute().left_0().right_0().top(px(top * squeeze)).h(px(height * squeeze)).opacity(shown)
        .bg(linear_gradient(180., linear_color_stop(accent.opacity(from), 0.), linear_color_stop(accent.opacity(to), 1.)));
    [light(0., 144., 0.10, 0.24).rounded_t(px(RADIUS - 1.)), light(144., 236., 0.24, 0.)]
}

/// O título grande e a frase embaixo dele.
pub(in crate::app) fn headline(title: String, body: impl IntoElement) -> Div {
    div().flex().flex_col().items_center().text_center()
        .child(div().text_size(px(27.)).line_height(px(31.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().mt(px(8.)).max_w(px(530.)).text_size(px(15.)).line_height(px(21.)).text_color(theme::muted()).whitespace_normal().child(body))
}

/// A bolinha de escolher. `dot`: quanto da marca aparece; `grown`: a mola dela.
pub(in crate::app) fn radio(shown: f32, dot: f32, grown: f32) -> Div {
    let side = 21. * (0.6 + 0.4 * grown);
    div().absolute().right_0().top_0().size(px(21.)).rounded_full().border_2().border_color(theme::faint()).opacity(shown)
        .flex().items_center().justify_center()
        .when(dot > 0.01, |el| el.child(div().absolute().left(px((17. - side) / 2.)).top(px((17. - side) / 2.)).size(px(side)).rounded_full().bg(theme::accent()).opacity(dot)
            .flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 13., theme::on_accent()))))
}

/// O contorno da linha escolhida, por cima da borda dela.
pub(in crate::app) fn row_mark(shown: f32) -> Div {
    div().absolute().left(px(-1.)).top(px(-1.)).right(px(-1.)).bottom(px(-1.)).rounded(px(14.)).opacity(shown)
        .border(px(1.5)).border_color(theme::accent()).bg(theme::accent().opacity(0.15))
}

/// Como uma etapa terminou: o ícone e as cores dele.
#[derive(Clone, Copy)]
pub(in crate::app) struct StepEnd { pub icon: IconName, pub ink: Hsla, pub fill: Hsla }

impl StepEnd {
    pub(in crate::app) fn good() -> Self { Self { icon: IconName::Check, ink: theme::success_text(), fill: theme::success().opacity(0.16) } }
}

/// O quadrado de uma etapa: esperando, a de agora (`now`) e terminada (`done`, com a mola em `grown`).
pub(in crate::app) fn step_mark(icon: IconName, end: StepEnd, now: f32, done: f32, grown: f32) -> Div {
    let face = |shown: f32| div().absolute().left(px(-1.)).top(px(-1.)).size(px(44.)).rounded(px(13.)).opacity(shown).flex().items_center().justify_center();
    div().relative().size(px(44.)).flex_shrink_0().rounded(px(13.)).border_1().border_color(theme::glass_border()).bg(theme::elevated())
        .flex().items_center().justify_center().child(chrome::small_icon(icon, 20., theme::faint()))
        .when(now * (1. - done) > 0.01, |el| el.child(face(now * (1. - done)).bg(theme::text()).shadow(vec![stage::halo(theme::text().opacity(0.08), 0., 6., 0.)])
            .child(chrome::small_icon(icon, 20., theme::raised()))))
        .when(done > 0.01, |el| el.child(face(done).bg(theme::elevated()))
            .child(face(done).bg(end.fill).border_1().border_color(end.ink.opacity(0.4)).child(chrome::small_icon(end.icon, 21. * (0.9 + 0.1 * grown), end.ink))))
}

/// A linha que desce de uma etapa à seguinte e se enche quando ela termina.
pub(in crate::app) fn step_line(filled: f32, ink: Hsla) -> Div {
    div().absolute().left(px(29.)).top(px(49.)).w(px(2.)).h(px(18.)).bg(theme::border_strong())
        .child(div().w_full().h(px(18. * filled)).bg(ink))
}

/// O jeito do botão grande em cada momento: sem o que fazer, a ação, andando e seguir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Look { Off, Go, Busy, Next }

pub(in crate::app) fn button_face(look: Look, label: String) -> Div {
    let face = div().absolute().inset_0().rounded(px(14.)).flex().items_center().justify_center().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(label);
    match look {
        Look::Off => face.bg(theme::text().opacity(0.07)).text_color(theme::faint()),
        Look::Go => face.bg(stage::accent_fill()).text_color(theme::on_accent()),
        Look::Busy => face.bg(theme::accent_dim()).text_color(theme::accent_text()),
        Look::Next => face.bg(theme::text()).text_color(theme::raised()),
    }
}

/// O botão que fica ao lado do grande, só com contorno.
pub(in crate::app) fn side_button(id: &'static str, label: String) -> Stateful<Div> {
    div().id(id).debug_selector(move || id.into()).role(Role::Button).aria_label(label.clone())
        .focusable().tab_stop(true).flex_1().h(px(50.)).rounded(px(14.)).border_1().border_color(theme::border_strong()).flex().items_center().justify_center()
        .text_size(px(16.)).font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
        .child(label)
}

/// O selo verde de quem já está ligado.
pub(in crate::app) fn good_pill(text: String) -> Div { pill(text, theme::success_text(), theme::success().opacity(0.15)) }
