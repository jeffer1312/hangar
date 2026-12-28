//! O catálogo e as capas vêm com o app. Só o vídeo escolhido usa a rede. Aqui também mora o player dos vídeos das
//! novidades e dos "Como funciona" da Memória e do Assistente: o mesmo diálogo dos tutoriais.
use std::{cell::RefCell, sync::LazyLock};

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

/// O vídeo "Como funciona" da Memória: a página dela e a novidade que o anuncia abrem este.
pub(crate) const MEMORY_VIDEO: &str = "https://hangar.dev.br/assets/media/tutorials/memoria-como-funciona-v1.mp4";
pub(crate) const MEMORY_POSTER: &str = "https://hangar.dev.br/assets/media/tutorials/memoria-como-funciona-v1.jpg";
const MEMORY_YOUTUBE: &str = "https://youtu.be/tScNxM7tiRE";
pub(crate) const MEMORY_LENGTH: &str = "1:23";
/// A capa vem com o app: o cartão da Memória aparece igual sem rede.
pub(crate) static MEMORY_COVER: LazyLock<Arc<Image>> = LazyLock::new(||
    Arc::new(Image::from_bytes(ImageFormat::Jpeg, include_bytes!("../../../site/media/tutorials/memoria-como-funciona-v1.jpg").to_vec())));

/// O vídeo "Como funciona" do Assistente: Configurações › Assistente e a novidade que o anuncia abrem este.
pub(crate) const ASSISTANT_VIDEO: &str = "https://hangar.dev.br/assets/media/tutorials/assistente-como-funciona-v1.mp4";
pub(crate) const ASSISTANT_POSTER: &str = "https://hangar.dev.br/assets/media/tutorials/assistente-como-funciona-v1.jpg";
const ASSISTANT_YOUTUBE: &str = "https://youtu.be/rtLHK6fasVM";
pub(crate) static ASSISTANT_COVER: LazyLock<Arc<Image>> = LazyLock::new(||
    Arc::new(Image::from_bytes(ImageFormat::Jpeg, include_bytes!("../../../site/media/tutorials/assistente-como-funciona-v1.jpg").to_vec())));

/// Um vídeo de "Como funciona" numa página das Configurações: a capa, a duração, os textos (chaves) e o que o abre.
/// `id` prefixa os ids dos botões e das animações.
pub(crate) struct Clip {
    pub(crate) id: &'static str,
    pub(crate) cover: &'static LazyLock<Arc<Image>>,
    pub(crate) length: &'static str,
    pub(crate) caption: &'static str,
    pub(crate) label: &'static str,
    pub(crate) pill: &'static str,
    pub(crate) pill_label: &'static str,
    pub(crate) play: fn(&mut Window, &mut App),
}

pub(crate) static MEMORY_CLIP: Clip = Clip { id: "memory-page", cover: &MEMORY_COVER, length: MEMORY_LENGTH,
    caption: "memory_page_video_caption", label: "memory_page_video_label", pill: "memory_page_video_pill",
    pill_label: "memory_page_video_pill_label", play: play_memory_video };
pub(crate) static ASSISTANT_CLIP: Clip = Clip { id: "assistant-page", cover: &ASSISTANT_COVER, length: "2:13",
    caption: "assistant_page_video_caption", label: "assistant_page_video_label", pill: "assistant_page_video_pill",
    pill_label: "assistant_page_video_pill_label", play: play_assistant_video };

thread_local! {
    /// O player aberto por aqui: a prévia da novidade embaixo dele para de tocar. Fraco porque o diálogo pode sumir sem
    /// passar pelo `on_close` (`close_all_dialogs`); o player vai junto com ele.
    static PLAYING: RefCell<Option<WeakEntity<VideoPlayer>>> = const { RefCell::new(None) };
    /// Capas baixadas, por endereço; `None` enquanto baixa ou depois de falhar (fica o fundo preto).
    static POSTERS: RefCell<HashMap<String, Option<Arc<Image>>>> = RefCell::default();
}

pub(super) fn install() -> Button { INSTALL.shortcut() }
pub(super) fn connect() -> Button { CONNECT.shortcut() }

/// O carrossel da instalação, na ordem do desenho: primeira conversa, Connect, instalação.
const SETUP_VIDEOS: [&Tutorial; 3] = [&CHAT, &CONNECT, &INSTALL];

