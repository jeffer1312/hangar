//! `central-caixa-de-conversa`: a caixa de conversa da Central em duas faixas, com o logo do túnel antes do texto e
//! os pontinhos da borda acendendo a partir dele conforme a frase é digitada.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::ActiveTheme, *};
use crate::{
    app::{self, central_parts::{ComposerGlow, GlowLook, TunnelLogo, TunnelLook}, chrome},
    i18n::{tr, tr_shared},
    theme,
};

const CYCLE: f32 = 6.;
/// As palavras entram uma a uma entre estes dois instantes.
const TYPE_FROM: f32 = 0.6;
const TYPE_TO: f32 = 4.;
/// O campo esvazia e a luz da borda recua até o ciclo recomeçar.
const CLEAR: f32 = 5.4;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a faixa de cima, numa linha.
const COMPACT_BELOW: f32 = 260.;
/// No cartão deitado o campo mostra só o fim da frase, como quem acompanha o cursor.
const COMPACT_TAIL: usize = 26;

/// Quantas das `words` palavras estão no campo no instante `t` do ciclo.
fn typed(t: f32, words: usize) -> usize {
    if words == 0 || !(TYPE_FROM..CLEAR).contains(&t) { return 0; }
    let step = (TYPE_TO - TYPE_FROM) / words as f32;
    (((t - TYPE_FROM) / step).floor() as usize + 1).min(words)
}

