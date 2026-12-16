//! Peças das páginas de Configurações desenhadas pelo dono (Assistente e Memória): o topo com o brilho do destaque e a
//! marca viva, os números que contam com o minigráfico de 7 barras, o cartão com ícone no cabeçalho, o interruptor que
//! estica e acende, o "Salvo", segurar para apagar e o aviso no pé da janela. A página guarda o estado; aqui só o desenho.
use super::*;
use gpui_kit::base::{Button as Press, Switch as SwitchBase};

/// Quanto tempo o "Salvo" fica à vista.
pub(in crate::app) const SAVED_FOR: Duration = Duration::from_millis(1600);
/// Quanto tempo o aviso fica parado no pé da janela antes de sair.
pub(in crate::app) const TOAST_FOR: Duration = Duration::from_millis(1400);

pub(in crate::app) const ICON_CHECK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 6.5l2.2 2.2L9.5 3.5"/></svg>"#;

pub(in crate::app) fn s2() -> Hsla { theme::hover() }
pub(in crate::app) fn s3() -> Hsla { theme::border() }

pub(in crate::app) fn svg_icon(data: &'static [u8], size: f32, color: Hsla) -> Icon { Icon::default().data(data).size(px(size)).text_color(color) }

/// "3,40" em português, "3.40" em inglês.
pub(in crate::app) fn money(value: f64) -> String {
    let text = format!("{value:.2}");
    if crate::i18n::english() { text } else { text.replace('.', ",") }
}

/// "1.240" em português, "1,240" em inglês.
pub(in crate::app) fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let sep = if crate::i18n::english() { "," } else { "." };
    let mut out = String::new();
    for (n, c) in digits.chars().enumerate() {
        if n > 0 && (digits.len() - n) % 3 == 0 { out.push_str(sep); }
        out.push(c);
    }
    out
}

/// Progresso (0 a 1, com curva) desde a última troca de `value` no elemento `key`; sem troca desde o primeiro desenho, 1.
pub(in crate::app) fn since_change(key: impl Into<ElementId>, value: u64, spec: motion::Spec, window: &mut Window, cx: &App) -> f32 {
    if cx.reduce_motion() { return 1.; }
    let at = window.with_global_id(key.into(), |id, window| window.with_element_state(id, |state: Option<(u64, Option<Instant>)>, _| {
        let (before, at) = state.unwrap_or((value, None));
        let at = if before == value { at } else { Some(Instant::now()) };
        (at, (value, at))
    }));
    match at {
        Some(at) if at.elapsed() < spec.total() => { motion::request_frame(window, cx); spec.ease(spec.raw(at)) }
        _ => 1.,
    }
}

/// O estado do indicador de gravação.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::app) enum Save { #[default] Idle, Saving, Saved(Instant), Failed }

impl Save {
    pub(in crate::app) fn code(self) -> u64 {
        match self { Save::Idle => 0, Save::Saving => 1, Save::Saved(at) if at.elapsed() < SAVED_FOR => 2, Save::Saved(_) => 0, Save::Failed => 3 }
    }
}

/// A linha "Salvando…" / "✓ Salvo" / "Não salvou" embaixo do campo; `labels` na ordem parado, salvando, salvo e falhou.
pub(in crate::app) fn save_indicator(key: &str, save: Save, labels: [String; 4], window: &mut Window, cx: &App) -> Div {
    let swap = since_change(SharedString::from(key.to_owned()), save.code(), motion::PAGE_TOGGLE, window, cx);
    let [idle, saving, saved, failed] = labels;
    let (slot, label, color) = match save.code() {
        1 => (Some(chrome::Spinner::new(SharedString::from(format!("{key}-spin")), IconName::LoaderCircle, px(12.), theme::muted()).into_any_element()), saving, theme::faint()),
        2 => (Some(svg_icon(ICON_CHECK, 12., theme::success()).into_any_element()), saved, theme::faint()),
        3 => (None, failed, theme::danger_text()),
        _ => (None, idle, theme::faint()),
    };
    div().mt(px(6.)).flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(color)
        .child(div().size(px(12.)).flex_shrink_0().opacity(swap).children(slot)).child(label)
}

/// Um botão do desenho: o comum, o quieto (sem fundo) ou o principal.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum Look { Plain, Ghost, Primary }

