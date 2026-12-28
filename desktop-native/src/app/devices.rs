//! Baixar o app do Hangar no celular: o QR de cada loja ao lado das telas do app.
use super::*;
use super::settings::{page_column_width, settings_box, SettingsPage};
use super::tutorials::cover;
use std::sync::LazyLock;

struct Store { name: &'static str, devices_key: &'static str, icon: &'static str, qr: LazyLock<Option<Arc<Image>>> }

static STORES: [Store; 2] = [
    Store { name: "App Store", devices_key: "devices_ios", icon: "stores/apple.svg",
        qr: LazyLock::new(|| qr_svg("https://apps.apple.com/app/id6843352272")) },
    Store { name: "Google Play", devices_key: "devices_android", icon: "stores/android.svg",
        qr: LazyLock::new(|| qr_svg("https://play.google.com/store/apps/details?id=br.dev.hangar")) },
];

/// As telas do app em português e em inglês: a conversa atrás, a pergunta na frente.
static SCREENS: LazyLock<[[Arc<Image>; 2]; 2]> = LazyLock::new(|| [
    [cover(include_bytes!("../../assets/phone-screens/done-pt.webp")), cover(include_bytes!("../../assets/phone-screens/ask-pt.webp"))],
    [cover(include_bytes!("../../assets/phone-screens/done-en.webp")), cover(include_bytes!("../../assets/phone-screens/ask-en.webp"))],
]);

/// Abaixo desta largura os celulares cobririam os QRs, mesmo com o de trás recolhido.
const PHONES_AT: f32 = 760.;
const HERO_HEIGHT: f32 = 452.;
const SCREEN_WIDTH: f32 = 200.;
const SCREEN_HEIGHT: f32 = SCREEN_WIDTH * 1110. / 540.;

fn qr_svg(text: &str) -> Option<Arc<Image>> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let svg = code.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build();
    Some(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
}

impl Hangar {
    pub(super) fn render_devices(&self, window: &Window) -> SettingsPage {
        let width = page_column_width(f32::from(window.viewport_size().width));
        // Na coluna que não chega à largura cheia, o celular de trás se recolhe sob o da frente e não encosta no texto.
        let tuck = (page_column_width(f32::MAX) - width).clamp(0., 80.);
        let [behind, front] = &SCREENS[crate::i18n::english() as usize];
        let accent = theme::accent();
        let stores = div().mt(px(28.)).flex().flex_wrap().gap(px(28.))
            .children(STORES.iter().map(store_block));
        let words = div().relative().p(px(32.)).flex().flex_col()
            .child(div().max_w(px(390.)).text_size(px(21.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(tr("devices_title")))
            .child(div().mt(px(8.)).max_w(px(390.)).text_size(px(13.5)).text_color(theme::muted()).whitespace_normal().child(tr("devices_about")))
            .child(stores);
        let hero = settings_box().relative()
            .when(width >= PHONES_AT, |el| el.h(px(HERO_HEIGHT))
                .child(div().absolute().inset_0().rounded(px(11.))
                    .bg(linear_gradient(100., linear_color_stop(accent.opacity(0.), 0.45), linear_color_stop(accent.opacity(0.10), 1.))))
                .child(phone(behind.clone()).right(px(192. - tuck)).top(px(84.)))
                .child(phone(front.clone()).right(px(28.)).top(px(36.))))
            .child(words);
        SettingsPage::new(self.page_top("settings_page_devices", tr("devices_lead")), hero)
    }
}

fn store_block(store: &Store) -> Div {
    div().flex().flex_col().gap(px(14.))
        .child(div().size(px(168.)).p(px(4.)).rounded(px(12.)).bg(gpui_kit::white()).children(store.qr.clone().map(|qr| img(qr).size_full())))
        .child(div().flex().items_center().gap(px(10.))
            .child(svg().path(store.icon).size(px(18.)).flex_shrink_0().text_color(theme::text()))
            .child(div().flex().flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(store.name))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(tr(store.devices_key)))))
}

/// Um celular com a tela do app; quem chama diz o lugar, e a borda de baixo do cartão o corta.
fn phone(screen: Arc<Image>) -> Div {
    div().absolute().p(px(6.)).rounded(px(31.)).border_1().border_color(theme::border_strong()).bg(gpui_kit::black())
        .shadow(vec![BoxShadow { color: hsla(0., 0., 0., if theme::palette_dark() { 0.5 } else { 0.25 }), offset: point(px(0.), px(22.)), blur_radius: px(44.), spread_radius: px(0.), inset: false }])
        .child(img(screen).w(px(SCREEN_WIDTH)).h(px(SCREEN_HEIGHT)).rounded(px(24.)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn every_store_has_a_qr_an_icon_and_a_name_for_the_device() {
        use gpui_kit::AssetSource;
        for store in &STORES {
            assert!(store.qr.is_some(), "{} sem QR", store.name);
            assert_ne!(tr(store.devices_key), store.devices_key, "{} sem tradução", store.devices_key);
            assert!(matches!(crate::AppAssets.load(store.icon), Ok(Some(_))), "{} fora do AppAssets", store.icon);
        }
    }
}
