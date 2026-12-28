//! Sessões da SMTC do Windows (`GlobalSystemMediaTransportControlsSessionManager`).
//!
//! As conversões são puras e compilam em todo sistema; só o leitor WinRT é `cfg(windows)`.

use super::art::fnv1a_hex;
use crate::model::{Can, Command, MusicError, Playback, Player, PlayerId, Track};

/// `TimeSpan` e `DateTime` do WinRT contam em 100 ns.
const TICKS_PER_MS: i64 = 10_000;
/// `DateTime.UniversalTime` conta desde 1601-01-01; isto é 1970-01-01 nessa escala.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// Os `Is…Enabled` de `GlobalSystemMediaTransportControlsSessionPlaybackControls`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SmtcControls {
    pub(crate) play: bool,
    pub(crate) pause: bool,
    pub(crate) toggle: bool,
    pub(crate) next: bool,
    pub(crate) previous: bool,
    pub(crate) position: bool,
}

/// O que uma sessão SMTC publica, já tirado dos tipos WinRT.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SmtcValues {
    /// `GlobalSystemMediaTransportControlsSessionPlaybackStatus` cru; tocando e pausado são
    /// [`PLAYING`] e [`PAUSED`] (`Playing` e `Paused` do enum).
    pub(crate) status: i32,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: String,
    /// A sessão publica `Thumbnail`.
    pub(crate) has_thumbnail: bool,
    pub(crate) controls: SmtcControls,
    pub(crate) start_ticks: i64,
    pub(crate) end_ticks: i64,
    pub(crate) position_ticks: i64,
    /// `LastUpdatedTime.UniversalTime` da linha do tempo; 0 quando a sessão não informa.
    pub(crate) last_updated_ticks: i64,
}

const PLAYING: i32 = 4;
const PAUSED: i32 = 5;

/// Os ids já dados às sessões; `K` identifica a mesma sessão entre leituras.
#[derive(Clone, Debug)]
pub(crate) struct SessionIds<K> {
    seen: Vec<SeenSession<K>>,
}

#[derive(Clone, Debug)]
struct SeenSession<K> {
    key: K,
    app_id: String,
    index: usize,
}

impl<K> Default for SessionIds<K> {
    fn default() -> Self {
        Self { seen: Vec::new() }
    }
}

/// O id de cada sessão de `current` (identidade, AUMID), na ordem recebida, e o registro novo. O id
/// é o AUMID com um índice entre as de mesmo AUMID, porque abas do navegador dividem o AUMID. A
/// sessão já vista mantém o índice, mesmo que a ordem mude; a nova recebe o menor livre do seu AUMID;
/// a que saiu libera o dela.
pub(crate) fn assign_ids<K: PartialEq + Clone>(
    previous: &SessionIds<K>,
    current: &[(K, String)],
) -> (Vec<PlayerId>, SessionIds<K>) {
    let mut claimed = vec![false; previous.seen.len()];
    let kept: Vec<Option<usize>> = current
        .iter()
        .map(|(key, app_id)| {
            let found = (0..previous.seen.len())
                .find(|&at| !claimed[at] && previous.seen[at].key == *key && previous.seen[at].app_id == *app_id)?;
            claimed[found] = true;
            Some(previous.seen[found].index)
        })
        .collect();
    // As que continuam ocupam o índice antes das novas escolherem.
    let mut taken: std::collections::HashSet<(&str, usize)> = current
        .iter()
        .zip(&kept)
        .filter_map(|((_, app_id), index)| index.map(|index| (app_id.as_str(), index)))
        .collect();
    let indexes: Vec<usize> = current
        .iter()
        .zip(kept)
        .map(|((_, app_id), kept)| {
            kept.unwrap_or_else(|| {
                let mut index = 0;
                while !taken.insert((app_id.as_str(), index)) {
                    index += 1;
                }
                index
            })
        })
        .collect();
    let ids = current.iter().zip(&indexes).map(|((_, app_id), index)| PlayerId(format!("{app_id}#{index}"))).collect();
    let seen = current
        .iter()
        .zip(indexes)
        .map(|((key, app_id), index)| SeenSession { key: key.clone(), app_id: app_id.clone(), index })
        .collect();
    (ids, SessionIds { seen })
}

