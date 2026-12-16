//! A faixa "Como funciona": os 4 passos com o ponto que corre por eles, os links que rolam até o cartão do ajuste e o
//! lado que diz que não é preciso fazer nada. "Entendi, esconder" vale para este aparelho.
use super::*;
use super::super::page_kit::{Look, grid_columns, icon_tile, press, svg_icon};

const ICON_CHAT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a8 8 0 0 1-11.6 7.1L4 20l1-4.6A8 8 0 1 1 21 12z"/></svg>"#;
const ICON_PEN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>"#;
const ICON_MOON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>"#;
const ICON_SEARCH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>"#;
/// A seta entre um passo e o próximo: o canto de um quadrado de 14 px girado, a 60%.
const ICON_NEXT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="0.9"><path d="M7 1.06L12.94 7L7 12.94"/></svg>"#;

/// Os passos: ícone, título, explicação e o link até o cartão do ajuste.
const STEPS: [(&[u8], &str, &str, Option<(&str, &str)>); 4] = [
    (ICON_CHAT, "memory_page_step1_title", "memory_page_step1_text", None),
    (ICON_PEN, "memory_page_step2_title", "memory_page_step2_text", Some(("memory_page_step2_link", TARGET_SUMMARY))),
    (ICON_MOON, "memory_page_step3_title", "memory_page_step3_text", Some(("memory_page_step3_link", TARGET_DREAM))),
    (ICON_SEARCH, "memory_page_step4_title", "memory_page_step4_text", Some(("memory_page_step4_link", TARGET_SEARCH))),
];

impl Hangar {
    /// "Como funciona" no topo: a faixa escondida volta, e a página rola até ela.
    pub(super) fn show_memory_how(&mut self, cx: &mut Context<Self>) {
        if appearance::get().memory_how_hidden {
            self.apply_appearance(appearance::Appearance { memory_how_hidden: false, ..appearance::get() }, true, cx);
            self.settings_ui.memory_page.how_motion = Some((true, Instant::now()));
            // Escondida, ela não tem posição medida; volta logo abaixo do topo da página.
            let from = f32::from(self.settings_ui.scroll.offset().y);
            self.settings_ui.memory_page.scrolling = (from != 0.).then(|| (from, 0., Instant::now()));
        } else {
            self.memory_jump(TARGET_HOW, false, false, cx);
        }
        cx.notify();
    }

    fn hide_memory_how(&mut self, cx: &mut Context<Self>) {
        self.apply_appearance(appearance::Appearance { memory_how_hidden: true, ..appearance::get() }, true, cx);
        self.settings_ui.memory_page.how_motion = Some((false, Instant::now()));
        cx.notify();
    }

