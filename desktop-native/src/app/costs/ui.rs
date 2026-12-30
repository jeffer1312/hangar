//! Peças só da página Custos, no desenho do mock aprovado: pílulas com o marcador que desliza, botões em contorno,
//! cartões sem ícone e a paleta dela. As telas vizinhas seguem com as peças de `costs.rs` e das Configurações.
use super::*;
use std::cell::Cell;
use std::rc::Rc;

/// As cores das fatias, na ordem do mock; a 1 é o destaque e o que passa da 5 é cinza.
pub(super) fn tint(slot: usize) -> Hsla {
    let dark = theme::is_dark();
    let pick = |d: u32, l: u32| -> Hsla { rgb(if dark { d } else { l }).into() };
    let color = match slot {
        1 => return theme::accent(),
        2 => pick(0x9b7cf0, 0x7a55d6),
        3 => pick(0xe070b0, 0xb8457f),
        4 => pick(0x3cc4d6, 0x1a8a9a),
        5 => pick(0xf08a4b, 0xc8622a),
        _ => return theme::faint(),
    };
    // O destaque escolhido em Aparência pode ser um destes tons: a fatia ficaria igual à primeira.
    if color == theme::accent() { pick(0x7c87e8, 0x5b6ad0) } else { color }
}

/// Cor por CLI, não por posição: um dia em que o Codex passasse o Claude não troca as duas cores.
pub(super) fn source_tint(key: &str) -> Hsla {
    tint(match key { "claude" => 1, "codex" => 5, "pi" => 2, "omp" => 3, "antigravity" => 4, _ => 6 })
}

/// Trilho das barras e fundo do item escolhido: no claro o tom elevado é branco e sumiria no cartão.
pub(super) fn track() -> Hsla { if theme::is_dark() { theme::elevated() } else { theme::inset() } }

pub(super) fn panel() -> Div {
    div().w_full().min_w_0().p(px(20.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed()).flex().flex_col()
}

pub(super) fn panel_title(title: String) -> Div {
    div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::MEDIUM).child(title)
}

pub(super) fn panel_head(title: String, hint: Option<String>) -> Div {
    div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(panel_title(title)).children(hint.map(hint_text))
}

pub(super) fn titled(title: String, hint: Option<String>) -> Div {
    // Sem `flex_1` aqui: numa coluna ele esticaria o título, não o cartão.
    panel().gap(px(12.)).child(panel_head(title, hint).flex_none())
}

/// Botão em pílula só com o contorno.
pub(super) fn outline_pill(id: impl Into<ElementId>, icon: Option<IconName>, label: String, cx: &App) -> Button {
    pill_base(id, cx).border_1().border_color(theme::border_strong())
        .child(div().flex().items_center().gap(px(6.)).text_size(px(13.)).text_color(theme::text())
            .children(icon.map(|i| chrome::small_icon(i, 14., theme::muted()))).child(label))
}

/// Pílula que liga e desliga: acesa ganha fundo e contorno mais forte.
pub(super) fn toggle_pill(id: impl Into<ElementId>, label: String, on: bool, enabled: bool, cx: &App) -> Button {
    pill_base(id, cx).border_1().border_color(if on { theme::muted() } else { theme::border_strong() })
        .when(on, |el| el.bg(track())).disabled(!enabled)
        .child(div().text_size(px(13.)).text_color(if on { theme::text() } else { theme::muted() }).child(label))
}

fn pill_base(id: impl Into<ElementId>, cx: &App) -> Button {
    Button::new(id).custom(quiet(cx)).small().h(px(32.)).px(px(12.)).rounded(px(16.)).flex_shrink_0()
}

fn quiet(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover())
}

/// O aviso de soma parcial dentro de um cartão, com o botão de tentar de novo.
pub(super) fn partial_bar(id: &'static str, partial: &Partial, retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> Div {
    div().px(px(12.)).py(px(10.)).rounded(px(8.)).border_1().border_color(theme::warning().alpha(0.2)).bg(theme::warning().alpha(0.08))
        .flex().items_center().gap(px(10.)).text_size(px(13.)).text_color(theme::warning())
        .child(chrome::small_icon(IconName::TriangleAlert, 16., theme::warning()))
        .child(div().flex_1().min_w_0().whitespace_normal().child(partial.text()))
        .child(outline_pill(id, None, web("config_server_tentar_de_novo"), cx).h(px(28.)).border_color(theme::warning().alpha(0.33)).on_click(retry))
}

