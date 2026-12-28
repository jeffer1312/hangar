//! Tipos do contrato entre o crate, o servidor e os clientes (JSON de `/api/music/*` e do evento `music`).

/// Linux: o nome no D-Bus sem o prefixo `org.mpris.MediaPlayer2.`; Windows: o AUMID com o índice da sessão.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct PlayerId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub has_art: bool,
}

/// O que o app aceita; botão sem o `can` correspondente fica desabilitado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Can {
    pub control: bool,
    pub play: bool,
    pub pause: bool,
    pub next: bool,
    pub previous: bool,
    pub seek: bool,
    pub volume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Player {
    pub id: PlayerId,
    /// O nome do app (`Identity` no MPRIS).
    pub name: String,
    pub playback: Playback,
    pub track: Option<Track>,
    pub position_ms: Option<u64>,
    /// 0..=100.
    pub volume: Option<u8>,
    pub can: Can,
    /// Muda quando a capa muda: o cliente a usa para quebrar o cache da imagem.
    pub art_key: Option<String>,
}

impl Player {
    /// Conta para a lista, o seletor e a escolha do ativo.
    /// Parado e sem faixa não conta: o navegador aberto sem mídia mantém o nome no barramento.
    pub fn is_visible(&self) -> bool {
        self.track.is_some() || self.playback != Playback::Stopped
    }

    /// O `can` aceita o comando no estado lido; alternar tocando é pausar, senão é tocar.
    pub fn accepts(&self, command: &Command) -> bool {
        let can = &self.can;
        match command {
            Command::Play => can.play,
            Command::Pause => can.pause,
            Command::Toggle if self.playback == Playback::Playing => can.pause,
            Command::Toggle => can.play,
            Command::Next => can.next,
            Command::Previous => can.previous,
            Command::Seek { .. } => can.seek,
            Command::Volume { .. } => can.volume,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MusicState {
    pub active: Option<PlayerId>,
    pub players: Vec<Player>,
    /// Relógio do servidor na leitura: o cliente interpola a posição a partir dele.
    pub at_ms: u64,
}

/// Comando a um player; no corpo de `POST /api/music/command` vem com `action`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek { position_ms: u64 },
    Volume { percent: u8 },
}

/// A capa já lida, com o MIME tirado do conteúdo; o `Bytes` deixa o cache servi-la sem copiar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Art {
    pub mime: &'static str,
    pub bytes: axum::body::Bytes,
}

/// Códigos do `detail` das respostas de erro.
pub mod code {
    pub const NO_PLAYER: &str = "music_no_player";
    pub const UNSUPPORTED: &str = "music_unsupported";
    pub const INVALID_COMMAND: &str = "music_invalid_command";
    pub const UNAVAILABLE: &str = "music_unavailable";
    pub const CONFIG_UNREADABLE: &str = "music_config_unreadable";
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{code} ({status}): {msg}")]
pub struct MusicError {
    pub status: u16,
    pub code: &'static str,
    pub msg: String,
}

impl MusicError {
    pub fn new(status: u16, code: &'static str, msg: impl Into<String>) -> Self {
        Self { status, code, msg: msg.into() }
    }

    /// 409: nenhum player, ou o pedido sumiu entre a leitura e o comando.
    pub fn no_player(msg: impl Into<String>) -> Self {
        Self::new(409, code::NO_PLAYER, msg)
    }

    /// 409: o app não aceita esse comando (`can` falso).
    pub fn unsupported(msg: impl Into<String>) -> Self {
        Self::new(409, code::UNSUPPORTED, msg)
    }

    /// 422: o pedido não vale, nem tentando de novo.
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::new(422, code::INVALID_COMMAND, msg)
    }

