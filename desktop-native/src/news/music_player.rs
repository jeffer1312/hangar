//! `player-do-pc`: o cartão do player no rodapé da barra lateral pausa a faixa, pula para a próxima, baixa o volume e
//! troca para o outro app que toca, desenhado pelo mesmo `card_view` da tela real.

use std::time::Instant;
use gpui_kit::{component::button::*, *};
use crate::{appearance::MusicPlayer, api::music::{Can, Player, Playback, Track}, app::{self, MusicAction as Action, MusicBar as Bar}, i18n::tr, theme};

const CYCLE: f32 = 8.;
/// Quanto cada clique deixa o cartão ocupado, até a resposta do app.
const BUSY: f32 = 0.35;
const PAUSE: f32 = 1.6;
const NEXT: f32 = 2.8;
/// O volume é arrastado entre estes dois instantes e solto no segundo.
const DRAG: (f32, f32) = (4.2, 5.2);
/// O arrasto anda em degraus deste tamanho.
const DRAG_STEP: f32 = 0.1;
/// Volume antes e depois do arrasto (%).
const VOLUME: (u8, u8) = (70, 30);
const SWITCH: f32 = 6.2;
/// Onde a primeira faixa estava quando o cartão aparece.
const START_MS: u64 = 72_000;
const FIRST_MS: u64 = 225_000;
const SECOND_MS: u64 = 198_000;
const VIDEO_MS: u64 = 2_530_000;
const VIDEO_AT_MS: u64 = 845_000;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") o palco é só o alto do cartão.
const COMPACT_BELOW: f32 = 240.;
/// O cartão na largura da barra lateral.
const CARD_WIDTH: f32 = 290.;
/// Altura do quadro mais alto (seletor em duas linhas): o cartão não pula entre os degraus.
const STAGE_HEIGHT: f32 = 232.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Song { First, Second, Video }

/// O que o cartão mostra num instante do roteiro.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { song: Song, playing: bool, position_ms: u64, volume: u8, drag: Option<f32>, busy: Option<Action> }

/// Movimento reduzido: a segunda faixa tocando, com o seletor e o volume à vista.
const STILL: Frame = Frame { song: Song::Second, playing: true, position_ms: 48_000, volume: VOLUME.0, drag: None, busy: None };

/// Desde quando a faixa à vista anda sozinha no instante `t`; `None` parada.
fn walking_from(t: f32) -> Option<f32> {
    if t < PAUSE + BUSY { Some(0.) } else if (NEXT + BUSY..SWITCH + BUSY).contains(&t) { Some(NEXT + BUSY) } else { None }
}

/// Segundos inteiros andados: a posição muda de segundo em segundo, como na tela real.
fn walked_ms(from: f32, t: f32) -> u64 { (t - from).max(0.).floor() as u64 * 1000 }

