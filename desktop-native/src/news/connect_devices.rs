//! `aparelhos-do-connect`: as listas do Connect com cada celular dizendo de onde e quando entrou. A legenda do celular
//! usado por último acende, e a linha dos de teste sai pelo "Tirar os 3".

use std::time::{Instant, SystemTime, UNIX_EPOCH};
use gpui_kit::{base::Selectable, prelude::FluentBuilder, *};
use crate::{app::{self, ConnectRow}, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 6.;
/// A legenda do primeiro celular acende: cidade, uso e liberação.
const LIT: f32 = 0.7;
/// O ponteiro chega ao "Tirar os 3".
const PRESS: f32 = 2.8;
/// A linha dos de teste some em `FADE_STEPS` degraus de `FADE_STEP`.
const FADE: f32 = 3.5;
const FADE_STEP: f32 = 0.08;
const FADE_STEPS: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    lit: bool,
    press: bool,
    /// Degrau da saída da linha dos de teste (0 = começando); `None` fora da saída.
    fading: Option<u8>,
    gone: bool,
}

fn frame(t: f32) -> Frame {
    let gone = FADE + FADE_STEPS as f32 * FADE_STEP;
    Frame {
        lit: t >= LIT && t < PRESS,
        press: t >= PRESS && t < FADE,
        fading: (t >= FADE && t < gone).then(|| ((t - FADE) / FADE_STEP).floor() as u8),
        gone: t >= gone,
    }
}

/// Movimento reduzido: a legenda acesa, que é o que a novidade mostra.
const STILL: Frame = Frame { lit: true, press: false, fading: None, gone: false };

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    let fade = (1..=FADE_STEPS).map(|k| FADE + k as f32 * FADE_STEP);
    fade.chain([LIT, PRESS, FADE, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a caixa dos celulares.
const COMPACT_BELOW: f32 = 240.;
/// Alturas fixas do palco: o cartão não pula quando a linha sai.
const STAGE_HEIGHT: f32 = 540.;
const COMPACT_HEIGHT: f32 = 150.;
const TESTS: usize = 3;
const MIN: f64 = 60.;
const DAY: f64 = 86_400.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);
    let pad = if compact { 8. } else { 14. };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0., |d| d.as_secs_f64());
    let (home, office) = (tr("news_devices_city_home"), tr("news_devices_city_office"));
    // As linhas como a página as monta: o celular primeiro, os de teste numa linha só.
    let look = ConnectRow { id: "news-devices-phone".into(), name: tr_shared("news_connect_sample_device", &[]), badge: None,
        legend: app::connect_device_legend(Some(home.clone()), Some(now - 5. * MIN), Some(now - 3. * DAY), false, now), error: None };
    let revoke = app::connect_revoke_button("news-devices-revoke-phone", tr_shared("connect_device_revoke", &[])).tab_stop(false);
    let phone = app::connect_row(look, Some(revoke.into_any_element()), true).when(f.lit, |el| el.bg(theme::accent_dim()));
    let tests = (!f.gone).then(|| {
        let look = ConnectRow { id: "news-devices-tests".into(), name: tr("connect_tests_name"), badge: Some(app::connect_tests_badge(TESTS)),
            legend: app::connect_device_legend(Some(home.clone()), Some(now - 40. * MIN), Some(now - DAY), true, now), error: None };
        let revoke = app::connect_revoke_button("news-devices-revoke-tests", app::connect_tests_revoke_label(TESTS)).tab_stop(false).selected(f.press);
        let row = app::connect_row(look, Some(revoke.into_any_element()), false);
        match f.fading { Some(step) => row.opacity(1. - (step as f32 + 1.) / (FADE_STEPS as f32 + 1.)), None => row }
    });
    let phones = app::settings_box().child(phone).children(tests);
    let content = if compact { phones } else {
        let count = 1 + if f.gone { 0 } else { TESTS };
        let this = app::connect_row(ConnectRow { id: "news-devices-this".into(), name: tr_shared("news_connect_sample_machine", &[]),
            badge: Some(app::connect_this_badge()), legend: app::connect_computer_legend(true, None, Some(home.clone()), now), error: None }, None, true);
        let away_name = tr_shared("news_auto_report_sample_machine", &[]);
        let menu = app::computer_menu_button("news-devices-away", &away_name, false).tab_stop(false);
        let away = app::connect_row(ConnectRow { id: "news-devices-away".into(), name: away_name, badge: None,
            legend: app::connect_computer_legend(false, Some(now - 6. * DAY), Some(office), now), error: None }, Some(menu.into_any_element()), false);
        div().flex().flex_col().gap_3().child(app::connect_phones_head(Some(count))).child(phones)
            .child(app::computers_head(Some((2, 1)))).child(app::settings_box().child(this).child(away))
    };
    div().id("news-connect-devices").relative().w(width).h(px(if compact { COMPACT_HEIGHT } else { STAGE_HEIGHT })).p(px(pad))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(content)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().occlude())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_lights_the_legend_and_removes_the_test_row() {
        let none = Frame { lit: false, press: false, fading: None, gone: false };
        assert_eq!(frame(0.3), none);
        assert_eq!(frame(1.5), Frame { lit: true, ..none });
        assert_eq!(frame(3.0), Frame { press: true, ..none });
        assert_eq!(frame(3.53), Frame { fading: Some(0), ..none });
        assert_eq!(frame(4.5), Frame { gone: true, ..none });
        assert!(STILL.lit && !STILL.gone);
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.5));
        assert!(close(until_next_step(3.0), 0.5));
        assert!(close(until_next_step(4.0), 2.0));
    }
}
