//! `navegador-abas`: a faixa de abas do navegador da sessão. A ativa troca, uma aba nova entra no fim já ativa e a
//! marca do agente aparece na aba escondida onde ele mexeu, sem tirar a sua da frente.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::{Disableable, button::Button}, prelude::FluentBuilder, *};
use crate::{app::chrome, i18n::tr, theme};

const CYCLE: f32 = 7.;
/// Clique na segunda aba.
const SWITCH: f32 = 1.4;
/// O `+` acende e, ao soltar, a aba nova entra no fim, já ativa.
const PLUS: f32 = 3.;
const PLUS_LIT: f32 = 0.25;
/// O agente mexe na primeira aba, que está escondida.
const AGENT: f32 = 4.8;
const HEIGHT: f32 = 230.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") ficam só a faixa e a página.
const COMPACT_BELOW: f32 = 240.;
const COMPACT_HEIGHT: f32 = 96.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { active: usize, count: usize, plus_lit: bool, agent: bool }

fn frame(t: f32) -> Frame {
    let added = t >= PLUS + PLUS_LIT;
    Frame {
        active: if added { 3 } else if t >= SWITCH { 1 } else { 0 },
        count: if added { 4 } else { 3 },
        plus_lit: (PLUS..PLUS + PLUS_LIT).contains(&t),
        agent: t >= AGENT,
    }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [SWITCH, PLUS, PLUS + PLUS_LIT, AGENT, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

const URLS: [&str; 4] = ["localhost:3000", "docs.exemplo.dev/api", "github.com/hangar/pull/664", "sandbox.exemplo.dev/checkout"];

/// Título de exemplo da aba `i` e o endereço dela.
pub(super) fn sample_tab(i: usize) -> (String, &'static str) {
    (tr(&format!("news_browser_tab_{}", i + 1)), URLS[i])
}

/// Uma aba da faixa, como no mock aprovado: ícone, título, marca do agente e ×; a ativa tem o fundo da barra e o
/// traço do acento em cima.
pub(super) fn tab(title: String, active: bool, agent: bool, compact: bool) -> Div {
    div().relative().flex_1().min_w_0().max_w(px(190.)).h(px(if compact { 24. } else { 30. })).flex().items_center().gap(px(6.))
        .pl(px(if compact { 6. } else { 10. })).pr(px(if compact { 4. } else { 8. })).rounded_t(px(8.))
        .text_size(px(if compact { 10.5 } else { 12. }))
        .map(|el| if active {
            el.bg(theme::chrome()).text_color(theme::text())
                .child(div().absolute().top_0().left(px(6.)).right(px(6.)).h(px(2.)).rounded(px(1.)).bg(theme::accent()))
        } else { el.text_color(theme::muted()) })
        .when(!compact, |el| el.child(chrome::small_icon(IconName::Globe, 13., theme::muted())))
        .child(div().flex_1().min_w_0().truncate().child(title))
        .when(agent, |el| el.child(chrome::small_icon(IconName::Bot, 13., theme::accent())))
        .when(!compact, |el| el.child(chrome::small_icon(IconName::Close, 12., theme::faint())))
}

/// A faixa acima da barra: as abas e o `+` no fim.
pub(super) fn tab_strip(tabs: Vec<Div>, plus_lit: bool, compact: bool) -> Div {
    let plus = div().flex_shrink_0().size(px(if compact { 20. } else { 24. })).mb(px(3.)).ml(px(2.)).rounded(px(6.))
        .flex().items_center().justify_center().when(plus_lit, |el| el.bg(theme::accent_dim()))
        .child(chrome::small_icon(IconName::Plus, 14., if plus_lit { theme::accent() } else { theme::muted() }));
    div().flex_shrink_0().flex().items_end().gap(px(2.)).px(px(if compact { 4. } else { 8. })).pt(px(6.))
        .border_b_1().border_color(theme::border()).bg(theme::inset())
        .children(tabs).child(plus)
}

/// A barra do navegador com voltar, avançar, recarregar e o endereço; `extra` entra depois do endereço.
pub(super) fn toolbar(url: &str, extra: Option<AnyElement>, cx: &App) -> Div {
    let address = div().flex_1().min_w_0().h(px(26.)).px(px(10.)).flex().items_center().rounded(px(6.)).border_1()
        .border_color(theme::border_strong()).text_size(px(12.)).text_color(theme::body_text())
        .child(div().truncate().child(url.to_owned()));
    let button = |b: Button| b.tab_stop(false);
    div().flex_shrink_0().flex().items_center().gap_1().px_2().py(px(6.)).border_b_1().border_color(theme::border())
        .child(button(chrome::icon_button("news-browser-back", IconName::ArrowLeft, tr("browser_back"), cx)))
        .child(button(chrome::icon_button("news-browser-forward", IconName::ArrowRight, tr("browser_forward"), cx).disabled(true)))
        .child(button(chrome::icon_button("news-browser-reload", IconName::RotateCw, tr("browser_reload"), cx)))
        .child(address).children(extra)
}

/// A página no lugar da imagem real: um cabeçalho na cor da aba e linhas de texto; `button` desenha um botão da
/// página, aceso quando clicado.
pub(super) fn page(hue: Hsla, button: Option<(String, bool)>, compact: bool) -> Div {
    let line = |w: f32| div().w(relative(w)).h(px(7.)).rounded(px(3.)).bg(theme::text().alpha(0.1));
    div().flex_1().min_h_0().p(px(if compact { 6. } else { 14. })).bg(theme::inset())
        .child(div().size_full().p(px(if compact { 8. } else { 14. })).rounded(px(6.)).bg(theme::raised()).flex().flex_col().gap(px(8.))
            .child(div().w(relative(0.4)).h(px(if compact { 8. } else { 12. })).rounded(px(3.)).bg(hue))
            .child(line(0.85)).when(!compact, |el| el.child(line(0.6)))
            .when_some(button, |el, (label, lit)| el.child(div().flex().child(div().mt(px(4.)).px(px(12.)).py(px(6.)).rounded(px(4.))
                .text_size(px(11.5)).text_color(theme::on_accent()).bg(if lit { theme::accent().alpha(0.7) } else { theme::accent() })
                .when(lit, |el| el.mt(px(5.))).child(label)))))
}

fn hue(i: usize) -> Hsla {
    [theme::accent(), theme::success(), theme::warning(), theme::danger()][i].alpha(0.8)
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a aba nova ativa e a marca do agente na escondida.
    let f = if cx.reduce_motion() { Frame { active: 3, count: 4, plus_lit: false, agent: true } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);
    let tabs = (0..f.count).map(|i| tab(sample_tab(i).0, i == f.active, f.agent && i == 0 && f.active != 0, compact)).collect();
    let stage = div().id("news-browser-tabs").relative().w(width).h(px(if compact { COMPACT_HEIGHT } else { HEIGHT }))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(theme::chrome()).flex().flex_col()
        .child(tab_strip(tabs, f.plus_lit, compact))
        .when(!compact, |el| el.child(toolbar(sample_tab(f.active).1, None, cx)))
        .child(page(hue(f.active), None, compact));
    // Miniatura só leitura: nada aqui dentro recebe o mouse.
    stage.child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_switches_tab_then_adds_one_at_the_end_and_marks_the_agent() {
        let start = Frame { active: 0, count: 3, plus_lit: false, agent: false };
        assert_eq!(frame(0.5), start);
        assert_eq!(frame(2.), Frame { active: 1, ..start });
        assert_eq!(frame(3.1), Frame { active: 1, plus_lit: true, ..start });
        assert_eq!(frame(3.5), Frame { active: 3, count: 4, ..start });
        assert_eq!(frame(6.), Frame { active: 3, count: 4, agent: true, ..start });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.4), 1.));
        assert!(close(until_next_step(3.1), 0.15));
        assert!(close(until_next_step(5.), 2.));
    }
}