/// Só a capa 16:9 com a pílula de duração no canto inferior esquerdo (mock `.vid .cv` / `.carousel .cv`).
pub(super) fn setup_video_cover(n: usize) -> Button {
    let tutorial = SETUP_VIDEOS[n % SETUP_VIDEOS.len()];
    let title = tutorial.label();
    let cover = Arc::clone(&tutorial.cover);
    let pill = div().absolute().left_3().bottom_3().flex().items_center().gap(px(7.))
        .rounded_full().bg(gpui::black().opacity(0.67)).pl(px(7.)).pr(px(11.)).py(px(5.))
        .child(div().size(px(20.)).rounded_full().bg(gpui::white()).flex().items_center().justify_center().pl(px(1.))
            .child(chrome::small_icon(IconName::Play, 10., gpui::black())))
        .child(div().text_xs().text_color(gpui::white()).child(tutorial.duration));
    let picture = div().relative().w_full().aspect_ratio(16. / 9.).overflow_hidden()
        .child(img(cover).absolute().size_full().object_fit(ObjectFit::Cover))
        .child(pill);
    Button::new(SharedString::from(format!("setup-cover-{}-{}", n, tutorial.anchor))).ghost().w_full().min_w_0().h_auto().p_0()
        .accessibility_label(format!("{title} · {}", tutorial.duration)).child(picture)
        .on_click(move |_, window, cx| tutorial.play(window, cx))
}

/// O "Veja em 36 segundos" de "Tudo pronto": a primeira conversa direto no player.
pub(super) fn play_first_chat(window: &mut Window, cx: &mut App) { CHAT.play(window, cx) }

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

pub(super) fn cover(bytes: &[u8]) -> Arc<Image> { Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())) }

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
        let lang = if crate::i18n::english() { "en/" } else { "" };
        let site = (tr("tutorial_site"), format!("https://hangar.dev.br/{lang}#{}", self.anchor));
        open_player(self.media, self.label(), Some(site), window, cx);
    }
}

/// O vídeo num diálogo, com os controles do player. `link`: o botão do rodapé (texto e endereço que ele abre).
fn open_player(url: impl Into<std::ffi::OsString>, title: String, link: Option<(String, String)>, window: &mut Window, cx: &mut App) {
    // Sem a libmpv o diálogo só diria que falta instalar algo: o mesmo vídeo toca no navegador.
    if let Some((_, page)) = link.as_ref().filter(|_| !hangar_video::Library::available()) { return cx.open_url(page); }
    let player = cx.new(|cx| VideoPlayer::tutorial(url, cx));
    let focus = player.read(cx).focus();
    PLAYING.set(Some(player.downgrade()));
    window.open_dialog(cx, move |dialog, window, _| {
        let viewport = window.viewport_size();
        let available = (f32::from(viewport.height) - 206.).max(100.);
        let width = (f32::from(viewport.width) - 88.).min(available * 16. / 9.).max(180.);
        let height = width * 9. / 16. + crate::video::CONTROLS_H + 8.;
        let closed = player.clone();
        let dialog = popup::dialog(dialog).w(px(width + 42.)).margin_top(px(((f32::from(viewport.height) - height - 130.) / 2.).max(8.)))
            .title(title.clone()).on_ok(enter_to_focused)
            .child(div().w_full().h(px(height)).child(player.clone()))
            .on_close(move |_, window, cx| {
                PLAYING.with_borrow_mut(|open| if open.as_ref().is_some_and(|open| open.entity_id() == closed.entity_id()) { *open = None });
                closed.update(cx, |player, cx| player.release(window, cx));
            });
        match link.clone() {
            Some((label, url)) => dialog.footer(Button::new("video-link").ghost().small().icon(IconName::ExternalLink).label(label)
                .on_click(move |_, _, cx| cx.open_url(&url))),
            None => dialog,
        }
    });
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
}

/// Há um player de vídeo aberto por cima da janela.
pub(crate) fn playing() -> bool { PLAYING.with_borrow(|player| player.as_ref().is_some_and(|player| player.upgrade().is_some())) }

/// O "Como funciona" da Memória no player, com o link para o YouTube no rodapé. A primeira abertura neste aparelho faz o
/// cartão grande da página virar o botão "Ver vídeo", depois que o aperto termina, como no desenho.
pub(crate) fn play_memory_video(window: &mut Window, cx: &mut App) {
    open_player(MEMORY_VIDEO, tr_shared("memory_video_title", &[]), Some((tr("video_open_youtube"), MEMORY_YOUTUBE.to_owned())), window, cx);
    if crate::appearance::get().memory_video_seen { return; }
    mark_seen(|look| crate::appearance::Appearance { memory_video_seen: true, ..look }, cx);
}

