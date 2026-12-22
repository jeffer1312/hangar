//! Peças que as abas da página dividem: o cartão com cabeçalho, as linhas dele e os botões quietos.
use super::*;
use super::super::memory_dream as mem;
use super::super::page_kit::{Look, marked, press};

/// Até esta largura de janela, os cartões lado a lado passam a ficar um embaixo do outro.
const STACK_AT: f32 = 1100.;

pub(super) fn stacked(window: &Window) -> bool { f32::from(window.viewport_size().width) <= STACK_AT }

pub(super) fn line() -> Hsla { theme::settings_card_border() }

pub(super) fn panel() -> Div {
    div().w_full().min_w_0().flex().flex_col().rounded(px(12.)).overflow_hidden().border_1().border_color(line())
        .bg(theme::settings_card()).shadow(theme::card_shadow())
}

pub(super) fn panel_head(title: String, sub: Option<String>, right: Option<AnyElement>) -> Div {
    div().flex().items_center().gap(px(10.)).px(px(16.)).pt(px(12.)).pb(px(10.))
        .child(div().flex_1().min_w_0().flex().flex_wrap().items_baseline().gap_x(px(10.))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .children(sub.map(|s| div().min_w_0().text_size(px(12.5)).text_color(theme::faint()).whitespace_normal().child(s))))
        .children(right)
}

/// Uma linha do cartão, com o traço em cima.
pub(super) fn ruled(row: impl Styled + IntoElement) -> impl IntoElement { row.border_t_1().border_color(line()) }

/// Um ajuste do cartão: título, a frase embaixo e o controle à direita.
pub(super) fn field_row(title: String, desc: Option<String>, right: impl IntoElement) -> Div {
    div().flex().items_center().gap(px(16.)).px(px(16.)).py(px(11.)).min_h(px(52.))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
            .children(desc.map(|d| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(d))))
        .child(right)
}

/// O botão sem fundo das linhas ("O que mudou", "Dispensar").
pub(super) fn quiet(id: impl Into<ElementId>, label: String) -> gpui_kit::base::Button {
    press(id, Look::Ghost).px(px(7.)).py(px(4.)).text_size(px(12.5)).child(label)
}

/// O texto com os trechos entre asteriscos duplos em destaque.
pub(super) fn rich(text: &str) -> StyledText {
    let strong = HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let (plain, ranges) = marked(text, "**");
    StyledText::new(plain).with_highlights(ranges.into_iter().map(move |r| (r, strong)))
}

/// Troca a dica de um campo só quando ela mudou: trocar a cada desenho faria o campo se redesenhar sem parar.
pub(super) fn set_hint(input: &Entity<InputState>, last: &mut String, text: String, window: &mut Window, cx: &mut App) {
    if *last == text { return; }
    last.clone_from(&text);
    input.update(cx, |input, cx| input.set_placeholder(text, window, cx));
}

/// "a, b e mais 2", com até `max` dos nomes conhecidos; `total` conta também os que não se sabe, e até três nomes saem todos.
pub(super) fn names_line(names: &[impl AsRef<str>], total: usize, max: usize) -> String {
    let shown = names.len().min(if names.len() == total && total <= 3 { 3 } else { max });
    let names: Vec<&str> = names[..shown].iter().map(AsRef::as_ref).collect();
    match (shown, total.saturating_sub(shown)) {
        (0, _) => String::new(),
        (_, 0) => crate::app::assistant::and_list(&names),
        (_, rest) => tr("memory_page_round_and_more").replace("{nomes}", &names.join(", ")).replace("{n}", &rest.to_string()),
    }
}

/// Um aviso de falha com o "Tentar de novo".
pub(super) fn failed(text: String, retry: gpui_kit::base::Button) -> Div {
    div().flex().flex_col().items_start().gap(px(8.))
        .child(div().text_size(px(13.)).text_color(theme::danger_text()).whitespace_normal().child(text))
        .child(retry.child(tr("retry")))
}

/// O Sonho com a configuração da máquina que sonha, e o estado dela se já veio; sem a configuração, o que a aba mostra no lugar:
/// carregando, ou qual máquina não respondeu.
pub(super) fn dream_ready(dream: Option<&Entity<DreamPage>>, cx: &App) -> Result<(Entity<DreamPage>, mem::Config, Option<mem::Status>), AnyElement> {
    let Some(dream) = dream else { return Err(div().into_any_element()) };
    let d = dream.read(cx);
    if let Some(config) = d.config() { return Ok((dream.clone(), config.clone(), d.status.clone())); }
    let body = match d.failure() {
        Some(text) => {
            let again = dream.clone();
            failed(text, press("memory-dream-retry", Look::Plain).disabled(d.loading())
                .on_click(move |_, window, cx| again.update(cx, |d, cx| d.load(window, cx))))
        }
        None => div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")),
    };
    Err(panel().p(px(20.)).child(body).into_any_element())
}

/// A máquina que sonha caiu depois de lida: o que está na tela é antigo, e isto diz de quem e por quê.
pub(super) fn dream_outdated(dream: &Entity<DreamPage>, cx: &App) -> Option<Div> {
    let d = dream.read(cx);
    let text = d.outdated()?;
    let again = dream.clone();
    Some(panel().p(px(20.)).child(failed(text, press("memory-dream-outdated-retry", Look::Plain).disabled(d.loading())
        .on_click(move |_, window, cx| again.update(cx, |d, cx| d.load(window, cx))))))
}

/// No lugar do que depende do estado do Sonho (projetos, noites, gasto), enquanto ele não vem: carregando, ou por que falhou.
pub(super) fn status_missing(dream: &Entity<DreamPage>, cx: &App) -> Div {
    let body = match &dream.read(cx).status_error {
        Some(error) => {
            let again = dream.clone();
            failed(tr_shared("dream_status_failed", &[("error", error)]), press("memory-dream-status-retry", Look::Plain)
                .on_click(move |_, window, cx| again.update(cx, |d, cx| d.load(window, cx))))
        }
        None => div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")),
    };
    panel().p(px(20.)).child(body)
}

#[cfg(test)]
mod tests {
    use super::names_line;

    #[test]
    fn the_line_names_the_first_projects_and_counts_the_others() {
        crate::i18n::english_in_this_thread(false);
        let line = |list: &[&str], total: usize, max: usize| names_line(list, total, max);
        assert_eq!(line(&["web", "app", "ia"], 3, 2), "web, app e ia");
        assert_eq!(line(&["web", "app", "ia", "pss"], 4, 2), "web, app e mais 2");
        assert_eq!(line(&["web"], 5, 2), "web e mais 4");
        assert_eq!(line(&[], 5, 2), "");
        assert_eq!(line(&["web"], 1, 3), "web");
        assert_eq!(line(&["web", "app", "ia", "pss"], 4, 3), "web, app, ia e mais 1");
    }
}
