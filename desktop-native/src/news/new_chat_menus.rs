//! `menus-da-conversa-nova`: a cópia nova nasce ao lado da sua pasta, com a branch de onde parte no arco, e depois o caminho cresce a
//! cada pasta aberta. São os palcos dos próprios menus.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::StageSample, i18n::tr_shared, theme};

/// Quanto cada palco fica, em segundos, e a passagem de um para o outro.
const COPY: f32 = 4.4;
const FOLDER: f32 = 4.;
const FADE: f32 = 0.3;
/// Quando a cópia é escolhida e quando cada pasta abre, contados do começo do palco deles.
const CHOSEN: f32 = 1.2;
const OPENS: [f32; 2] = [1.1, 2.2];
const FRAME: f32 = 1. / 30.;
/// A branch de exemplo e o caminho, pelos textos do nome de cada parada.
const BASE: &str = "main";
const PATH: [(&str, IconName); 4] = [("news_rows_sample_machine", IconName::Laptop), ("mobile_memory_projects", IconName::Folder),
    ("new_chat_news_sample_clients", IconName::Folder), ("new_chat_news_sample_store", IconName::GitBranch)];
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só o desenho da cópia, sem texto nem branch.
const COMPACT_BELOW: f32 = 300.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene { Copy, Folder }

/// O palco, o tempo dentro dele e quanto se vê. `both`: na largura que não cabe o caminho, o ciclo é só o da cópia.
fn frame(elapsed: f32, both: bool) -> (Scene, f32, f32) {
    let t = elapsed % if both { COPY + FOLDER } else { COPY };
    let (scene, now, length) = if t < COPY { (Scene::Copy, t, COPY) } else { (Scene::Folder, t - COPY, FOLDER) };
    (scene, now, (now / FADE).min((length - now) / FADE).clamp(0., 1.))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let inner = f32::from(width) - 2.;
    let (compact, both) = (inner < COMPACT_BELOW, inner >= StageSample::FULL);
    // Movimento reduzido: quadro parado com a cópia já escolhida.
    let still = cx.reduce_motion();
    let (scene, now, shown) = if still { (Scene::Copy, COPY, 1.) } else {
        super::repaint_in(FRAME, window, cx);
        frame(started.elapsed().as_secs_f32(), both)
    };
    let sample = StageSample { now, still, width: inner.min(StageSample::FULL) };
    let stage = match scene {
        Scene::Copy => sample.copy(CHOSEN, if compact { "" } else { BASE }, !compact),
        Scene::Folder => {
            let names = PATH.map(|(key, icon)| (tr_shared(key, &[]), icon));
            sample.folder(&names.each_ref().map(|(name, icon)| (name.as_str(), *icon)), &OPENS)
        }
    };
    div().id("news-new-chat-menus").w(width).when(!compact, |el| el.py(px(6.))).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().justify_center().child(stage.opacity(shown)).into_any_element()
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{CHOSEN, COPY, FADE, FOLDER, OPENS, Scene, frame};

    #[test]
    fn the_copy_comes_first_then_the_folders_and_the_cycle_restarts() {
        assert_eq!(frame(0., true), (Scene::Copy, 0., 0.));
        assert_eq!(frame(COPY / 2., true).0, Scene::Copy);
        let (scene, now, shown) = frame(COPY + 1., true);
        assert!(scene == Scene::Folder && (now - 1.).abs() < 0.001 && shown == 1.);
        assert!(frame(COPY + FOLDER + 0.1, true).0 == Scene::Copy && frame(COPY + FOLDER + 0.1, true).1 < 0.2);
    }

    #[test]
    fn a_narrow_card_repeats_only_the_copy() {
        for step in 0..40 { assert_eq!(frame(step as f32 * 0.5, false).0, Scene::Copy); }
    }

    #[test]
    fn each_stage_finishes_before_it_fades() {
        // O último movimento de cada um: a branch no arco, e a última pasta acendendo.
        assert!(CHOSEN + 1.75 < COPY - FADE && OPENS[1] + 1.05 < FOLDER - FADE);
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("menus-da-conversa-nova").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