pub(in crate::app) fn press(id: impl Into<ElementId>, look: Look) -> Press {
    let (bg, fg, line, hover) = match look {
        Look::Plain => (s2(), theme::text(), theme::border_strong(), s3()),
        Look::Ghost => (transparent_black(), theme::muted(), transparent_black(), s2()),
        Look::Primary => (theme::accent(), theme::on_accent(), theme::accent(), theme::accent_text()),
    };
    Press::new(id).flex().items_center().justify_center().gap(px(6.)).px(px(13.)).py(px(7.)).rounded(px(8.)).border_1().border_color(line)
        .bg(bg).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(fg).whitespace_nowrap().cursor_pointer()
        .hover(move |s| if look == Look::Ghost { s.bg(hover).text_color(theme::text()) } else { s.bg(hover) })
        .active(|s| s.opacity(0.85))
        .focus_visible(|s| s.border_color(theme::accent_focus()))
}

/// O interruptor do desenho: 42 × 24, o botão estica enquanto apertado e o ligado acende.
pub(in crate::app) fn toggle(id: SharedString, on: bool, disabled: bool, label: String, window: &mut Window, cx: &App,
    change: impl Fn(bool, &mut Window, &mut App) + 'static) -> AnyElement {
    toggle_scaled(id, on, disabled, label, 1., window, cx, change)
}

/// O mesmo interruptor em outra escala (o dos projetos do Sonho é 0,8 do normal).
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn toggle_scaled(id: SharedString, on: bool, disabled: bool, label: String, scale: f32, window: &mut Window, cx: &App,
    change: impl Fn(bool, &mut Window, &mut App) + 'static) -> AnyElement {
    let s = |v: f32| px(v * scale);
    let t = since_change(SharedString::from(format!("{id}-motion")), on as u64, motion::PAGE_TOGGLE, window, cx);
    let lit = if on { t } else { 1. - t };
    let group = SharedString::from(format!("{id}-group"));
    let accent = theme::accent();
    let glow = vec![
        BoxShadow { color: accent.opacity(0.18 * lit), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false },
        BoxShadow { color: accent.opacity(0.55 * lit), offset: point(px(0.), px(0.)), blur_radius: px(14.), spread_radius: px(-2.), inset: false },
    ];
    SwitchBase::new(id).checked(on).disabled(disabled).accessibility_label(label)
        .on_change(move |next, _, window, cx| change(next, window, cx))
        .group(group.clone())
        .relative().w(s(42.)).h(s(24.)).flex_shrink_0().rounded_full().bg(theme::border_strong())
        .when(lit > 0., |el| el.shadow(glow))
        .when(disabled, |el| el.opacity(0.5)).when(!disabled, |el| el.cursor_pointer())
        .focus_visible(|st| st.border_2().border_color(theme::accent_focus()))
        .child(div().absolute().inset_0().rounded_full().bg(accent).opacity(lit))
        .child(div().id("knob").absolute().top(s(3.)).left(s(3. + 18. * lit)).w(s(18.)).h(s(18.)).rounded_full().bg(theme::on_press())
            .group_active(group, move |st| if on { st.w(s(23.)).left(s(16.)) } else { st.w(s(23.)) }))
        .into_any_element()
}

/// O quadradinho de destaque com o ícone, no cabeçalho do cartão e nos passos.
pub(in crate::app) fn icon_tile(icon: &'static [u8], side: f32, radius: f32, icon_size: f32) -> Div {
    div().size(px(side)).flex_shrink_0().rounded(px(radius)).flex().items_center().justify_center()
        .bg(theme::accent().opacity(0.12)).border_1().border_color(theme::accent().opacity(0.22))
        .child(svg_icon(icon, icon_size, theme::accent_text()))
}

