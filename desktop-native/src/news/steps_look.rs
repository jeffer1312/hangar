//! `estilo-etapas`: o trabalho de um turno numa linha que abre com uma etapa por linha, e o resultado de um comando em
//! campos com nome.

use std::time::Instant;
use gpui_kit::*;
use serde_json::{Value, json};
use crate::{api::dto::ChatEvent, app, i18n::tr, theme};

const CYCLE: f32 = 9.;
/// O bloco abre e mostra as etapas.
const OPEN: f32 = 1.5;
/// A etapa do comando abre e mostra o resultado.
const DETAIL: f32 = 3.8;
/// Linha do comando no bloco: pensamento, arquivos lidos, edição e comando.
const COMMAND_ROW: usize = 3;
/// Altura do quadro com tudo aberto: o cartão da novidade não pula quando o bloco abre.
const STAGE_HEIGHT: f32 = 322.;

fn frame(t: f32) -> (bool, Option<usize>) { (t >= OPEN, (t >= DETAIL).then_some(COMMAND_ROW)) }

/// Segundos até o próximo instante em que o roteiro muda; entre um e outro, quem pede quadro é a abertura.
fn until_next_step(t: f32) -> f32 { [OPEN, DETAIL, CYCLE].into_iter().find(|at| *at > t).unwrap_or(CYCLE) - t }

fn call(id: &str, name: &str, input: Value, ts: f64) -> ChatEvent {
    ChatEvent { kind: "tool_use".into(), id: id.into(), tool_name: Some(name.into()), tool_input: input.as_object().cloned(), ts: Some(ts), ..Default::default() }
}

fn result(text: &str, ts: f64) -> ChatEvent {
    ChatEvent { kind: "tool_result".into(), result: Some(text.into()), ts: Some(ts), ..Default::default() }
}

fn sample() -> Vec<ChatEvent> {
    let data = json!({"ok": true, "total": 42, "duration": "12s", "file": "src/button.rs"}).to_string();
    vec![
        ChatEvent { kind: "thinking".into(), id: "news-steps-thought".into(), text: Some(tr("news_steps_thought")), ts: Some(100.), ..Default::default() },
        call("news-steps-read-1", "Read", json!({"file_path": "src/button.rs"}), 104.), result("", 104.),
        call("news-steps-read-2", "Read", json!({"file_path": "src/theme.rs"}), 106.), result("", 106.),
        call("news-steps-edit", "Edit", json!({"file_path": "src/button.rs", "old_string": "fn color()", "new_string": "fn color()\nfn hover()\nfn focus()"}), 118.), result("", 118.),
        call("news-steps-run", "Bash", json!({"command": "cargo test", "description": tr("news_steps_command")}), 124.), result(&data, 136.),
    ]
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com tudo aberto.
    let (open, detail) = if cx.reduce_motion() { frame(CYCLE) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let block = app::steps_sample_block("news-steps", &sample(), open, detail, window, cx);
    div().id("news-steps-look").relative().w(width).h(px(STAGE_HEIGHT)).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text()).bg(theme::background())
        .child(block)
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
    fn the_block_opens_before_the_step_and_both_close_on_restart() {
        assert_eq!(frame(0.), (false, None));
        assert_eq!(frame(OPEN), (true, None));
        assert_eq!(frame(DETAIL), (true, Some(COMMAND_ROW)));
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), OPEN - 0.5));
        assert!(close(until_next_step(OPEN), DETAIL - OPEN));
        assert!(close(until_next_step(DETAIL), CYCLE - DETAIL));
    }
}
