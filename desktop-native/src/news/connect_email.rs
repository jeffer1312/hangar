//! `email-do-connect`: o aviso de conta sem e-mail em Ajustes › Connect, o Cadastrar e-mail, o e-mail e a senha, o
//! código de 6 dígitos e o e-mail confirmado na conta. Mesmo roteiro da animação do celular.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::button::*, *};
use crate::{app::{self, chrome}, i18n::tr_shared, theme};
use super::connect_sign_in::field_box;

const CYCLE: f32 = 6.5;
/// O Cadastrar e-mail do aviso é tocado e abre a etapa do e-mail.
const OPEN: f32 = 1.2;
const TYPE_START: f32 = 1.4;
/// Entre uma letra e a seguinte do e-mail.
const TYPE_GAP: f32 = 0.06;
const PASSWORD: f32 = 2.4;
const SEND: f32 = 2.7;
const CODE: f32 = 3.1;
const DIGIT_START: f32 = 3.3;
const DIGIT_GAP: f32 = 0.1;
const CONFIRM: f32 = 4.1;
const DONE: f32 = 4.5;
/// Movimento reduzido: o e-mail já confirmado, que é o que a novidade promete.
const STILL: f32 = 5.5;
const SAMPLE_CODE: &str = "482913";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase { Banner, Form, Code, Done }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { phase: Phase, typed: usize, password: bool, busy: bool, digits: usize }

/// O quadro no instante `t` do ciclo, para um e-mail de `letters` letras.
fn frame(t: f32, letters: usize) -> Frame {
    let phase = if t >= DONE { Phase::Done } else if t >= CODE { Phase::Code } else if t >= OPEN { Phase::Form } else { Phase::Banner };
    let typed = (0..letters).filter(|i| t >= TYPE_START + *i as f32 * TYPE_GAP).count();
    let digits = (0..SAMPLE_CODE.len()).filter(|i| t >= DIGIT_START + *i as f32 * DIGIT_GAP).count();
    let busy = (SEND..CODE).contains(&t) || (CONFIRM..DONE).contains(&t);
    Frame { phase, typed, password: t >= PASSWORD, busy, digits }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32, letters: usize) -> f32 {
    (0..letters).map(|i| TYPE_START + i as f32 * TYPE_GAP).chain((0..SAMPLE_CODE.len()).map(|i| DIGIT_START + i as f32 * DIGIT_GAP))
        .chain([OPEN, PASSWORD, SEND, CODE, CONFIRM, DONE, CYCLE])
        .filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a peça do momento: botão, campo ou e-mail confirmado.
const COMPACT_BELOW: f32 = 240.;
const COMPACT_HEIGHT: f32 = 74.;
/// A etapa do e-mail, a mais alta, dá a altura do palco: nada pula na troca.
const STAGE_HEIGHT: f32 = 246.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let address = tr_shared("news_email_sample_address", &[]);
    let letters = address.chars().count();
    let f = if cx.reduce_motion() { frame(STILL, letters) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t, letters), window, cx);
        frame(t, letters)
    };
    let typed: String = address.chars().take(f.typed).collect();
    let code: String = SAMPLE_CODE.chars().take(f.digits).collect();
    let email_field = |cx: &App| app::labeled_field(tr_shared("connect_email", &[]),
        field_box(typed.clone(), String::new(), !f.password, cx));
    let code_field = |cx: &App| app::labeled_field(tr_shared("connect_email_code", &[]),
        field_box(code.clone(), String::new(), f.digits < SAMPLE_CODE.len(), cx));
    let confirmed = || div().flex().items_center().gap_2().text_sm().text_color(theme::success())
        .child(chrome::small_icon(IconName::CircleCheck, 15., theme::success())).child(tr_shared("connect_email_confirmed", &[]));
    let button = |id: &'static str| Button::new(id).tab_stop(false);
    let compact = width < px(COMPACT_BELOW);

    let stage = if compact {
        let piece = match f.phase {
            Phase::Banner => app::connect_email_section_ready(app::connect_email_section(), None, None, Some(button("news-email-add"))),
            Phase::Form => email_field(cx),
            Phase::Code => code_field(cx),
            Phase::Done => app::connect_email_section_ready(app::connect_email_section(), Some(address.clone()), None, None).child(confirmed()),
        };
        div().h(px(COMPACT_HEIGHT)).child(piece)
    } else {
        let section = |confirmed: Option<String>| app::settings_box().p_4().gap_2()
            .child(app::connect_email_section_ready(app::connect_email_section(), confirmed, None, None));
        // As etapas mais baixas ficam no meio do palco, não coladas em cima.
        let layer = |el: Div, on: bool| div().absolute().top_0().left_0().size_full().flex().flex_col().justify_center()
            .opacity(if on { 1. } else { 0. }).child(el);
        let banner = div().flex().flex_col().gap_3()
            .child(app::connect_email_banner(button("news-email-later"), button("news-email-banner-add")))
            .child(section(None));
        let password = app::labeled_field(tr_shared("connect_email_current_password", &[]),
            field_box(if f.password { "••••••••".into() } else { String::new() }, String::new(), f.password && !f.busy, cx));
        let form = app::connect_email_form_step(false, email_field(cx), password, None, f.phase == Phase::Form && f.busy,
            f.password, button("news-email-send"), button("news-email-cancel"));
        let code_step = app::connect_email_code_step(&address, code_field(cx), None, f.phase == Phase::Code && f.busy,
            f.digits == SAMPLE_CODE.len(), button("news-email-confirm"), button("news-email-resend"), button("news-email-later-code"));
        let done = section(Some(address.clone())).child(confirmed());
        div().relative().h(px(STAGE_HEIGHT))
            .child(layer(banner, f.phase == Phase::Banner)).child(layer(form, f.phase == Phase::Form))
            .child(layer(code_step, f.phase == Phase::Code)).child(layer(done, f.phase == Phase::Done))
    };
    // Miniatura só leitura: a tampa por cima não deixa o mouse levar o foco para os botões.
    div().id("news-connect-email").relative().w(width).p(px(if compact { 8. } else { 14. })).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(stage).child(div().absolute().top_0().left_0().size_full().occlude()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_opens_the_form_sends_the_code_and_confirms() {
        assert_eq!(frame(0.5, 5).phase, Phase::Banner);
        assert_eq!((frame(1.3, 5).phase, frame(1.3, 5).typed), (Phase::Form, 0));
        assert_eq!(frame(1.5, 5).typed, 2);
        assert!(frame(2.5, 5).password && !frame(2.5, 5).busy);
        assert!(frame(2.8, 5).busy);
        assert_eq!((frame(3.2, 5).phase, frame(3.2, 5).busy, frame(3.2, 5).digits), (Phase::Code, false, 0));
        assert_eq!(frame(3.85, 5).digits, 6);
        assert!(frame(4.2, 5).busy);
        // Parado: o e-mail confirmado.
        assert_eq!(frame(STILL, 5), Frame { phase: Phase::Done, typed: 5, password: true, busy: false, digits: 6 });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5, 5), 0.7));
        assert!(close(until_next_step(2.5, 5), 0.2));
        assert!(close(until_next_step(4.6, 5), 1.9));
    }
}
