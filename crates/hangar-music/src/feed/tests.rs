use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use super::Feed;
use crate::clock::Clock;
use crate::model::{Command, MusicError, MusicState, Playback};
use crate::service::fixtures::{id, player, rig, Rig};

/// Espera a condição no ritmo do executor; o teto só estoura se o produtor travar.
async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    // estavel: teto generoso que só estoura se o produtor travar; a espera é pela condição.
    let waited = tokio::time::timeout(Duration::from_secs(10), async {
        while !ready() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(waited.is_ok(), "{what}");
}

/// O produtor voltou a dormir no relógio falso: a leitura da volta terminou.
async fn asleep(rig: &Rig) {
    let clock = rig.clock.clone();
    until("o produtor não voltou a dormir", move || clock.sleepers() == 1).await;
}

fn published(rx: &mut watch::Receiver<Option<Arc<str>>>) -> MusicState {
    serde_json::from_str(rx.borrow_and_update().as_deref().expect("algo publicado")).unwrap()
}

fn counted() -> (super::Report, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    (Arc::new(move |_: &MusicError| { seen.fetch_add(1, Ordering::SeqCst); }), count)
}

/// Um player tocando a 10 s, produtor ligado e a primeira leitura já publicada.
async fn playing() -> (Rig, Arc<Feed>, watch::Receiver<Option<Arc<str>>>) {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let feed = Feed::new(rig.service.clone(), counted().0);
    let mut rx = feed.subscribe();
    feed.set_demand(true);
    asleep(&rig).await;
    assert_eq!(published(&mut rx).players[0].position_ms, Some(10_000));
    (rig, feed, rx)
}

async fn tick(rig: &Rig, seconds: u64) {
    rig.clock.advance(Duration::from_secs(seconds));
    asleep(rig).await;
}

async fn stop(feed: &Arc<Feed>, rig: &Rig) {
    feed.set_demand(false);
    rig.clock.advance(Duration::from_secs(5));
    let feed = feed.clone();
    until("o produtor não parou", move || !feed.running()).await;
}

#[tokio::test]
async fn feed_position_moving_with_the_clock_does_not_publish() {
    let (rig, feed, rx) = playing().await;
    for second in 1..=4 {
        rig.system.update("a", |p| p.position_ms = Some(10_000 + second * 1_000));
        tick(&rig, 1).await;
        assert!(!rx.has_changed().unwrap(), "publicou a posição que andou no ritmo do relógio ({second} s)");
    }
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_seek_far_from_the_clock_publishes() {
    let (rig, feed, mut rx) = playing().await;
    rig.system.update("a", |p| p.position_ms = Some(60_000));
    tick(&rig, 1).await;
    assert!(rx.has_changed().unwrap());
    assert_eq!(published(&mut rx).players[0].position_ms, Some(60_000));
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_pause_publishes() {
    let (rig, feed, mut rx) = playing().await;
    rig.system.update("a", |p| p.playback = Playback::Paused);
    tick(&rig, 1).await;
    assert!(rx.has_changed().unwrap());
    assert_eq!(published(&mut rx).players[0].playback, Playback::Paused);
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_command_wakes_it_without_waiting_the_cadence() {
    let rig = rig(vec![player("a", Playback::Paused)]).await;
    let feed = Feed::new(rig.service.clone(), counted().0);
    let mut rx = feed.subscribe();
    feed.set_demand(true);
    asleep(&rig).await;
    assert_eq!(published(&mut rx).players[0].playback, Playback::Paused);

    rig.service.command(None, Command::Play).await.unwrap();
    let changed = rx.clone();
    until("o produtor esperou a cadência depois do comando", move || changed.has_changed().unwrap()).await;
    assert_eq!(published(&mut rx).players[0].playback, Playback::Playing);
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_without_demand_reads_nothing() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let feed = Feed::new(rig.service.clone(), counted().0);
    for _ in 0..1_000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(rig.system.lists(), 0, "sem lista do dono nada é lido");

    feed.set_demand(true);
    asleep(&rig).await;
    let reads = rig.system.lists();
    assert!(reads > 0);
    stop(&feed, &rig).await;
    assert_eq!(rig.system.lists(), reads, "a lista fechou: nenhuma leitura a mais");
}

#[tokio::test]
async fn feed_stopping_clears_the_frame_and_the_return_publishes_again() {
    let (rig, feed, mut rx) = playing().await;
    feed.set_demand(false);
    assert!(rx.borrow_and_update().is_none(), "o quadro de antes da parada ficou no canal");
    feed.set_demand(true);
    tick(&rig, 1).await;
    assert!(rx.has_changed().unwrap(), "a volta não publicou a leitura nova");
    assert_eq!(published(&mut rx).players[0].id, id("a"));
    stop(&feed, &rig).await;
    assert!(rx.borrow().is_none(), "parou com quadro no canal");
}

#[tokio::test]
async fn feed_reading_from_before_a_stop_is_not_published_after_the_return() {
    let (rig, feed, rx) = playing().await;
    let stale = rig.service.last().unwrap();
    let round = crate::lock(&feed.control).round;
    feed.set_demand(false);
    feed.set_demand(true);
    assert!(!feed.publish(&mut None, stale, round));
    assert!(rx.borrow().is_none(), "a leitura velha voltou à tela");
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_read_failure_goes_to_the_diary_and_never_to_the_screen() {
    let rig = rig(vec![player("a", Playback::Paused)]).await;
    rig.system.fail(Some(MusicError::unavailable("barramento fora")));
    let (report, reports) = counted();
    let feed = Feed::new(rig.service.clone(), report);
    let rx = feed.subscribe();
    feed.set_demand(true);
    asleep(&rig).await;
    for _ in 0..11 {
        tick(&rig, 5).await;
    }
    // O diário limita a repetição por evento e código; o produtor entrega cada falha.
    assert_eq!(reports.load(Ordering::SeqCst), 12, "12 falhas em 55 s");
    assert!(rx.borrow().is_none(), "a falha foi à tela");
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_with_the_media_control_gone_takes_the_last_track_off_the_screen() {
    let (rig, feed, mut rx) = playing().await;
    rig.system.fail(Some(MusicError::unavailable("barramento caiu")));
    tick(&rig, 1).await;
    assert!(!rx.has_changed().unwrap(), "uma falha isolada mantém o cartão");
    for _ in 0..2 {
        tick(&rig, 5).await;
    }
    assert_eq!(published(&mut rx).players.len(), 0, "o cartão seguiu com a faixa parada");
    rig.system.fail(None);
    tick(&rig, 5).await;
    assert_eq!(published(&mut rx).players[0].id, id("a"), "a volta traz o cartão");
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_after_a_command_that_changes_the_active_player_still_rereads_at_the_fast_cadence() {
    // O comando a um player que não é o ativo muda o ativo já na leitura dele, mas o player só passa a
    // tocar depois: a janela rápida não pode acabar com a publicação dessa leitura.
    let rig = rig(vec![player("a", Playback::Paused), player("b", Playback::Paused)]).await;
    rig.system.lag(rig.clock.clone());
    let feed = Feed::new(rig.service.clone(), counted().0);
    let mut rx = feed.subscribe();
    feed.set_demand(true);
    asleep(&rig).await;
    published(&mut rx);

    rig.service.command(Some(crate::PlayerId("b".into())), Command::Play).await.unwrap();
    let (clock, fast) = (rig.clock.clone(), rig.clock.now_ms() + 1_000);
    until("o produtor não passou à cadência rápida", move || clock.next_deadline_ms() == Some(fast)).await;
    let moved = published(&mut rx);
    assert_eq!(moved.active, Some(crate::PlayerId("b".into())));

    tick(&rig, 1).await;
    assert!(rx.has_changed().unwrap(), "a mudança esperou a cadência lenta");
    let now = published(&mut rx);
    let b = now.players.iter().find(|p| p.id == crate::PlayerId("b".into())).unwrap();
    assert_eq!(b.playback, Playback::Playing);
    stop(&feed, &rig).await;
}

#[tokio::test]
async fn feed_after_a_command_publishes_its_reading_and_rereads_at_the_fast_cadence_while_the_player_catches_up() {
    let rig = rig(vec![player("a", Playback::Paused)]).await;
    rig.system.lag(rig.clock.clone());
    let feed = Feed::new(rig.service.clone(), counted().0);
    let mut rx = feed.subscribe();
    feed.set_demand(true);
    asleep(&rig).await;
    assert_eq!(published(&mut rx).players[0].playback, Playback::Paused);

    let before = rig.system.lists();
    let answer = rig.service.command(None, Command::Play).await.unwrap();
    assert_eq!(answer.players[0].playback, Playback::Paused, "o dublê mudou antes de o relógio andar");
    // Acordado pelo comando, o produtor volta a dormir na cadência rápida.
    let (clock, fast) = (rig.clock.clone(), rig.clock.now_ms() + 1_000);
    until("o produtor não passou à cadência rápida", move || clock.next_deadline_ms() == Some(fast)).await;
    assert_eq!(rig.system.lists(), before + 2, "o comando lê duas vezes e o produtor usa a leitura dele");
    assert!(!rx.has_changed().unwrap(), "publicou sem o player ter mudado");

    tick(&rig, 1).await;
    assert!(rx.has_changed().unwrap(), "a mudança esperou a cadência lenta");
    assert_eq!(published(&mut rx).players[0].playback, Playback::Playing);
    assert_eq!(rig.system.lists(), before + 3);
    stop(&feed, &rig).await;
}