/// As sessões lidas, com o id do registro, viram players ordenados por `id`. Sessão que falhou
/// (`None`) fica fora.
pub(crate) fn to_players(sessions: Vec<(PlayerId, String, Option<SmtcValues>)>, now_ms: u64) -> Vec<Player> {
    let mut players: Vec<Player> = sessions
        .into_iter()
        .filter_map(|(id, app_id, values)| values.map(|values| from_smtc(id, &app_id, &values, now_ms)))
        .collect();
    players.sort_by(|a, b| a.id.cmp(&b.id));
    players
}

/// Converte a sessão SMTC; `now_ms` (época Unix) avança a posição, que a SMTC só atualiza em evento.
/// Sem linha do tempo informada (`last_updated_ticks` 0 ou fim antes do início), duração e posição
/// ficam ausentes em vez de zero.
pub(crate) fn from_smtc(id: PlayerId, app_id: &str, values: &SmtcValues, now_ms: u64) -> Player {
    let playback = match values.status {
        PLAYING => Playback::Playing,
        PAUSED => Playback::Paused,
        _ => Playback::Stopped,
    };
    let timeline = values.last_updated_ticks > 0 && values.end_ticks > values.start_ticks;
    let duration_ms = timeline.then(|| ms(values.end_ticks - values.start_ticks)).filter(|d| *d > 0);
    let has_art = values.has_thumbnail;
    let track = (!values.title.is_empty()).then(|| Track {
        title: values.title.clone(),
        artist: values.artist.clone(),
        album: Some(values.album.clone()).filter(|a| !a.is_empty()),
        duration_ms,
        has_art,
    });
    let position_ms = track.as_ref().filter(|_| timeline).map(|_| {
        let position = ms(values.position_ticks - values.start_ticks);
        let advanced = match playback {
            Playback::Playing => position + now_ms.saturating_sub(ms(values.last_updated_ticks - UNIX_EPOCH_TICKS)),
            _ => position,
        };
        duration_ms.map_or(advanced, |d| advanced.min(d))
    });
    // A capa vem como stream, sem endereço: a chave sai da faixa.
    let art_key = track.as_ref().filter(|_| has_art).map(|_| art_key(&values.title, &values.artist, &values.album));
    let c = values.controls;
    Player {
        id,
        // O nome amigável do app pede outra API; o AUMID já distingue.
        name: app_id.to_owned(),
        playback,
        track,
        position_ms,
        // A SMTC não tem volume por app.
        volume: None,
        can: Can {
            control: c.play || c.pause || c.toggle || c.next || c.previous || c.position,
            // Só alternar basta para tocar e pausar.
            play: c.play || c.toggle,
            pause: c.pause || c.toggle,
            next: c.next,
            previous: c.previous,
            seek: c.position,
            volume: false,
        },
        art_key,
    }
}

/// O pedido WinRT que um `Command` vira; `Nothing` quando o app já está como pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmtcCall {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek { position_ms: u64 },
    Nothing,
}

/// O comando pelos controles da sessão, conferidos antes de chamar o app. Tocar e pausar saem pelo
/// alternar quando é só o que o app aceita; a SMTC não tem volume por app.
pub(crate) fn plan_command(controls: SmtcControls, status: i32, command: &Command) -> Result<SmtcCall, MusicError> {
    let playing = status == PLAYING;
    let call = match command {
        Command::Play if controls.play => Some(SmtcCall::Play),
        Command::Play if controls.toggle => Some(if playing { SmtcCall::Nothing } else { SmtcCall::Toggle }),
        Command::Pause if controls.pause => Some(SmtcCall::Pause),
        Command::Pause if controls.toggle => Some(if playing { SmtcCall::Toggle } else { SmtcCall::Nothing }),
        Command::Toggle if controls.toggle => Some(SmtcCall::Toggle),
        Command::Toggle if playing && controls.pause => Some(SmtcCall::Pause),
        Command::Toggle if !playing && controls.play => Some(SmtcCall::Play),
        Command::Next if controls.next => Some(SmtcCall::Next),
        Command::Previous if controls.previous => Some(SmtcCall::Previous),
        Command::Seek { position_ms } if controls.position => Some(SmtcCall::Seek { position_ms: *position_ms }),
        _ => None,
    };
    call.ok_or_else(|| MusicError::unsupported("o app não aceita esse comando"))
}

/// A posição pedida na escala da linha do tempo, que começa em `StartTime`; limitada ao fim quando
/// a sessão informa um.
pub(crate) fn seek_ticks(start_ticks: i64, end_ticks: i64, position_ms: u64) -> i64 {
    let offset = i64::try_from(position_ms).unwrap_or(i64::MAX).saturating_mul(TICKS_PER_MS);
    let wanted = start_ticks.saturating_add(offset);
    if end_ticks > start_ticks { wanted.min(end_ticks) } else { wanted }
}

