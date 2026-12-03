//! `perguntas-no-painel`: rolar a conversa para reler leva a pergunta do agente para a aba Perguntas do painel lateral;
//! depois da resposta, o painel volta à aba de antes.

use std::time::Instant;
use gpui_kit::{component::{ActiveTheme, Disableable, Sizable, button::*, radio::Radio}, prelude::FluentBuilder, *};
use crate::{api::dto::AskOption, app, i18n::tr, theme};

const CYCLE: f32 = 7.;
/// A conversa começa a rolar para cima, para reler.
const SCROLL: f32 = 1.2;
const SCROLL_END: f32 = 1.7;
/// Longe do fim: a pergunta sai de cima do compositor e chega à aba Perguntas.
const DOCK: f32 = 1.8;
/// A opção é marcada no painel.
const PICK: f32 = 3.6;
/// Respondida: a aba some e o painel volta ao Contexto.
const ANSWERED: f32 = 4.8;
/// Quanto a conversa rola.
const SCROLL_BY: f32 = 120.;
const STAGE_HEIGHT: f32 = 360.;
/// Abaixo disto (o cartão deitado do "Atualizar?") a conversa não cabe ao lado: fica só o painel.
const COMPACT_BELOW: f32 = 300.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { scrolled: f32, docked: bool, picked: bool, answered: bool }

fn frame(t: f32) -> Frame {
    let scrolled = ((t - SCROLL) / (SCROLL_END - SCROLL)).clamp(0., 1.);
    Frame { scrolled, docked: (DOCK..ANSWERED).contains(&t), picked: (PICK..ANSWERED).contains(&t), answered: t >= ANSWERED }
}

/// Segundos até o próximo quadro: durante a rolagem, a cada quadro; fora dela, só nos degraus do roteiro.
fn until_next_step(t: f32) -> f32 {
    if (SCROLL..SCROLL_END).contains(&t) { return 1. / 60.; }
    [SCROLL, DOCK, PICK, ANSWERED, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// A pergunta como o formulário real a monta: o texto, as opções com o controle da linha inteira e o rodapé com o aviso.
fn parts(picked: bool) -> app::AskParts {
    let options = ["news_questions_sample_option_1", "news_questions_sample_option_2"].into_iter().enumerate().map(|(i, key)| {
        let option = AskOption { label: tr(key), description: String::new(), preview: None };
        let on = picked && i == 0;
        app::ask_option(Radio::new(SharedString::from(format!("news-ask-{i}"))).tab_stop(false).checked(on), &option, on, false).into_any_element()
    });
    let body = div().flex().flex_col().gap_2()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("news_questions_sample_question")))
        .child(div().flex().flex_col().gap_1().children(options));
    let footer = app::ask_footer(picked)
        .child(Button::new("news-ask-cancel").small().ghost().tab_stop(false).label(tr("cancel")))
        .child(Button::new("news-ask-send").small().primary().tab_stop(false).label(tr("ask_send")).disabled(!picked));
    let progress = tr("ask_progress").replace("{done}", if picked { "1" } else { "0" }).replace("{total}", "1");
    app::AskParts { progress, tabs: None, body: body.into_any_element(), footer: footer.into_any_element() }
}

/// O cabeçalho do painel lateral com as abas dele; a de Perguntas só existe com a pergunta lá.
fn side_tabs(docked: bool, cx: &App) -> Div {
    let tab = |id: &'static str, label: String, selected: bool| app::side_tab_slot(selected, app::side_tab_button(id, label, selected, None, cx).tab_stop(false));
    div().flex_shrink_0().h(px(40.)).relative().px_2().flex().items_center()
        .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(theme::border()))
        .child(div().flex_1().h_full().min_w_0().flex().gap(px(2.)).overflow_hidden()
            .child(tab("news-side-tab-context", tr("side_context"), !docked))
            .when(docked, |el| el.child(tab("news-side-tab-questions", format!("{} · 1", tr("questions_tab")), true)))
            .child(tab("news-side-tab-media", tr("media_tab"), false)))
}

