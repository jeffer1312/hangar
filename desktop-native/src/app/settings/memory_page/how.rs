//! A faixa "Como funciona": os 4 passos com o ponto que corre por eles, os links que rolam até o cartão do ajuste e o
//! lado que diz que não é preciso fazer nada, com o vídeo em cima. "Entendi, esconder" e o vídeo já visto valem para
//! este aparelho.
use super::*;
use super::super::page_kit::{Look, grid_columns, icon_tile, press, s2, s3, since_change, svg_icon};
use gpui_kit::base::Button as Press;

/// O vídeo do "Como funciona" (83 s).
const VIDEO_URL: &str = "https://youtu.be/tScNxM7tiRE";
const VIDEO_THUMBNAIL: &str = "https://i.ytimg.com/vi/tScNxM7tiRE/hqdefault.jpg";
const VIDEO_LENGTH: &str = "1:23";
const ICON_PLAY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M8 5.5v13l11-6.5z" fill="currentColor"/></svg>"#;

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
        let seen = appearance::get().memory_video_seen;
        if !seen && self.settings_ui.memory_page.video_thumb.is_none() { self.load_memory_video_thumb(cx); }
        let title = div().text_size(px(13.5)).font_weight(FontWeight::BOLD).text_color(theme::text()).child(tr("memory_page_how_side"));
        let text = div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("memory_page_how_side_text"));
        let hide = div().mt(px(4.)).flex().items_start().child(press("memory-page-how-hide", Look::Plain).px(px(11.)).py(px(5.)).rounded_full().text_size(px(12.5))
            .child(tr("memory_page_how_hide")).on_click(cx.listener(|this, _, _, cx| this.hide_memory_how(cx))));
        let side = div().px(px(20.)).py(px(18.)).min_w_0().bg(theme::accent().opacity(0.05))
            .map(|el| if row { el.border_l_1() } else { el.border_t_1() }).border_color(theme::settings_card_border());
        let side = if row || seen {
            let video = if seen { div().flex().child(self.memory_video_pill(window, cx)) } else { div().mb(px(6.)).child(self.memory_video_card(true, window, cx)) };
            side.flex().flex_col().justify_center().gap(px(8.)).child(video).child(title).child(text).child(hide)
        } else {
            // Na linha inteira, o vídeo vai à esquerda e o texto à direita; as três linhas do texto repartem a altura que
            // sobra do vídeo, como as linhas da grade do desenho.
            let fill = |mut el: Div| { el.style().flex_grow = Some(1.); el };
            side.flex().gap(px(20.)).child(self.memory_video_card(false, window, cx))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(fill(title)).child(fill(text)).child(fill(hide)))
        };
        let grow = |mut el: Div, by: f32| { el.style().flex_grow = Some(by); el.style().flex_basis = Some(relative(0.).into()); el };
        let band = if row {
            let mut band = div().flex();
            for step in steps { band = band.child(grow(step, 1.)); }
            band.child(grow(side.min_w(px(280.)), 1.))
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

impl Hangar {
    fn load_memory_video_thumb(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.memory_page.video_thumb = Some(None);
        let task = self.runtime.spawn(async move {
            let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(15)).build()
                .map_err(|e| e.to_string())?;
            let reply = client.get(VIDEO_THUMBNAIL).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
            reply.bytes().await.map(|bytes| bytes.to_vec()).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            // Sem a miniatura o cartão mostra o degradê; o motivo fica no log para quem investigar.
            let bytes = match task.await {
                Ok(Ok(bytes)) => Some(bytes),
                Ok(Err(e)) => { crate::log_line(&format!("[memoria] miniatura do video nao veio de {VIDEO_THUMBNAIL}: {e}")); None }
                Err(e) => { crate::log_line(&format!("[memoria] miniatura do video: {e}")); None }
            };
            let _ = this.update(cx, |this, cx| {
                this.settings_ui.memory_page.video_thumb = Some(bytes.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes))));
                cx.notify();
            });
        }).detach();
    }

    /// Abre o vídeo no navegador do sistema; na primeira vez, o cartão vira o botão compacto depois que o aperto termina.
    fn open_memory_video(&mut self, cx: &mut Context<Self>) {
        cx.open_url(VIDEO_URL);
        if appearance::get().memory_video_seen { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = this.update(cx, |this, cx| {
                this.apply_appearance(appearance::Appearance { memory_video_seen: true, ..appearance::get() }, true, cx);
            });
        }).detach();
    }

    /// Quanto o vídeo está encolhido pelo aperto (0 a 1); com movimento reduzido, nada.
    fn memory_video_squeeze(&self, key: &'static str, window: &mut Window, cx: &App) -> f32 {
        if cx.reduce_motion() { return 0.; }
        let pressed = self.settings_ui.memory_page.video_press;
        let t = since_change(key, pressed as u64, motion::MEMORY_VIDEO_PRESS, window, cx);
        if pressed { t } else { 1. - t }
    }

    /// O botão sem estilo do vídeo, com o ponteiro e o aperto guardados para as animações.
    fn memory_video_press(&self, id: &'static str, label: String, cx: &mut Context<Self>) -> Press {
        Press::new(id).relative().cursor_pointer().accessibility_label(label)
            .focus_visible(|s| s.border_2().border_color(theme::accent_focus()))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| { this.settings_ui.memory_page.video_hover = *hovered; cx.notify(); }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.video_press = true; cx.notify(); }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.video_press = false; cx.notify(); }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.video_press = false; cx.notify(); }))
            .on_click(cx.listener(|this, _, _, cx| this.open_memory_video(cx)))
    }

    /// O cartão grande: a miniatura 16:9 (sem ela, o degradê do destaque), o play no centro e a legenda embaixo. Em cima
    /// dos passos (`wide`) ocupa a largura da coluna; na linha inteira, de 220 a 320 px.
    fn memory_video_card(&self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Press {
        let page = &self.settings_ui.memory_page;
        let still = cx.reduce_motion();
        let hover = page.video_hover;
        let t = since_change("memory-page-video-hover", hover as u64, motion::MEMORY_VIDEO_PRESS, window, cx);
        let lit = if hover { t } else { 1. - t };
        // Sem transformação na GPUI: o quadro recua 2% de cada lado, que é o 0,96 do desenho.
        let inset = relative(0.02 * self.memory_video_squeeze("memory-page-video-press", window, cx));
        let play = 46. * if still { 1. } else { 1. + 0.06 * lit };
        let accent = theme::accent();
        let shade = gpui::black();
        let frame = div().absolute().left(inset).right(inset).top(inset).bottom(inset).rounded(px(12.)).overflow_hidden()
            .bg(linear_gradient(135., linear_color_stop(s3().blend(accent.opacity(0.35)), 0.), linear_color_stop(s2(), 1.)))
            .shadow(vec![
                BoxShadow { color: theme::border_strong(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
                BoxShadow { color: shade.opacity(0.6), offset: point(px(0.), px(8.)), blur_radius: px(20.), spread_radius: px(-10.), inset: false },
            ])
            .children(page.video_thumb.clone().flatten().map(|image| img(image).absolute().inset_0().size_full().rounded(px(12.)).object_fit(ObjectFit::Cover)))
            .child(div().absolute().inset_0().rounded(px(12.)).border_1().border_color(gpui::white().opacity(0.1)))
            .child(div().absolute().inset_0().flex().items_center().justify_center()
                .child(div().relative().size(px(play)).rounded_full().flex().items_center().justify_center().bg(shade.opacity(0.55))
                    .child(div().absolute().inset_0().rounded_full().bg(accent).opacity(lit))
                    .child(div().ml(px(2.)).child(svg_icon(ICON_PLAY, 20., gpui::white())))))
            .child(div().absolute().left_0().right_0().bottom_0().flex().justify_between().gap(px(8.)).pt(px(18.)).px(px(10.)).pb(px(8.))
                .text_size(px(12.)).line_height(px(15.)).font_weight(FontWeight::MEDIUM).text_color(gpui::white())
                .bg(linear_gradient(180., linear_color_stop(shade.opacity(0.), 0.), linear_color_stop(shade.opacity(0.72), 1.)))
                .child(div().min_w_0().truncate().child(tr("memory_page_video_caption")))
                .child(div().flex_shrink_0().child(tr("memory_page_video_where").replace("{length}", VIDEO_LENGTH))));
        let label = tr("memory_page_video_label").replace("{length}", VIDEO_LENGTH);
        self.memory_video_press("memory-page-video", label, cx)
            .map(|el| if wide { el.w_full() } else { el.w(px(320.)).min_w(px(220.)).self_start() })
            .aspect_ratio(16. / 9.).rounded(px(12.))
            .child(frame)
    }

    /// O botão compacto depois de visto: o play no círculo do destaque, "Ver vídeo" e a duração.
    fn memory_video_pill(&self, window: &mut Window, cx: &mut Context<Self>) -> Press {
        let inset = relative(0.02 * self.memory_video_squeeze("memory-page-video-pill-press", window, cx));
        let group = "memory-page-video-pill";
        let label = tr("memory_page_video_pill_label").replace("{length}", VIDEO_LENGTH);
        self.memory_video_press("memory-page-video-pill", label, cx).group(group)
            .gap(px(8.)).pl(px(6.)).pr(px(12.)).py(px(6.)).rounded_full().whitespace_nowrap()
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
            // Borda e não anel de sombra: o fundo é translúcido e a sombra apareceria através dele.
            .child(div().absolute().left(inset).right(inset).top(inset).bottom(inset).rounded_full().bg(s2())
                .border_1().border_color(theme::border_strong())
                .group_hover(group, |s| s.bg(s3())))
            .child(div().size(px(22.)).rounded_full().flex().items_center().justify_center().bg(theme::accent())
                .child(div().ml(px(1.)).child(svg_icon(ICON_PLAY, 11., theme::on_accent()))))
            .child(div().child(tr("memory_page_video_pill")))
            .child(div().text_color(theme::faint()).child(VIDEO_LENGTH))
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
