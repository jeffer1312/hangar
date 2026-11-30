//! `grupos-cores-etiquetas`: as melhorias da lista nascem desligadas; ligadas uma a uma no editor, o grupo ganha cor e
//! faixa, quem aguarda ganha fundo, a sessão diz o que está fazendo e o grupo recolhido mostra uma bolinha por sessão.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::switch::Switch, prelude::FluentBuilder, *};
use crate::{app::{self, chrome, RowSub}, i18n::tr_shared, theme};

const CYCLE: f32 = 8.0;
/// Quando cada interruptor liga, na ordem das linhas do editor.
const COLORS_ON: f32 = 1.0;
const ASK_ON: f32 = 2.4;
const TOOL_ON: f32 = 3.8;
const SUMMARY_ON: f32 = 5.2;
/// Ligado o resumo, o grupo se recolhe para mostrá-lo.
const COLLAPSE: f32 = 5.8;
const STAGE_HEIGHT: f32 = 236.;
/// O quadro parado leva o grupo recolhido embaixo do aberto.
const STILL_HEIGHT: f32 = 268.;
/// Grupo de exemplo: o gid escolhe a cor automática, como no app.
const GID: &str = "news-group";
const OTHER_GID: &str = "news-group-other";
const CODE: &str = "ABC-12";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { colors: bool, ask: bool, tool: bool, summary: bool, open: bool }

fn frame(t: f32) -> Frame {
    Frame { colors: t >= COLORS_ON, ask: t >= ASK_ON, tool: t >= TOOL_ON, summary: t >= SUMMARY_ON, open: t < COLLAPSE }
}

/// Movimento reduzido: o grupo aberto com tudo ligado e, embaixo, um segundo grupo recolhido com as bolinhas, para as quatro
/// mudanças se verem juntas no quadro parado.
fn still() -> [Frame; 2] {
    let all = Frame { colors: true, ask: true, tool: true, summary: true, open: true };
    [all, Frame { open: false, ..all }]
}

/// A pergunta de exemplo da linha que aguarda; não há chave de mensagem para ela.
const SAMPLE_QUESTION: &str = "Posso apagar os testes antigos do login?";

/// O texto embaixo do nome de cada sessão do grupo: o que faz agora, a pergunta e a última resposta.
fn subs(f: Frame) -> [(String, RowSub); 3] {
    let working = if f.tool { tr_shared("current_tool_edit", &[("target", "login.rs")]) } else { tr_shared("news_linked_sample_task_parent", &[]) };
    [(working, RowSub::Working), (SAMPLE_QUESTION.to_owned(), RowSub::Question), (tr_shared("news_linked_sample_task_docs", &[]), RowSub::Reply)]
}

fn until_next_step(t: f32) -> f32 {
    [COLORS_ON, ASK_ON, TOOL_ON, SUMMARY_ON, COLLAPSE, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

#[derive(Clone, Copy, PartialEq)]
enum State { Working, Waiting, Idle }

/// O cabeçalho do bloco do grupo como a barra o desenha: seta, ícone, código, tarefa, etiqueta, bolinhas no recolhido e
/// as contagens.
fn header(f: Frame, tint: Hsla, task: String, tag: String, states: &[State]) -> Div {
    let pill = |text: String, color: Hsla, bg: Hsla| div().flex_shrink_0().min_w(px(18.)).px(px(6.)).rounded_full().bg(bg)
        .flex().justify_center().font_family(theme::MONO).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(text);
    let (glyph_color, code_color) = if f.colors { (tint, tint) } else { (theme::accent(), theme::accent_text()) };
    let waiting = states.iter().filter(|s| **s == State::Waiting).count();
    div().relative().flex_shrink_0().mt(px(4.)).min_h(px(26.)).px(px(8.)).rounded(px(8.)).flex().items_center().gap(px(6.))
        .child(chrome::small_icon(if f.open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint()))
        .child(svg().path(crate::GROUP_GLYPH).size(px(13.)).flex_shrink_0().text_color(glyph_color))
        .child(div().flex_1().min_w_0().flex().items_center().gap(px(4.)).text_xs()
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(code_color).child(CODE))
            .child(div().min_w_0().truncate().text_color(theme::muted()).child(task))
            .child(div().flex_shrink_0().max_w(px(96.)).px(px(5.)).rounded(px(4.)).bg(tint.opacity(0.16)).text_color(tint)
                .text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).truncate().child(tag)))
        .when(f.summary && !f.open, |el| el.child(div().flex_shrink_0().flex().items_center().gap(px(3.))
            .children(states.iter().map(|state| div().size(px(6.)).flex_shrink_0().rounded_full().bg(match state {
                State::Working => theme::accent(), State::Waiting => theme::warning(), State::Idle => theme::faint(),
            })))))
        .when(waiting > 0, |el| el.child(pill(waiting.to_string(), theme::warning(), theme::warning().opacity(0.14))))
        .child(pill(states.len().to_string(), theme::muted(), theme::inset()))
        .when(f.colors && f.open, |el| el.child(div().absolute().left(px(8.)).top(px(20.)).bottom(px(-3.)).w(px(2.)).bg(tint)))
}

