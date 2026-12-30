//! `levar-o-grupo` e `continuar-em-outra-maquina`: o grupo entra no palco e viaja para a outra máquina, uma sessão de cada vez,
//! com as mesmas peças da janela (`app/machine_move/scene.rs`).

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::{MOVE_STAGE_HEIGHT as STAGE, MoveOrb, MovePlace, MoveSpot, MoveStage, MoveStep, MoveStepKind, move_rider_card, move_size, move_stage, move_step_row}, i18n::{tr, tr_shared},
    motion::{MAIN_MACHINE_GLIDE, MAIN_MACHINE_SHOW}, theme};

const CYCLE: f32 = 9.5;
/// As outras do grupo saem dos cartões para o palco.
const GROUP: f32 = 1.8;
/// A escolha vira a ida.
const GO: f32 = 3.4;
const TRIPS: [f32; 3] = [4., 5.2, 6.4];
const TRIP: f32 = 1.1;
const END: f32 = 7.8;
/// Movimento reduzido: o grupo escolhido, antes de ir.
const STILL: f32 = 3.2;
const CARD_TOP: f32 = STAGE + 34.;
const HEIGHT: f32 = STAGE + 3. * 64. + 2. * 8. + 14.;
const SIZES: [u64; 3] = [287 * 1024 * 1024, 144 * 1024 * 1024, 116 * 1024 * 1024];
const GLYPHS: [&str; 3] = ["claude", "claude", "codex"];

fn trip(t: f32, index: usize) -> f32 { ((t - TRIPS[index]) / TRIP).clamp(0., 1.) }

fn step(t: f32, index: usize) -> MoveStep {
    match trip(t, index) {
        part if part >= 1. => MoveStep::at(MoveStepKind::Done, 1., None),
        part if part > 0. => MoveStep::at(MoveStepKind::Sending, part, Some((SIZES[index] as f32 / 4. * part) as u64 + 1)),
        _ => MoveStep::waiting(),
    }
}

/// Quanto de algo que começa em `at` e leva `secs` já andou.
fn shown(t: f32, at: f32, secs: f32) -> f32 { MAIN_MACHINE_SHOW.ease(((t - at) / secs).clamp(0., 1.)) }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let still = cx.reduce_motion();
    let t = if still { STILL } else { super::repaint_in(1. / 60., window, cx); started.elapsed().as_secs_f32() % CYCLE };
    let width = f32::from(width);
    let inner = width - 2.;
    let pad = if width < 400. { 8. } else { 18. };
    let machine = tr_shared("news_rows_sample_machine", &[]);
    let names = [tr_shared("news_rename_sample_name", &[]), tr_shared("news_tags_sample_session", &[]), tr_shared("news_tags_sample_session_other", &[])];
    let place = |icon: IconName, name: String, line: &str| MovePlace { icon, name, lines: vec![tr_shared(line, &[])], usable: true };
    let (here, there) = (place(IconName::Laptop, tr("news_placement_free"), "machine_move_here"), place(IconName::Monitor, machine.clone(), "machine_move_status_has_repo"));
    let card = (inner - 2. * pad - 20.) / 3.;
    let joins = |index: usize| GROUP + index as f32 * 0.09;
    let riders: Vec<MoveOrb> = (0..3).filter(|index| *index == 0 || t >= joins(*index)).map(|index| MoveOrb {
        slot: index, glyph: GLYPHS[index].into(), shown: if index == 0 { shown(t, 1.2, 0.14) } else { 1. },
        from: (index > 0).then(|| MoveSpot { at: (pad + (card + 10.) * index as f32 + card / 2., CARD_TOP), since: joins(index) }),
        travel: MAIN_MACHINE_GLIDE.ease(trip(t, index)), sending: trip(t, index) > 0. && trip(t, index) < 1.,
    }).collect();
    let (go, done) = (shown(t, GO, 0.3), shown(t, END, 0.4));
    let landed = TRIPS.iter().map(|at| at + TRIP).filter(|at| *at <= t).last();
    let stage = move_stage(MoveStage { width: inner, now: t, still, here: &here, there: &there, others: &[], route: Some(tr_shared("machine_move_route_lan", &[])), riders: &riders, slots: 3,
        files: 2, files_at: -10., files_from: None, files_travel: MAIN_MACHINE_GLIDE.ease(trip(t, 0)), go, done, landed, pick: None });
    let notes = [move_size(SIZES[0]), move_size(SIZES[1]), tr_shared("machine_move_rider_working", &[])];
    let cards = (0..3).map(|index| div().w(px(card)).child(move_rider_card(GLYPHS[index], names[index].clone(), notes[index].clone(), if index == 0 { 1. } else { shown(t, joins(index), 0.24) })));
    let rows = (0..3).map(|index| move_step_row(GLYPHS[index], names[index].clone(), &step(t, index), &machine, trip(t, index), shown(t, TRIPS[index] + TRIP + 0.2, 0.3)));
    div().id("news-machine-move").relative().w(px(width)).h(px(HEIGHT)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .opacity(if still { 1. } else { shown(t, 0., 0.25).min(1. - shown(t, CYCLE - 0.3, 0.3)) })
        .when(go < 0.99, |el| el.child(div().absolute().top(px(STAGE)).left(px(pad)).right(px(pad)).flex().gap(px(10.)).opacity(shown(t, 0.8, 0.34) * (1. - go)).children(cards)))
        .when(go > 0.01, |el| el.child(div().absolute().top(px(STAGE)).left(px(pad)).right(px(pad)).flex().flex_col().gap(px(8.)).opacity(go).children(rows)))
        .child(stage.absolute().top_0().left_0())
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
    fn the_sessions_leave_one_at_a_time_and_all_arrive_before_the_end() {
        for index in 0..3 {
            assert_eq!(step(GO, index).kind, MoveStepKind::Queued);
            assert_eq!(step(TRIPS[index] + TRIP / 2., index).kind, MoveStepKind::Sending);
            assert_eq!(step(END, index).kind, MoveStepKind::Done);
        }
        assert_eq!(step(TRIPS[1] - 0.05, 1).kind, MoveStepKind::Queued, "a segunda espera a primeira");
        assert!(STILL < GO && STILL > GROUP + 0.6, "parado, o quadro é o do grupo escolhido");
    }

    #[test]
    fn both_news_names_open_this_animation() {
        for name in ["levar-o-grupo", "continuar-em-outra-maquina"] { assert!(super::super::animation(name).is_some(), "{name}"); }
    }
}
