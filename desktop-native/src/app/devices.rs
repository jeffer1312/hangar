//! Instalar o app do Hangar no Android: o QR do APK e o print de cada toque.
use super::*;
use super::settings::{settings_box, SettingsPage};

pub(super) const APK_URL: &str = "https://github.com/jeffer1312/hangar/releases/download/mobile-latest/hangar.apk";
/// Pasta dos prints no `AppAssets`; o arquivo é o `image` do passo.
const ASSET_DIR: &str = "install-guide/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GuideStep { pub(super) image: &'static str, pub(super) title_key: &'static str, pub(super) why_key: &'static str }

macro_rules! step {
    ($id:literal, $image:literal) => { GuideStep { image: $image, title_key: concat!("devices_", $id), why_key: concat!("devices_", $id, "_why") } };
}

pub(super) const ANDROID: [GuideStep; 20] = [
    step!("a01", "android-01-abrir-navegador.png"), step!("a02", "android-02-baixando.png"), step!("a03", "android-03-abrir-arquivo.png"),
    step!("a04", "android-04-aviso-fonte.png"), step!("a05", "android-05-permitir-fonte.png"), step!("a06", "android-06-instalar.png"),
    step!("a07", "android-07-instalando.png"), step!("a08", "android-08-abrir-app.png"), step!("a09", "android-09-app-aberto.png"),
    step!("a10", "android-10-deslizar-para-cima.png"), step!("a11", "android-11-abrir-configuracoes.png"), step!("a12", "android-12-apps.png"),
    step!("a13", "android-13-hangar.png"), step!("a14", "android-14-notificacoes.png"), step!("a15", "android-15-ligar-notificacoes.png"),
    step!("a16", "android-16-voltar.png"), step!("a17", "android-17-uso-da-bateria.png"), step!("a18", "android-18-segundo-plano.png"),
    step!("a19", "android-19-sem-restricoes.png"), step!("a20", "android-20-pronto.png"),
];

fn qr_svg(text: &str) -> Option<Arc<Image>> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let svg = code.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build();
    Some(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
}

#[derive(Default)]
pub(in crate::app) struct Devices {
    qr: Option<Arc<Image>>,
    /// O print aberto em tamanho maior; um clique no print abre e fecha.
    enlarged: Option<&'static str>,
}

impl Hangar {
    pub(super) fn render_devices(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        let header = self.page_top("settings_page_devices", tr("devices_lead"));
        if self.devices.qr.is_none() { self.devices.qr = qr_svg(APK_URL); }
        let body = div().flex().flex_col()
            .child(settings_box().child(qr_block(self.devices.qr.clone(), tr("devices_apk_qr"), APK_URL)))
            .child(self.heading("devices_android_steps"))
            .child(steps_box(&ANDROID, self.devices.enlarged, cx));
        SettingsPage::new(header, body)
    }
}

fn qr_block(qr: Option<Arc<Image>>, label: String, link: &str) -> Div {
    div().p_4().flex().items_center().gap(px(16.))
        .child(div().flex_shrink_0().size(px(168.)).p(px(8.)).rounded(px(10.)).bg(gpui_kit::white())
            .children(qr.map(|qr| img(qr).size_full())))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).whitespace_normal().child(label))
            .child(div().font_family(theme::MONO).text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(link.to_owned())))
}

/// Uma linha por passo: número, o que tocar, o porquê e o print à direita, pequeno até o clique.
fn steps_box(steps: &[GuideStep], enlarged: Option<&'static str>, cx: &mut Context<Hangar>) -> Div {
    settings_box().children(steps.iter().enumerate().map(|(n, step)| {
        let image = step.image;
        let (w, h) = if enlarged == Some(image) { (440., 640.) } else { (150., 216.) };
        let shot = div().id(SharedString::from(format!("devices-shot-{image}"))).flex_shrink_0().w(px(w)).h(px(h)).cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.devices.enlarged = if this.devices.enlarged == Some(image) { None } else { Some(image) };
                cx.notify();
            }))
            .child(img(format!("{ASSET_DIR}{image}")).size_full().object_fit(ObjectFit::Contain));
        div().when(n > 0, |el| el.border_t_1().border_color(theme::border())).px_4().py(px(14.)).flex().items_start().gap(px(14.))
            .child(div().size(px(24.)).flex_shrink_0().rounded_full().bg(theme::accent_dim()).flex().items_center().justify_center()
                .text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).child((n + 1).to_string()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).whitespace_normal().child(tr(step.title_key)))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr(step.why_key))))
            .child(shot)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn devices_every_key_has_both_translations() {
        let dicts = [include_str!("../../../messages/pt.json"), include_str!("../../../messages/en.json")]
            .map(|s| serde_json::from_str::<serde_json::Map<String, Value>>(s).unwrap());
        let mut keys: Vec<&str> = ANDROID.iter().flat_map(|s| [s.title_key, s.why_key]).collect();
        keys.extend(["settings_page_devices", "devices_lead", "devices_apk_qr", "devices_android_steps"]);
        let missing: Vec<&&str> = keys.iter().filter(|k| dicts.iter().any(|d| !d.contains_key(&format!("native_{k}")))).collect();
        assert!(missing.is_empty(), "sem native_* em pt.json/en.json: {missing:?}");
    }

    #[test]
    fn devices_every_image_exists() {
        use gpui_kit::AssetSource;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("install-guide");
        for step in ANDROID {
            assert!(dir.join(step.image).is_file(), "{} não existe em assets/install-guide", step.image);
            assert!(matches!(crate::AppAssets.load(&format!("{ASSET_DIR}{}", step.image)), Ok(Some(_))), "{} fora do AppAssets", step.image);
        }
    }
}