/// A chave da capa: título, artista e álbum.
fn art_key(title: &str, artist: &str, album: &str) -> String {
    // O separador impede que "ab" + "c" e "a" + "bc" deem a mesma chave.
    fnv1a_hex([title, artist, album].into_iter().flat_map(|part| part.bytes().chain([0xff])))
}

/// Ticks de 100 ns em milissegundos; negativo vira zero.
fn ms(ticks: i64) -> u64 {
    ticks.max(0) as u64 / TICKS_PER_MS as u64
}

#[cfg(windows)]
pub(crate) use reader::SmtcPlayers;

#[cfg(windows)]
mod reader {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use futures_util::future::{BoxFuture, join_all};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackInfo as PlaybackInfo,
    };
    use windows::Storage::Streams::{DataReader, IRandomAccessStreamWithContentType};

    use super::{SessionIds, SmtcCall, SmtcControls, SmtcValues, assign_ids, plan_command, seek_ticks, to_players};
    use crate::clock::{Clock, within};
    use crate::lock;
    use crate::model::{Art, Command, MusicError, Player, PlayerId, code};
    use crate::system::SystemPlayers;
    use crate::system::art::{MAX_ART_BYTES, art_from_bytes};

    /// Prazo de cada ida à SMTC (gerenciador, sessões, uma sessão, a capa).
    const READ_LIMIT: Duration = Duration::from_secs(2);
    /// Prazo do app para aceitar um comando.
    const COMMAND_LIMIT: Duration = Duration::from_secs(5);

    pub(crate) struct SmtcPlayers {
        clock: Arc<dyn Clock>,
        /// O `RequestAsync` custa uma ida ao serviço de mídia: o gerenciador fica entre leituras e
        /// sai na falha, para a próxima leitura pedir outro.
        cache: Mutex<Option<Cache>>,
    }

    /// O gerenciador e os ids que as sessões dele já receberam; saem juntos.
    struct Cache {
        manager: Manager,
        /// A sessão é reconhecida entre leituras pela igualdade do crate `windows` (identidade COM).
        /// Que o `GetSessions` devolva o mesmo objeto para a mesma sessão não foi provado no Windows;
        /// se não devolver, toda sessão parece nova a cada leitura e o id volta a ser o da posição.
        ids: SessionIds<Session>,
    }

    /// Falha de um comando: a recusa do contrato ou o erro do WinRT, que ainda pode ser sessão fechada.
    enum Failure {
        Music(MusicError),
        WinRt(windows::core::Error),
    }

    impl From<MusicError> for Failure {
        fn from(error: MusicError) -> Self {
            Self::Music(error)
        }
    }

    impl From<windows::core::Error> for Failure {
        fn from(error: windows::core::Error) -> Self {
            Self::WinRt(error)
        }
    }

    impl SmtcPlayers {
        pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
            Self { clock, cache: Mutex::new(None) }
        }

        async fn manager(&self) -> windows::core::Result<Manager> {
            let cached = lock(&self.cache).as_ref().map(|cache| cache.manager.clone());
            if let Some(manager) = cached {
                return Ok(manager);
            }
            let manager = Manager::RequestAsync()?.await?;
            // Outra leitura pode ter guardado um no meio: fica o dela, com o registro que já tiver.
            let mut cached = lock(&self.cache);
            Ok(cached.get_or_insert_with(|| Cache { manager, ids: SessionIds::default() }).manager.clone())
        }

        /// As sessões com id e AUMID, na ordem de `GetSessions`; a falha ou o prazo soltam o
        /// gerenciador e o registro dos ids.
        async fn sessions(&self) -> Result<Vec<(PlayerId, String, Session)>, MusicError> {
            let read = within(&*self.clock, READ_LIMIT, async {
                let manager = self.manager().await?;
                sessions_of(&manager).map(|sessions| (manager, sessions))
            })
            .await;
            let error = match read {
                Some(Ok((manager, sessions))) => return Ok(self.identify(&manager, sessions)),
                Some(Err(error)) => MusicError::unavailable(format!("SMTC indisponível: {error}")),
                None => MusicError::unavailable("a SMTC não respondeu no prazo"),
            };
            *lock(&self.cache) = None;
            Err(error)
        }

        /// Os ids pelo registro do gerenciador que leu. Se outra leitura o soltou ou trocou no meio, o
        /// registro dela não é dessas sessões: os ids saem de um vazio, sem gravar.
        fn identify(&self, manager: &Manager, sessions: Vec<Session>) -> Vec<(PlayerId, String, Session)> {
            let current: Vec<(Session, String)> = sessions
                .into_iter()
                .map(|session| {
                    let app_id = app_id_of(&session);
                    (session, app_id)
                })
                .collect();
            let ids = match lock(&self.cache).as_mut().filter(|cache| cache.manager == *manager) {
                Some(cache) => {
                    let (ids, seen) = assign_ids(&cache.ids, &current);
                    cache.ids = seen;
                    ids
                }
                None => assign_ids(&SessionIds::default(), &current).0,
            };
            ids.into_iter().zip(current).map(|(id, (session, app_id))| (id, app_id, session)).collect()
        }

        /// A sessão do `id` pelo registro; sumiu, `music_no_player`.
        async fn find(&self, id: &PlayerId) -> Result<Session, MusicError> {
            self.sessions()
                .await?
                .into_iter()
                .find_map(|(session_id, _, session)| (session_id == *id).then_some(session))
                .ok_or_else(|| MusicError::no_player(format!("a sessão {} não existe mais", id.0)))
        }

        /// Erro do WinRT num comando: a sessão fechada no meio é `music_no_player`, o resto é indisponível.
        async fn command_error(&self, id: &PlayerId, error: windows::core::Error) -> MusicError {
            match self.find(id).await {
                Err(gone) if gone.code == code::NO_PLAYER => gone,
                _ => MusicError::unavailable(format!("o app não recebeu o comando: {error}")),
            }
        }
    }

    impl SystemPlayers for SmtcPlayers {
        fn list(&self) -> BoxFuture<'_, Result<Vec<Player>, MusicError>> {
            Box::pin(async move {
                let sessions = self.sessions().await?;
                // Em paralelo e com prazo por sessão: um app travado não segura os outros.
                let reads = join_all(sessions.into_iter().map(|(id, app_id, session)| async move {
                    let values = match within(&*self.clock, READ_LIMIT, read_session(session)).await {
                        Some(Ok(values)) => Some(values),
                        Some(Err(error)) => {
                            tracing::debug!(%app_id, %error, "sessão SMTC ilegível");
                            None
                        }
                        None => {
                            tracing::debug!(%app_id, "sessão SMTC sem resposta no prazo");
                            None
                        }
                    };
                    (id, app_id, values)
                }))
                .await;
                Ok(to_players(reads, self.clock.now_ms()))
            })
        }

        fn send(&self, id: &PlayerId, command: &Command) -> BoxFuture<'_, Result<(), MusicError>> {
            let id = id.clone();
            let command = command.clone();
            Box::pin(async move {
                let session = self.find(&id).await?;
                match within(&*self.clock, COMMAND_LIMIT, run(&session, &command)).await {
                    Some(Ok(())) => Ok(()),
                    Some(Err(Failure::Music(error))) => Err(error),
                    Some(Err(Failure::WinRt(error))) => Err(self.command_error(&id, error).await),
                    None => Err(MusicError::unavailable("o app não respondeu ao comando no prazo")),
                }
            })
        }

        fn art(&self, id: &PlayerId, key: Option<String>) -> BoxFuture<'_, Result<Option<Art>, MusicError>> {
            let id = id.clone();
            Box::pin(async move {
                let session = self.find(&id).await?;
                // A capa que some ou não abre no meio da leitura é "sem capa", nunca erro.
                Ok(match within(&*self.clock, READ_LIMIT, thumbnail(session, key)).await {
                    Some(Ok(art)) => art,
                    Some(Err(error)) => {
                        tracing::debug!(player = %id.0, %error, "capa SMTC ilegível");
                        None
                    }
                    None => None,
                })
            })
        }
    }

    /// Fora do `async`: a lista do WinRT não é `Send` e não pode atravessar um `await`.
    fn sessions_of(manager: &Manager) -> windows::core::Result<Vec<Session>> {
        Ok(manager.GetSessions()?.into_iter().collect())
    }

    /// Sessão sem AUMID legível ainda conta no índice das outras.
    fn app_id_of(session: &Session) -> String {
        session.SourceAppUserModelId().map(|id| id.to_string_lossy()).unwrap_or_default()
    }

    async fn read_session(session: Session) -> windows::core::Result<SmtcValues> {
        let media = session.TryGetMediaPropertiesAsync()?.await?;
        let info = session.GetPlaybackInfo()?;
        let timeline = session.GetTimelineProperties()?;
        Ok(SmtcValues {
            status: info.PlaybackStatus()?.0,
            title: media.Title()?.to_string_lossy(),
            artist: media.Artist()?.to_string_lossy(),
            album: media.AlbumTitle()?.to_string_lossy(),
            // Sem capa o WinRT devolve o ponteiro nulo, que o crate entrega como erro.
            has_thumbnail: media.Thumbnail().is_ok(),
            controls: controls_of(&info)?,
            start_ticks: timeline.StartTime()?.Duration,
            end_ticks: timeline.EndTime()?.Duration,
            position_ticks: timeline.Position()?.Duration,
            last_updated_ticks: timeline.LastUpdatedTime()?.UniversalTime,
        })
    }

    fn controls_of(info: &PlaybackInfo) -> windows::core::Result<SmtcControls> {
        let controls = info.Controls()?;
        Ok(SmtcControls {
            play: controls.IsPlayEnabled()?,
            pause: controls.IsPauseEnabled()?,
            toggle: controls.IsPlayPauseToggleEnabled()?,
            next: controls.IsNextEnabled()?,
            previous: controls.IsPreviousEnabled()?,
            position: controls.IsPlaybackPositionEnabled()?,
        })
    }

    /// Controles e status lidos na hora do comando; o `false` do `Try…Async` é a recusa do app.
    async fn run(session: &Session, command: &Command) -> Result<(), Failure> {
        // Num bloco: o objeto do WinRT não atravessa o `await` da chamada.
        let planned = {
            let info = session.GetPlaybackInfo()?;
            plan_command(controls_of(&info)?, info.PlaybackStatus()?.0, command)?
        };
        let call = match planned {
            SmtcCall::Nothing => return Ok(()),
            SmtcCall::Play => session.TryPlayAsync()?,
            SmtcCall::Pause => session.TryPauseAsync()?,
            SmtcCall::Toggle => session.TryTogglePlayPauseAsync()?,
            SmtcCall::Next => session.TrySkipNextAsync()?,
            SmtcCall::Previous => session.TrySkipPreviousAsync()?,
            SmtcCall::Seek { position_ms } => {
                let timeline = session.GetTimelineProperties()?;
                let ticks = seek_ticks(timeline.StartTime()?.Duration, timeline.EndTime()?.Duration, position_ms);
                session.TryChangePlaybackPositionAsync(ticks)?
            }
        };
        if call.await? { Ok(()) } else { Err(MusicError::unsupported("o app recusou o comando").into()) }
    }

    async fn thumbnail(session: Session, key: Option<String>) -> windows::core::Result<Option<Art>> {
        let media = session.TryGetMediaPropertiesAsync()?.await?;
        if let Some(key) = key {
            // A faixa trocou desde a leitura: a capa nova não pode ficar guardada na chave da antiga.
            let (title, artist, album) = (media.Title()?.to_string_lossy(), media.Artist()?.to_string_lossy(), media.AlbumTitle()?.to_string_lossy());
            if key != super::art_key(&title, &artist, &album) {
                return Ok(None);
            }
        }
        let open = match media.Thumbnail() {
            Ok(thumbnail) => thumbnail.OpenReadAsync()?,
            Err(_) => return Ok(None),
        };
        let (reader, size) = reader_of(open.await?)?;
        if size > MAX_ART_BYTES as u64 {
            return Ok(None);
        }
        // Stream sem tamanho informado: lê até um byte além do teto, que o `art_from_bytes` recusa.
        let wanted = if size == 0 { MAX_ART_BYTES + 1 } else { size as usize };
        let loaded = reader.LoadAsync(wanted as u32)?.await?;
        let mut bytes = vec![0; loaded as usize];
        reader.ReadBytes(&mut bytes)?;
        Ok(art_from_bytes(bytes))
    }

    /// Fora do `async`: o stream do WinRT não é `Send`; o `DataReader` que o envolve é.
    fn reader_of(stream: IRandomAccessStreamWithContentType) -> windows::core::Result<(DataReader, u64)> {
        Ok((DataReader::CreateDataReader(&stream)?, stream.Size()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Instante arbitrário em ms da época Unix.
    const NOW_MS: u64 = 1_765_800_000_000;

    fn ticks_at(unix_ms: u64) -> i64 {
        UNIX_EPOCH_TICKS + unix_ms as i64 * 10_000
    }

    fn id(text: &str) -> PlayerId {
        PlayerId(text.into())
    }

    fn all_controls() -> SmtcControls {
        SmtcControls { play: true, pause: true, toggle: true, next: true, previous: true, position: true }
    }

    /// 3 min 35 s de faixa, em 30 s, atualizada agora.
    fn playing() -> SmtcValues {
        SmtcValues {
            status: 4,
            title: "Faixa".into(),
            artist: "A, B".into(),
            album: "Álbum".into(),
            has_thumbnail: true,
            controls: all_controls(),
            start_ticks: 0,
            end_ticks: 2_150_000_000,
            position_ticks: 300_000_000,
            last_updated_ticks: ticks_at(NOW_MS),
        }
    }

    #[test]
    fn smtc_session_becomes_the_contract_player() {
        let player = from_smtc(id("Spotify.exe#0"), "Spotify.exe", &playing(), NOW_MS);
        assert_eq!(player.id, id("Spotify.exe#0"));
        assert_eq!(player.name, "Spotify.exe");
        assert_eq!(player.playback, Playback::Playing);
        assert_eq!(
            player.track,
            Some(Track {
                title: "Faixa".into(),
                artist: "A, B".into(),
                album: Some("Álbum".into()),
                duration_ms: Some(215_000),
                has_art: true,
            })
        );
        assert_eq!(player.position_ms, Some(30_000));
        assert_eq!(player.volume, None);
        assert!(player.art_key.is_some());
    }

    #[test]
    fn smtc_status_maps_to_playback() {
        let mut values = playing();
        values.status = 5;
        assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).playback, Playback::Paused);
        for other in [0, 1, 2, 3, 9] {
            values.status = other;
            assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).playback, Playback::Stopped, "status {other}");
        }
        values.status = 4;
        assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).playback, Playback::Playing);
    }

    #[test]
    fn smtc_controls_map_to_can_and_volume_is_never_allowed() {
        let mut values = playing();
        let can = from_smtc(id("a#0"), "a", &values, NOW_MS).can;
        assert_eq!(can, Can { control: true, play: true, pause: true, next: true, previous: true, seek: true, volume: false });

        values.controls = SmtcControls { next: true, ..SmtcControls::default() };
        let can = from_smtc(id("a#0"), "a", &values, NOW_MS).can;
        assert_eq!(can, Can { control: true, play: false, pause: false, next: true, previous: false, seek: false, volume: false });

        // Só alternar: tocar e pausar saem por ele.
        values.controls = SmtcControls { toggle: true, ..SmtcControls::default() };
        let can = from_smtc(id("a#0"), "a", &values, NOW_MS).can;
        assert!(can.control && can.play && can.pause && !can.next && !can.seek && !can.volume);

        values.controls = SmtcControls::default();
        assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).can, Can::default());
    }

    #[test]
    fn smtc_without_timeline_has_no_position_nor_duration() {
        let values = SmtcValues { status: 4, title: "Faixa".into(), ..SmtcValues::default() };
        let player = from_smtc(id("a#0"), "a", &values, NOW_MS);
        assert_eq!(player.track.as_ref().map(|t| t.title.as_str()), Some("Faixa"));
        assert_eq!(player.track.as_ref().and_then(|t| t.duration_ms), None);
        assert_eq!(player.position_ms, None);

        // Linha do tempo atualizada, mas sem fim depois do início.
        let mut values = playing();
        values.end_ticks = values.start_ticks;
        let player = from_smtc(id("a#0"), "a", &values, NOW_MS);
        assert_eq!((player.track.and_then(|t| t.duration_ms), player.position_ms), (None, None));
    }

    #[test]
    fn smtc_playing_position_advances_since_last_update_up_to_duration() {
        let mut values = playing();
        values.last_updated_ticks = ticks_at(NOW_MS - 4_000);
        assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).position_ms, Some(34_000));

        values.status = 5;
        assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).position_ms, Some(30_000), "pausado não anda");

        values.status = 4;
        values.last_updated_ticks = ticks_at(NOW_MS - 600_000);
        assert_eq!(from_smtc(id("a#0"), "a", &values, NOW_MS).position_ms, Some(215_000));
    }

    #[test]
    fn smtc_position_counts_from_the_timeline_start() {
        let mut values = playing();
        values.start_ticks = 100_000_000;
        values.end_ticks = 2_250_000_000;
        values.position_ticks = 400_000_000;
        let player = from_smtc(id("a#0"), "a", &values, NOW_MS);
        assert_eq!(player.track.and_then(|t| t.duration_ms), Some(215_000));
        assert_eq!(player.position_ms, Some(30_000));
    }

    #[test]
    fn smtc_without_title_has_no_track_nor_art() {
        let values = SmtcValues { status: 3, has_thumbnail: true, ..SmtcValues::default() };
        let player = from_smtc(id("a#0"), "a", &values, NOW_MS);
        assert_eq!(player.track, None);
        assert_eq!(player.position_ms, None);
        assert_eq!(player.art_key, None);
    }

    #[test]
    fn smtc_art_key_is_the_fnv1a_of_title_artist_and_album() {
        assert_eq!(from_smtc(id("a#0"), "a", &playing(), NOW_MS).art_key.as_deref(), Some("e86bd202242f81b0"));
    }

    #[test]
    fn smtc_art_key_changes_with_the_track() {
        let key = |values: &SmtcValues| from_smtc(id("a#0"), "a", values, NOW_MS).art_key;
        let first = playing();
        let mut later = playing();
        later.position_ticks = 900_000_000;
        later.status = 5;
        assert_eq!(key(&first), key(&later), "a mesma faixa mantém a chave");

        for change in [
            SmtcValues { title: "Outra".into(), ..playing() },
            SmtcValues { artist: "C".into(), ..playing() },
            SmtcValues { album: "Outro".into(), ..playing() },
        ] {
            assert!(key(&change).is_some());
            assert_ne!(key(&change), key(&first), "{change:?}");
        }

        let without = SmtcValues { has_thumbnail: false, ..playing() };
        let player = from_smtc(id("a#0"), "a", &without, NOW_MS);
        assert_eq!(player.art_key, None);
        assert_eq!(player.track.map(|t| t.has_art), Some(false));
    }

    /// Uma leitura: `current` são (identidade, AUMID) na ordem de `GetSessions`.
    fn read(previous: &SessionIds<char>, current: &[(char, &str)]) -> (Vec<String>, SessionIds<char>) {
        let current: Vec<(char, String)> = current.iter().map(|(key, app_id)| (*key, app_id.to_string())).collect();
        let (ids, next) = assign_ids(previous, &current);
        (ids.into_iter().map(|id| id.0).collect(), next)
    }

    #[test]
    fn smtc_same_app_sessions_get_distinct_ids() {
        let (ids, _) = read(&SessionIds::default(), &[('a', "Chrome"), ('b', "Chrome"), ('c', "Chrome")]);
        assert_eq!(ids, ["Chrome#0", "Chrome#1", "Chrome#2"]);
    }

    #[test]
    fn smtc_sessions_keep_their_ids_when_an_earlier_one_closes() {
        let (_, seen) = read(&SessionIds::default(), &[('a', "Chrome"), ('b', "Chrome"), ('c', "Chrome")]);
        let (ids, _) = read(&seen, &[('b', "Chrome"), ('c', "Chrome")]);
        assert_eq!(ids, ["Chrome#1", "Chrome#2"]);
    }

    #[test]
    fn smtc_new_session_takes_the_lowest_free_index_of_its_app() {
        let (_, seen) = read(&SessionIds::default(), &[('a', "Chrome"), ('b', "Chrome"), ('c', "Chrome")]);
        let (_, seen) = read(&seen, &[('b', "Chrome"), ('c', "Chrome")]);
        let (ids, seen) = read(&seen, &[('b', "Chrome"), ('c', "Chrome"), ('d', "Chrome")]);
        assert_eq!(ids, ["Chrome#1", "Chrome#2", "Chrome#0"]);
        let (ids, _) = read(&seen, &[('e', "Chrome"), ('b', "Chrome"), ('c', "Chrome"), ('d', "Chrome")]);
        assert_eq!(ids, ["Chrome#3", "Chrome#1", "Chrome#2", "Chrome#0"]);
    }

    #[test]
    fn smtc_reordered_sessions_keep_their_ids() {
        let (_, seen) = read(&SessionIds::default(), &[('a', "Chrome"), ('b', "Chrome"), ('c', "Chrome")]);
        let (ids, _) = read(&seen, &[('c', "Chrome"), ('a', "Chrome"), ('b', "Chrome")]);
        assert_eq!(ids, ["Chrome#2", "Chrome#0", "Chrome#1"]);
    }

    #[test]
    fn smtc_ids_of_different_apps_do_not_interfere() {
        let (ids, seen) = read(&SessionIds::default(), &[('a', "Chrome"), ('s', "Spotify.exe"), ('b', "Chrome")]);
        assert_eq!(ids, ["Chrome#0", "Spotify.exe#0", "Chrome#1"]);
        let (ids, seen) = read(&seen, &[('s', "Spotify.exe"), ('b', "Chrome")]);
        assert_eq!(ids, ["Spotify.exe#0", "Chrome#1"]);
        let (ids, _) = read(&seen, &[('t', "Spotify.exe"), ('s', "Spotify.exe"), ('b', "Chrome"), ('x', "Chrome")]);
        assert_eq!(ids, ["Spotify.exe#1", "Spotify.exe#0", "Chrome#1", "Chrome#0"]);
    }

    #[test]
    fn smtc_players_are_sorted_and_skip_failed_sessions() {
        let sessions = vec![
            (id("Chrome#0"), "Chrome".to_string(), None),
            (id("Spotify.exe#0"), "Spotify.exe".to_string(), Some(playing())),
            (id("Chrome#1"), "Chrome".to_string(), Some(SmtcValues { status: 5, title: "Vídeo".into(), ..SmtcValues::default() })),
        ];
        let players = to_players(sessions, NOW_MS);
        let ids: Vec<&str> = players.iter().map(|p| p.id.0.as_str()).collect();
        assert_eq!(ids, ["Chrome#1", "Spotify.exe#0"]);
        assert_eq!(players[0].name, "Chrome");
        assert_eq!(players[0].playback, Playback::Paused);
    }

    #[test]
    fn smtc_command_follows_the_session_controls() {
        let all = all_controls();
        assert_eq!(plan_command(all, PLAYING, &Command::Play), Ok(SmtcCall::Play));
        assert_eq!(plan_command(all, PLAYING, &Command::Pause), Ok(SmtcCall::Pause));
        assert_eq!(plan_command(all, PAUSED, &Command::Toggle), Ok(SmtcCall::Toggle));
        assert_eq!(plan_command(all, PLAYING, &Command::Next), Ok(SmtcCall::Next));
        assert_eq!(plan_command(all, PLAYING, &Command::Previous), Ok(SmtcCall::Previous));
        assert_eq!(
            plan_command(all, PLAYING, &Command::Seek { position_ms: 9_000 }),
            Ok(SmtcCall::Seek { position_ms: 9_000 })
        );

        let none = SmtcControls::default();
        for command in [
            Command::Play,
            Command::Pause,
            Command::Toggle,
            Command::Next,
            Command::Previous,
            Command::Seek { position_ms: 1 },
        ] {
            let refused = plan_command(none, PAUSED, &command).unwrap_err();
            assert_eq!(refused.code, "music_unsupported", "{command:?}");
        }
    }

    #[test]
    fn smtc_volume_is_always_unsupported() {
        let refused = plan_command(all_controls(), PLAYING, &Command::Volume { percent: 40 }).unwrap_err();
        assert_eq!((refused.status, refused.code), (409, "music_unsupported"));
    }

    #[test]
    fn smtc_play_and_pause_go_through_toggle_when_it_is_all_the_app_has() {
        let toggle = SmtcControls { toggle: true, ..SmtcControls::default() };
        assert_eq!(plan_command(toggle, PAUSED, &Command::Play), Ok(SmtcCall::Toggle));
        assert_eq!(plan_command(toggle, PLAYING, &Command::Play), Ok(SmtcCall::Nothing));
        assert_eq!(plan_command(toggle, PLAYING, &Command::Pause), Ok(SmtcCall::Toggle));
        assert_eq!(plan_command(toggle, PAUSED, &Command::Pause), Ok(SmtcCall::Nothing));

        let play_pause = SmtcControls { play: true, pause: true, ..SmtcControls::default() };
        assert_eq!(plan_command(play_pause, PLAYING, &Command::Toggle), Ok(SmtcCall::Pause));
        assert_eq!(plan_command(play_pause, PAUSED, &Command::Toggle), Ok(SmtcCall::Play));
    }

    #[test]
    fn smtc_seek_ticks_count_from_the_start_and_stop_at_the_end() {
        assert_eq!(seek_ticks(0, 2_150_000_000, 30_000), 300_000_000);
        assert_eq!(seek_ticks(100_000_000, 2_250_000_000, 30_000), 400_000_000);
        assert_eq!(seek_ticks(0, 2_150_000_000, 600_000), 2_150_000_000);
        // Sem fim informado, não há teto.
        assert_eq!(seek_ticks(0, 0, 30_000), 300_000_000);
    }
}
