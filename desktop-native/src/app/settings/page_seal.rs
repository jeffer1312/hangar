//! O selo das páginas de Configurações: o quadrado com o degradê da área, a luz de cima, os arcos da marca em marca
//! d'água e o símbolo em branco. Na lista lateral fica só o símbolo, na cor da área.
use super::*;

/// A família de cor de uma página. As cores são da marca e valem em todo tema; só a da lista troca de tom no claro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SealArea { Graphite, Violet, Teal, Amber, Blue, Rose, Green, Sky, Lime }

impl SealArea {
    /// O tom claro (canto de cima à esquerda do selo), o escuro (canto de baixo à direita) e o da lista no tema escuro,
    /// como em `packages/core/src/settings-pages.json`.
    fn tones(self) -> (u32, u32, u32) {
        match self {
            SealArea::Graphite => (0x5B5F66, 0x2A2C31, 0xB3B7BF),
            SealArea::Violet => (0xA29BFF, 0x5B45D9, 0xA29BFF),
            SealArea::Teal => (0x46D3BF, 0x11807F, 0x46D3BF),
            SealArea::Amber => (0xF7B955, 0xDE6A26, 0xF7B955),
            SealArea::Blue => (0x62A8FF, 0x2D63E0, 0x62A8FF),
            SealArea::Rose => (0xFF8DA8, 0xD8436B, 0xFF8DA8),
            SealArea::Green => (0x5FD68A, 0x1F9A55, 0x5FD68A),
            SealArea::Sky => (0x5ED0F2, 0x1A8FC4, 0x5ED0F2),
            SealArea::Lime => (0xD4E45A, 0x8FA51C, 0xD4E45A),
        }
    }

    /// A cor do símbolo na lista: no tema claro o tom escuro, onde o claro some no fundo.
    pub(in crate::app) fn list_color(self) -> Hsla {
        let (_, dark, list_dark) = self.tones();
        rgb(if theme::palette_dark() { list_dark } else { dark }).into()
    }
}

/// O símbolo de uma página: um ícone do kit ou um desenho próprio de `assets/settings/`.
#[derive(Clone, Copy)]
pub(in crate::app) enum Glyph { Icon(IconName), Asset(&'static str) }

/// Quanto o desenho próprio cresce sobre o ícone do Lucide de mesmo tamanho: o Lucide tem respiro largo no quadro de 24.
const ASSET_WEIGHT: f32 = 1.125;
/// A partir deste lado o selo tem o canto mais aberto e leva a marca d'água; abaixo, ela vira ruído.
const FULL_SEAL: f32 = 40.;

impl Glyph {
    /// O símbolo ocupando o lugar de um ícone de lado `size`; o desenho próprio sai maior, centrado no mesmo lugar.
    pub(in crate::app) fn render(self, size: f32, color: Hsla) -> AnyElement {
        match self {
            Glyph::Icon(icon) => chrome::small_icon(icon, size, color).into_any_element(),
            Glyph::Asset(path) => div().size(px(size)).flex_shrink_0().flex().items_center().justify_center()
                .child(svg().path(path).size(px(size * ASSET_WEIGHT)).flex_shrink_0().text_color(color)).into_any_element(),
        }
    }
}

/// O selo no topo da página, com lado `size`; as medidas do desenho são frações do lado de 64.
pub(in crate::app) fn seal(area: SealArea, glyph: Glyph, size: f32) -> Div {
    let unit = size / 64.;
    let radius = px(unit * if size >= FULL_SEAL { 15. } else { 13.5 });
    let (light, dark, _) = area.tones();
    let ink = hsla(0., 0., 1., 1.);
    // Os arcos ficam no canto de baixo à direita, cortados pelo selo.
    let watermark = (size >= FULL_SEAL).then(|| svg().path(crate::HANGAR_MARK).absolute().left(px(30. * unit)).top(px(30. * unit))
        .size(px(60. * unit)).text_color(ink.opacity(0.09)));
    let layer = || div().absolute().inset_0().rounded(radius);
    div().relative().size(px(size)).flex_shrink_0().rounded(radius).overflow_hidden()
        .bg(linear_gradient(135., linear_color_stop(rgb(light), 0.), linear_color_stop(rgb(dark), 1.)))
        // No tema claro a sombra cheia do desenho vira um borrão cinza em volta; metade basta para descolar do fundo.
        .shadow(vec![BoxShadow { color: hsla(0., 0., 0., if theme::palette_dark() { 0.4 } else { 0.2 }), offset: point(px(0.), px(8. * size / 60.)), blur_radius: px(16. * size / 60.), spread_radius: px(0.), inset: false }])
        .children(watermark)
        .child(layer().bg(linear_gradient(180., linear_color_stop(ink.opacity(0.26), 0.), linear_color_stop(ink.opacity(0.), 0.5))))
        .child(layer().border_1().border_color(ink.opacity(0.16)))
        .child(layer().flex().items_center().justify_center().child(glyph.render(size * 0.5, ink)))
}

#[cfg(test)]
mod tests {
    use super::super::Page;
    use super::{Glyph, SealArea};
    use serde_json::Value;

    // O app Expo lê a mesma tabela: página, área, ícone ou cor diferente aqui faz os dois apps divergirem.
    #[test]
    fn pages_and_areas_match_the_shared_table() {
        let table: Value = serde_json::from_str(include_str!("../../../../packages/core/src/settings-pages.json")).unwrap();
        let hex = |v: &Value| u32::from_str_radix(v.as_str().unwrap().trim_start_matches('#'), 16).unwrap();
        let area_key = |area: SealArea| format!("{area:?}").to_lowercase();
        for page in Page::sections() {
            let row = &table["pages"][page.key()];
            assert_eq!(row["area"].as_str(), Some(area_key(page.area()).as_str()), "área de {}", page.key());
            let icon = match page.icon() {
                Glyph::Icon(icon) => icon.path().trim_start_matches("icons/").trim_end_matches(".svg").to_owned(),
                Glyph::Asset(crate::GLYPH_MEMORY) => "custom:memory".into(),
                Glyph::Asset(crate::GLYPH_INTEGRATIONS) => "custom:integrations".into(),
                Glyph::Asset(crate::GLYPH_ASSISTANT) => "custom:assistant".into(),
                Glyph::Asset(crate::HANGAR_MARK) => "custom:hangar".into(),
                Glyph::Asset(other) => other.into(),
            };
            assert_eq!(row["icon"].as_str(), Some(icon.as_str()), "ícone de {}", page.key());
            let colors = &table["areas"][area_key(page.area())];
            assert_eq!(page.area().tones(), (hex(&colors["c1"]), hex(&colors["c2"]), hex(&colors["list_dark"])), "cores de {}", page.key());
        }
        assert_eq!(table["pages"].as_object().unwrap().len(), Page::sections().count(), "página na tabela sem par no app");
    }
}
