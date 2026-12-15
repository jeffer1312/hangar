//! O catálogo e as capas vêm com o app. Só o vídeo escolhido usa a rede.
use std::sync::LazyLock;

use super::*;
use super::machines::enter_to_focused;
use crate::video::VideoPlayer;

struct Tutorial {
    anchor: &'static str,
    title: &'static str,
    duration: &'static str,
    media: &'static str,
    cover: LazyLock<Arc<Image>>,
}

static INSTALL: Tutorial = Tutorial {
    anchor: "tutorial-install", title: "tutorials_install", duration: "0:38",
    media: "https://hangar.dev.br/assets/media/tutorials/install-v1-horizontal.mp4",
    cover: LazyLock::new(|| cover(include_bytes!("../../../site/media/tutorials/install-v1.webp"))),
};
static CHAT: Tutorial = Tutorial {
    anchor: "tutorial-first-chat", title: "tutorials_first_chat", duration: "0:36",
    media: "https://hangar.dev.br/assets/media/tutorials/first-chat-v1-horizontal.mp4",
    cover: LazyLock::new(|| cover(include_bytes!("../../../site/media/tutorials/first-chat-v1.webp"))),
};
static CONNECT: Tutorial = Tutorial {
    anchor: "tutorial-connect", title: "tutorials_connect", duration: "0:42",
    media: "https://hangar.dev.br/assets/media/tutorials/connect-v1-horizontal.mp4",
    cover: LazyLock::new(|| cover(include_bytes!("../../../site/media/tutorials/connect-v1.webp"))),
};
const VIDEOS: [&Tutorial; 3] = [&INSTALL, &CHAT, &CONNECT];

pub(super) fn install() -> Button { INSTALL.shortcut() }
pub(super) fn connect() -> Button { CONNECT.shortcut() }

impl Hangar {
    pub(super) fn first_chat_tutorial(&self) -> Option<Div> {
        (self.session_count() == 0).then(|| {
            div().flex().justify_center().child(popup::anchor(
                div().relative().child(CHAT.shortcut()), crate::tour::anchors::TUTORIAL_FIRST_CHAT,
            ))
        })
    }
}

pub(super) fn open_gallery(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, window, _| {
        let width = (f32::from(window.viewport_size().width) - 48.).clamp(240., 940.);
        popup::dialog(dialog).w(px(width)).title(tr_shared("tutorials_all", &[])).on_ok(enter_to_focused)
            .children(cards("", width - 42.))
    });
}

pub(super) fn cards(search: &str, width: f32) -> Option<Div> {
    let query = settings::fold(search);
    let columns = if width < 420. { 1 } else if width < 650. { 2 } else { 3 };
    let mut grid = div().w_full().grid().grid_cols(columns).gap_3();
    let mut found = false;
    for video in VIDEOS {
        let title = video.label();
        if !query.is_empty() && !settings::fold(&title).contains(&query) { continue; }
        found = true;
        grid = grid.child(Button::new(video.anchor).ghost().w_full().min_w_0().h_auto().p_0()
            .accessibility_label(format!("{title} · {}", video.duration))
            .child(video.tile(false))
            .on_click(move |_, window, cx| video.play(window, cx)));
    }
    found.then_some(grid)
}

pub(crate) fn preview_tile(selected: bool) -> Div { CHAT.tile(selected) }

fn cover(bytes: &[u8]) -> Arc<Image> { Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())) }

impl Tutorial {
    fn label(&self) -> String { tr_shared(self.title, &[]) }

    fn shortcut(&'static self) -> Button {
        Button::new(self.anchor).ghost().small().icon(IconName::Play).label(self.label())
            .on_click(move |_, window, cx| self.play(window, cx))
    }

    fn tile(&self, selected: bool) -> Div {
        let cover = Arc::clone(&self.cover);
        let picture = div().relative().w_full().aspect_ratio(16. / 9.).overflow_hidden()
            .child(img(cover).absolute().size_full().object_fit(ObjectFit::Contain))
            .child(div().absolute().bottom_2().right_2().rounded_md().px_2().py(px(2.))
                .bg(theme::popup_fill(theme::raised())).text_color(theme::text()).text_xs().child(self.duration));
        let caption = div().w_full().px_3().py_2().flex().gap_2().items_center()
            .child(chrome::small_icon(IconName::Play, 16., theme::accent()))
            .child(div().flex_1().min_w_0().text_sm().text_color(theme::text()).whitespace_normal().child(self.label()));
        div().w_full().min_w_0().flex().flex_col().overflow_hidden().rounded_lg().border_1()
            .border_color(if selected { theme::accent() } else { theme::glass_border() })
            .bg(if selected { theme::hover() } else { theme::inset() })
            .hover(|s| s.bg(theme::hover()).border_color(theme::accent()))
            .child(picture).child(caption)
    }

    fn play(&'static self, window: &mut Window, cx: &mut App) {
        let player = cx.new(|cx| VideoPlayer::tutorial(self.media, cx));
        let focus = player.read(cx).focus();
        window.open_dialog(cx, move |dialog, window, _| {
            let viewport = window.viewport_size();
            let available = (f32::from(viewport.height) - 206.).max(100.);
            let width = (f32::from(viewport.width) - 88.).min(available * 16. / 9.).max(180.);
            let height = width * 9. / 16. + crate::video::CONTROLS_H + 8.;
            let closed = player.clone();
            let site = Button::new("tutorial-site").ghost().small().icon(IconName::ExternalLink)
                .label(tr("tutorial_site")).on_click(move |_, _, cx| {
                    let lang = if crate::i18n::english() { "en/" } else { "" };
                    cx.open_url(&format!("https://hangar.dev.br/{lang}#{}", self.anchor));
                });
            popup::dialog(dialog).w(px(width + 42.)).margin_top(px(((f32::from(viewport.height) - height - 130.) / 2.).max(8.)))
                .title(self.label()).on_ok(enter_to_focused)
                .child(div().w_full().h(px(height)).child(player.clone()))
                .footer(site)
                .on_close(move |_, window, cx| closed.update(cx, |player, cx| player.release(window, cx)))
        });
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
    }
}
