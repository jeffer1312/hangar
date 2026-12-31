//! Peças do painel de estado: o cartão, o bloco de estado, as seções e as linhas. Só desenho; quem chama traz os dados.
use super::*;

/// Largura em que o painel larga colunas e rótulos de apoio.
const NARROW: f32 = 400.;

#[derive(Clone, Copy)]
pub(in crate::app) struct Room { pub width: f32, pub narrow: bool }

impl Room {
    pub(in crate::app) fn new(width: f32) -> Self { Self { width, narrow: width <= NARROW } }
    pub(in crate::app) fn pad(self) -> f32 { if self.narrow { 12. } else { 16. } }
    pub(in crate::app) fn inner(self) -> f32 { self.width - self.pad() * 2. - PANEL_EDGE }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Mood { Calm, Good, Bad, Quiet }

impl Mood {
    pub(in crate::app) fn ink(self) -> Hsla {
        match self { Self::Calm => theme::accent_text(), Self::Good => theme::success_text(), Self::Bad => theme::danger_text(), Self::Quiet => theme::muted() }
    }

    fn fill(self) -> Hsla {
        match self {
            Self::Calm => theme::accent_dim(),
            Self::Good => theme::success().opacity(0.13),
            Self::Bad => theme::danger().opacity(0.11),
            Self::Quiet => theme::quiet_fill(),
        }
    }
}

fn lift() -> Vec<BoxShadow> {
    if theme::is_dark() || theme::see_through() { return Vec::new(); }
    let shadow = |y: f32, blur: f32, alpha: f32| BoxShadow { color: hsla(0.66, 0.3, 0.15, alpha), offset: point(px(0.), px(y)),
        blur_radius: px(blur), spread_radius: px(0.), inset: false };
    vec![shadow(1., 2., 0.05), shadow(3., 12., 0.04)]
}

fn foot_fill() -> Hsla { theme::elevated().blend(theme::text().opacity(0.025)) }

/// O cartão de estado; `alert` avermelha a borda.
pub(in crate::app) fn card(alert: bool) -> Div {
    let edge = if alert { theme::border().blend(theme::danger().opacity(0.4)) } else { theme::border() };
    div().w_full().min_w_0().flex().flex_col().rounded(px(12.)).border_1().border_color(edge).bg(theme::elevated()).shadow(lift()).overflow_hidden()
}

/// Um andar do cartão; os de baixo levam a divisória.
pub(in crate::app) fn floor(room: Room, first: bool) -> Div {
    div().w_full().min_w_0().flex().flex_col().p(px(room.pad())).when(!first, |el| el.border_t_1().border_color(theme::border()))
}

pub(in crate::app) fn foot(room: Room) -> Div {
    div().w_full().min_w_0().min_h(px(44.)).flex().flex_wrap().items_center().justify_between().gap_x(px(12.)).gap_y(px(4.)).px(px(room.pad())).py(px(8.))
        .rounded_b(px(11.)).border_t_1().border_color(theme::border()).bg(foot_fill()).text_size(px(12.)).line_height(px(16.)).text_color(theme::muted())
}

pub(in crate::app) fn strong(text: String) -> Div { div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(text) }

pub(in crate::app) fn pill(text: String, mood: Mood) -> Div {
    div().flex_shrink_0().px(px(9.)).py(px(3.)).rounded_full().bg(mood.fill()).text_color(mood.ink()).text_size(px(12.)).line_height(px(16.))
        .font_weight(FontWeight::MEDIUM).whitespace_nowrap().child(text)
}

/// Marca, identificação, origem apagada e a pílula do estado.
pub(in crate::app) fn eyebrow(mark: AnyElement, name: Div, detail: Option<String>, badge: Option<Div>) -> Div {
    div().w_full().min_w_0().flex().items_center().gap(px(8.)).child(mark)
        .child(name.flex_shrink_0().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD))
        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).children(detail))
        .children(badge)
}

/// O bloco que se lê primeiro: o quadro com o ícone, o estado e uma linha de apoio.
pub(in crate::app) fn hero(room: Room, mood: Mood, icon: IconName, title: String, beside: Option<Div>, under: Option<AnyElement>) -> Div {
    let (side, radius, glyph, size) = if room.narrow { (32., 8., 18., 17.) } else { (40., 10., 20., 19.) };
    div().w_full().min_w_0().mt(px(room.pad())).flex().gap(px(12.)).map(|el| if room.narrow { el.items_start() } else { el.items_center() })
        .child(div().size(px(side)).flex_shrink_0().rounded(px(radius)).bg(mood.fill()).flex().items_center().justify_center()
            .child(chrome::small_icon(icon, glyph, mood.ink())))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().min_w_0().flex().flex_wrap().items_baseline().gap_x(px(10.))
                .child(div().min_w_0().whitespace_normal().text_size(px(size)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .children(beside))
            .children(under))
}