fn frame(t: f32) -> Frame {
    let busy = [(PAUSE, Action::Toggle), (NEXT, Action::Next), (DRAG.1, Action::Volume), (SWITCH, Action::Switch)]
        .into_iter().find(|(at, _)| (*at..at + BUSY).contains(&t)).map(|(_, action)| action);
    let (song, playing, position_ms) = match walking_from(t) {
        Some(from) if from == 0. => (Song::First, true, START_MS + walked_ms(0., t)),
        Some(from) => (Song::Second, true, walked_ms(from, t)),
        None if t >= SWITCH + BUSY => (Song::Video, false, VIDEO_AT_MS),
        None => (Song::First, false, START_MS + walked_ms(0., PAUSE + BUSY)),
    };
    // Solta a barra em DRAG.1, e a posição escolhida fica até a resposta, como na tela real.
    let drag = (DRAG.0..DRAG.1 + BUSY).contains(&t).then(|| {
        let total = ((DRAG.1 - DRAG.0) / DRAG_STEP).round();
        let done = (((t.min(DRAG.1) - DRAG.0) / DRAG_STEP + 1e-3).floor() / total).min(1.);
        (VOLUME.0 as f32 + (VOLUME.1 as f32 - VOLUME.0 as f32) * done) / 100.
    });
    let volume = if t >= DRAG.1 + BUSY { VOLUME.1 } else { VOLUME.0 };
    Frame { song, playing, position_ms, volume, drag, busy }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    let drag = if (DRAG.0..DRAG.1).contains(&t) { DRAG.0 + (((t - DRAG.0) / DRAG_STEP + 1e-3).floor() + 1.) * DRAG_STEP } else { DRAG.0 };
    let second = walking_from(t).map_or(CYCLE, |from| from + (t - from).floor() + 1.);
    [PAUSE, PAUSE + BUSY, NEXT, NEXT + BUSY, DRAG.1, DRAG.1 + BUSY, SWITCH, SWITCH + BUSY, drag, second, CYCLE]
        .into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// Os dois apps de amostra no quadro: o do cartão primeiro, e o seletor com os dois.
fn sample(frame: &Frame) -> (Player, Vec<app::MusicChoice>) {
    let all = Can { play: true, pause: true, next: true, previous: true, seek: true, volume: true };
    let first = frame.song == Song::First;
    let spotify = Player {
        id: "spotify".into(), name: "Spotify".into(),
        playback: if frame.playing && frame.song != Song::Video { Playback::Playing } else { Playback::Paused },
        track: Some(Track { title: tr(if first { "news_music_sample_title_1" } else { "news_music_sample_title_2" }),
            artist: tr("news_music_sample_artist"), duration_ms: Some(if first { FIRST_MS } else { SECOND_MS }), has_art: false }),
        position_ms: Some(frame.position_ms), volume: Some(frame.volume), can: all, art_key: None,
    };
    // O navegador não publica volume nem faixa anterior e seguinte: o cartão esconde e desabilita o que o app não aceita.
    let browser = Player {
        id: "firefox".into(), name: "Firefox".into(), playback: Playback::Paused,
        track: Some(Track { title: tr("news_music_sample_video"), artist: String::new(), duration_ms: Some(VIDEO_MS), has_art: false }),
        position_ms: Some(VIDEO_AT_MS), volume: None, can: Can { next: false, previous: false, volume: false, ..all }, art_key: None,
    };
    let current = if frame.song == Song::Video { browser.id.clone() } else { spotify.id.clone() };
    let players = [spotify, browser];
    let choices = app::music_choices(&players, &current);
    let [spotify, browser] = players;
    (if frame.song == Song::Video { browser } else { spotify }, choices)
}

/// Miniatura só leitura: nenhum clique ligado e nada recebe foco.
struct Still;

impl app::MusicCardWire for Still {
    fn button(&self, button: Button, _: Action) -> Button { button.tab_stop(false) }
    fn bar(&self, el: Stateful<Div>, _: Bar, _: bool) -> Stateful<Div> { el }
    fn look(&self, button: Button, _: MusicPlayer) -> Button { button.tab_stop(false) }
    fn choice(&self, chip: Stateful<Div>, _: String) -> Stateful<Div> { chip }
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let frame = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        self::frame(t)
    };
    let (player, choices) = sample(&frame);
    let card = app::music_card_view(app::MusicCardView { popover: false, strip: false, position_ms: frame.position_ms, player,
        drag: frame.drag.map(|fraction| (Bar::Volume, fraction)), busy: frame.busy, choices, error: None, image: None }, &Still);
    let compact = width < px(COMPACT_BELOW);
    let stage = div().id("news-music-player").relative().w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    // Compacto: o alto do cartão (capa, faixa, posição e controles), cortado embaixo.
    let stage = if compact { stage.h(px(124.)).child(card) } else {
        stage.h(px(STAGE_HEIGHT)).p(px(14.)).flex().flex_col().justify_end().items_center()
            .child(div().w(px(CARD_WIDTH)).max_w_full().child(card))
    };
    stage.child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_card_pauses_skips_lowers_the_volume_and_switches_app() {
        let f = frame(0.5);
        assert_eq!((f.song, f.playing, f.position_ms, f.busy), (Song::First, true, START_MS, None));
        assert_eq!(frame(1.2).position_ms, START_MS + 1000, "a posição anda de segundo em segundo");
        assert_eq!(frame(1.7).busy, Some(Action::Toggle));
        let paused = frame(2.2);
        assert_eq!((paused.song, paused.playing), (Song::First, false));
        assert_eq!(frame(2.6).position_ms, paused.position_ms, "pausada, a posição para");
        assert_eq!(frame(2.9).busy, Some(Action::Next));
        assert_eq!(frame(3.3), Frame { song: Song::Second, playing: true, position_ms: 0, volume: VOLUME.0, drag: None, busy: None });
        assert_eq!(frame(4.25).drag, Some(0.70));
        assert!(frame(4.75).drag.is_some_and(|f| f < 0.55 && f > 0.45), "{:?}", frame(4.75).drag);
        assert_eq!((frame(5.3).drag, frame(5.3).busy), (Some(0.30), Some(Action::Volume)));
        assert_eq!((frame(5.7).drag, frame(5.7).volume), (None, VOLUME.1));
        assert_eq!(frame(6.3).busy, Some(Action::Switch));
        assert_eq!((frame(6.7).song, frame(6.7).playing), (Song::Video, false));
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(close(until_next_step(0.2), 0.8), "{}", until_next_step(0.2));
        assert!(close(until_next_step(1.2), 0.4));
        assert!(close(until_next_step(2.2), 0.6));
        assert!(close(until_next_step(4.25), 0.05), "{}", until_next_step(4.25));
        assert!(close(until_next_step(7.), 1.));
    }

    #[test]
    fn the_browser_card_hides_what_the_app_does_not_accept() {
        let (player, choices) = sample(&frame(7.));
        assert_eq!(player.id, "firefox");
        assert_eq!((player.volume, player.can.next), (None, false));
        assert_eq!(choices.iter().map(|c| (c.id.as_str(), c.selected)).collect::<Vec<_>>(), [("spotify", false), ("firefox", true)]);
    }

    #[test]
    fn the_news_file_finds_this_animation() {
        assert!(super::super::animation("player-do-pc").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