/// O que a aba Contexto mostra, em barras: o que importa aqui é a troca de aba, não o texto dela.
fn context_lines() -> Div {
    let bar = |w: f32, color: Hsla| div().h(px(7.)).w(relative(w)).rounded(px(4.)).bg(color);
    div().flex().flex_col().gap(px(14.)).p_3()
        .children([0.55, 0.4, 0.7, 0.35].map(|w| div().flex().flex_col().gap(px(6.)).child(bar(0.3, theme::border_strong())).child(bar(w, theme::raised()))))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let reduce = cx.reduce_motion();
    // Movimento reduzido: a pergunta já no painel, com a resposta marcada e a conversa rolada atrás.
    let (cycle, now) = if reduce { (0, Frame { scrolled: 1., docked: true, picked: true, answered: false }) } else {
        let elapsed = started.elapsed().as_secs_f32();
        let t = elapsed % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        ((elapsed / CYCLE) as u64, frame(t))
    };
    let scroll = ScrollHandle::new();
    let compact = width < px(COMPACT_BELOW);
    let panel_width = if compact { f32::from(width) } else { (f32::from(width) * 0.44).clamp(200., 300.) };
    let panel_height = if compact { 120. } else { STAGE_HEIGHT };
    // A chegada é a da tela real; a chave muda a cada volta para ela se repetir.
    let docked = now.docked.then(|| app::ask_arrive(app::ask_panel(parts(now.picked), &scroll, panel_height - 64.).into_any_element(),
        &format!("news-{cycle}"), reduce));
    let side = div().w(px(panel_width)).h_full().flex_shrink_0().flex().flex_col().bg(theme::chrome()).overflow_hidden()
        .when(!compact, |el| el.border_l_1().border_color(theme::border()))
        .child(side_tabs(now.docked, cx))
        .child(match docked { Some(form) => div().flex_1().min_h_0().flex().flex_col().p_3().child(form), None => context_lines() });
    let stage = div().id("news-questions-panel").relative().w(width).h(px(panel_height)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text()).flex()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    let stage = if compact { stage.child(side) } else {
        let text = |key: &str| div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::body_text()).child(tr(key));
        let user = |key: &str| div().flex().justify_end().child(app::user_bubble(div().text_size(px(12.)).child(tr(key))).px(px(10.)).py(px(6.)).rounded(px(12.)));
        let messages = div().relative().top(px(SCROLL_BY * crate::motion::ease_out(now.scrolled))).flex().flex_col().gap(px(10.))
            .child(user("news_questions_sample_user")).child(text("news_questions_sample_reply"))
            .child(user("news_questions_sample_user_2")).child(text("news_questions_sample_reply_2"));
        // No lugar do cartão, o aviso de uma linha que traz a pergunta de volta; respondida, nenhum dos dois.
        let top = if now.docked { Some(div().py_1().child(app::question_docked_back().tab_stop(false)).into_any_element()) }
            else if now.answered { None }
            else { Some(app::ask_card_with_toggle(false, parts(now.picked), &scroll, 220., app::ask_card_toggle(false).tab_stop(false))) };
        let field = div().text_size(px(12.)).min_h(px(18.)).truncate().text_color(cx.theme().muted_foreground)
            .child(tr("composer").replace("{agent}", "Claude"));
        let composer = app::composer_card(false).gap(px(6.)).p(px(8.)).pl(px(12.)).rounded(px(12.)).child(field)
            .child(app::composer_control_row([], [], app::send_button("news-questions-send", false, tr("send"), cx).tab_stop(false)));
        let chat = div().flex_1().min_w_0().h_full().flex().flex_col().gap(px(8.)).p(px(10.))
            .child(div().flex_1().min_h_0().overflow_hidden().flex().flex_col().justify_end().child(messages))
            .child(div().flex_shrink_0().flex().flex_col().children(top))
            .child(composer);
        stage.child(chat).child(side)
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
    fn question_docks_after_scrolling_and_leaves_once_answered() {
        assert_eq!(frame(0.5), Frame { scrolled: 0., docked: false, picked: false, answered: false });
        assert!(frame(1.45).scrolled > 0. && !frame(1.45).docked);
        assert_eq!(frame(2.5), Frame { scrolled: 1., docked: true, picked: false, answered: false });
        assert_eq!(frame(4.), Frame { scrolled: 1., docked: true, picked: true, answered: false });
        assert_eq!(frame(5.), Frame { scrolled: 1., docked: false, picked: false, answered: true });
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 0.7));
        assert!(close(until_next_step(1.4), 1. / 60.));
        assert!(close(until_next_step(2.), 1.6));
        assert!(close(until_next_step(5.), 2.));
    }
}