/// "+12 −3"; nada sem linha mudada.
pub(in crate::app) fn diff(added: u64, removed: u64) -> Option<Div> {
    (added > 0 || removed > 0).then(|| div().flex_shrink_0().flex().gap(px(6.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap()
        .child(div().text_color(theme::success_text()).child(format!("+{}", grouped(added))))
        .child(div().text_color(theme::danger_text()).child(format!("−{}", grouped(removed)))))
}

/// Milhar separado, como o idioma escreve.
pub(in crate::app) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mark = if crate::i18n::english() { ',' } else { '.' };
    digits.chars().enumerate().fold(String::new(), |mut out, (at, digit)| {
        if at > 0 && (digits.len() - at).is_multiple_of(3) { out.push(mark); }
        out.push(digit);
        out
    })
}

/// Uma linha de 28 px: ícone, texto que corta e a ponta direita.
pub(in crate::app) fn line(icon: impl IntoElement, text: impl IntoElement, tail: Option<Div>) -> Div {
    div().w_full().min_w_0().min_h(px(28.)).flex().items_center().gap(px(8.)).text_left().text_size(px(13.)).line_height(px(20.)).text_color(theme::text())
        .child(div().flex_shrink_0().child(icon))
        .child(div().flex_1().min_w_0().truncate().child(text))
        .children(tail.map(|tail| tail.flex_shrink_0().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(theme::muted()).whitespace_nowrap()))
}

/// A linha que abre alguma coisa: o fundo do hover passa um pouco da margem, sem deslocar o texto.
pub(in crate::app) fn open_line(id: String, spoken: String, body: Div, cx: &App) -> (Div, Button) {
    let button = Button::new(SharedString::from(id))
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .w_full().h_auto().min_h(px(28.)).px(px(8.)).py_0().rounded(px(6.)).accessibility_label(spoken).child(body);
    (div().mx(px(-8.)), button)
}

/// Ação em texto no fim de uma linha de título.
pub(in crate::app) fn link(id: &'static str, label: String, icon: Option<IconName>, cx: &App) -> Button {
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::accent_text()).hover(theme::hover()).active(theme::hover()))
        .flex_shrink_0().h(px(24.)).px(px(4.)).mr(px(-4.)).rounded(px(6.)).accessibility_label(label.clone())
        .child(div().flex().items_center().gap(px(4.)).text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM)
            .child(label).children(icon.map(|icon| chrome::small_icon(icon, 14., theme::accent_text()))))
}

/// "Ver todos" e "Mostrar menos" de uma lista.
pub(in crate::app) fn fold_link(id: &'static str, open: bool, more: String, cx: &App) -> Button {
    let (label, icon) = if open { (tr("side_show_less"), IconName::ChevronUp) } else { (more, IconName::ChevronDown) };
    link(id, label, Some(icon), cx)
}

pub(in crate::app) fn section_head(title: String, note: Option<String>, tail: Option<Button>) -> Div {
    div().w_full().min_w_0().min_h(px(24.)).mb(px(8.)).flex().items_center().gap(px(8.))
        .child(div().flex_shrink_0().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).children(note))
        .children(tail)
}

/// As seções em pilha, separadas por uma linha.
pub(in crate::app) fn stack(sections: Vec<AnyElement>) -> Div {
    div().w_full().flex().flex_col().children(sections.into_iter().enumerate().map(|(at, section)| div().w_full().min_w_0().pt(px(20.))
        .when(at > 0, |el| el.mt(px(20.)).border_t_1().border_color(theme::border())).child(section)))
}

/// Ícone pequeno e texto, os dados curtos embaixo de um título.
pub(in crate::app) fn fact(icon: Option<IconName>, text: String) -> Div {
    div().min_w_0().flex().items_center().gap(px(6.)).children(icon.map(|icon| chrome::small_icon(icon, 14., theme::faint()).flex_shrink_0()))
        .child(div().min_w_0().truncate().child(text))
}

pub(in crate::app) fn facts() -> Div {
    div().w_full().min_w_0().flex().flex_wrap().gap_x(px(16.)).gap_y(px(4.)).text_size(px(12.)).line_height(px(16.)).text_color(theme::muted())
}

/// O logo de um serviço de `assets/integrations`; marca desconhecida cai no ícone genérico.
pub(in crate::app) fn brand(name: &str) -> AnyElement {
    let color: Hsla = match name {
        "jira" => rgb(if theme::is_dark() { 0x6aa5ff } else { 0x2673e8 }).into(),
        "gitlab" => rgb(if theme::is_dark() { 0xfc7a3c } else { 0xe24329 }).into(),
        "github" => theme::text(),
        _ => return chrome::small_icon(IconName::Ticket, 16., theme::accent_text()).into_any_element(),
    };
    svg().path(format!("integrations/{name}.svg")).size(px(16.)).flex_shrink_0().text_color(color).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Room, grouped};

    #[test]
    fn thousands_follow_the_language() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!([grouped(0), grouped(999), grouped(1481), grouped(1_234_567)], ["0", "999", "1.481", "1.234.567"]);
        crate::i18n::english_in_this_thread(true);
        assert_eq!(grouped(1481), "1,481");
    }

    #[test]
    fn the_narrow_panel_starts_at_four_hundred() {
        assert!(Room::new(400.).narrow && !Room::new(401.).narrow);
        assert!(Room::new(300.).inner() < Room::new(300.).width - 24.);
    }
}
