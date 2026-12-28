//! Dublê dos players do sistema e o serviço montado sobre ele, para os testes do crate.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;

use super::MusicService;
use crate::clock::{Clock, FakeClock};
use crate::config::ConfigFile;
use crate::feed::Report;
use crate::lock;
use crate::model::{Art, Can, Command, MusicError, Playback, Player, PlayerId, Track};
use crate::system::SystemPlayers;

/// Players em memória: o comando muda o player como o app mudaria.
pub(crate) struct FakePlayers {
    players: Mutex<Vec<Player>>,
    failure: Mutex<Option<MusicError>>,
    /// `Some`: as leituras depois do próximo comando falham com esse erro.
    fail_after_send: Mutex<Option<MusicError>>,
    /// Com relógio: o comando só aparece numa leitura depois de o relógio passar do instante do envio,
    /// como o player MPRIS que atualiza o `PlaybackStatus` só depois de o método voltar.
    lag: Mutex<Option<Lag>>,
    art: Mutex<Result<Option<Art>, MusicError>>,
    sent: Mutex<Vec<(PlayerId, Command)>>,
    pub(crate) lists: AtomicUsize,
    pub(crate) arts: AtomicUsize,
}

impl FakePlayers {
    pub(crate) fn new(players: Vec<Player>) -> Self {
        Self {
            players: Mutex::new(players),
            failure: Mutex::new(None),
            fail_after_send: Mutex::new(None),
            lag: Mutex::new(None),
            art: Mutex::new(Ok(None)),
            sent: Mutex::default(),
            lists: AtomicUsize::new(0),
            arts: AtomicUsize::new(0),
        }
    }
    pub(crate) fn update(&self, id: &str, change: impl FnOnce(&mut Player)) {
        let mut players = lock(&self.players);
        change(players.iter_mut().find(|p| p.id.0 == id).expect("player do dublê"));
    }
    /// Tira o player das próximas leituras, como o leitor que deixa de fora quem estourou o prazo.
    pub(crate) fn remove(&self, id: &str) -> Player {
        let mut players = lock(&self.players);
        let at = players.iter().position(|p| p.id.0 == id).expect("player do dublê");
        players.remove(at)
    }
    pub(crate) fn add(&self, player: Player) {
        lock(&self.players).push(player);
    }
    /// Os comandos seguintes só aparecem numa leitura feita depois de o relógio andar.
    pub(crate) fn lag(&self, clock: Arc<FakeClock>) {
        *lock(&self.lag) = Some(Lag { clock, pending: Vec::new() });
    }
    pub(crate) fn fail_after_send(&self, failure: MusicError) {
        *lock(&self.fail_after_send) = Some(failure);
    }
    /// `Some`: as próximas leituras falham com esse erro.
    pub(crate) fn fail(&self, failure: Option<MusicError>) {
        *lock(&self.failure) = failure;
    }
    pub(crate) fn set_art(&self, art: Result<Option<Art>, MusicError>) {
        *lock(&self.art) = art;
    }
    pub(crate) fn sent(&self) -> Vec<(PlayerId, Command)> {
        lock(&self.sent).clone()
    }
    pub(crate) fn lists(&self) -> usize {
        self.lists.load(Ordering::SeqCst)
    }
}

impl SystemPlayers for FakePlayers {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Player>, MusicError>> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        if let Some(lag) = lock(&self.lag).as_mut() {
            let now = lag.clock.now_ms();
            let mut players = lock(&self.players);
            lag.pending.retain(|(at, id, command)| {
                if *at >= now {
                    return true;
                }
                if let Some(player) = players.iter_mut().find(|p| p.id == *id) {
                    apply(player, command);
                }
                false
            });
        }
        let read = match lock(&self.failure).clone() {
            Some(error) => Err(error),
            None => {
                let mut players = lock(&self.players).clone();
                players.sort_by(|a, b| a.id.cmp(&b.id));
                Ok(players)
            }
        };
        Box::pin(std::future::ready(read))
    }

    fn send(&self, id: &PlayerId, command: &Command) -> BoxFuture<'_, Result<(), MusicError>> {
        lock(&self.sent).push((id.clone(), command.clone()));
        if let Some(failure) = lock(&self.fail_after_send).take() {
            *lock(&self.failure) = Some(failure);
        }
        let mut players = lock(&self.players);
        let done = match players.iter_mut().find(|p| p.id == *id) {
            None => Err(MusicError::no_player("o player fechou")),
            Some(player) => {
                match lock(&self.lag).as_mut() {
                    Some(lag) => lag.pending.push((lag.clock.now_ms(), id.clone(), command.clone())),
                    None => apply(player, command),
                }
                Ok(())
            }
        };
        Box::pin(std::future::ready(done))
    }

    fn art(&self, _id: &PlayerId, _key: Option<String>) -> BoxFuture<'_, Result<Option<Art>, MusicError>> {
        self.arts.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(lock(&self.art).clone()))
    }
}

struct Lag {
    clock: Arc<FakeClock>,
    /// Instante do envio, player e comando ainda não aplicados.
    pending: Vec<(u64, PlayerId, Command)>,
}

/// O comando muda o player como o app mudaria.
fn apply(player: &mut Player, command: &Command) {
    match command {
        Command::Play => player.playback = Playback::Playing,
        Command::Pause => player.playback = Playback::Paused,
        Command::Toggle => {
            player.playback = if player.playback == Playback::Playing { Playback::Paused } else { Playback::Playing };
        }
        Command::Next | Command::Previous => {}
        Command::Seek { position_ms } => player.position_ms = Some(*position_ms),
        Command::Volume { percent } => player.volume = Some(*percent),
    }
}

/// Player com faixa, aceitando tudo, a 10 s.
pub(crate) fn player(id: &str, playback: Playback) -> Player {
    Player {
        id: PlayerId(id.into()),
        name: format!("App {id}"),
        playback,
        track: Some(Track { title: "Faixa".into(), artist: "Artista".into(), album: None, duration_ms: Some(200_000), has_art: true }),
        position_ms: Some(10_000),
        volume: Some(50),
        can: Can { control: true, play: true, pause: true, next: true, previous: true, seek: true, volume: true },
        art_key: Some(format!("capa-{id}")),
    }
}

pub(crate) fn id(raw: &str) -> PlayerId {
    PlayerId(raw.into())
}

pub(crate) struct Rig {
    pub(crate) service: Arc<MusicService>,
    pub(crate) system: Arc<FakePlayers>,
    pub(crate) clock: Arc<FakeClock>,
    pub(crate) file: ConfigFile,
    _dir: tempfile::TempDir,
}

/// O serviço sobre o dublê, com `music.json` numa pasta temporária.
pub(crate) async fn rig(players: Vec<Player>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let file = ConfigFile::new(dir.path().join("music.json"));
    let system = Arc::new(FakePlayers::new(players));
    let clock = Arc::new(FakeClock::new(1_000_000));
    let service = Arc::new(MusicService::new(Some(system.clone()), clock.clone(), file.clone(), ignored()));
    Rig { service, system, clock, file, _dir: dir }
}

/// O diário que nenhum teste confere.
pub(crate) fn ignored() -> Report {
    Arc::new(|_: &MusicError| {})
}
