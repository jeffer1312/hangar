use std::sync::{Arc, Mutex};

use super::fixtures::{id, ignored, player, rig, FakePlayers};
use super::MusicService;
use crate::clock::FakeClock;
use crate::config::ConfigFile;
use crate::model::{Command, MusicError, Playback};

#[tokio::test]
async fn service_manual_choice_holds_until_another_player_starts_playing() {
    let rig = rig(vec![player("a", Playback::Playing), player("b", Playback::Paused), player("c", Playback::Paused)]).await;
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("a")));

    assert_eq!(rig.service.set_manual(id("b")).await.unwrap().active, Some(id("b")));
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("b")), "o que já tocava não solta a escolha");

    // Leitura que falha não conta como parada: a volta de "a" tocando não é começar a tocar.
    rig.system.fail(Some(MusicError::unavailable("barramento fora")));
    assert!(rig.service.state().await.is_err());
    rig.system.fail(None);
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("b")));

    rig.system.update("c", |p| p.playback = Playback::Playing);
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("c")), "outro passou a tocar");
    let saved = rig.file.load().await.unwrap();
    assert_eq!((saved.manual, saved.last_used), (None, Some(id("c"))));
}

#[tokio::test]
async fn service_manual_choice_of_unknown_player_is_no_player() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let error = rig.service.set_manual(id("sumiu")).await.unwrap_err();
    assert_eq!((error.status, error.code), (409, "music_no_player"));
    assert_eq!(rig.file.load().await.unwrap().manual, None);
}

#[tokio::test]
async fn service_command_without_player_goes_to_the_active_one() {
    let rig = rig(vec![player("a", Playback::Paused), player("b", Playback::Playing)]).await;
    let state = rig.service.command(None, Command::Pause).await.unwrap();
    assert_eq!(rig.system.sent(), [(id("b"), Command::Pause)]);
    let b = state.players.iter().find(|p| p.id == id("b")).unwrap();
    assert_eq!(b.playback, Playback::Paused, "o estado devolvido é o de depois do comando");
}

#[tokio::test]
async fn service_command_the_app_does_not_take_is_409_and_not_sent() {
    let mut radio = player("a", Playback::Playing);
    radio.can.next = false;
    let rig = rig(vec![radio]).await;
    let error = rig.service.command(Some(id("a")), Command::Next).await.unwrap_err();
    assert_eq!((error.status, error.code), (409, "music_unsupported"));
    assert!(rig.system.sent().is_empty());
}

#[tokio::test]
async fn service_command_to_a_player_that_does_not_exist_is_no_player() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let error = rig.service.command(Some(id("sumiu")), Command::Pause).await.unwrap_err();
    assert_eq!((error.status, error.code), (409, "music_no_player"));
    let empty = super::fixtures::rig(vec![]).await;
    let error = empty.service.command(None, Command::Play).await.unwrap_err();
    assert_eq!((error.status, error.code), (409, "music_no_player"));
    assert!(rig.system.sent().is_empty() && empty.system.sent().is_empty());
}

#[tokio::test]
async fn service_without_reader_is_empty_and_commands_are_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let file = crate::config::ConfigFile::new(dir.path().join("music.json"));
    let clock = std::sync::Arc::new(crate::clock::FakeClock::new(5));
    let service = super::MusicService::new(None, clock, file, ignored());
    let state = service.state().await.unwrap();
    assert_eq!((state.active.clone(), state.players.len(), state.at_ms), (None, 0, 5));
    let error = service.command(None, Command::Play).await.unwrap_err();
    assert_eq!((error.status, error.code), (503, "music_unavailable"));
}

#[tokio::test]
async fn service_stopped_player_without_track_is_left_out() {
    let mut idle = player("a", Playback::Stopped);
    idle.track = None;
    let rig = rig(vec![idle, player("b", Playback::Paused)]).await;
    let state = rig.service.state().await.unwrap();
    assert_eq!(state.players.iter().map(|p| p.id.clone()).collect::<Vec<_>>(), [id("b")]);
    assert_eq!(state.active, Some(id("b")));
}

#[tokio::test]
async fn service_player_missing_from_one_read_does_not_drop_the_manual_choice() {
    let rig = rig(vec![player("a", Playback::Paused), player("b", Playback::Playing)]).await;
    rig.service.set_manual(id("a")).await.unwrap();

    // O leitor deixou "b" de fora (prazo estourado) e ele voltou tocando na leitura seguinte.
    let b = rig.system.remove("b");
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("a")));
    rig.system.add(b);
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("a")), "a falta de uma leitura contou como parada");
    let saved = rig.file.load().await.unwrap();
    assert_eq!((saved.manual, saved.last_used), (Some(id("a")), Some(id("b"))));
}

#[tokio::test]
async fn service_player_missing_from_two_reads_in_a_row_counts_as_stopped() {
    let rig = rig(vec![player("a", Playback::Paused), player("b", Playback::Playing)]).await;
    rig.service.set_manual(id("a")).await.unwrap();

    let b = rig.system.remove("b");
    rig.service.state().await.unwrap();
    rig.service.state().await.unwrap();
    rig.system.add(b);
    assert_eq!(rig.service.state().await.unwrap().active, Some(id("b")), "duas faltas seguidas e a volta tocando");
    assert_eq!(rig.file.load().await.unwrap().manual, None);
}

#[tokio::test]
async fn service_command_sent_with_last_used_unsaved_goes_to_the_diary_and_answers_the_state() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("hangar");
    let system = Arc::new(FakePlayers::new(vec![player("a", Playback::Playing), player("b", Playback::Playing)]));
    let clock = Arc::new(FakeClock::new(1_000_000));
    let reported = Arc::new(Mutex::new(Vec::new()));
    let seen = reported.clone();
    let report = Arc::new(move |error: &MusicError| seen.lock().unwrap().push(error.code));
    let service = MusicService::new(Some(system.clone()), clock, ConfigFile::new(folder.join("music.json")), report);
    assert_eq!(service.state().await.unwrap().active, Some(id("a")));

    // music.json deixa de gravar: a pasta dele vira arquivo (vale também para quem roda como root).
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, "").unwrap();
    let state = service.command(Some(id("b")), Command::Next).await.unwrap();
    assert_eq!(system.sent(), [(id("b"), Command::Next)]);
    assert_eq!(state.players.len(), 2);
    assert_eq!(*reported.lock().unwrap(), ["music_config_unreadable"]);

    // A leitura que muda o último usado também segue: o player não some por causa do arquivo.
    system.remove("b");
    let state = service.state().await.unwrap();
    assert_eq!((state.active.clone(), state.players.len()), (Some(id("a")), 1));
}

#[tokio::test]
async fn service_command_to_a_known_player_reads_the_system_only_after_sending() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    rig.service.state().await.unwrap();
    let before = rig.system.lists();
    rig.service.command(Some(id("a")), Command::Pause).await.unwrap();
    assert_eq!(rig.system.lists() - before, 1, "um app travado atrasaria o clique em outro");
}

#[tokio::test]
async fn service_command_sent_with_the_final_read_failing_answers_the_last_known_state() {
    let rig = rig(vec![player("a", Playback::Paused)]).await;
    rig.system.fail_after_send(MusicError::unavailable("barramento caiu"));
    let state = rig.service.command(Some(id("a")), Command::Play).await.unwrap();
    assert_eq!(rig.system.sent(), [(id("a"), Command::Play)]);
    assert_eq!((state.players[0].playback, state.at_ms), (Playback::Paused, 1_000_000), "o último estado lido");
}
