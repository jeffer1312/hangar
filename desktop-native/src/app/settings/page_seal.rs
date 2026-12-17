//! O selo das páginas de Configurações: o quadrado com o degradê da área, a luz de cima, os arcos da marca em marca
//! d'água e o símbolo em branco. Na lista lateral fica só o símbolo, na cor da área.
use super::*;

/// A família de cor de uma página. As cores são da marca e valem em todo tema; só a da lista troca de tom no claro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SealArea { Graphite, Violet, Teal, Amber, Blue, Rose, Green, Sky, Lime }

impl SealArea {
    /// O tom claro (canto de cima à esquerda do selo) e o escuro (canto de baixo à direita).
    fn tones(self) -> (u32, u32) {
        match self {
            SealArea::Graphite => (0x5B5F66, 0x2A2C31),
            SealArea::Violet => (0xA29BFF, 0x5B45D9),
            SealArea::Teal => (0x46D3BF, 0x11807F),
            SealArea::Amber => (0xF7B955, 0xDE6A26),
            SealArea::Blue => (0x62A8FF, 0x2D63E0),
            SealArea::Rose => (0xFF8DA8, 0xD8436B),
            SealArea::Green => (0x5FD68A, 0x1F9A55),
            SealArea::Sky => (0x5ED0F2, 0x1A8FC4),
            SealArea::Lime => (0xD4E45A, 0x8FA51C),
        }
    }

    /// A cor do símbolo na lista: o tom claro no tema escuro e o escuro no claro, onde o claro some no fundo. O grafite
    /// claro também some no fundo escuro, por isso clareia.
    pub(in crate::app) fn list_color(self) -> Hsla {
        let (light, dark) = self.tones();
        let tone = if !theme::is_dark() { dark } else if self == SealArea::Graphite { 0xB3B7BF } else { light };
        rgb(tone).into()
    }
}

/// O símbolo de uma página: um ícone do kit ou um desenho próprio de `assets/settings/`.
#[derive(Clone, Copy)]
pub(in crate::app) enum Glyph { Icon(IconName), Asset(&'static str) }

impl Glyph {
    /// Os desenhos próprios vêm no quadro 2 2 20 20, mais justo que o do Lucide: no mesmo tamanho, pesam como os ícones.
    pub(in crate::app) fn render(self, size: f32, color: Hsla) -> AnyElement {
        match self {
            Glyph::Icon(icon) => chrome::small_icon(icon, size, color).into_any_element(),
            Glyph::Asset(path) => svg().path(path).size(px(size)).flex_shrink_0().text_color(color).into_any_element(),
        }
    }
}

/// O selo no topo da página, com lado `size`; as medidas do desenho são frações do lado de 64.
pub(in crate::app) fn seal(area: SealArea, glyph: Glyph, size: f32) -> Div {
    let unit = size / 64.;
    let radius = px(unit * if size >= 40. { 15. } else { 13.5 });
    let (light, dark) = area.tones();
    let ink = hsla(0., 0., 1., 1.);
    // Os arcos ficam no canto de baixo à direita, cortados pelo selo; pequeno demais, viram ruído.
    let watermark = (size >= 40.).then(|| svg().path(crate::HANGAR_MARK).absolute().left(px(30. * unit)).top(px(30. * unit))
        .size(px(60. * unit)).text_color(ink.opacity(0.09)));
    let symbol = match glyph { Glyph::Icon(_) => size * 0.5, Glyph::Asset(_) => size * 30. / 64. };
    let layer = || div().absolute().inset_0().rounded(radius);
    div().relative().size(px(size)).flex_shrink_0().rounded(radius).overflow_hidden()
        .bg(linear_gradient(135., linear_color_stop(rgb(light), 0.), linear_color_stop(rgb(dark), 1.)))
        // No tema claro a sombra cheia do desenho vira um borrão cinza em volta; metade basta para descolar do fundo.
        .shadow(vec![BoxShadow { color: hsla(0., 0., 0., if theme::is_dark() { 0.4 } else { 0.2 }), offset: point(px(0.), px(8. * size / 60.)), blur_radius: px(16. * size / 60.), spread_radius: px(0.), inset: false }])
        .children(watermark)
        .child(layer().bg(linear_gradient(180., linear_color_stop(ink.opacity(0.26), 0.), linear_color_stop(ink.opacity(0.), 0.5))))
        .child(layer().border_1().border_color(ink.opacity(0.16)))
        .child(layer().flex().items_center().justify_center().child(glyph.render(symbol, ink)))
}
