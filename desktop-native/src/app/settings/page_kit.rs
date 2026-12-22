//! Peças das páginas de Configurações desenhadas pelo dono (Assistente e Memória): o topo com o brilho do destaque e a
//! marca viva, os números que contam com o minigráfico de 7 barras, o cartão com ícone no cabeçalho, o interruptor que
//! estica e acende, o "Salvo", segurar para apagar, o aviso no pé da janela e as datas curtas. A página guarda o estado;
//! aqui o desenho e o tempo de cada um.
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

/// "US$ 3,40".
pub(in crate::app) fn usd(value: f64) -> String { tr("bench_usd").replace("{valor}", &money(value)) }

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
    eased_since(at, spec, window, cx)
}

/// O avanço com curva desde `at`, pedindo o próximo quadro enquanto não chega ao fim; sem `at`, 1.
fn eased_since(at: Option<Instant>, spec: motion::Spec, window: &mut Window, cx: &App) -> f32 {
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
    toggle_tri(id, Some(on), disabled, label, scale, window, cx, change)
}

/// O valor que desliza até `target` desde a última troca, partindo de onde estava: troca no meio do caminho
/// volta dali, sem pular. Com movimento reduzido, direto.
pub(in crate::app) fn glide(key: impl Into<ElementId>, target: f32, spec: motion::Spec, window: &mut Window, cx: &App) -> f32 {
    if cx.reduce_motion() { return target; }
    let (from, at) = window.with_global_id(key.into(), |id, window| window.with_element_state(id, |state: Option<(f32, f32, Option<Instant>)>, _| {
        let (was, from, at) = state.unwrap_or((target, target, None));
        if was == target { return ((from, at), (was, from, at)); }
        let now = at.map_or(was, |at| from + (was - from) * spec.ease(spec.raw(at)));
        let at = Some(Instant::now());
        ((now, at), (target, now, at))
    }));
    let t = eased_since(at, spec, window, cx);
    if t >= 1. { target } else { from + (target - from) * t }
}

/// O interruptor de três estados (o "Sonhar todos" do Sonho): `None` é o misto, com o botão no meio e o fundo aceso pela
/// metade. Apertar liga, menos quando já está tudo ligado.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn toggle_tri(id: SharedString, state: Option<bool>, disabled: bool, label: String, scale: f32, window: &mut Window, cx: &App,
    change: impl Fn(bool, &mut Window, &mut App) + 'static) -> AnyElement {
    let s = |v: f32| px(v * scale);
    let target = match state { Some(true) => 1., Some(false) => 0., None => 0.5 };
    let lit = glide(SharedString::from(format!("{id}-motion")), target, motion::PAGE_TOGGLE, window, cx);
    let on = state == Some(true);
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

/// O segmento pequeno (API/Assinatura, Todos/Ligados/Desligados do Sonho).
pub(in crate::app) fn seg(options: Vec<AnyElement>) -> Div {
    div().flex().flex_shrink_0().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(theme::page_backdrop()).border_1().border_color(theme::settings_card_border())
        .children(options)
}

/// Uma opção do segmento: a marcada acende devagar no lugar da anterior; apertada, cede um pouco.
pub(in crate::app) fn seg_option(id: SharedString, label: String, pressed: bool, disabled: bool, window: &mut Window, cx: &App) -> Press {
    let lit = glide(SharedString::from(format!("{id}-lit")), if pressed { 1. } else { 0. }, motion::PAGE_TOGGLE, window, cx);
    Press::new(id).selected(pressed).disabled(disabled).px(px(9.)).py(px(3.)).rounded(px(6.)).text_size(px(12.)).whitespace_nowrap()
        .text_color(if pressed { theme::text() } else { theme::muted() })
        .bg(s3().opacity(lit)).border_1().border_color(theme::border_strong().opacity(lit))
        .when(disabled, |el| el.opacity(0.5))
        .when(!disabled, |el| el.cursor_pointer().hover(|s| s.text_color(theme::text())).active(|s| s.opacity(0.8)))
        .focus_visible(|s| s.border_color(theme::accent_focus()))
        .child(label)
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
    page_head_with_badge(mark, title, None, lines, actions)
}