    /// 503: barramento ou SMTC fora, sistema sem leitor ou player que não respondeu no prazo.
    pub fn unavailable(msg: impl Into<String>) -> Self {
        Self::new(503, code::UNAVAILABLE, msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_music_state_json_matches_contract() {
        let state = MusicState {
            active: Some(PlayerId("vlc".into())),
            players: vec![
                Player {
                    id: PlayerId("chromium.instance42".into()),
                    name: "Chromium".into(),
                    playback: Playback::Paused,
                    track: None,
                    position_ms: None,
                    volume: None,
                    can: Can::default(),
                    art_key: None,
                },
                Player {
                    id: PlayerId("vlc".into()),
                    name: "VLC media player".into(),
                    playback: Playback::Playing,
                    track: Some(Track {
                        title: "Faixa".into(),
                        artist: "Artista".into(),
                        album: Some("Álbum".into()),
                        duration_ms: Some(200_000),
                        has_art: true,
                    }),
                    position_ms: Some(1_500),
                    volume: Some(70),
                    can: Can { control: true, play: true, pause: true, next: true, previous: false, seek: true, volume: true },
                    art_key: Some("file:///tmp/capa.png".into()),
                },
            ],
            at_ms: 42,
        };
        let expected: serde_json::Value = serde_json::from_str(
            r#"{
                "active": "vlc",
                "players": [
                    {"id": "chromium.instance42", "name": "Chromium", "playback": "paused", "track": null,
                     "position_ms": null, "volume": null,
                     "can": {"control": false, "play": false, "pause": false, "next": false, "previous": false,
                             "seek": false, "volume": false},
                     "art_key": null},
                    {"id": "vlc", "name": "VLC media player", "playback": "playing",
                     "track": {"title": "Faixa", "artist": "Artista", "album": "Álbum", "duration_ms": 200000,
                               "has_art": true},
                     "position_ms": 1500, "volume": 70,
                     "can": {"control": true, "play": true, "pause": true, "next": true, "previous": false,
                             "seek": true, "volume": true},
                     "art_key": "file:///tmp/capa.png"}
                ],
                "at_ms": 42
            }"#,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(&state).unwrap(), expected);
        assert_eq!(serde_json::from_value::<MusicState>(expected).unwrap(), state);
        assert_eq!(serde_json::to_value(Playback::Stopped).unwrap(), "stopped");
    }

    #[test]
    fn model_command_json_uses_action_tag() {
        let parse = |json: &str| serde_json::from_str::<Command>(json);
        assert_eq!(parse(r#"{"action":"play"}"#).unwrap(), Command::Play);
        assert_eq!(parse(r#"{"action":"pause"}"#).unwrap(), Command::Pause);
        assert_eq!(parse(r#"{"action":"toggle"}"#).unwrap(), Command::Toggle);
        assert_eq!(parse(r#"{"action":"next"}"#).unwrap(), Command::Next);
        assert_eq!(parse(r#"{"action":"previous"}"#).unwrap(), Command::Previous);
        assert_eq!(parse(r#"{"action":"seek","position_ms":30000}"#).unwrap(), Command::Seek { position_ms: 30_000 });
        assert_eq!(parse(r#"{"action":"volume","percent":40}"#).unwrap(), Command::Volume { percent: 40 });
        assert!(parse(r#"{"action":"seek"}"#).is_err());
        assert!(parse(r#"{"action":"stop"}"#).is_err());
        assert_eq!(
            serde_json::to_value(Command::Volume { percent: 40 }).unwrap(),
            serde_json::json!({"action": "volume", "percent": 40})
        );
    }

    #[test]
    fn model_accepts_follows_can_and_toggle_follows_playback() {
        let mut player = crate::service::fixtures::player("a", Playback::Playing);
        player.can = Can::default();
        let all = [
            Command::Play,
            Command::Pause,
            Command::Toggle,
            Command::Next,
            Command::Previous,
            Command::Seek { position_ms: 1 },
            Command::Volume { percent: 1 },
        ];
        assert!(all.iter().all(|command| !player.accepts(command)), "sem `can` nada passa");

        player.can = Can { pause: true, ..Can::default() };
        assert!(player.accepts(&Command::Toggle), "tocando, alternar é pausar");
        player.playback = Playback::Paused;
        assert!(!player.accepts(&Command::Toggle), "pausado, alternar é tocar");
        player.can = Can { play: true, ..Can::default() };
        assert!(player.accepts(&Command::Toggle) && player.accepts(&Command::Play) && !player.accepts(&Command::Pause));

        player.can = Can { next: true, previous: true, seek: true, volume: true, ..Can::default() };
        for command in [Command::Next, Command::Previous, Command::Seek { position_ms: 1 }, Command::Volume { percent: 1 }] {
            assert!(player.accepts(&command), "{command:?}");
        }
    }

    #[test]
    fn model_error_helpers_carry_contract_codes() {
        let pairs = [
            (MusicError::no_player("x"), 409, "music_no_player"),
            (MusicError::unsupported("x"), 409, "music_unsupported"),
            (MusicError::invalid("x"), 422, "music_invalid_command"),
            (MusicError::unavailable("x"), 503, "music_unavailable"),
        ];
        for (error, status, code) in pairs {
            assert_eq!((error.status, error.code), (status, code));
        }
    }
}
