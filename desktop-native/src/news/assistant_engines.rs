//! `assistente-motores`: a rodada tenta as contas de "Onde ele pensa" na ordem e passa da que está sem login para a
//! próxima.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use hangar_api::assistant::EngineProvider;
use crate::{app, i18n::tr, theme};

const CYCLE: f32 = 7.;
/// Quando a Claude mostra "sem login".
const REFUSED: f32 = 1.6;
/// Quando a vez passa para o Codex.
const NEXT: f32 = 2.4;
/// Quando o Codex termina a rodada.
const DONE: f32 = 4.4;

/// Quadro do roteiro no instante `t`: a linha da vez, se a Claude já mostra a recusa e se o Codex já rodou.
fn frame(t: f32) -> (usize, bool, bool) {
    (usize::from(t >= NEXT), t >= REFUSED, t >= DONE)
}

fn until_next_step(t: f32) -> f32 {
    [REFUSED, NEXT, DONE, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O modelo da linha como a pílula do cartão o mostra, só leitura.
fn model_pill(text: String) -> AnyElement {
    div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(3.)).rounded(px(8.)).border_1().border_color(theme::border_strong())
        .text_size(px(12.)).text_color(theme::text()).child(text).into_any_element()
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: o fim do roteiro, com a Claude pulada e o Codex já rodado.
    let (current, refused, done) = if cx.reduce_motion() { (1, true, true) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let standard = tr("assistant_engines_default");
    let rows = [
        (EngineProvider::Claude, "Sonnet".to_owned(), refused.then(|| app::assistant_engine_chip(tr("assistant_engines_signed_out"), theme::warning()))),
        (EngineProvider::Codex, tr("assistant_engines_model_default"), done.then(|| app::assistant_engine_chip(tr("news_engines_ran"), theme::success()))),
        (EngineProvider::Antigravity, tr("assistant_engines_model_default"), Some(app::assistant_engine_chip(tr("assistant_engines_cards"), theme::info()))),
    ];
    // No cartão deitado do "Atualizar?" cabem as duas primeiras, que contam a história.
    let shown = if width < px(420.) { 2 } else { 3 };
    div().id("news-assistant-engines").w_full().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().gap(px(6.))
        .children(rows.into_iter().take(shown).enumerate().map(|(i, (provider, model, chip))| {
            app::assistant_engine_row(i, provider, standard.clone(), model_pill(model), chip, Vec::new(), if i == current { 1. } else { 0. })
                .when(i == 0 && refused, |el| el.opacity(0.7))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn script_skips_the_signed_out_account_and_runs_the_next() {
        assert_eq!(frame(0.5), (0, false, false));
        assert_eq!(frame(1.8), (0, true, false));
        assert_eq!(frame(3.0), (1, true, false));
        assert_eq!(frame(5.0), (1, true, true));
        assert!((until_next_step(0.6) - 1.0).abs() < 1e-4);
        assert!((until_next_step(6.0) - 1.0).abs() < 1e-4);
    }
}
