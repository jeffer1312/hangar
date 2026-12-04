//! `ordem-manual`: Alt+↓ e Alt+↑ levam a sessão aberta para baixo e para cima na lista, e a ordem fica guardada.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{app::{self, chrome, RowSub}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// Cada tecla apertada: o instante e o passo (1 desce, -1 sobe).
const PRESSES: [(f32, isize); 3] = [(1.2, 1), (2.6, 1), (4.2, -1)];
/// Quanto tempo a tecla fica à mostra depois do aperto.
const KEY_SHOWN: f32 = 0.7;
/// Onde a sessão aberta começa, entre as amostras.
const START: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { at: usize, key: Option<isize> }

fn frame(t: f32) -> Frame {
    let done = PRESSES.iter().filter(|(when, _)| *when <= t);
    let at = done.clone().fold(START as isize, |at, (_, step)| at + step) as usize;
    let key = done.last().filter(|(when, _)| t < when + KEY_SHOWN).map(|(_, step)| *step);
    Frame { at, key }
}

fn until_next_step(t: f32) -> f32 {
    PRESSES.iter().flat_map(|(when, _)| [*when, when + KEY_SHOWN]).chain([CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

struct Sample { name: String, provider: &'static str, state: &'static str, sub: Option<(String, RowSub)> }

fn samples() -> [Sample; 4] {
    [
        Sample { name: tr_shared("news_tags_sample_session", &[]), provider: "claude", state: "idle", sub: None },
        Sample { name: tr_shared("news_rename_sample_name", &[]), provider: "claude", state: "working",
            sub: Some((tr_shared("news_codex_agent_task", &[]), RowSub::Working)) },
        Sample { name: tr_shared("news_tags_sample_session_other", &[]), provider: "codex", state: "idle",
            sub: Some((tr_shared("news_codex_split", &[]), RowSub::Reply)) },
        Sample { name: tr_shared("news_rename_sample_generic", &[]), provider: "claude", state: "idle", sub: None },
    ]
}

fn row(sample: &Sample, selected: bool) -> Stateful<Div> {
    let avatar = chrome::session_avatar(&chrome::AvatarLook::new(sample.provider, None, sample.state, false), 30., None);
    app::session_row_frame(SharedString::from(format!("news-order-{}", sample.name)), selected)
        .child(avatar)
        .child(app::session_row_text().child(div().flex().items_center().child(app::session_row_name(sample.name.clone())))
            .when_some(sample.sub.clone(), |el, (text, kind)| el.child(app::session_row_sub(text, kind, theme::muted(), sample.state == "working"))))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a sessão já levada para baixo e a tecla à mostra.
    let f = if cx.reduce_motion() { Frame { at: START + 1, key: Some(1) } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let mut samples: Vec<Sample> = samples().into_iter().collect();
    let selected = samples.remove(START);
    samples.insert(f.at, selected);
    let list = div().w(px(260.).min(width - px(28.))).flex().flex_col().gap(px(2.))
        .children(samples.iter().enumerate().map(|(i, s)| row(s, i == f.at)));
    let key = f.key.map(|step| chrome::kbd(if step > 0 { "Alt+↓" } else { "Alt+↑" }).text_size(px(14.)).px(px(8.)).py(px(3.)));
    div().id("news-session-order").relative().w(width).h(px(232.)).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().items_center().gap(px(18.))
        .child(list)
        .children(key)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_open_session_goes_down_twice_and_up_once() {
        assert_eq!(frame(0.5), Frame { at: 1, key: None });
        assert_eq!(frame(1.3), Frame { at: 2, key: Some(1) });
        assert_eq!(frame(2.0), Frame { at: 2, key: None });
        assert_eq!(frame(2.7), Frame { at: 3, key: Some(1) });
        assert_eq!(frame(4.3), Frame { at: 2, key: Some(-1) });
        assert_eq!(frame(5.5), Frame { at: 2, key: None });
    }
}
