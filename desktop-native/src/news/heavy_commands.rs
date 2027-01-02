//! `comandos-pesados`: a pessoa escolhe "Ajuda" numa máquina, e o teste do notebook passa a rodar nela.

use std::time::Instant;
use gpui_kit::{assets::IconName, *};
use crate::{app::{self, HeavyFace, HeavyFaceRun, HeavyRole}, i18n::tr_shared, theme};

const CYCLE: f32 = 9.5;
/// A escolha muda para "Ajuda" e começa a gravar.
const CHOOSE: f32 = 1.5;
const SAVED: f32 = 2.1;
/// O comando chega à máquina, e quando termina.
const RUN: f32 = 3.2;
const DONE: f32 = 8.2;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") as três escolhas não cabem: fica só quem está rodando.
const COMPACT_BELOW: f32 = 340.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { helps: bool, saving: bool, running: Option<u8> }

fn frame(t: f32) -> Frame {
    Frame { helps: t >= CHOOSE, saving: (CHOOSE..SAVED).contains(&t), running: (RUN..DONE).contains(&t).then(|| (t - RUN) as u8) }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, e o tempo do comando, de segundo em segundo.
fn until_next_step(t: f32) -> f32 {
    let second = RUN + (t - RUN).floor() + 1.;
    [CHOOSE, SAVED, RUN, DONE, CYCLE].into_iter().chain((RUN..DONE).contains(&t).then_some(second)).filter(|at| *at > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com o comando já rodando na outra máquina.
    let f = if cx.reduce_motion() { frame(RUN + 4.) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let (laptop, server) = (tr_shared("news_scheduled_machine_laptop", &[]), tr_shared("news_scheduled_machine_server", &[]));
    let face = |key: &'static str, name: &str, icon, role, cpu, memory| HeavyFace { key: key.into(), name: name.to_owned(), icon, idle: tr_shared("heavy_free", &[]),
        runs: Vec::new(), cpu: Some(cpu), memory: Some(memory), role, saving: false, kept: None, disk: None, unlock: None };
    let asks = face("news-laptop", &laptop, IconName::Laptop, HeavyRole::Off, 34., 61.);
    let (cpu, memory) = if f.running.is_some() { (81., 47.) } else { (7., 22.) };
    let helper = HeavyFace {
        saving: f.saving,
        runs: f.running.map(|seconds| HeavyFaceRun { id: "news".into(), command: "cargo test".into(), from: laptop.clone(),
            time: app::heavy_elapsed(0., f64::from(seconds)) }).into_iter().collect(),
        ..face("news-server", &server, IconName::Server, if f.helps { HeavyRole::Help } else { HeavyRole::Off }, cpu, memory)
    };
    let compact = width < px(COMPACT_BELOW);
    let stage = div().id("news-heavy-commands").relative().w(width).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::settings_panel())
        .overflow_hidden().flex().flex_col();
    let stage = if compact {
        stage.p(px(10.)).child(app::heavy_machine_head(&helper, window, cx))
    } else {
        // A altura é a dos dois cartões: nada pula entre os passos.
        stage.p(px(14.)).gap(px(12.))
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(app::heavy_headline(helper.runs.len())))
            .child(app::heavy_machine_card(&asks, None, window, cx))
            .child(app::heavy_machine_card(&helper, None, window, cx))
    };
    // Miniatura só leitura: nada aqui dentro recebe o mouse.
    stage.child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_choice_is_saved_before_the_command_runs_there() {
        assert_eq!(frame(1.), Frame { helps: false, saving: false, running: None });
        assert_eq!(frame(1.8), Frame { helps: true, saving: true, running: None });
        assert_eq!(frame(2.5), Frame { helps: true, saving: false, running: None });
        assert_eq!(frame(5.5), Frame { helps: true, saving: false, running: Some(2) });
        assert_eq!(frame(9.), Frame { helps: true, saving: false, running: None });
    }

    #[test]
    fn the_running_time_repaints_each_second() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(1.), 0.5) && close(until_next_step(3.5), 0.7));
        assert!(close(until_next_step(8.), 0.2) && close(until_next_step(9.), 0.5));
    }
}