/// Uma sessão do grupo: a faixa à esquerda (do grupo, ou a de antes) e as duas linhas de texto.
fn member(i: usize, name: String, state: State, sub: (String, RowSub), f: Frame, tint: Hsla) -> Stateful<Div> {
    let provider = if i == 1 { "codex" } else { "claude" };
    let look = match state { State::Working => "working", State::Waiting => "awaiting_input", State::Idle => "idle" };
    let avatar = chrome::session_avatar(&chrome::AvatarLook::new(provider, None, look, false), 26., None);
    let waiting = state == State::Waiting;
    let (text, kind) = sub;
    let sub_color = if kind == RowSub::Question { theme::warning() } else { theme::muted() };
    let strip = if f.colors {
        div().absolute().left_0().top(px(-1.)).bottom(px(-1.)).w(px(2.)).bg(tint)
    } else {
        div().absolute().left_0().top(px(6.)).bottom(px(6.)).w(px(2.)).rounded_full().bg(if waiting { theme::warning() } else { theme::accent() })
    };
    app::session_row_frame(SharedString::from(format!("news-group-tags-row-{i}")), false).ml(px(8.))
        .when(f.ask && waiting, |el| el.bg(theme::ask_highlight().opacity(0.14)))
        .child(strip)
        .when(f.colors && waiting, |el| el.child(div().absolute().left(px(-2.)).top_0().bottom_0().flex().items_center()
            .child(div().size(px(6.)).rounded_full().bg(theme::warning()))))
        .child(avatar)
        .child(app::session_row_text().child(app::session_row_name(name))
            .child(app::session_row_sub(text, kind, sub_color, kind == RowSub::Working)))
}

/// Uma linha do editor de linhas: nome da melhoria e o interruptor.
fn option(key: &str, on: bool) -> Div {
    let title = tr_shared(&format!("row_option_{key}"), &[]);
    div().flex().items_center().gap(px(8.)).py(px(4.))
        .child(div().flex_1().min_w_0().text_size(px(11.5)).child(title.clone()))
        .child(Switch::new(SharedString::from(format!("news-group-tags-{key}"))).checked(on).tab_stop(false).accessibility_label(title))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let (f, collapsed) = if cx.reduce_motion() { let [open, collapsed] = still(); (open, Some(collapsed)) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        (frame(t), None)
    };
    let tint = theme::group_color(GID, Some("violet"));
    let states = [State::Working, State::Waiting, State::Idle];
    let names = ["news_linked_sample_parent", "news_linked_sample_child_tests", "news_linked_sample_child_docs"];
    let narrow = width < px(460.);
    let mut list = div().w(px(if narrow { f32::from(width) - 20. } else { 262. })).flex().flex_col().gap(px(2.))
        .child(header(f, tint, tr_shared("news_linked_sample_parent", &[]), tr_shared("news_tags_sample_account_work", &[]), &states));
    if f.open {
        for (i, (state, sub)) in states.into_iter().zip(subs(f)).enumerate() {
            list = list.child(member(i, tr_shared(names[i], &[]), state, sub, f, tint));
        }
    }
    // O quadro parado também mostra um grupo recolhido, com uma bolinha por sessão.
    if let Some(c) = collapsed {
        list = list.child(header(c, theme::group_color(OTHER_GID, Some("green")), tr_shared("news_tags_sample_session", &[]),
            tr_shared("news_tags_sample_account_personal", &[]), &[State::Working, State::Idle, State::Waiting, State::Idle]));
    }
    let editor = div().flex_1().min_w_0().p(px(8.)).rounded(px(10.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
        .child(div().flex().items_center().gap(px(6.)).pb(px(4.))
            .child(div().flex_1().min_w_0().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("row_options_title", &[]))))
        .child(option("group_colors", f.colors))
        .child(option("row_ask_fill", f.ask))
        .child(option("current_tool", f.tool))
        .child(option("collapsed_summary", f.summary));
    div().id("news-group-tags").relative().w(width).h(px(if collapsed.is_some() { STILL_HEIGHT } else { STAGE_HEIGHT })).p(px(10.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().gap(px(10.)).child(list).when(!narrow, |el| el.child(editor))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn script_turns_each_option_on_in_order_then_collapses_the_group() {
        let off = Frame { colors: false, ask: false, tool: false, summary: false, open: true };
        assert_eq!(frame(0.5), off);
        assert_eq!(frame(1.2), Frame { colors: true, ..off });
        assert_eq!(frame(2.5), Frame { colors: true, ask: true, ..off });
        assert_eq!(frame(4.0), Frame { colors: true, ask: true, tool: true, ..off });
        assert_eq!(frame(5.4), Frame { colors: true, ask: true, tool: true, summary: true, open: true });
        assert_eq!(frame(6.0), Frame { colors: true, ask: true, tool: true, summary: true, open: false });
    }

    #[test]
    fn still_frame_shows_the_four_changes_and_a_collapsed_group_with_dots() {
        let [open, collapsed] = still();
        assert_eq!(open, Frame { colors: true, ask: true, tool: true, summary: true, open: true }, "o grupo aberto com tudo ligado");
        assert_eq!(collapsed, Frame { open: false, ..open }, "o recolhido mostra as bolinhas");
    }

    #[test]
    fn waiting_row_shows_a_sample_question() {
        let [_, waiting, _] = subs(still()[0]);
        assert_eq!(waiting.1, RowSub::Question);
        assert_eq!(waiting.0, SAMPLE_QUESTION);
        assert!(SAMPLE_QUESTION.len() > 8 && SAMPLE_QUESTION.ends_with('?'), "uma pergunta de verdade: {SAMPLE_QUESTION}");
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.8));
        assert!(close(until_next_step(5.3), 0.5));
        assert!(close(until_next_step(7.0), 1.0));
    }
}