/// Escolha marcada que se tira no X.
pub(super) fn chip(id: String, label: String, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> Div {
    div().flex().items_center().gap(px(4.)).h(px(30.)).pl(px(10.)).pr(px(5.)).rounded_full().bg(theme::raised()).border_1().border_color(theme::border())
        .text_size(px(12.5)).text_color(theme::body_text())
        .child(div().max_w(px(220.)).truncate().child(label.clone()))
        .child(Button::new(SharedString::from(id)).custom(quiet(cx)).xsmall().size(px(20.)).p(px(0.)).rounded(px(10.))
            .accessibility_label(web_with("custos_tirar_da_lista", &[("nome", label)]))
            .child(chrome::small_icon(IconName::Close, 12., theme::muted())).on_click(close))
}

/// O "i" que abre a explicação no balão.
pub(super) fn info(id: impl Into<ElementId>, tip: String) -> Stateful<Div> {
    div().id(id).size(px(16.)).flex_shrink_0().rounded_full().border_1().border_color(theme::border_strong()).flex().items_center().justify_center()
        .text_size(px(10.)).line_height(px(12.)).text_color(theme::muted()).child("i")
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
}

/// Linha de lista: ponto e nome, o número de apoio e o valor.
pub(super) fn list_line(first: bool, dot: Option<Hsla>, name: String, mid: Option<String>, value: String, color: Option<Hsla>) -> Div {
    div().flex().items_center().gap(px(12.)).py(px(9.)).text_size(px(13.5)).when(!first, |el| el.border_t_1().border_color(theme::border()))
        .child(div().flex_1().min_w_0().flex().items_center().gap(px(8.)).text_color(theme::body_text())
            .children(dot.map(swatch)).child(div().truncate().child(name)))
        .children(mid.map(|m| div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).child(m)))
        .child(div().flex_shrink_0().text_color(color.unwrap_or_else(theme::text)).child(value))
}

/// Barra fina de 100% com uma fatia por valor; cresce da esquerda uma vez por leitura.
pub(super) fn thin_stack(id: &str, parts: Vec<(f64, Hsla)>, motion: Option<u64>) -> AnyElement {
    let parts: Vec<(f64, Hsla)> = parts.into_iter().filter(|p| p.0 > 0.).collect();
    let last = parts.len().saturating_sub(1);
    week::animated(div().h(px(10.)).w_full(), id.to_owned(), motion, 700, move |t| {
        div().h_full().w(relative(t)).flex().gap(px(2.)).children(parts.iter().enumerate().map(|(i, (v, c))| {
            div().h_full().min_w(px(2.)).bg(*c).flex_basis(px(0.)).flex_grow(*v as f32)
                .when(i == 0, |el| el.rounded_l(px(5.))).when(i == last, |el| el.rounded_r(px(5.)))
        }))
    })
}