/// Segundos até a próxima palavra, o esvaziar ou o recomeço: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32, words: usize) -> f32 {
    let step = (TYPE_TO - TYPE_FROM) / words.max(1) as f32;
    (0..words).map(|k| TYPE_FROM + k as f32 * step).chain([CLEAR, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn tail(text: &str) -> String {
    let count = text.chars().count();
    if count <= COMPACT_TAIL { return text.to_owned(); }
    format!("…{}", text.chars().skip(count - (COMPACT_TAIL - 1)).collect::<String>())
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let reduced = cx.reduce_motion();
    let sample = tr("news_central_composer_sample");
    let words: Vec<&str> = sample.split_whitespace().collect();
    // Movimento reduzido: quadro parado com a frase inteira e a borda acesa até onde ela chega.
    let shown = if reduced { words.len() } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t, words.len()), window, cx);
        typed(t, words.len())
    };
    let text = words[..shown].join(" ");
    let compact = width < px(COMPACT_BELOW);
    let folder = tr_shared("news_tags_sample_session", &[]);

    // As mesmas peças do compositor da Central: o logo em miniatura e a borda que acende pelo tamanho do texto.
    let tunnel = TunnelLook { color: theme::accent(), own_colors: true, speed: 0.75, pulse: 0.06, paused: reduced };
    let logo = |size: f32| div().flex_shrink_0().size(px(size)).mt(px(-1.))
        .child(TunnelLogo::new("news-central-composer-logo", size, size, tunnel));
    let glow = ComposerGlow::new("news-central-composer-glow", GlowLook {
        base: theme::accent(), warm: theme::warning(), chars: text.chars().take(121).count(), focused: true, paused: reduced,
    });

    let size = if compact { 11. } else { 13.5 };
    let caret = div().flex_shrink_0().w(px(1.5)).h(px(size + 2.5)).bg(cx.theme().caret);
    // Cursor antes do texto de exemplo e depois do digitado, como no campo de verdade.
    let field = if text.is_empty() {
        div().flex().items_center().gap(px(1.)).text_size(px(size)).child(caret)
            .child(div().min_w_0().truncate().text_color(cx.theme().muted_foreground)
                .child(tr("composer_in_folder").replace("{agent}", "Claude").replace("{folder}", &folder)))
    } else if compact {
        div().flex().items_center().gap(px(1.)).text_size(px(size))
            .child(div().min_w_0().truncate().text_color(theme::text()).child(tail(&text))).child(caret)
    } else {
        div().flex().items_end().gap(px(1.)).text_size(px(size))
            .child(div().min_w_0().text_color(theme::text()).child(text.clone())).child(caret)
    };

    if compact {
        let card = app::composer_card(true).h_full().justify_center().p(px(6.)).pl(px(10.))
            .child(div().flex().items_center().gap(px(8.)).child(logo(22.)).child(div().flex_1().min_w_0().child(field)));
        return div().id("news-central-composer").w(width).h(px(74.)).p(px(12.)).rounded(px(8.)).border_1()
            .border_color(theme::border().alpha(0.07)).bg(theme::inset())
            .child(div().relative().h_full().child(card).child(glow)).into_any_element();
    }

    // Faixa de cima: logo, texto, ações e o Enviar.
    let [commands, attach, recent] = app::composer_icons(cx);
    let actions = div().flex_shrink_0().flex().items_center().gap(px(2.))
        .children([commands, attach, recent, app::composer_mic(tr("dictation_start"), cx)].map(|button| button.w(px(26.)).h(px(26.)).tab_stop(false)));
    let send = app::send_button("send", !text.is_empty(), tr("send"), cx).tab_stop(false);
    let top = div().flex().items_center().gap(px(10.))
        .child(logo(26.)).child(div().flex_1().min_w_0().child(field)).child(actions).child(send);

    // Faixa de baixo: a pasta em destaque e a linha discreta de máquina, conta e terminal; o modelo à direita.
    let folder_pill = div().flex_shrink_0().h(px(26.)).px(px(6.)).rounded(px(6.)).flex().items_center().gap(px(5.))
        .text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
        .child(chrome::small_icon(IconName::Folder, 14., theme::muted()))
        .child(div().max_w(px(220.)).truncate().child(folder))
        .child(chrome::small_icon(IconName::ChevronDown, 12., theme::faint()));
    let quiet = |icon: IconName, text: String| div().flex_shrink_0().h(px(24.)).px(px(6.)).rounded(px(6.)).flex().items_center().gap(px(5.))
        .text_size(px(12.)).text_color(theme::faint())
        .child(chrome::small_icon(icon, 12., theme::faint()))
        .child(div().max_w(px(320.)).truncate().child(text))
        .child(chrome::small_icon(IconName::ChevronDown, 12., theme::faint()));
    let dot = || div().text_size(px(11.)).text_color(theme::faint()).opacity(0.6).child("·");
    let choices = div().min_w_0().flex().flex_wrap().items_center().gap(px(2.))
        .child(folder_pill)
        .child(div().w(px(1.)).h(px(14.)).mx(px(4.)).bg(theme::border()))
        .child(div().flex().items_center().gap(px(2.))
            .child(quiet(app::machine_icon("cloud"), tr_shared("news_tags_sample_machine", &[])))
            .child(dot())
            .child(quiet(app::account_icon("id-card").unwrap_or(IconName::CircleUser), tr_shared("news_tags_sample_account_work", &[])))
            .child(dot())
            .child(app::quiet_button("news-central-composer-mode", IconName::SquareTerminal, tr("create_mode_tmux"), true, cx).tab_stop(false)));
    let bottom = div().flex().flex_wrap().items_center().gap(px(6.)).gap_y(px(4.)).pt(px(6.)).border_t_1().border_color(theme::border())
        .child(choices)
        .child(div().flex_1())
        .child(app::model_pill("news-central-composer-model", "claude", "Opus 5.5".into(), None, None, cx).tab_stop(false));

    let card = app::composer_card(true).w_full().gap(px(6.)).pt(px(8.)).pb(px(6.)).child(top).child(bottom);
    div().id("news-central-composer").w_full().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(div().relative().child(card).child(glow)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn words_arrive_one_by_one_and_the_field_clears() {
        assert_eq!(typed(0.3, 20), 0);
        assert_eq!(typed(TYPE_FROM, 20), 1);
        assert_eq!(typed(TYPE_TO - 0.01, 20), 20);
        assert_eq!(typed(5., 20), 20);
        assert_eq!(typed(CLEAR, 20), 0);
    }

    #[test]
    fn repaint_waits_for_the_next_word() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2, 20), TYPE_FROM - 0.2));
        assert!(close(until_next_step(4.5, 20), CLEAR - 4.5));
        assert!(close(until_next_step(5.5, 20), CYCLE - 5.5));
    }
}
