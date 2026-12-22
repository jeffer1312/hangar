//! O mostrador de 24 h, a pílula e os botões do modo noite: só desenho, o mesmo no popover e na novidade.
use super::*;

/// O desenho do mostrador tem 230 pontos de lado; `k` é quanto vale cada um na tela.
const SIDE: f32 = 230.;
const TRACK: f32 = 94.;

/// Minutos do dia. `now` só com o modo ligado: o pedaço que já passou fica apagado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dial {
    pub(crate) start: f32,
    pub(crate) now: Option<f32>,
    pub(crate) end: f32,
    /// Quanto do arco já cresceu na abertura, de 0 a 1.
    pub(crate) grown: f32,
}

impl Dial {
    /// Os arcos `(começo, tamanho)` em voltas: o período inteiro e o que falta dele.
    fn arcs(self) -> ((f32, f32), (f32, f32)) {
        let start = calc::dial_turn(self.start);
        let whole = calc::dial_share(self.start, self.end) * self.grown;
        let gone = self.now.map_or(0., |now| calc::dial_share(self.start, now));
        ((start, whole), (start + gone, (whole - gone).max(0.)))
    }
}

/// O mostrador com `side` de lado: `top` é a linha miúda acima do valor do meio.
pub(crate) fn dial_view(dial: Dial, side: f32, top: Option<String>, value: String) -> Div {
    let k = side / SIDE;
    let ((start, whole), (left_from, left)) = dial.arcs();
    let on = dial.now.is_some();
    let ink = theme::on_accent();
    let place = move |radius: f32, turn: f32| {
        let angle = std::f32::consts::TAU * turn - std::f32::consts::FRAC_PI_2;
        (radius * k * angle.cos(), radius * k * angle.sin())
    };
    let paint = canvas(|_, _, _| (), move |bounds, _, window, _| {
        let center = bounds.center();
        let at = |radius: f32, turn: f32| { let (x, y) = place(radius, turn); point(center.x + px(x), center.y + px(y)) };
        let disc = |radius: f32| Bounds::centered_at(center, size(px(radius * 2. * k), px(radius * 2. * k)));
        chrome::paint_ring_on(bounds, (TRACK * 2. + 30.) * k, 30. * k, theme::night_track(), &[], window);
        let arcs = if on { vec![(start, whole, theme::night_past()), (left_from, left, theme::accent())] } else { vec![(start, whole, theme::accent())] };
        chrome::paint_ring_on(bounds, (TRACK * 2. + 26.) * k, 26. * k, transparent_black(), &arcs, window);
        window.paint_quad(fill(disc(74.), theme::night_face()).corner_radii(px(74. * k)));
        // As 48 meias horas num traçado só; as de cada duas horas entram um pouco mais.
        let mut ticks = PathBuilder::stroke(px(1.));
        for i in 0..48 {
            let turn = i as f32 / 48.;
            ticks.move_to(at(70., turn));
            ticks.line_to(at(if i % 4 == 0 { 65. } else { 67. }, turn));
        }
        if let Ok(path) = ticks.build() { window.paint_path(path, theme::faint().opacity(0.6)); }
        let dot = Bounds::centered_at(at(TRACK, start + whole), size(px(10. * k), px(10. * k)));
        window.paint_quad(fill(dot, ink).corner_radii(px(5. * k)));
    }).absolute().top_0().left_0().size_full();
    let hour = |turn: f32, text: &'static str| {
        let (x, y) = place(52., turn);
        div().absolute().left(px(side / 2. + x - 18.)).top(px(side / 2. + y - 8.)).w(px(36.)).h(px(16.)).flex().items_center().justify_center()
            .text_size(px(12.5 * k)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(text)
    };
    let (moon_x, moon_y) = place(TRACK, start);
    let moon = 16.3 * k;
    div().relative().size(px(side)).flex_shrink_0().font_features(tabular())
        .child(paint)
        .children([hour(0., "0h"), hour(0.25, "6h"), hour(0.5, "12h"), hour(0.75, "18h")])
        .when(!on, |el| el.child(div().absolute().left(px(side / 2. + moon_x - moon / 2.)).top(px(side / 2. + moon_y - moon / 2.))
            .child(chrome::small_icon(IconName::Moon, moon, ink))))
        .child(div().absolute().top_0().left_0().size_full().flex().flex_col().items_center().justify_center()
            .children(top.map(|text| div().text_size(px(11.5 * k)).line_height(px(15. * k)).text_color(theme::muted()).child(text)))
            .child(div().text_size(px(17. * k)).line_height(px(21. * k)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(value)))
}

/// A lua e a hora do fim: o miolo da pílula da barra do topo.
pub(crate) fn pill_face(label: String) -> Div {
    div().flex().items_center().gap(px(6.)).text_size(px(12.5)).font_features(tabular()).text_color(theme::accent_text())
        .child(chrome::small_icon(IconName::Moon, 14., theme::accent_text())).child(label)
}

/// Botão em pílula do modo noite: o principal na cor de destaque, os outros neutros.
pub(super) fn night_button(id: impl Into<ElementId>, label: String, primary: bool, enabled: bool, cx: &App) -> Button {
    let (rest, over) = if primary { (theme::accent(), theme::accent().opacity(0.88)) } else { (theme::text().opacity(0.1), theme::text().opacity(0.16)) };
    let ink = if primary { theme::on_accent() } else { theme::text() };
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(rest).foreground(ink).hover(over).active(over))
        .h(px(36.)).px(px(14.)).rounded_full().flex_shrink_0().disabled(!enabled).when(!enabled, |el| el.opacity(0.5))
        .accessibility_label(label.clone())
        .child(div().text_size(px(14.)).text_color(ink).when(primary, |el| el.font_weight(FontWeight::SEMIBOLD)).child(label))
}

/// Botão redondo do cabeçalho do popover.
pub(super) fn round_button(id: &'static str, icon: IconName, label: String, cx: &App) -> Button {
    let (rest, over) = (theme::text().opacity(0.08), theme::text().opacity(0.14));
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(rest).foreground(theme::text()).hover(over).active(over))
        .icon(chrome::small_icon(icon, 15., theme::text())).size(px(30.)).rounded_full().flex_shrink_0().accessibility_label(label)
}

/// Algarismos da mesma largura: a hora e a contagem não dançam.
pub(super) fn tabular() -> FontFeatures { FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])) }

/// "fora do modo", na linha da sessão que ficou de fora da noite.
pub(in crate::app) fn outside_tag() -> Div {
    div().flex_shrink_0().text_size(px(11.5)).text_color(theme::faint()).child(tr_shared("night_outside_short", &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn near(a: f32, b: f32) -> bool { (a - b).abs() < 1e-4 }

    #[test]
    fn what_is_left_starts_where_the_past_stops() {
        // 23:40 às 06:00, às 02:00.
        let dial = Dial { start: 1420., now: Some(120.), end: 360., grown: 1. };
        let ((start, whole), (from, left)) = dial.arcs();
        assert!(near(whole, 380. / 1440.) && near(from, start + 140. / 1440.) && near(left, 240. / 1440.));
        let ((_, whole), (_, left)) = Dial { now: None, ..dial }.arcs();
        assert!(near(whole, left), "desligado, o arco inteiro ainda falta");
    }

    #[test]
    fn the_arc_grows_from_the_start() {
        let dial = Dial { start: 1420., now: Some(120.), end: 360., grown: 0.25 };
        let ((_, whole), (_, left)) = dial.arcs();
        assert!(near(whole, 95. / 1440.) && left == 0., "o que falta só aparece depois do que passou");
    }
}
