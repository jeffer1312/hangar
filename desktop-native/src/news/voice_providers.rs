//! `voz-codex-ou-google`: a escolha passa do Codex ao Google e o pedido falado aparece feito.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{app, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// A troca para o Google e o pedido feito.
const STEPS: [f32; 2] = [1.8, 3.6];
const GOOGLE: usize = 1;
const DONE: usize = 2;

/// Quantos degraus do roteiro já passaram no instante `t`.
fn step(t: f32) -> usize { STEPS.iter().filter(|at| t >= **at).count() }

/// Segundos até o próximo degrau: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 { STEPS.into_iter().find(|at| *at > t).unwrap_or(CYCLE) - t }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() { DONE } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        step(t)
    };
    let google = step >= GOOGLE;
    let codex = app::voice_provider_card(false, vec![tr_shared("live_voice_provider_codex_plan", &[])], !google, true, cx).tab_stop(false);
    let google = app::voice_provider_card(true, vec![tr_shared("live_voice_provider_google_account", &[])], google, true, cx).tab_stop(false);
    let at = chrono::Local::now().date_naive().and_hms_opt(9, 30, 0).and_then(|t| t.and_local_timezone(chrono::Local).single()).map_or(0, |t| t.timestamp_millis());
    let done = [app::VoiceDoneItem { text: tr_shared("news_voice_providers_done", &[]), asked: Some(tr_shared("news_voice_providers_asked", &[])), at, ..Default::default() }];
    div().id("news-voice-providers").relative().w(width).p(px(8.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::raised()).overflow_hidden()
        .flex().flex_col().gap(px(8.))
        .child(app::voice_provider_track(codex, google))
        // O lugar do cartão fica reservado: a novidade não muda de altura entre os passos.
        .child(app::voice_done_card(app::voice_done_rows(&done)).when(step < DONE, |el| el.opacity(0.)))
        // Só mostra: o clique e o teclado ficam com o modal.
        .child(div().absolute().inset_0().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_picks_google_then_shows_the_request_done() {
        assert_eq!([0., 1.8, 3.6, 5.9].map(step), [0, GOOGLE, DONE, DONE]);
        assert!((until_next_step(1.) - 0.8).abs() < 1e-3 && (until_next_step(5.) - 1.).abs() < 1e-3);
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("voz-codex-ou-google").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