    /// A faixa, ou nada quando escondida (depois de sair).
    pub(super) fn render_memory_how(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let hidden = appearance::get().memory_how_hidden;
        let motion_state = self.settings_ui.memory_page.how_motion;
        let (spec, showing) = match motion_state {
            Some((true, _)) => (motion::MEMORY_HOW_SHOW, true),
            _ => (motion::MEMORY_HOW_HIDE, false),
        };
        let t = motion_state.filter(|(show, _)| *show != hidden).map(|(_, at)| spec.ease(spec.raw(at)));
        if t.is_some_and(|t| t < 1.) { motion::request_frame(window, cx); }
        // Entrando, vai de 0 a 1; saindo, de 1 a 0; parada, inteira ou nenhuma.
        let shown = match t {
            Some(t) if showing => t,
            Some(t) => 1. - t,
            None if hidden => return None,
            None => 1.,
        };
        if hidden && shown <= 0. { return None; }
        let width = f32::from(window.viewport_size().width);
        let columns = grid_columns(width);
        let row = columns == 3;
        let steps: Vec<Div> = STEPS.into_iter().enumerate().map(|(n, (icon, title, text, link))| {
            let jump = link.map(|(label, target)| div().mt(px(6.)).child(div().id(SharedString::from(format!("memory-page-step-link-{n}")))
                .text_size(px(12.)).text_color(theme::accent_text()).cursor_pointer().hover(|s| s.underline())
                .child(tr(label))
                .on_click(cx.listener(move |this, _, _, cx| this.memory_jump(target, true, true, cx)))));
            div().relative().flex().gap(px(12.)).p(px(18.)).min_w_0()
                .when(row && n > 0, |el| el.child(div().absolute().left(px(-7.)).top(px(30.)).size(px(14.)).child(svg_icon(ICON_NEXT, 14., theme::border_strong()))))
                .child(icon_tile(icon, 34., 10., 17.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().flex().items_center().gap(px(7.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child((n + 1).to_string()))
                        .child(tr(title)))
                    .child(div().mt(px(3.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr(text)))
                    .children(jump))
        }).collect();
        let side = div().flex().flex_col().justify_center().gap(px(8.)).px(px(20.)).py(px(18.)).min_w_0().bg(theme::accent().opacity(0.05))
            .map(|el| if row { el.border_l_1() } else { el.border_t_1() }).border_color(theme::settings_card_border())
            .child(div().text_size(px(13.5)).font_weight(FontWeight::BOLD).text_color(theme::text()).child(tr("memory_page_how_side")))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("memory_page_how_side_text")))
            .child(div().mt(px(4.)).flex().child(press("memory-page-how-hide", Look::Plain).px(px(11.)).py(px(5.)).rounded_full().text_size(px(12.5))
                .child(tr("memory_page_how_hide")).on_click(cx.listener(|this, _, _, cx| this.hide_memory_how(cx)))));
        let grow = |mut el: Div, by: f32| { el.style().flex_grow = Some(by); el.style().flex_basis = Some(relative(0.).into()); el };
        let band = if row {
            let mut band = div().flex();
            for step in steps { band = band.child(grow(step, 1.)); }
            band.child(grow(side.min_w(px(240.)), 0.9))
        } else {
            div().flex().flex_col().child(div().grid().grid_cols(columns).children(steps)).child(side)
        };
        let still = cx.reduce_motion();
        Some(self.memory_target(TARGET_HOW, div().w_full(), window, cx)
            .opacity(shown).when(!still, |el| el.top(px(-4. * (1. - shown))))
            .child(div().relative().w_full().rounded(px(16.)).overflow_hidden().border_1().border_color(theme::settings_card_border())
                .bg(theme::settings_card()).shadow(theme::card_shadow())
                .child(band)
                .when(row && !still, |el| el.child(FlowDot))))
    }
}

/// O ponto que corre pela borda de cima da faixa, de passo em passo.
#[derive(IntoElement)]
struct FlowDot;

struct FlowView;

impl Render for FlowView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = motion::MEMORY_FLOW_DOT;
        let phase = if chrome::motion_allowed(cx) { chrome::pulse_phase(spec.total()) } else { 0. };
        let (left, alpha) = flow_dot(phase, |x| spec.ease(x));
        let glow = theme::accent_text();
        div().size_full().relative()
            .child(div().absolute().top(px(-2.)).left(relative(left)).size(px(6.)).rounded_full().bg(glow).opacity(alpha)
                .shadow(vec![BoxShadow { color: glow, offset: point(px(0.), px(0.)), blur_radius: px(10.), spread_radius: px(0.), inset: false }]))
    }
}

impl RenderOnce for FlowDot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let view = chrome::keyed_view("memory-page-flow-dot".into(), window, cx, |cx| { chrome::pulse(Duration::ZERO, |_: &FlowView| true, cx); FlowView });
        view.cached(StyleRefinement::default().absolute().top_0().left_0().w_full().h(px(6.)))
    }
}

/// Onde está o ponto (fração da largura) e quanto aparece, no ponto `phase` da passada, como os quadros-chave do
/// desenho: anda de 5% a 72% até 70% do tempo e a 74% até 80%; acende até 8%, apaga de 70% a 80%. `ease` é a curva de
/// cada trecho.
fn flow_dot(phase: f32, ease: impl Fn(f32) -> f32) -> (f32, f32) {
    let segment = |from: f32, to: f32| ease(((phase - from) / (to - from)).clamp(0., 1.));
    let left = if phase < 0.7 { 0.05 + 0.67 * segment(0., 0.7) } else { 0.72 + 0.02 * segment(0.7, 0.8) };
    let alpha = if phase < 0.08 { 0.8 * segment(0., 0.08) } else if phase < 0.7 { 0.8 } else { 0.8 * (1. - segment(0.7, 0.8)) };
    (left, alpha)
}

#[cfg(test)]
mod tests {
    use super::flow_dot;

    #[test]
    fn the_dot_follows_the_keyframes_of_the_mock() {
        let linear = |x: f32| x;
        let close = |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4;
        assert!(close(flow_dot(0., linear), (0.05, 0.)));
        assert!(close(flow_dot(0.08, linear), (0.05 + 0.67 * 0.08 / 0.7, 0.8)));
        assert!(close(flow_dot(0.7, linear), (0.72, 0.8)));
        assert!(close(flow_dot(0.9, linear), (0.74, 0.)));
    }
}