/// Barra de um valor só, de 0 a 1, sobre o trilho.
pub(super) fn fill_bar(id: String, height: f32, value: f32, color: Hsla, motion: Option<u64>) -> AnyElement {
    week::animated(div().h(px(height)).w_full().rounded_full().bg(track()), id, motion, 800,
        move |t| div().h_full().rounded_full().bg(color).w(relative((value.clamp(0., 1.) * t).max(0.01))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark { Fill, Underline, Lifted }

/// A fileira de opções com o marcador que desliza até a escolhida. A posição de cada opção é medida no próprio desenho,
/// então o marcador acompanha rótulo que muda de tamanho sem ficar um quadro atrás.
#[derive(IntoElement)]
struct Sliding { id: SharedString, items: Vec<AnyElement>, on: Option<usize>, mark: Mark }

impl RenderOnce for Sliding {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Sliding { id, items, on, mark } = self;
        let last = window.use_keyed_state(SharedString::from(format!("{id}-mark")), cx, |_, _| Rc::new(Cell::new((on, on)))).read(cx).clone();
        if last.get().1 != on { last.set((last.get().1, on)); }
        let (from, to) = last.get();
        let spots: Rc<Vec<Cell<Option<Bounds<Pixels>>>>> = Rc::new(items.iter().map(|_| Cell::new(None)).collect());
        let marks = spots.clone();
        let draw = move |t: f32| {
            let spots = marks.clone();
            canvas(|_, _, _| {}, move |_, _, window, _| {
                let at = |i: Option<usize>| i.and_then(|i| spots.get(i)).and_then(Cell::get);
                let Some(end) = at(to) else { return };
                let start = at(from).unwrap_or(end);
                let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
                let (x, w) = (mix(start.origin.x, end.origin.x), mix(start.size.width, end.size.width));
                match mark {
                    Mark::Fill => window.paint_quad(fill(Bounds::new(point(x, end.origin.y), size(w, end.size.height)), track())
                        .corner_radii(end.size.height / 2.)),
                    Mark::Lifted => {
                        let thumb = Bounds::new(point(x, end.origin.y), size(w, end.size.height));
                        window.paint_quad(fill(thumb, if theme::palette_dark() { theme::accent_dim() } else { theme::boxed().alpha(1.) })
                            .corner_radii(px(6.)));
                        window.paint_quad(outline(thumb, theme::border(), BorderStyle::Solid).corner_radii(px(6.)));
                    }
                    Mark::Underline => window.paint_quad(fill(Bounds::new(point(x, end.origin.y + end.size.height - px(2.)), size(w, px(2.))), theme::accent())),
                }
            }).absolute().inset_0()
        };
        let slide = if from == to || cx.reduce_motion() { draw(1.).into_any_element() } else {
            div().absolute().inset_0().with_animation(SharedString::from(format!("{id}-{from:?}-{to:?}")),
                Animation::new(Duration::from_millis(260)).with_easing(crate::motion::ease_out), move |el, t| el.child(draw(t))).into_any_element()
        };
        let row = div().relative().flex().items_center().child(slide).children(items.into_iter().enumerate().map(|(i, item)| {
            let spots = spots.clone();
            div().relative().flex_shrink_0().child(canvas(move |b, _, _| spots[i].set(Some(b)), |_, _, _, _| {}).absolute().inset_0()).child(item)
        }));
        match mark {
            Mark::Fill => row.flex_shrink_0().p(px(3.)).rounded_full().bg(theme::boxed()).border_1().border_color(theme::border()),
            Mark::Lifted => row.flex_shrink_0().p(px(2.)).rounded(px(8.)).bg(theme::quiet_fill()),
            Mark::Underline => row.gap(px(2.)),
        }
    }
}

fn option_button(id: String, label: String, on: bool, enabled: bool, cx: &App) -> Button {
    Button::new(SharedString::from(id)).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
            .hover(transparent_black()).active(transparent_black()))
        .small().h(px(30.)).px(px(12.)).rounded(px(15.)).disabled(!enabled).accessibility_label(label.clone())
        .child(div().text_size(px(13.5)).whitespace_nowrap().text_color(if on { theme::text() } else if enabled { theme::muted() } else { theme::faint() })
            .hover(|s| s.text_color(theme::text())).child(label))
}

fn choices(id: &'static str, labels: &[String], selected: usize, available: usize, off_note: String, mark: Mark,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    let items = labels.iter().enumerate().map(|(n, label)| {
        let (on, enabled, pick) = (n == selected, n < available, pick.clone());
        option_button(format!("{id}-{n}"), label.clone(), on, enabled, cx).aria_selected(on)
            .when(!enabled && !off_note.is_empty(), |el| el.tooltip(off_note.clone()))
            .when(mark == Mark::Underline, |el| el.h(px(40.)).rounded(px(0.)))
            .on_click(cx.listener(move |this, _, window, cx| if enabled && !on { pick(this, n, window, cx) })).into_any_element()
    }).collect();
    Sliding { id: id.into(), items, on: Some(selected), mark }.into_any_element()
}

/// Seletor compacto da Central: trilho sem contorno e a opção escolhida em relevo, que desliza até o lugar novo.
pub(in crate::app) fn compact_choice(id: &'static str, labels: &[String], selected: usize,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    let items = labels.iter().enumerate().map(|(n, label)| {
        let (on, pick) = (n == selected, pick.clone());
        option_button(format!("{id}-{n}"), label.clone(), on, true, cx).h(px(22.)).px(px(9.)).rounded(px(6.)).aria_selected(on)
            .on_click(cx.listener(move |this, _, window, cx| if !on { pick(this, n, window, cx) })).into_any_element()
    }).collect();
    Sliding { id: id.into(), items, on: Some(selected), mark: Mark::Lifted }.into_any_element()
}

/// Uma escolha entre poucas, em pílula. `off_note`: a dica das opções além de `available`, dizendo por que estão desligadas.
pub(super) fn pills(id: &'static str, labels: &[String], selected: usize, available: usize, off_note: String,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    choices(id, labels, selected, available, off_note, Mark::Fill, pick, cx)
}

/// Abas sublinhadas.
pub(super) fn tabs(id: &'static str, labels: &[String], selected: usize,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    choices(id, labels, selected, labels.len(), String::new(), Mark::Underline, pick, cx)
}

/// Pílulas em que mais de uma pode ficar acesa: `(rótulo, acesa, dica)`. Com uma só, o marcador desliza como nas outras.
pub(super) fn multi_pills(id: &'static str, options: Vec<(String, bool, String)>,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    let lit = options.iter().filter(|o| o.1).count();
    let on = if lit == 1 { options.iter().position(|o| o.1) } else { None };
    let items = options.into_iter().enumerate().map(|(n, (label, lit_here, tip))| {
        let pick = pick.clone();
        option_button(format!("{id}-{n}"), label, lit_here, true, cx).aria_selected(lit_here).when(lit_here && lit > 1, |el| el.bg(track()))
            .when(!tip.is_empty(), |el| el.tooltip(tip))
            .on_click(cx.listener(move |this, _, window, cx| pick(this, n, window, cx))).into_any_element()
    }).collect();
    Sliding { id: id.into(), items, on, mark: Mark::Fill }.into_any_element()
}
