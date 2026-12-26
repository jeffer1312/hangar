//! `modelos-transcricao`: Medir passa por cada modelo da transcrição, a lista fica do mais rápido e o primeiro vira o escolhido.

use std::time::Instant;
use gpui_kit::{base::Selectable, prelude::FluentBuilder, *};
use crate::{app::{self, TranscriptionModelFace as Face, TranscriptionModelTime as Time}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.5;
/// Medir apertado, cada modelo medindo, a rodada pronta, a ordem do mais rápido e a troca do escolhido.
const STEPS: [f32; 8] = [0.7, 1., 1.6, 2.2, 2.8, 3.4, 4., 4.7];
const MEASURING: usize = 2;
const MEASURED: usize = MEASURING + MODELS.len();
const FASTEST: usize = MEASURED + 1;
const PICKED: usize = FASTEST + 1;

/// Nome, id, dólares por hora de fala e milissegundos, do mais barato para o mais caro.
const MODELS: [(&str, &str, f64, u64); 4] = [
    ("Whisper Large V3 Turbo", "openai/whisper-large-v3-turbo", 0.012, 1600),
    ("Cohere Transcribe 2", "cohere/transcribe-2", 0.09, 1100),
    ("Voxtral Mini Transcribe", "mistralai/voxtral-mini-transcribe", 0.18, 1400),
    ("Voxtral Mini Transcribe 3.1", "mistralai/voxtral-mini-transcribe-3-1", 0.21, 1200),
];

/// Quantos degraus do roteiro já passaram no instante `t`.
fn step(t: f32) -> usize { STEPS.iter().filter(|at| t >= **at).count() }

/// Segundos até o próximo degrau: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 { STEPS.into_iter().find(|at| *at > t).unwrap_or(CYCLE) - t }

/// Os modelos na ordem da tela, pelo índice em `MODELS`.
fn order(step: usize) -> [usize; 4] {
    let mut order = [0, 1, 2, 3];
    if step >= FASTEST { order.sort_by_key(|n| MODELS[*n].3); }
    order
}

fn time(step: usize, model: usize) -> Time {
    match step.checked_sub(MEASURING) {
        Some(at) if model < at => Time::Ms(MODELS[model].3),
        Some(at) if model == at => Time::Measuring,
        _ => Time::Unmeasured,
    }
}

fn t(key: &str) -> String { tr_shared(&format!("transcription_models_{key}"), &[]) }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: a lista medida, do mais rápido, com o primeiro escolhido.
    let step = if cx.reduce_motion() { PICKED } else {
        let at = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(at), window, cx);
        step(at)
    };
    let running = (MEASURING..MEASURED).contains(&step);
    let help = if running {
        tr_shared("transcription_models_measuring_progress", &[("n", &(step - MEASURING + 1).to_string()), ("total", &MODELS.len().to_string())])
    } else { t("help") };
    // A lista fica dentro da folga e da borda do quadro.
    let narrow = app::transcription_models_narrow(f32::from(width) - 18.);
    let order = order(step);
    let chosen = if step >= PICKED { order[0] } else { 0 };
    let rows = order.into_iter().enumerate().map(|(place, n)| {
        let (name, id, price, _) = MODELS[n];
        let time = time(step, n);
        let day = if matches!(time, Time::Ms(_)) { t("today") } else { String::new() };
        app::transcription_model_row(place == 0, app::transcription_model_button(Face { id, name, time, day, price: Some(price), on: n == chosen }, narrow, cx).tab_stop(false))
    }).collect::<Vec<_>>();
    let sort = div().w(px(204.)).flex_shrink_0()
        .child(app::segments_preview("news-transcription-models-sort", &[t("fastest"), t("cheapest")], usize::from(step < FASTEST), cx));
    div().id("news-transcription-models").relative().w(width).p(px(8.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::background())
        .text_color(theme::text()).overflow_hidden().flex().flex_col()
        // Altura da ajuda em duas linhas: a lista não sobe quando o andamento, mais curto, toma o lugar dela.
        .child(app::transcription_models_bar().when(!narrow, |el| el.min_h(px(64.))).child(app::transcription_models_head(help, false, narrow))
            .child(app::transcription_models_controls(sort, app::transcription_measure_button(running).selected(step == 1).tab_stop(false))))
        .child(app::transcription_models_table(narrow).children(rows))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn each_model_is_measured_before_the_order_and_the_choice_change() {
        assert_eq!([0., 0.8, 1.2, 3.5, 4.2, 6.].map(step), [0, 1, MEASURING, MEASURED, FASTEST, PICKED]);
        assert!(matches!([time(3, 0), time(3, 1), time(3, 2)], [Time::Ms(1600), Time::Measuring, Time::Unmeasured]));
        assert!((0..MODELS.len()).all(|n| matches!(time(MEASURED, n), Time::Ms(_))));
        assert_eq!((order(MEASURED), order(FASTEST)), ([0, 1, 2, 3], [1, 3, 2, 0]), "a ordem só muda depois da rodada");
        assert!((until_next_step(1.1) - 0.5).abs() < 1e-4 && (until_next_step(5.) - 1.5).abs() < 1e-4);
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("modelos-transcricao").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
