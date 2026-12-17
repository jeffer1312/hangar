//! O vídeo de uma novidade (`video` do `GET /api/update/notes`): a prévia sem som que toca em laço no lugar da
//! animação do cartão, com a pílula "Assistir com som", e o clique que abre o vídeo inteiro no player do app.
use std::{cell::Cell, rc::Rc};

use gpui_kit::{base::Button as Press, component::Icon, prelude::FluentBuilder, *};
use gpui_kit::assets::IconName;
use serde::Deserialize;

use crate::{app::{chrome, tutorials}, i18n::tr_shared, theme, video::VideoPlayer};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct NewsVideo {
    pub(crate) url: String,
    pub(crate) preview: String,
    pub(crate) poster: String,
    /// Como a pílula mostra, `1:23`.
    pub(crate) duration: String,
}

/// Arquivo no site do Hangar, a mesma regra do servidor (`crates/hangar-docs`).
pub(crate) fn hosted_media(url: &str) -> bool {
    url.strip_prefix("https://hangar.dev.br/").is_some_and(|path| !path.is_empty()
        && path.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '@' | '\\' | '"' | '\'' | '<' | '>')))
}

const ICON_PLAY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M8 5.5v13l11-6.5z" fill="currentColor"/></svg>"#;

const KEY_CONTEXT: &str = "NewsVideo";

/// Enter no vídeo abre o player: sem isto o aviso em volta toma a tecla como "confirmar" e fecha.
pub(crate) fn key_bindings() -> [KeyBinding; 1] { [KeyBinding::new("enter", NoAction, Some(KEY_CONTEXT))] }

fn play_icon(size: f32) -> Icon { Icon::default().data(ICON_PLAY).size(px(size)).text_color(white()) }