/// O tutorial do Assistente no player; a primeira abertura, por aqui ou pela novidade, marca o mesmo visto.
pub(crate) fn play_assistant_video(window: &mut Window, cx: &mut App) {
    open_player(ASSISTANT_VIDEO, tr_shared("assistant_video_title", &[]), Some((tr("video_open_youtube"), ASSISTANT_YOUTUBE.to_owned())), window, cx);
    if crate::appearance::get().assistant_video_seen { return; }
    mark_seen(|look| crate::appearance::Appearance { assistant_video_seen: true, ..look }, cx);
}

/// Grava o visto depois que o aperto do cartão termina, como no desenho.
fn mark_seen(seen: fn(crate::appearance::Appearance) -> crate::appearance::Appearance, cx: &mut App) {
    let Some(hangar) = Hangar::weak(cx) else { return crate::log_line("tutorial: visto do vídeo não gravado: app sem janela principal") };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
        if hangar.update(cx, |this, cx| this.apply_appearance(seen(crate::appearance::get()), true, cx)).is_err() {
            crate::log_line("tutorial: visto do vídeo não gravado: a janela fechou antes");
        }
    }).detach();
}

/// O vídeo de uma novidade. O servidor só manda arquivo do site do Hangar; o app confere de novo antes de entregar o
/// endereço à libmpv.
pub(crate) fn play_news_video(video: &crate::news::NewsVideo, title: &str, window: &mut Window, cx: &mut App) {
    if video.url == MEMORY_VIDEO { return play_memory_video(window, cx); }
    if video.url == ASSISTANT_VIDEO { return play_assistant_video(window, cx); }
    if !crate::news::hosted_media(&video.url) { return crate::log_line(&format!("novidade: vídeo fora do site ignorado: {}", video.url)); }
    open_player(video.url.clone(), title.to_owned(), None, window, cx);
}

/// O tokio do app, para baixar a capa fora do `render` do próprio Hangar.
pub(crate) fn runtime(cx: &App) -> Option<tokio::runtime::Handle> {
    Hangar::weak(cx)?.upgrade().map(|hangar| hangar.read(cx).runtime.handle().clone())
}

/// A capa do vídeo de uma novidade: a da Memória vem com o app; outra é baixada uma vez e redesenha a janela quando
/// chega. `None` enquanto baixa ou se falhou (o motivo vai ao log).
pub(crate) fn poster(url: &str, runtime: &tokio::runtime::Handle, cx: &mut App) -> Option<Arc<Image>> {
    if url == MEMORY_POSTER { return Some(MEMORY_COVER.clone()); }
    if url == ASSISTANT_POSTER { return Some(ASSISTANT_COVER.clone()); }
    if let Some(found) = POSTERS.with_borrow(|posters| posters.get(url).cloned()) { return found; }
    if !crate::news::hosted_media(url) { return None; }
    POSTERS.with_borrow_mut(|posters| posters.insert(url.to_owned(), None));
    let format = crate::composer::image_format(url).unwrap_or(ImageFormat::Jpeg);
    let address = url.to_owned();
    let task = runtime.spawn(async move {
        // Sem seguir redirecionamento: só o endereço conferido no site do Hangar é baixado.
        let client = reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(5)).timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none()).build().map_err(|e| e.to_string())?;
        let reply = client.get(&address).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
        let bytes = reply.bytes().await.map_err(|e| e.to_string())?.to_vec();
        // Página de erro ou arquivo quebrado com 200 viraria capa preta para sempre: só imagem que decodifica entra.
        image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|e| e.to_string())?
            .into_dimensions().map_err(|e| format!("não é imagem: {e}"))?;
        Ok::<_, String>(bytes)
    });
    let key = url.to_owned();
    cx.spawn(async move |cx| {
        let image = match task.await {
            Ok(Ok(bytes)) => Some(Arc::new(Image::from_bytes(format, bytes))),
            Ok(Err(e)) => { crate::log_line(&format!("novidade: capa do vídeo não veio de {key}: {e}")); None }
            Err(e) => { crate::log_line(&format!("novidade: capa do vídeo: {e}")); None }
        };
        let failed = image.is_none();
        POSTERS.with_borrow_mut(|posters| posters.insert(key.clone(), image));
        cx.update(|cx| cx.refresh_windows());
        // Falhou: sem rede ao abrir, por exemplo. Um minuto depois a entrada sai e o próximo quadro tenta de novo.
        if failed {
            cx.background_executor().timer(std::time::Duration::from_secs(60)).await;
            POSTERS.with_borrow_mut(|posters| posters.remove(&key));
            cx.update(|cx| cx.refresh_windows());
        }
    }).detach();
    None
}