/// Mesmo topo de `page_head`, com uma pílula de escopo integrada na linha do título.
pub(in crate::app) fn page_head_with_badge(mark: Div, title: String, badge: Option<AnyElement>, lines: Vec<AnyElement>, actions: Vec<AnyElement>) -> Div {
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
            .child(div().flex().flex_wrap().items_center().gap_x(px(12.)).gap_y(px(6.))
                .child(div().text_size(px(28.)).line_height(relative(1.15)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .children(badge))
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
fn toast_lasts() -> Duration { TOAST_FOR + motion::PAGE_TOAST.total() }

/// O aviso no pé da janela da página: o texto e desde quando.
#[derive(Default)]
pub(in crate::app) struct Toast(Option<(String, Instant)>);

impl Toast {
    /// Mostra o aviso; ao fim do tempo a página desenha de novo para ele sumir.
    pub(in crate::app) fn show<V: 'static>(&mut self, text: String, cx: &mut Context<V>) {
        self.0 = Some((text, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(toast_lasts()).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }).detach();
    }

    pub(in crate::app) fn render(&self, window: &mut Window, cx: &App) -> Option<AnyElement> {
        let (text, at) = self.0.clone()?;
        toast(text, at, window, cx)
    }
}

/// O aviso no pé da janela: sobe, fica `TOAST_FOR` e some. Passado o tempo, nada.
fn toast(text: String, at: Instant, window: &mut Window, cx: &App) -> Option<AnyElement> {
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

/// Segurar para apagar: o que está segurado (`key`, com o que a página guarda junto), desde quando, a espera que conclui
/// ao fim e a escuta do foco; e a faixa voltando quando a pessoa solta antes do fim: o que era, quando soltou e quanto
/// tinha enchido.
pub(in crate::app) struct HoldState<T> { held: Option<Held<T>>, released: Option<(String, Instant, f32)> }

struct Held<T> { key: String, data: T, since: Instant, _timer: Task<()>, _blur: Subscription }

impl<T> Default for HoldState<T> {
    fn default() -> Self { Self { held: None, released: None } }
}

impl<T: 'static> HoldState<T> {
    pub(in crate::app) fn holding(&self, key: &str) -> bool { self.held.as_ref().is_some_and(|h| h.key == key) }

    /// Começa a segurar `key`: ao fim do tempo roda `finish` com ela; o foco saindo do botão roda `stop`, porque a tecla
    /// solta lá fora não chegaria nele.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn start<V: 'static>(&mut self, key: String, data: T, focus: &FocusHandle, window: &mut Window, cx: &mut Context<V>,
        finish: impl FnOnce(&mut V, &str, &mut Context<V>) + 'static, stop: impl Fn(&mut V, &mut Context<V>) + 'static) {
        let held = key.clone();
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::PAGE_HOLD).await;
            let _ = this.update(cx, |this, cx| finish(this, &held, cx));
        });
        let blur = cx.on_blur(focus, window, move |this, _, cx| stop(this, cx));
        (self.held, self.released) = (Some(Held { key, data, since: Instant::now(), _timer: timer, _blur: blur }), None);
        cx.notify();
    }

    /// Soltou antes do fim: a faixa volta de onde estava. `false` sem nada segurado.
    pub(in crate::app) fn stop(&mut self) -> bool {
        let Some(held) = self.held.take() else { return false };
        let level = (held.since.elapsed().as_secs_f32() / motion::PAGE_HOLD.as_secs_f32()).min(1.);
        self.released = Some((held.key, Instant::now(), level));
        true
    }

    /// O tempo acabou com `key` ainda segurada: solta e devolve o que a página guardou junto.
    pub(in crate::app) fn finish(&mut self, key: &str) -> Option<T> {
        if !self.holding(key) { return None; }
        self.held.take().map(|held| held.data)
    }

    pub(in crate::app) fn clear(&mut self) { (self.held, self.released) = (None, None); }

    /// Quanto a faixa de `key` encheu.
    pub(in crate::app) fn level(&self, key: &str, window: &mut Window, cx: &App) -> f32 {
        hold_level(self.held.as_ref().filter(|h| h.key == key).map(|h| h.since),
            self.released.as_ref().filter(|(k, _, _)| k == key).map(|(_, at, level)| (*at, *level)), window, cx)
    }
}

/// Quanto a faixa vermelha do "Segure para apagar" encheu: segurando, pelo tempo; solta antes do fim, voltando de onde
/// estava.
fn hold_level(holding: Option<Instant>, released: Option<(Instant, f32)>, window: &mut Window, cx: &App) -> f32 {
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

/// O instante de uma data RFC 3339 no fuso daqui.
pub(in crate::app) fn parse_local(at: &str) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|at| at.with_timezone(&chrono::Local))
}

/// Como a data curta aparece: `Ago` do mais perto ao mais longe ("agora há pouco", "há 2 h", "ontem", "seg", "10/12" ou
/// "10/12/25"); `Clock` igual, mas hoje é a hora ("01:02"); `Dated` sempre com a hora ("hoje 01:02", "ontem 23:10" ou
/// "12/12 01:00").
#[derive(Clone, Copy)]
pub(in crate::app) enum Day { Ago, Clock, Dated }