/// A prévia no lugar da animação: largura do cartão, 16:9. Fora da área visível do aviso, ou com um player aberto por
/// cima, ela pausa; com "reduzir movimento" fica a capa com o play no centro. `runtime` baixa a capa; sem ele, fundo preto.
pub(crate) fn slot(id: &str, title: &str, video: &NewsVideo, runtime: Option<&tokio::runtime::Handle>, window: &mut Window, cx: &mut App) -> AnyElement {
    let still = cx.reduce_motion();
    let poster = runtime.and_then(|runtime| tutorials::poster(&video.poster, runtime, cx));
    // Pelo menos 15% à vista, como no desenho; medido na pintura, vale para o quadro seguinte.
    let visible = window.use_keyed_state(SharedString::from(format!("news-video-visible-{id}")), cx, |_, _| Rc::new(Cell::new(false)))
        .read(cx).clone();
    let player = (!still && hosted_media(&video.preview)).then(|| {
        let url = video.preview.clone();
        window.use_keyed_state(SharedString::from(format!("news-video-preview-{id}")), cx, move |_, cx| VideoPlayer::preview(url, cx))
    });
    if let Some(player) = &player {
        let run = visible.get() && !tutorials::playing();
        player.update(cx, |player, _| player.set_running(run));
    }
    let group = SharedString::from(format!("news-video-{id}"));
    let length = video.duration.as_str();
    let label = tr_shared("update_news_video_watch_label", &[("title", title), ("length", length)]);
    let (black, accent) = (black(), theme::accent());
    let open = { let (video, title) = (video.clone(), title.to_owned()); move |_: &ClickEvent, window: &mut Window, cx: &mut App| tutorials::play_news_video(&video, &title, window, cx) };
    // O fio do desenho é sombra, fora da caixa; a borda aqui fica dentro, e o recuo de 1 devolve o mesmo tamanho.
    let pill = div().absolute().left(px(10.)).bottom(px(10.)).flex().items_center().gap(px(8.)).pl(px(4.)).pr(px(10.)).py(px(4.))
        .rounded_full().border_1().border_color(white().opacity(0.12)).bg(black.opacity(0.6)).group_hover(group.clone(), |s| s.bg(black.opacity(0.75)))
        .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(white()).whitespace_nowrap()
        .child(div().relative().size(px(22.)).flex().items_center().justify_center()
            // Sem escala na GPUI: o círculo cresce 0,88 px de cada lado, os 8% do desenho.
            .child(div().absolute().inset_0().rounded_full().bg(accent)
                .group_hover(group.clone(), |s| s.top(px(-0.88)).bottom(px(-0.88)).left(px(-0.88)).right(px(-0.88))))
            .child(div().ml(px(1.)).child(play_icon(11.))))
        .child(tr_shared("update_news_video_watch", &[("length", length)]));
    let measure = canvas(move |bounds, window, _| {
        let shown = window.content_mask().bounds.intersect(&bounds);
        let now = shown.size.height >= bounds.size.height * 0.15 && shown.size.width > px(0.);
        if visible.get() != now { visible.set(now); window.refresh(); }
    }, |_, _, _, _| {}).absolute().top_0().left_0().size_full();
    let inset = relative(0.0075);
    let content = div().id(SharedString::from(format!("news-video-frame-{id}"))).absolute().inset_0().rounded(px(8.)).overflow_hidden().bg(black)
        // Sem escala na GPUI: apertado, o quadro recua 0,75% de cada lado, o 0,985 do desenho.
        .group_active(group.clone(), move |s| s.top(inset).bottom(inset).left(inset).right(inset))
        .children(poster.map(|image| img(image).absolute().inset_0().size_full().object_fit(ObjectFit::Cover)))
        .children(player.map(|player| div().absolute().inset_0().child(player)))
        .child(div().absolute().inset_0().opacity(0.9).group_hover(group.clone(), |s| s.opacity(1.))
            .bg(linear_gradient(180., linear_color_stop(black.opacity(0.), 0.55), linear_color_stop(black.opacity(0.55), 1.))))
        .child(div().absolute().inset_0().rounded(px(8.)).border_1().border_color(white().opacity(0.1)))
        .when(!still, |el| el.child(div().id(SharedString::from(format!("news-video-muted-{id}"))).absolute().top(px(10.)).right(px(10.))
            .size(px(26.)).rounded(px(7.)).flex().items_center().justify_center().bg(black.opacity(0.5))
            .child(chrome::small_icon(IconName::VolumeX, 14., white().opacity(0.85)))
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr_shared("update_news_video_muted", &[])).build(window, cx))))
        .when(still, |el| el.child(div().absolute().inset_0().flex().items_center().justify_center()
            .child(div().size(px(46.)).rounded_full().flex().items_center().justify_center().bg(black.opacity(0.55))
                .group_hover(group.clone(), move |s| s.bg(accent))
                .child(div().ml(px(2.)).child(play_icon(20.))))))
        .child(pill);
    Press::new(group.clone()).group(group).key_context(KEY_CONTEXT).relative().w_full().aspect_ratio(16. / 9.).rounded(px(8.)).cursor_pointer()
        .accessibility_label(label)
        .focus_visible(|s| s.border_2().border_color(theme::accent_focus()))
        .on_click(open)
        .child(content)
        .child(measure)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{Context, FocusHandle, Window, div, prelude::*};
    use gpui_kit::base::{Button as Press, actions::Confirm};

    struct InDialog { focus: FocusHandle, opened: bool, confirmed: bool }

    impl Render for InDialog {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().key_context("Dialog").on_action(cx.listener(|this, _: &Confirm, _, _| this.confirmed = true))
                .child(Press::new("video").key_context(super::KEY_CONTEXT).track_focus(&self.focus)
                    .on_click(cx.listener(|this, _, _, _| this.opened = true)).child("video"))
        }
    }

    #[gpui::test]
    fn enter_on_a_news_video_inside_a_dialog_opens_it_instead_of_confirming(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| { gpui_kit::init(cx); cx.bind_keys(super::key_bindings()); });
        let (view, cx) = cx.add_window_view(|_, cx| InDialog { focus: cx.focus_handle(), opened: false, confirmed: false });
        cx.update(|window, cx| {
            let _ = window.draw(cx);
            view.read(cx).focus.clone().focus(window, cx);
            let _ = window.draw(cx);
        });
        // O clique de teclado do botão sai na tecla solta; o "confirmar" do aviso, na apertada.
        let enter = gpui::Keystroke::parse("enter").unwrap();
        cx.simulate_event(gpui::KeyDownEvent { keystroke: enter.clone(), is_held: false, prefer_character_input: false, physical_digit: None });
        cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
        view.read_with(cx, |view, _| assert!(view.opened && !view.confirmed, "opened {} confirmed {}", view.opened, view.confirmed));
    }
}
