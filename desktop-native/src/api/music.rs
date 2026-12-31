//! Player do PC desta máquina (`/api/music/*`, crate `hangar-music` do servidor). O nativo não depende do crate: os
//! tipos daqui espelham só o JSON das rotas e do evento `music`.
use std::sync::LazyLock;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use super::{Api, Failure, parse};

/// O player ligado na Aparência: só com ele a lista desta máquina pede a música, e o servidor a lê.
static WANTED: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::Sender::new(false));

pub(crate) fn want(on: bool) { WANTED.send_if_modified(|was| std::mem::replace(was, on) != on); }

/// Muda quando o player é ligado ou desligado: a lista desta máquina reconecta para pedir ou largar a música.
pub(super) fn wanted() -> watch::Receiver<bool> { WANTED.subscribe() }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Track {
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub has_art: bool,
}

/// O que o app aceita; o botão sem o `can` correspondente fica desabilitado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Can {
    pub play: bool,
    pub pause: bool,
    pub next: bool,
    pub previous: bool,
    pub seek: bool,
    pub volume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Player {
    pub id: String,
    /// O nome do app.
    pub name: String,
    pub playback: Playback,
    #[serde(default)]
    pub track: Option<Track>,
    #[serde(default)]
    pub position_ms: Option<u64>,
    /// 0 a 100.
    #[serde(default)]
    pub volume: Option<u8>,
    #[serde(default)]
    pub can: Can,
    /// Muda quando a capa muda: vai no `?v=` da rota da capa.
    #[serde(default)]
    pub art_key: Option<String>,
}

/// `GET /api/music/state`, a resposta dos comandos e o evento `music` da lista do dono.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct MusicState {
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub players: Vec<Player>,
    /// Relógio do servidor na leitura: o cliente anda a posição a partir dele.
    pub at_ms: u64,
}

/// Comando do `POST /api/music/command`; no corpo vai com `action`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    Toggle,
    Next,
    Previous,
    Seek { position_ms: u64 },
    Volume { percent: u8 },
}

#[derive(Serialize)]
struct CommandBody<'a> {
    player: &'a str,
    #[serde(flatten)]
    command: &'a Command,
}

/// Prazo de cada comando: o player que não responde não deixa o cartão ocupado para sempre.
const COMMAND_SECONDS: u64 = 15;

impl Api {
    /// Um comando ao player do cartão; devolve o estado depois dele.
    pub async fn music_command(&self, player: &str, command: &Command) -> Result<MusicState, Failure> {
        let body = serde_json::to_value(CommandBody { player, command }).map_err(|_| Failure::local("invalid_request"))?;
        parse(self.server_send(reqwest::Method::POST, &["music", "command"], Some(body), COMMAND_SECONDS).await?)
    }

    /// Troca manual do player do cartão (o seletor).
    pub async fn music_set_active(&self, player: &str) -> Result<MusicState, Failure> {
        let body = serde_json::json!({ "player": player });
        parse(self.server_send(reqwest::Method::PUT, &["music", "active"], Some(body), COMMAND_SECONDS).await?)
    }

    /// A capa do player; `art_key` só quebra o cache quando a capa muda.
    pub async fn music_art(&self, player: &str, art_key: &str) -> Result<Vec<u8>, Failure> {
        self.server_bytes_query(&["music", "art"], &[("player", player), ("v", art_key)], 15).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_command_body_carries_player_and_action() {
        let body = serde_json::to_value(CommandBody { player: "vlc", command: &Command::Seek { position_ms: 30_000 } }).unwrap();
        assert_eq!(body, serde_json::json!({"player": "vlc", "action": "seek", "position_ms": 30000}));
        let body = serde_json::to_value(CommandBody { player: "vlc", command: &Command::Volume { percent: 40 } }).unwrap();
        assert_eq!(body, serde_json::json!({"player": "vlc", "action": "volume", "percent": 40}));
        let body = serde_json::to_value(CommandBody { player: "chromium.instance42", command: &Command::Toggle }).unwrap();
        assert_eq!(body, serde_json::json!({"player": "chromium.instance42", "action": "toggle"}));
    }

    #[test]
    fn music_state_reads_the_server_json() {
        let state: MusicState = serde_json::from_value(serde_json::json!({
            "active": "vlc",
            "players": [{"id": "vlc", "name": "VLC media player", "playback": "playing",
                "track": {"title": "Faixa", "artist": "Artista", "album": "Álbum", "duration_ms": 200000, "has_art": true},
                "position_ms": 1500, "volume": 70,
                "can": {"control": true, "play": true, "pause": true, "next": true, "previous": false, "seek": true, "volume": true},
                "art_key": "file:///tmp/capa.png"}],
            "at_ms": 42
        })).unwrap();
        assert_eq!(state.active.as_deref(), Some("vlc"));
        let player = &state.players[0];
        assert_eq!(player.track.as_ref().map(|t| (t.title.as_str(), t.has_art)), Some(("Faixa", true)));
        assert_eq!((player.playback, player.volume, player.can.previous, player.can.seek), (Playback::Playing, Some(70), false, true));
        assert_eq!(state.at_ms, 42);
    }
}