/// Cartão do desenho: ícone no quadradinho de destaque, título, a linha que explica e o corpo.
pub(in crate::app) fn card(icon: &'static [u8], title: String, subtitle: Option<String>, right: Option<AnyElement>, body: impl IntoElement) -> Div {
    div().w_full().flex().flex_col().rounded(px(16.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card())
        .shadow(theme::card_shadow())
        .hover(|s| s.border_color(theme::border_strong()))
        .child(div().flex().items_center().gap(px(14.)).px(px(22.)).pt(px(20.))
            .child(icon_tile(icon, 30., 9., 16.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .children(subtitle.map(|s| div().mt(px(3.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(s))))
            .children(right))
        .child(div().px(px(22.)).pt(px(16.)).pb(px(22.)).child(body))
}

/// O anel que sai da marca ligada, numa view própria que bate no relógio comum.
#[derive(IntoElement)]
pub(in crate::app) struct RingPing { key: &'static str }

impl RingPing {
    pub(in crate::app) fn new(key: &'static str) -> Self { Self { key } }
}

struct RingView;

impl Render for RingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = if chrome::motion_allowed(cx) { chrome::pulse_phase(motion::PAGE_RING_PING) } else { 1. };
        // Escala de 0,92 a 1,12 em 80% do ciclo, apagando; a GPUI não escala div: o quadro cresce em volta do centro.
        let p = (phase / 0.8).min(1.);
        let eased = motion::PAGE_REVEAL.ease(p);
        let scale = 0.92 + 0.2 * eased;
        let side = 72. * scale;
        let inset = (60. - side) / 2.;
        div().absolute().left(px(inset)).top(px(inset)).size(px(side)).rounded(px(22. * scale)).border(px(1.5))
            .border_color(theme::accent().opacity(0.45 * 0.7 * (1. - eased)))
    }
}

impl RenderOnce for RingPing {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let view = chrome::keyed_view(self.key.into(), window, cx, |cx| { chrome::pulse(Duration::ZERO, |_: &RingView| true, cx); RingView });
        view.cached(StyleRefinement::default().absolute().top_0().left_0().size(px(60.)))
    }
}

/// O quadrado de 60 px da marca no topo: tom do destaque, contorno e sombra dele; ligada, o anel sai dela; desligada, a
/// marca esmaece.
pub(in crate::app) fn head_mark(ring_key: &'static str, on: bool, mark: impl IntoElement, cx: &App) -> Div {
    let accent = theme::accent();
    div().relative().size(px(60.)).flex_shrink_0().rounded(px(18.)).flex().items_center().justify_center()
        .bg(accent.opacity(0.12)).border_1().border_color(accent.opacity(0.3))
        .shadow(vec![BoxShadow { color: accent.opacity(0.45), offset: point(px(0.), px(6.)), blur_radius: px(20.), spread_radius: px(-6.), inset: false }])
        .when(on && !cx.reduce_motion(), |el| el.child(RingPing::new(ring_key)))
        .child(div().when(!on, |el| el.opacity(0.35)).child(mark))
}

/// O "● Ligada" do topo: o ponto com halo e o estado, em verde ligado e apagado desligado.
pub(in crate::app) fn live_status(on: bool, text: String) -> Div {
    let color = if on { theme::success() } else { theme::faint() };
    div().flex().items_center().gap(px(6.)).font_weight(FontWeight::MEDIUM).text_color(color)
        .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color)
            .shadow(vec![BoxShadow { color: color.opacity(0.25), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false }]))
        .child(text)
}

/// A linha de estado do topo, as partes separadas por "·".
pub(in crate::app) fn head_meta(parts: Vec<AnyElement>) -> Div {
    let count = parts.len();
    div().mt(px(4.)).flex().flex_wrap().items_center().gap(px(8.)).text_size(px(13.)).text_color(theme::muted())
        .children(parts.into_iter().enumerate().flat_map(move |(n, part)| {
            let dot = (n + 1 < count).then(|| div().child("·").into_any_element());
            std::iter::once(part).chain(dot)
        }))
}

/// O topo da página: o brilho do destaque no canto, a marca, o título com as linhas embaixo e as ações à direita (embaixo
/// do texto, quando falta largura).
pub(in crate::app) fn page_head(mark: Div, title: String, lines: Vec<AnyElement>, actions: Vec<AnyElement>) -> Div {
    let accent = theme::accent();
    let glow = div().absolute().right(px(-40.)).bottom(px(-60.)).size(px(1.)).rounded_full()
        .shadow(vec![BoxShadow { color: accent.opacity(0.10), offset: point(px(0.), px(0.)), blur_radius: px(140.), spread_radius: px(90.), inset: false }]);
    div().relative().overflow_hidden().flex().flex_wrap().items_center().gap(px(16.)).px(px(26.)).py(px(24.)).rounded(px(20.))
        .border_1().border_color(theme::settings_card_border())
        .bg(linear_gradient(180., linear_color_stop(s2(), 0.), linear_color_stop(theme::settings_card(), 1.)))
        .child(div().absolute().inset_0().rounded(px(20.)).bg(linear_gradient(135., linear_color_stop(accent.opacity(0.16), 0.), linear_color_stop(transparent_black(), 0.55))))
        .child(glow)
        .child(mark)
        .child(div().relative().flex_1().min_w(px(240.)).flex().flex_col()
            .child(div().text_size(px(28.)).line_height(relative(1.15)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .children(lines))
        .child(div().relative().ml_auto().flex().items_center().gap(px(8.)).children(actions))
}

/// Quanto o número já contou (0 a 1) desde que `key` apareceu; com movimento reduzido, 1.
pub(in crate::app) fn count_progress(key: SharedString, window: &mut Window, cx: &App) -> f32 {
    motion::enter(key, motion::PAGE_COUNT, window, cx)
}

/// O minigráfico: uma barra por dia, a de hoje no destaque, crescendo uma depois da outra. Sem nenhum valor, as barras
/// ficam rentes ao chão.
pub(in crate::app) fn spark(key: &str, series: &[f64], window: &mut Window, cx: &App) -> Div {
    let top = series.iter().copied().fold(0., f64::max);
    let last = series.len().saturating_sub(1);
    div().h(px(34.)).flex_shrink_0().flex().items_end().gap(px(3.)).children(series.iter().enumerate().map(|(i, v)| {
        let t = motion::enter(SharedString::from(format!("{key}-{i}")), motion::PAGE_SPARK.after(i as u64 * motion::PAGE_SPARK_STEP), window, cx);
        let ratio = if top > 0. { (v / top) as f32 } else { 0. };
        let color = if i == last { theme::accent_text() } else { theme::accent().opacity(0.55) };
        div().w(px(5.)).h(px(34. * ratio * (0.15 + 0.85 * t))).rounded(px(2.)).bg(color).opacity(0.4 + 0.6 * t)
    }))
}

/// Um número da semana: rótulo, valor, a linha de baixo e o minigráfico à direita. `wrap` (página larga): a linha de
/// baixo quebra em vez de cortar e o valor fica numa linha só; sem ele, o valor quebra antes de cobrir o minigráfico.
pub(in crate::app) fn stat_tile(label: String, value: impl IntoElement, sub: String, spark: Div, wrap: bool) -> Div {
    div().flex().flex_col().px(px(18.)).pt(px(18.)).pb(px(16.)).rounded(px(14.)).border_1().border_color(theme::settings_card_border())
        .bg(theme::settings_card()).shadow(theme::card_shadow())
        .child(div().text_size(px(12.)).text_color(theme::muted()).child(label))
        .child(div().flex().items_end().justify_between().gap(px(8.))
            .child(div().flex().flex_col().min_w_0()
                .child(div().mt(px(2.)).text_size(px(26.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).map(|el| if wrap { el.whitespace_nowrap() } else { el }).child(value))
                .child(div().text_size(px(12.)).text_color(theme::faint()).map(|el| if wrap { el.whitespace_normal() } else { el.truncate() }).child(sub)))
            .child(spark))
}

/// Quanto tempo o aviso fica na tela, da entrada ao fim da saída.
pub(in crate::app) fn toast_lasts() -> Duration { TOAST_FOR + motion::PAGE_TOAST.total() }

/// O aviso no pé da janela: sobe, fica `TOAST_FOR` e some. Passado o tempo, nada.
pub(in crate::app) fn toast(text: String, at: Instant, window: &mut Window, cx: &App) -> Option<AnyElement> {
    let elapsed = at.elapsed();
    if elapsed >= toast_lasts() { return None; }
    motion::request_frame(window, cx);
    let t_in = if cx.reduce_motion() { 1. } else { motion::PAGE_TOAST.ease(motion::PAGE_TOAST.raw(at)) };
    let t_out = if elapsed > TOAST_FOR { ((elapsed - TOAST_FOR).as_secs_f32() / motion::PAGE_TOAST.total().as_secs_f32()).min(1.) } else { 0. };
    let size = window.viewport_size();
    let lift = if cx.reduce_motion() { 0. } else { 16. * (1. - t_in) };
    Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).anchor(Anchor::BottomCenter)
        .position(point(size.width / 2., size.height - px(24. - lift)))
        .child(div().px(px(14.)).py(px(8.)).rounded_full().bg(theme::elevated()).border_1().border_color(theme::border_strong())
            .text_size(px(12.5)).text_color(theme::body_text()).opacity(t_in * (1. - t_out)).child(text))).with_priority(2).into_any_element())
}

/// Quanto a faixa vermelha do "Segure para apagar" encheu: segurando, pelo tempo; solta antes do fim, voltando de onde
/// estava.
pub(in crate::app) fn hold_level(holding: Option<Instant>, released: Option<(Instant, f32)>, window: &mut Window, cx: &App) -> f32 {
    match (holding, released) {
        (Some(since), _) => { motion::request_frame(window, cx); (since.elapsed().as_secs_f32() / motion::PAGE_HOLD.as_secs_f32()).min(1.) }
        (_, Some(_)) if cx.reduce_motion() => 0.,
        (_, Some((at, level))) => {
            let t = (at.elapsed().as_secs_f32() / 0.2).min(1.);
            if t < 1. { motion::request_frame(window, cx); }
            level * (1. - motion::PAGE_TOGGLE.ease(t))
        }
        _ => 0.,
    }
}

/// O botão de segurar para apagar: clique, Enter ou Espaço segurados chamam `start`; soltar antes, tirar o ponteiro ou o
/// foco chama `stop`. A faixa vermelha mostra `level`.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn hold_button<V: 'static>(id: SharedString, label: String, aria: String, level: f32, holding: bool, window: &mut Window,
    cx: &mut Context<V>, start: impl Fn(&mut V, &FocusHandle, &mut Window, &mut Context<V>) + Clone + 'static,
    stop: impl Fn(&mut V, &mut Context<V>) + Clone + 'static) -> Stateful<Div> {
    let focus = window.use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle()).read(cx).clone();
    let (mouse_focus, key_focus) = (focus.clone(), focus.clone());
    let (start_key, stop_up, stop_key, stop_hover) = (start.clone(), stop.clone(), stop.clone(), stop);
    let tip = label.clone();
    // Enter ou Espaço segurados fazem o que o clique segurado faz; a tecla solta antes do fim desiste.
    let hold_key = |event: &str| matches!(event, "enter" | "space");
    div().id(id).track_focus(&focus.tab_index(0).tab_stop(true))
        .role(Role::Button).aria_label(aria)
        .relative().overflow_hidden().flex_shrink_0()
        .px(px(12.)).py(px(6.)).rounded_full().border_1().border_color(theme::border_strong()).text_size(px(12.5)).cursor_pointer()
        .text_color(if holding { theme::danger_text() } else { theme::muted() })
        .focus_visible(|s| s.border_color(theme::accent_focus()))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| start(this, &mouse_focus, window, cx)))
        .on_mouse_up(MouseButton::Left, cx.listener(move |this, _, _, cx| stop_up(this, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| if hold_key(&event.keystroke.key) {
            cx.stop_propagation();
            start_key(this, &key_focus, window, cx);
        }))
        .on_key_up(cx.listener(move |this, event: &KeyUpEvent, _, cx| if hold_key(&event.keystroke.key) {
            cx.stop_propagation();
            stop_key(this, cx);
        }))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| if !*hovered { stop_hover(this, cx) }))
        .child(div().absolute().top_0().bottom_0().left_0().w(relative(level)).bg(theme::danger().opacity(0.28)))
        .child(div().relative().child(label))
}

/// Colunas de uma grade de cartões pela largura da janela, como o desenho: 3, 2 abaixo de 1280 px e 1 abaixo de 900 px.
pub(in crate::app) fn grid_columns(window: f32) -> u16 {
    if window <= 900. { 1 } else if window <= 1280. { 2 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::{grid_columns, thousands};

    #[test]
    fn thousands_are_grouped_by_three() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!([thousands(7), thousands(1240), thousands(1_300_000)], ["7".to_owned(), "1.240".into(), "1.300.000".into()]);
    }

    #[test]
    fn the_grid_follows_the_mock_breakpoints() {
        assert_eq!([grid_columns(1600.), grid_columns(1280.), grid_columns(1100.), grid_columns(900.), grid_columns(700.)], [3, 2, 2, 1, 1]);
    }
}
