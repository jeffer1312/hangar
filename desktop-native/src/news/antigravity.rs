//! `antigravity` e `opencode`: um agente novo entra no seletor da conversa nova; na sessão, a pílula do modelo mostra o
//! modelo dele e a do modo troca como nos outros agentes.

use std::time::Instant;
use gpui_kit::{base::Selectable, component::ActiveTheme, prelude::FluentBuilder, *};
use crate::{app, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 6.;
/// O ponteiro para sobre o segmento do agente novo.
const HOVER: f32 = 0.6;
/// O agente novo é escolhido: o compositor passa a ser dele e a pílula do modelo ainda não leu o modelo.
const AGENT: f32 = 1.2;
/// A pílula do modelo mostra o modelo dele.
const MODEL: f32 = 2.4;
/// A pílula do modo troca.
const MODE: f32 = 3.8;
/// Quanto a pílula fica acesa depois da troca.
const LIT: f32 = 0.35;

/// O agente que entra: o id, o nome na tela, o modelo da pílula e o modo em que ela termina.
struct Newcomer { id: &'static str, name: &'static str, model: &'static str, mode: &'static str }
const ANTIGRAVITY: Newcomer = Newcomer { id: "antigravity", name: "Antigravity", model: "Gemini 4 Neon (Low)", mode: "mode_auto" };
const OPENCODE: Newcomer = Newcomer { id: "opencode", name: "OpenCode", model: "GPT-6.2 Sol", mode: "mode_plan" };

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { hover: bool, picked: bool, model: bool, model_lit: bool, switched: bool, mode_lit: bool }

fn frame(t: f32) -> Frame {
    Frame { hover: (HOVER..AGENT).contains(&t), picked: t >= AGENT, model: t >= MODEL, model_lit: (MODEL..MODEL + LIT).contains(&t),
        switched: t >= MODE, mode_lit: (MODE..MODE + LIT).contains(&t) }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [HOVER, AGENT, MODEL, MODEL + LIT, MODE, MODE + LIT, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// Abaixo desta largura (o cartão deitado do "Atualizar?") a trilha dos agentes não cabe: ficam as duas pílulas.
const COMPACT_BELOW: f32 = 360.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    arrival(&ANTIGRAVITY, started, width, window, cx)
}

pub(super) fn opencode(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    arrival(&OPENCODE, started, width, window, cx)
}

fn arrival(agent: &Newcomer, started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no fim, com o agente novo escolhido, o modelo dele e o modo trocado.
    let f = if cx.reduce_motion() { Frame { hover: false, picked: true, model: true, model_lit: false, switched: true, mode_lit: false } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    // As pílulas da sessão: a do Claude tem o esforço ao lado; a do agente novo mostra "Modelo" até ler o modelo, como na
    // conversa de verdade.
    let model = if f.picked {
        let text = if f.model { agent.model.to_owned() } else { tr("ctl_model") };
        app::ctl_pill("ctl-model", text, Some(agent.id), false, cx)
    } else {
        app::model_pill("ctl-model", "claude", "Opus 5.5".into(), Some(tr_shared("reasoning_level_high", &[])), None, cx)
    };
    let model = model.selected(f.model_lit).tab_stop(false);
    let mode = app::menu_pill("ctl-mode", tr(if f.switched { agent.mode } else { "mode_acceptEdits" }), false, cx).selected(f.mode_lit).tab_stop(false);
    let stage = div().id("news-antigravity").w(width).overflow_hidden().rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col();
    if width < px(COMPACT_BELOW) {
        return stage.p(px(8.)).gap(px(6.)).items_start().child(model).child(mode).into_any_element();
    }
    let agents = app::provider_track().children(["claude", "codex", agent.id].into_iter().map(|p| {
        app::provider_segment(p, if p == agent.id { f.picked } else { !f.picked && p == "claude" }, cx).tab_stop(false)
            .when(f.hover && p == agent.id, |el| el.bg(theme::hover()))
    }));
    let speaking = if f.picked { agent.name } else { "Claude" };
    let field = div().text_size(px(13.5)).min_h(px(22.)).flex().items_center().overflow_hidden()
        .child(div().truncate().text_color(cx.theme().muted_foreground).child(tr("composer").replace("{agent}", speaking)));
    let send = app::send_button("send", false, tr("send"), cx).tab_stop(false);
    let composer = app::composer_card(false).w_full().child(field)
        .child(app::composer_control_row([], [model.into_any_element(), mode.into_any_element()], send));
    stage.p(px(14.)).gap(px(14.)).child(agents).child(composer).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_picks_the_new_agent_then_shows_the_model_then_the_mode() {
        let start = frame(0.3);
        assert!(!start.hover && !start.picked && !start.model && !start.switched);
        assert!(frame(0.8).hover && !frame(0.8).picked);
        let picked = frame(1.5);
        assert!(picked.picked && !picked.hover && !picked.model);
        assert!(frame(2.5).model && frame(2.5).model_lit);
        assert!(frame(3.).model && !frame(3.).model_lit && !frame(3.).switched);
        assert!(frame(3.9).switched && frame(3.9).mode_lit);
        assert!(frame(5.).switched && !frame(5.).mode_lit);
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.4));
        assert!(close(until_next_step(1.5), 0.9));
        assert!(close(until_next_step(2.5), 0.25));
        assert!(close(until_next_step(4.5), 1.5));
    }
}