pub(in crate::app) fn day_label(at: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>, style: Day) -> String {
    use chrono::Datelike;
    let days = (now.date_naive() - at.date_naive()).num_days();
    let hour = at.format("%H:%M").to_string();
    match (style, days) {
        (Day::Dated, 0) => return tr("memory_page_dream_today").replace("{hora}", &hour),
        (Day::Dated, 1) => return tr("memory_page_dream_yesterday").replace("{hora}", &hour),
        (Day::Dated, _) => return at.format("%d/%m %H:%M").to_string(),
        (Day::Clock, 0) => return hour,
        _ => {}
    }
    if (now - at).num_minutes() < 60 && days == 0 { return tr("memory_page_when_now"); }
    if days == 0 { return tr("memory_page_when_hours").replace("{n}", &(now - at).num_hours().max(1).to_string()); }
    if days == 1 { return tr("memory_page_when_yesterday"); }
    if (2..7).contains(&days) { return weekday(&at); }
    if at.year() == now.year() { at.format("%d/%m").to_string() } else { at.format("%d/%m/%y").to_string() }
}

/// O dia da semana curto ("seg").
pub(in crate::app) fn weekday(day: &impl chrono::Datelike) -> String {
    use chrono::Weekday;
    tr(match day.weekday() {
        Weekday::Mon => "memory_page_when_mon", Weekday::Tue => "memory_page_when_tue", Weekday::Wed => "memory_page_when_wed",
        Weekday::Thu => "memory_page_when_thu", Weekday::Fri => "memory_page_when_fri", Weekday::Sat => "memory_page_when_sat",
        Weekday::Sun => "memory_page_when_sun",
    })
}

/// O texto sem as marcas (`**`, crases) e os trechos que elas cercavam, para destacar no meio da frase.
pub(in crate::app) fn marked(text: &str, mark: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let (mut plain, mut ranges) = (String::new(), Vec::new());
    for (n, part) in text.split(mark).enumerate() {
        let start = plain.len();
        plain.push_str(part);
        if n % 2 == 1 && !part.is_empty() { ranges.push(start..plain.len()); }
    }
    (plain, ranges)
}

/// Colunas de uma grade de cartões pela largura da janela, como o desenho: 3, 2 abaixo de 1280 px e 1 abaixo de 900 px.
pub(in crate::app) fn grid_columns(window: f32) -> u16 {
    if window <= 900. { 1 } else if window <= 1280. { 2 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::{Day, day_label, grid_columns, marked, thousands};
    use chrono::{Local, TimeZone};

    #[test]
    fn thousands_are_grouped_by_three() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!([thousands(7), thousands(1240), thousands(1_300_000)], ["7".to_owned(), "1.240".into(), "1.300.000".into()]);
    }

    #[test]
    fn the_grid_follows_the_mock_breakpoints() {
        assert_eq!([grid_columns(1600.), grid_columns(1280.), grid_columns(1100.), grid_columns(900.), grid_columns(700.)], [3, 2, 2, 1, 1]);
    }

    #[test]
    fn the_short_date_goes_from_now_to_the_year() {
        crate::i18n::english_in_this_thread(false);
        let now = Local.with_ymd_and_hms(2026, 12, 16, 15, 0, 0).unwrap();
        let at = |days: i64, hours: i64| now - chrono::Duration::days(days) - chrono::Duration::hours(hours);
        assert_eq!(day_label(at(0, 0), now, Day::Ago), "agora há pouco");
        assert_eq!(day_label(at(0, 2), now, Day::Ago), "há 2 h");
        assert_eq!(day_label(at(1, 0), now, Day::Ago), "ontem");
        assert_eq!(day_label(at(2, 0), now, Day::Ago), "seg");
        assert_eq!(day_label(at(10, 0), now, Day::Ago), "06/12");
        assert_eq!(day_label(at(400, 0), now, Day::Ago), "11/11/25");
        assert_eq!(day_label(at(0, 2), now, Day::Clock), "13:00");
        assert_eq!(day_label(at(1, 0), now, Day::Clock), "ontem");
    }

    #[test]
    fn the_last_dream_says_today_yesterday_or_the_date() {
        crate::i18n::english_in_this_thread(false);
        let now = Local.with_ymd_and_hms(2026, 12, 16, 9, 0, 0).unwrap();
        assert_eq!(day_label(Local.with_ymd_and_hms(2026, 12, 16, 1, 2, 0).unwrap(), now, Day::Dated), "hoje 01:02");
        assert_eq!(day_label(Local.with_ymd_and_hms(2026, 12, 15, 23, 10, 0).unwrap(), now, Day::Dated), "ontem 23:10");
        assert_eq!(day_label(Local.with_ymd_and_hms(2026, 12, 12, 1, 0, 0).unwrap(), now, Day::Dated), "12/12 01:00");
    }

    #[test]
    fn the_marks_turn_into_ranges() {
        let (plain, ranges) = marked("Um agente pode **preparar** um rascunho; só você **publica**.", "**");
        assert_eq!(&plain[ranges[0].clone()], "preparar");
        assert_eq!(&plain[ranges[1].clone()], "publica");
        assert_eq!(marked("sem marca", "**").1.len(), 0);
        assert_eq!(marked("a `b` c", "`").0, "a b c");
    }
}
