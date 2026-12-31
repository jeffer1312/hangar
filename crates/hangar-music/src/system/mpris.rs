//! Players MPRIS (`org.mpris.MediaPlayer2.*`) no D-Bus de sessão.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use zbus::zvariant::{OwnedValue, Value};

use super::{art, SystemPlayers};
use crate::clock::{within, Clock};
use crate::lock;
use crate::model::{Art, Can, Command, MusicError, Playback, Player, PlayerId, Track};

const BUS_PREFIX: &str = "org.mpris.MediaPlayer2.";
/// Proxy do playerctl: repetiria outro player da lista.
const PLAYERCTLD: &str = "playerctld";
const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
/// Prazo de cada ida ao barramento numa leitura: o `zbus` não tem prazo de método, e um player
/// travado seguraria a lista inteira.
/// Acima disto (30 dias) o `mpris:length` não é a duração de nada.
const MAX_LENGTH_US: i64 = 30 * 24 * 3_600 * 1_000_000;
/// Navegadores da família do Chromium: publicam `Volume` fixo em 1 e aceitam a gravação sem mudar nada.
const FIXED_VOLUME: &str = "chromium.";
const READ_LIMIT: Duration = Duration::from_secs(2);
/// Prazo de um comando inteiro: a leitura do estado na hora e a chamada.
const COMMAND_LIMIT: Duration = Duration::from_secs(3);
/// O `trackid` de quem não tem faixa: `SetPosition` com ele não faz nada.
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
/// Prazo de achar a capa (arquivo ou download); estourado, fica sem capa.
const ART_LIMIT: Duration = Duration::from_secs(5);
/// Redirecionamentos seguidos ao baixar a capa, todos em https.
const MAX_REDIRECTS: usize = 5;

/// O resultado de um `GetAll`: propriedade → valor.
type Props = HashMap<String, OwnedValue>;

#[derive(Debug)]
enum BusError {
    /// Sem D-Bus de sessão, ou falha fora de uma resposta do outro lado: a conexão é solta.
    NoBus(String),
    /// O nome não tem dono: o player fechou.
    NoOwner,
    /// O player ou o barramento respondeu com erro.
    Failed(String),
}

/// O barramento atrás de um trait: os testes trocam o D-Bus por dublê.
trait Bus: Send + Sync {
    /// Os nomes com dono no barramento de sessão.
    fn names(&self) -> BoxFuture<'_, Result<Vec<String>, BusError>>;
    /// Todas as propriedades de uma interface do player numa ida só.
    fn get_all<'a>(&'a self, name: &'a str, interface: &'static str) -> BoxFuture<'a, Result<Props, BusError>>;
    fn call<'a>(&'a self, name: &'a str, call: Call) -> BoxFuture<'a, Result<(), BusError>>;
}

/// O que um comando vira no barramento.
#[derive(Clone, Debug, PartialEq)]
enum Call {
    Play,
    Pause,
    Next,
    Previous,
    SetPosition { track_id: String, position_us: i64 },
    Seek { offset_us: i64 },
    SetVolume(f64),
}

/// O download da capa atrás de um trait: os testes não vão à rede.
trait Fetch: Send + Sync {
    /// O corpo da resposta; `None` em falha, acima do teto ou fora de https.
    fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Option<Vec<u8>>>;
}

pub(crate) struct MprisPlayers {
    bus: Arc<dyn Bus>,
    fetch: Arc<dyn Fetch>,
    clock: Arc<dyn Clock>,
    /// O nome do app (`Identity` da raiz) por nome no barramento: não muda enquanto o nome tem dono, e a
    /// leitura de cada tique pede só a interface do player. Sai quando o nome some do `ListNames`.
    identities: Mutex<HashMap<String, String>>,
}

impl MprisPlayers {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self::with(Arc::new(SessionBus::default()), Arc::new(HttpsFetch::new()), clock)
    }

    fn with(bus: Arc<dyn Bus>, fetch: Arc<dyn Fetch>, clock: Arc<dyn Clock>) -> Self {
        Self { bus, fetch, clock, identities: Mutex::default() }
    }

    /// A interface do player e, na primeira vez do nome, a raiz; quem não responde no prazo ou responde com
    /// erro fica fora desta leitura.
    async fn read(&self, id: PlayerId) -> Option<(Player, u64)> {
        let name = bus_name(&id);
        let known = lock(&self.identities).get(&name).cloned();
        let work = async {
            match known {
                Some(identity) => Ok::<_, BusError>((identity, self.bus.get_all(&name, PLAYER_INTERFACE).await?)),
                None => {
                    let both = futures_util::future::try_join(
                        self.bus.get_all(&name, ROOT_INTERFACE),
                        self.bus.get_all(&name, PLAYER_INTERFACE),
                    );
                    let (root, player) = both.await?;
                    let identity = identity_of(&id, &root);
                    lock(&self.identities).insert(name.clone(), identity.clone());
                    Ok((identity, player))
                }
            }
        };
        match within(&*self.clock, READ_LIMIT, work).await {
            Some(Ok((identity, player))) => Some((to_player(id, identity, &player), self.clock.now_ms())),
            Some(Err(error)) => {
                tracing::debug!(player = %name, ?error, "player MPRIS fora desta leitura");
                None
            }
            None => {
                tracing::debug!(player = %name, "player MPRIS não respondeu no prazo");
                None
            }
        }
    }
}

/// O nome no barramento do player que pode ser chamado: o `playerctld` seria ativado só por ser chamado.
fn checked_name(id: &PlayerId) -> Result<String, MusicError> {
    let name = bus_name(id);
    if player_id(&name).is_some() && zbus::names::WellKnownName::try_from(name.as_str()).is_ok() {
        Ok(name)
    } else {
        Err(MusicError::no_player(format!("não há player MPRIS {name}")))
    }
}

/// O player `elapsed_ms` depois de lido: a posição anda só tocando e para no fim da faixa.
fn walked(mut player: Player, elapsed_ms: u64) -> Player {
    if player.playback == Playback::Playing {
        let duration = player.track.as_ref().and_then(|track| track.duration_ms).unwrap_or(u64::MAX);
        player.position_ms = player.position_ms.map(|at| at.saturating_add(elapsed_ms).min(duration.max(at)));
    }
    player
}

fn late(name: &str) -> MusicError {
    MusicError::unavailable(format!("{name} não respondeu no prazo"))
}

fn bus_error(name: &str, error: BusError) -> MusicError {
    match error {
        BusError::NoOwner => MusicError::no_player(format!("{name} fechou")),
        BusError::NoBus(why) => MusicError::unavailable(format!("D-Bus de sessão fora: {why}")),
        BusError::Failed(why) => MusicError::unavailable(format!("{name} respondeu com erro: {why}")),
    }
}

/// A chamada que cumpre o comando, conferida contra o que o player diz aceitar agora.
fn plan_call(id: &PlayerId, props: &Props, command: &Command) -> Result<Call, MusicError> {
    let now = to_player(id.clone(), String::new(), props);
    if !now.accepts(command) {
        return Err(MusicError::unsupported(format!("o player não aceita {command:?}")));
    }
    Ok(match command {
        Command::Play => Call::Play,
        Command::Pause => Call::Pause,
        // O estado é o desta hora: `PlayPause` daria erro num player sem `CanPause` mesmo pausado.
        Command::Toggle if now.playback == Playback::Playing => Call::Pause,
        Command::Toggle => Call::Play,
        Command::Next => Call::Next,
        Command::Previous => Call::Previous,
        Command::Seek { position_ms } => {
            let length_us = length_us(props);
            let target_us = i64::try_from(position_ms.saturating_mul(1_000)).unwrap_or(i64::MAX);
            let target_us = length_us.map_or(target_us, |length| target_us.min(length));
            let track_id = meta(props, "mpris:trackid")
                .and_then(text)
                .filter(|id| id != NO_TRACK && zbus::zvariant::ObjectPath::try_from(id.as_str()).is_ok());
            match track_id {
                Some(track_id) => Call::SetPosition { track_id, position_us: target_us },
                // Sem faixa identificada, só o deslocamento relativo chega lá.
                None => {
                    let position_us = props.get("Position").and_then(|value| integer(value)).unwrap_or(0);
                    Call::Seek { offset_us: target_us.saturating_sub(position_us) }
                }
            }
        }
        Command::Volume { percent } => Call::SetVolume(f64::from(*percent) / 100.0),
    })
}

/// O id do player pelo nome no barramento; o `playerctld` e os nomes de fora do MPRIS não são player.
fn player_id(name: &str) -> Option<PlayerId> {
    name.strip_prefix(BUS_PREFIX).filter(|rest| !rest.is_empty() && *rest != PLAYERCTLD).map(|rest| PlayerId(rest.to_owned()))
}

fn bus_name(id: &PlayerId) -> String {
    format!("{BUS_PREFIX}{}", id.0)
}

impl SystemPlayers for MprisPlayers {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Player>, MusicError>> {
        Box::pin(async move {
            let names = within(&*self.clock, READ_LIMIT, self.bus.names())
                .await
                .ok_or_else(|| MusicError::unavailable("o D-Bus de sessão não respondeu no prazo"))?
                .map_err(|error| MusicError::unavailable(format!("o D-Bus de sessão não listou os players: {error:?}")))?;
            lock(&self.identities).retain(|name, _| names.contains(name));
            let reads = names.iter().filter_map(|name| player_id(name)).map(|id| self.read(id));
            let reads = futures_util::future::join_all(reads).await;
            // A lista só sai com o último player: a posição de quem respondeu antes anda até agora.
            let now = self.clock.now_ms();
            let mut players: Vec<Player> =
                reads.into_iter().flatten().map(|(player, at)| walked(player, now.saturating_sub(at))).collect();
            players.sort_by(|a, b| a.id.cmp(&b.id));
            Ok(players)
        })
    }
    fn send(&self, id: &PlayerId, command: &Command) -> BoxFuture<'_, Result<(), MusicError>> {
        let (checked, id, command) = (checked_name(id), id.clone(), command.clone());
        Box::pin(async move {
            let name = checked?;
            // O estado é lido na hora: o `trackid` da leitura anterior pode ser de outra faixa.
            let work = async {
                let props = self.bus.get_all(&name, PLAYER_INTERFACE).await.map_err(|error| bus_error(&name, error))?;
                let call = plan_call(&id, &props, &command)?;
                self.bus.call(&name, call).await.map_err(|error| bus_error(&name, error))
            };
            within(&*self.clock, COMMAND_LIMIT, work).await.unwrap_or_else(|| Err(late(&name)))
        })
    }
    fn art(&self, id: &PlayerId, key: Option<String>) -> BoxFuture<'_, Result<Option<Art>, MusicError>> {
        let checked = checked_name(id);
        Box::pin(async move {
            let name = checked?;
            let props = within(&*self.clock, READ_LIMIT, self.bus.get_all(&name, PLAYER_INTERFACE))
                .await
                .ok_or_else(|| late(&name))?
                .map_err(|error| bus_error(&name, error))?;
            let Some(url) = meta(&props, "mpris:artUrl").and_then(text) else {
                return Ok(None);
            };
            // A faixa trocou desde a leitura: a capa nova não pode ficar guardada na chave da antiga.
            if key.is_some_and(|key| key != art::fnv1a_hex(url.bytes())) {
                return Ok(None);
            }
            Ok(within(&*self.clock, ART_LIMIT, art_at(&url, &*self.fetch)).await.flatten())
        })
    }
}

/// A capa no endereço do `mpris:artUrl`. Arquivo que sumiu (o Chromium apaga a capa temporária ao trocar
/// de faixa), caminho de dentro de um sandbox Flatpak e qualquer outro esquema ficam sem capa.
async fn art_at(url: &str, fetch: &dyn Fetch) -> Option<Art> {
    let parsed = reqwest::Url::parse(url).ok()?;
    match parsed.scheme() {
        "file" => art::art_from_file(&parsed.to_file_path().ok()?).await,
        "https" => art::art_from_bytes(fetch.get(url).await?),
        _ => None,
    }
}

/// A capa por `https://` (o Spotify publica a URL do CDN), baixada no servidor.
struct HttpsFetch {
    client: Option<reqwest::Client>,
}

impl HttpsFetch {
    fn new() -> Self {
        // Redirecionar para http entregaria a capa sem TLS: para ali.
        let policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" || attempt.previous().len() >= MAX_REDIRECTS {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        let client = hangar_core::net::http_client().https_only(true).redirect(policy).build();
        if let Err(error) = &client {
            tracing::warn!(%error, "cliente HTTP da capa MPRIS não nasceu: capa por https fica sem");
        }
        Self { client: client.ok() }
    }
}

impl Fetch for HttpsFetch {
    fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let mut response = self.client.as_ref()?.get(url).send().await.ok()?;
            if !response.status().is_success() || response.content_length().is_some_and(|n| n > art::MAX_ART_BYTES as u64) {
                return None;
            }
            // O tamanho declarado pode mentir: o teto vale para o que chega.
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.ok()? {
                body.extend_from_slice(&chunk);
                if body.len() > art::MAX_ART_BYTES {
                    return None;
                }
            }
            Some(body)
        })
    }
}

/// O D-Bus de sessão, com uma conexão guardada entre leituras e refeita depois de cair.
#[derive(Default)]
struct SessionBus {
    /// Assíncrono para uma conexão só nascer quando várias leituras chegam juntas.
    connection: tokio::sync::Mutex<Option<zbus::Connection>>,
}

impl SessionBus {
    async fn connection(&self) -> Result<zbus::Connection, BusError> {
        let mut slot = self.connection.lock().await;
        if let Some(connection) = slot.as_ref() {
            return Ok(connection.clone());
        }
        let connection = zbus::Connection::session().await.map_err(|error| BusError::NoBus(error.to_string()))?;
        *slot = Some(connection.clone());
        Ok(connection)
    }

    /// Um método no destino; nunca ativa um serviço parado.
    async fn call<B, R>(&self, destination: &str, path: &str, interface: &str, method: &str, body: &B) -> Result<R, BusError>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let connection = self.connection().await?;
        let answer = async {
            let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(&connection)
                .destination(destination)?
                .path(path)?
                .interface(interface)?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await?;
            // Sem a flag, pedir a um player que fechou o abriria de novo pela ativação do D-Bus.
            let flags = zbus::proxy::MethodFlags::NoAutoStart.into();
            proxy.call_with_flags::<_, _, R>(method, flags, body).await?.ok_or(zbus::Error::InvalidReply)
        }
        .await;
        match answer {
            Ok(reply) => Ok(reply),
            Err(error) => {
                let error = classify(error);
                if matches!(error, BusError::NoBus(_)) {
                    *self.connection.lock().await = None;
                }
                Err(error)
            }
        }
    }
}

/// Resposta de erro vem do outro lado, com a conexão boa; qualquer outra falha solta a conexão, e a
/// próxima leitura reconecta.
fn classify(error: zbus::Error) -> BusError {
    const GONE: [&str; 2] = ["org.freedesktop.DBus.Error.ServiceUnknown", "org.freedesktop.DBus.Error.NameHasNoOwner"];
    match error {
        zbus::Error::MethodError(name, _, _) if GONE.contains(&name.as_str()) => BusError::NoOwner,
        zbus::Error::FDO(fdo) if matches!(*fdo, zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)) => {
            BusError::NoOwner
        }
        zbus::Error::MethodError(..) | zbus::Error::FDO(_) => BusError::Failed(error.to_string()),
        other => BusError::NoBus(other.to_string()),
    }
}

impl Bus for SessionBus {
    fn names(&self) -> BoxFuture<'_, Result<Vec<String>, BusError>> {
        Box::pin(self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames", &()))
    }

    fn get_all<'a>(&'a self, name: &'a str, interface: &'static str) -> BoxFuture<'a, Result<Props, BusError>> {
        Box::pin(async move { self.call(name, OBJECT_PATH, "org.freedesktop.DBus.Properties", "GetAll", &(interface,)).await })
    }

    fn call<'a>(&'a self, name: &'a str, call: Call) -> BoxFuture<'a, Result<(), BusError>> {
        Box::pin(async move {
            let simple = |method: &'static str| self.call::<_, ()>(name, OBJECT_PATH, PLAYER_INTERFACE, method, &());
            match call {
                Call::Play => simple("Play").await,
                Call::Pause => simple("Pause").await,
                Call::Next => simple("Next").await,
                Call::Previous => simple("Previous").await,
                Call::SetPosition { track_id, position_us } => {
                    let track = zbus::zvariant::ObjectPath::try_from(track_id.as_str()).map_err(|error| BusError::Failed(error.to_string()))?;
                    self.call(name, OBJECT_PATH, PLAYER_INTERFACE, "SetPosition", &(track, position_us)).await
                }
                Call::Seek { offset_us } => self.call(name, OBJECT_PATH, PLAYER_INTERFACE, "Seek", &(offset_us,)).await,
                Call::SetVolume(volume) => {
                    let body = (PLAYER_INTERFACE, "Volume", Value::from(volume));
                    self.call(name, OBJECT_PATH, "org.freedesktop.DBus.Properties", "Set", &body).await
                }
            }
        })
    }
}

/// O nome do app pela raiz; sem `Identity` (o Chromium sem janela a manda vazia), o id sem o `.instance123` do processo.
fn identity_of(id: &PlayerId, root: &Props) -> String {
    root.get("Identity").and_then(|value| text(value)).filter(|name| !name.is_empty()).unwrap_or_else(|| id.0.split(".instance").next().unwrap_or(&id.0).to_owned())
}

/// O `Player` do contrato a partir do nome do app e do `GetAll` da interface do player.
fn to_player(id: PlayerId, name: String, player: &Props) -> Player {
    let art_url = meta(player, "mpris:artUrl").and_then(text).filter(|url| !url.is_empty());
    let has_art = art_url.as_deref().is_some_and(|url| url.starts_with("file://") || url.starts_with("https://"));
    let volume = player.get("Volume").filter(|_| !id.0.starts_with(FIXED_VOLUME)).and_then(|value| float(value)).filter(|v| v.is_finite()).map(volume_percent);
    let control = flag(player, "CanControl");
    Player {
        name,
        id,
        playback: playback(player),
        track: track(player, has_art),
        position_ms: player.get("Position").and_then(|value| integer(value)).map(micros_to_ms),
        volume,
        can: Can {
            control,
            // MPRIS 2.2: sem `CanControl`, nenhum método vale e todo outro `Can*` é falso.
            play: control && flag(player, "CanPlay"),
            pause: control && flag(player, "CanPause"),
            next: control && flag(player, "CanGoNext"),
            previous: control && flag(player, "CanGoPrevious"),
            seek: control && flag(player, "CanSeek"),
            // O MPRIS não tem `CanSetVolume`: quem controla e publica `Volume` aceita gravá-lo.
            volume: control && volume.is_some(),
        },
        // Hash do `artUrl`: curta mesmo com a capa em `data:`.
        art_key: art_url.as_deref().map(|url| art::fnv1a_hex(url.bytes())),
    }
}

fn playback(player: &Props) -> Playback {
    match player.get("PlaybackStatus").and_then(|value| text(value)).as_deref() {
        Some("Playing") => Playback::Playing,
        Some("Paused") => Playback::Paused,
        _ => Playback::Stopped,
    }
}

/// Sem título não há faixa: é o que o navegador publica entre um vídeo e outro.
fn track(player: &Props, has_art: bool) -> Option<Track> {
    let title = meta(player, "xesam:title").and_then(text).filter(|title| !title.is_empty())?;
    Some(Track {
        title,
        artist: meta(player, "xesam:artist").map(|value| texts(value).join(", ")).unwrap_or_default(),
        album: meta(player, "xesam:album").and_then(text).filter(|album| !album.is_empty()),
        duration_ms: length_us(player).map(micros_to_ms),
        has_art,
    })
}

/// A duração; a transmissão ao vivo do Chromium vem com o maior inteiro, e sem fim não há duração.
fn length_us(player: &Props) -> Option<i64> {
    meta(player, "mpris:length").and_then(integer).filter(|us| (1..MAX_LENGTH_US).contains(us))
}

fn micros_to_ms(us: i64) -> u64 {
    us.max(0) as u64 / 1_000
}

/// O MPRIS permite `Volume` acima de 1.0 (amplificação); o contrato vai até 100.
fn volume_percent(volume: f64) -> u8 {
    (volume.clamp(0.0, 1.0) * 100.0).round() as u8
}

fn flag(props: &Props, name: &str) -> bool {
    props.get(name).is_some_and(|value| matches!(unwrap(value), Value::Bool(true)))
}

/// Uma chave do `Metadata` (`a{sv}`).
fn meta<'a>(player: &'a Props, key: &str) -> Option<&'a Value<'a>> {
    let Value::Dict(dict) = unwrap(player.get("Metadata")?) else {
        return None;
    };
    dict.iter().find(|(k, _)| matches!(unwrap(k), Value::Str(s) if s.as_str() == key)).map(|(_, value)| unwrap(value))
}

/// Tira as camadas de variante (`v`) em volta do valor.
fn unwrap<'a, 'b>(value: &'a Value<'b>) -> &'a Value<'b> {
    match value {
        Value::Value(inner) => unwrap(inner),
        other => other,
    }
}

fn text(value: &Value<'_>) -> Option<String> {
    match unwrap(value) {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        _ => None,
    }
}

/// `xesam:artist` é lista pelo MPRIS, mas há player que manda texto.
fn texts(value: &Value<'_>) -> Vec<String> {
    match unwrap(value) {
        Value::Array(items) => items.iter().filter_map(text).filter(|s| !s.is_empty()).collect(),
        other => text(other).into_iter().filter(|s| !s.is_empty()).collect(),
    }
}

/// O MPRIS pede `x`, mas há player que manda `t` ou 32 bits.
fn integer(value: &Value<'_>) -> Option<i64> {
    match unwrap(value) {
        Value::I64(n) => Some(*n),
        Value::U64(n) => i64::try_from(*n).ok(),
        Value::I32(n) => Some(i64::from(*n)),
        Value::U32(n) => Some(i64::from(*n)),
        _ => None,
    }
}

fn float(value: &Value<'_>) -> Option<f64> {
    match unwrap(value) {
        Value::F64(n) => Some(*n),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use crate::system::art::PNG;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};
    use zbus::zvariant::ObjectPath;

    enum Fake {
        Answers { root: Props, player: Props },
        Fails,
        Hangs,
    }

    /// O barramento de mentira: `names: None` é o D-Bus de sessão fora.
    #[derive(Default)]
    struct FakeBus {
        names: Mutex<Option<Vec<String>>>,
        players: Mutex<HashMap<String, Fake>>,
        /// Tudo o que chegou ao barramento: `GetAll` e chamadas.
        asked: Mutex<Vec<String>>,
        calls: Mutex<Vec<(String, Call)>>,
    }

    impl FakeBus {
        fn with(players: Vec<(&str, Fake)>) -> Self {
            let players: HashMap<String, Fake> = players.into_iter().map(|(name, fake)| (name.to_owned(), fake)).collect();
            let mut names: Vec<String> = players.keys().cloned().collect();
            names.extend([":1.42".to_owned(), "org.freedesktop.Notifications".to_owned()]);
            Self { names: Mutex::new(Some(names)), players: Mutex::new(players), ..Self::default() }
        }
    }

    impl Bus for FakeBus {
        fn names(&self) -> BoxFuture<'_, Result<Vec<String>, BusError>> {
            Box::pin(async move { self.names.lock().unwrap().clone().ok_or_else(|| BusError::NoBus("sem D-Bus de sessão".into())) })
        }
        fn get_all<'a>(&'a self, name: &'a str, interface: &'static str) -> BoxFuture<'a, Result<Props, BusError>> {
            Box::pin(async move {
                self.asked.lock().unwrap().push(format!("{name} GetAll {interface}"));
                let answer = match self.players.lock().unwrap().get(name) {
                    None => Err(BusError::NoOwner),
                    Some(Fake::Fails) => Err(BusError::Failed("o player respondeu com erro".into())),
                    Some(Fake::Hangs) => Ok(None),
                    Some(Fake::Answers { root, player }) => {
                        let props = if interface == ROOT_INTERFACE { root } else { player };
                        Ok(Some(props.iter().map(|(k, v)| (k.clone(), v.try_clone().unwrap())).collect()))
                    }
                };
                match answer {
                    Ok(Some(props)) => Ok(props),
                    Ok(None) => std::future::pending().await,
                    Err(error) => Err(error),
                }
            })
        }
        fn call<'a>(&'a self, name: &'a str, call: Call) -> BoxFuture<'a, Result<(), BusError>> {
            Box::pin(async move {
                self.asked.lock().unwrap().push(format!("{name} {call:?}"));
                self.calls.lock().unwrap().push((name.to_owned(), call));
                Ok(())
            })
        }
    }

    /// A rede de mentira: URL → corpo.
    #[derive(Default)]
    struct FakeFetch {
        bodies: HashMap<String, Vec<u8>>,
        asked: Mutex<Vec<String>>,
    }

    impl Fetch for FakeFetch {
        fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Option<Vec<u8>>> {
            Box::pin(async move {
                self.asked.lock().unwrap().push(url.to_owned());
                self.bodies.get(url).cloned()
            })
        }
    }

    fn players(bus: &Arc<FakeBus>, clock: Arc<FakeClock>) -> MprisPlayers {
        MprisPlayers::with(bus.clone(), Arc::new(FakeFetch::default()), clock)
    }

    fn answers(identity: &str, player: Props) -> Fake {
        Fake::Answers { root: props(vec![("Identity", Value::from(identity.to_owned()))]), player }
    }

    fn props(entries: Vec<(&str, Value<'_>)>) -> Props {
        entries.into_iter().map(|(key, value)| (key.to_owned(), value.try_to_owned().unwrap())).collect()
    }

    fn metadata(entries: Vec<(&'static str, Value<'static>)>) -> Value<'static> {
        Value::from(entries.into_iter().collect::<HashMap<&'static str, Value<'static>>>())
    }

    fn vlc() -> String {
        "VLC media player".into()
    }

    fn playing() -> Props {
        props(vec![
            ("PlaybackStatus", Value::from("Playing")),
            (
                "Metadata",
                metadata(vec![
                    ("mpris:trackid", Value::from(ObjectPath::try_from("/org/videolan/vlc/playlist/7").unwrap())),
                    ("mpris:length", Value::from(215_000_000_i64)),
                    ("xesam:title", Value::from("Faixa")),
                    ("xesam:artist", Value::from(vec!["A", "B"])),
                    ("xesam:album", Value::from("Álbum")),
                    ("mpris:artUrl", Value::from("file:///tmp/capa.png")),
                ]),
            ),
            ("Position", Value::from(30_000_000_i64)),
            ("Volume", Value::from(0.5_f64)),
            ("CanControl", Value::from(true)),
            ("CanPlay", Value::from(true)),
            ("CanPause", Value::from(true)),
            ("CanGoNext", Value::from(true)),
            ("CanGoPrevious", Value::from(false)),
            ("CanSeek", Value::from(true)),
        ])
    }

    #[test]
    fn mpris_properties_become_the_contract_player() {
        let player = to_player(PlayerId("vlc".into()), vlc(), &playing());
        assert!(player.art_key.is_some());
        assert_eq!(
            player,
            Player {
                id: PlayerId("vlc".into()),
                name: "VLC media player".into(),
                playback: Playback::Playing,
                track: Some(Track {
                    title: "Faixa".into(),
                    artist: "A, B".into(),
                    album: Some("Álbum".into()),
                    duration_ms: Some(215_000),
                    has_art: true,
                }),
                position_ms: Some(30_000),
                volume: Some(50),
                can: Can { control: true, play: true, pause: true, next: true, previous: false, seek: true, volume: true },
                art_key: player.art_key.clone(),
            }
        );
    }

    #[test]
    fn mpris_paused_and_unknown_status() {
        let mut player = playing();
        player.insert("PlaybackStatus".into(), Value::from("Paused").try_to_owned().unwrap());
        assert_eq!(to_player(PlayerId("vlc".into()), vlc(), &player).playback, Playback::Paused);
        player.insert("PlaybackStatus".into(), Value::from("Buffering").try_to_owned().unwrap());
        assert_eq!(to_player(PlayerId("vlc".into()), vlc(), &player).playback, Playback::Stopped);
    }

    #[test]
    fn mpris_empty_title_has_no_track() {
        let mut player = playing();
        let empty = metadata(vec![("xesam:title", Value::from("")), ("xesam:artist", Value::from(vec!["A"]))]);
        player.insert("Metadata".into(), empty.try_to_owned().unwrap());
        assert_eq!(to_player(PlayerId("vlc".into()), vlc(), &player).track, None);
        player.remove("Metadata");
        assert_eq!(to_player(PlayerId("vlc".into()), vlc(), &player).track, None);
    }

    #[test]
    fn mpris_art_outside_file_and_https_is_not_art() {
        let mut player = playing();
        let http = metadata(vec![("xesam:title", Value::from("Faixa")), ("mpris:artUrl", Value::from("http://x/capa.png"))]);
        player.insert("Metadata".into(), http.try_to_owned().unwrap());
        let read = to_player(PlayerId("vlc".into()), vlc(), &player);
        assert_eq!(read.track.map(|track| track.has_art), Some(false));
        assert!(read.art_key.is_some());
    }

    #[test]
    fn mpris_art_key_is_the_fnv1a_of_the_art_url() {
        assert_eq!(to_player(PlayerId("vlc".into()), vlc(), &playing()).art_key.as_deref(), Some("e0748036e3837682"));
    }

    #[test]
    fn mpris_art_key_is_short_and_changes_with_the_art() {
        let key = |url: String| {
            let player = with_metadata(playing(), vec![("xesam:title", Value::from("Faixa")), ("mpris:artUrl", Value::from(url))]);
            to_player(PlayerId("vlc".into()), vlc(), &player).art_key.unwrap()
        };
        let first = key("file:///tmp/capa.png".into());
        assert_eq!(key("file:///tmp/capa.png".into()), first, "a mesma capa mantém a chave");
        assert_ne!(key("file:///tmp/outra.png".into()), first);
        // Um player que publique a capa em `data:` não incha cada evento.
        let inline = key(format!("data:image/png;base64,{}", "A".repeat(64 * 1024)));
        assert!(inline.len() <= 16, "{} bytes", inline.len());
        assert_ne!(inline, key(format!("data:image/png;base64,{}B", "A".repeat(64 * 1024))));
    }

    #[tokio::test]
    async fn mpris_list_skips_playerctld_and_sorts_by_id() {
        let bus = Arc::new(FakeBus::with(vec![
            ("org.mpris.MediaPlayer2.vlc", answers("VLC media player", playing())),
            ("org.mpris.MediaPlayer2.playerctld", answers("playerctld", playing())),
            ("org.mpris.MediaPlayer2.brave.instance12", answers("Brave", playing())),
        ]));
        let list = players(&bus, Arc::new(FakeClock::new(0))).list().await.unwrap();
        let ids: Vec<&str> = list.iter().map(|player| player.id.0.as_str()).collect();
        assert_eq!(ids, ["brave.instance12", "vlc"]);
        assert_eq!(list[0].name, "Brave");
    }

    #[test]
    fn mpris_list_drops_failing_and_stuck_players() {
        let bus = Arc::new(FakeBus::with(vec![
            ("org.mpris.MediaPlayer2.vlc", answers("VLC media player", playing())),
            ("org.mpris.MediaPlayer2.brave.instance1", Fake::Fails),
            ("org.mpris.MediaPlayer2.firefox.instance_1_2", Fake::Hangs),
        ]));
        let clock = Arc::new(FakeClock::new(0));
        let players = players(&bus, clock.clone());
        let mut cx = Context::from_waker(Waker::noop());
        let mut list = players.list();
        assert!(list.as_mut().poll(&mut cx).is_pending(), "o player travado não segurou a leitura");
        assert_eq!(clock.sleepers(), 1, "a leitura do player travado não armou o prazo");

        clock.advance(READ_LIMIT);
        let Poll::Ready(Ok(list)) = list.as_mut().poll(&mut cx) else { panic!("a lista não saiu no prazo") };
        let ids: Vec<&str> = list.iter().map(|player| player.id.0.as_str()).collect();
        assert_eq!(ids, ["vlc"]);
        assert_eq!(list[0].position_ms, Some(32_000), "a posição lida no começo saiu como se fosse de agora");
    }

    #[test]
    fn mpris_app_without_a_name_is_called_by_the_bus_name_without_the_process() {
        let unnamed = props(vec![("Identity", Value::from(""))]);
        assert_eq!(identity_of(&PlayerId("chromium.instance28359".into()), &unnamed), "chromium");
        assert_eq!(identity_of(&PlayerId("vlc".into()), &Props::default()), "vlc");
    }

    /// Os `GetAll` da raiz pedidos ao barramento.
    fn root_reads(bus: &FakeBus) -> usize {
        bus.asked.lock().unwrap().iter().filter(|asked| asked.ends_with(&format!("GetAll {ROOT_INTERFACE}"))).count()
    }

    #[tokio::test]
    async fn mpris_list_reads_the_identity_once_while_the_name_stays_on_the_bus() {
        let bus = vlc_bus(playing());
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        players.list().await.unwrap();
        bus.players.lock().unwrap().insert("org.mpris.MediaPlayer2.vlc".into(), answers("VLC novo", playing()));
        let list = players.list().await.unwrap();
        assert_eq!((root_reads(&bus), list[0].name.as_str()), (1, "VLC media player"), "o tique releu a raiz");

        let names = bus.names.lock().unwrap().replace(vec![":1.42".into()]);
        assert!(players.list().await.unwrap().is_empty());
        *bus.names.lock().unwrap() = names;
        let list = players.list().await.unwrap();
        assert_eq!((root_reads(&bus), list[0].name.as_str()), (2, "VLC novo"), "o nome que saiu do barramento não esqueceu o app");
    }

    #[tokio::test]
    async fn mpris_list_without_session_bus_is_unavailable() {
        let bus = Arc::new(FakeBus::default());
        let error = players(&bus, Arc::new(FakeClock::new(0))).list().await.unwrap_err();
        assert_eq!(error.code, "music_unavailable");
    }

    #[tokio::test]
    async fn mpris_list_volume_over_one_is_capped_and_missing_volume_cannot_be_set() {
        let mut loud = playing();
        loud.insert("Volume".into(), Value::from(1.25_f64).try_to_owned().unwrap());
        let mut mute = playing();
        mute.remove("Volume");
        let bus = Arc::new(FakeBus::with(vec![
            ("org.mpris.MediaPlayer2.loud", answers("Alto", loud)),
            ("org.mpris.MediaPlayer2.mute", answers("Sem volume", mute)),
        ]));
        let list = players(&bus, Arc::new(FakeClock::new(0))).list().await.unwrap();
        assert_eq!((list[0].volume, list[0].can.volume), (Some(100), true));
        assert_eq!((list[1].volume, list[1].can.volume), (None, false));
    }

    #[test]
    fn mpris_chromium_has_no_volume_and_a_live_stream_has_no_duration() {
        let id = || PlayerId("chromium.instance42".into());
        let live = with_metadata(playing(), vec![("xesam:title", Value::from("Ao vivo")), ("mpris:length", Value::from(i64::MAX))]);
        let read = to_player(id(), "Chromium".into(), &live);
        assert_eq!((read.volume, read.can.volume), (None, false));
        assert_eq!(read.track.and_then(|track| track.duration_ms), None);
        let refused = plan_call(&id(), &live, &Command::Volume { percent: 30 }).unwrap_err();
        assert_eq!(refused.code, "music_unsupported");
    }

    #[tokio::test]
    async fn mpris_art_of_another_track_is_not_served_under_the_old_key() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("capa.png");
        std::fs::write(&png, PNG).unwrap();
        let url = file_url(&png);
        let players = players(&art_bus(&url), Arc::new(FakeClock::new(0)));
        let art = |key: &str| players.art(&PlayerId("vlc".into()), Some(key.to_owned()));
        assert!(art(&art::fnv1a_hex(url.bytes())).await.unwrap().is_some());
        assert_eq!(art("capa-antiga").await.unwrap(), None);
    }

    fn vlc_bus(player: Props) -> Arc<FakeBus> {
        Arc::new(FakeBus::with(vec![("org.mpris.MediaPlayer2.vlc", answers("VLC media player", player))]))
    }

    fn calls(bus: &FakeBus) -> Vec<Call> {
        bus.calls.lock().unwrap().iter().map(|(_, call)| call.clone()).collect()
    }

    fn with_metadata(mut player: Props, entries: Vec<(&'static str, Value<'static>)>) -> Props {
        player.insert("Metadata".into(), metadata(entries).try_to_owned().unwrap());
        player
    }

    #[tokio::test]
    async fn mpris_simple_commands_call_their_methods() {
        let bus = vlc_bus(playing());
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        let vlc = PlayerId("vlc".into());
        for command in [Command::Play, Command::Pause, Command::Toggle, Command::Next] {
            players.send(&vlc, &command).await.unwrap();
        }
        assert_eq!(calls(&bus), [Call::Play, Call::Pause, Call::Pause, Call::Next]);
        assert!(bus.calls.lock().unwrap().iter().all(|(name, _)| name == "org.mpris.MediaPlayer2.vlc"));
    }

    #[tokio::test]
    async fn mpris_seek_uses_set_position_with_the_trackid_read_at_command_time() {
        let bus = vlc_bus(playing());
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        players.list().await.unwrap();
        let next_track = with_metadata(
            playing(),
            vec![
                ("mpris:trackid", Value::from(ObjectPath::try_from("/org/videolan/vlc/playlist/8").unwrap())),
                ("mpris:length", Value::from(215_000_000_i64)),
                ("xesam:title", Value::from("Outra")),
            ],
        );
        bus.players.lock().unwrap().insert("org.mpris.MediaPlayer2.vlc".into(), answers("VLC media player", next_track));

        players.send(&PlayerId("vlc".into()), &Command::Seek { position_ms: 60_000 }).await.unwrap();
        assert_eq!(
            calls(&bus),
            [Call::SetPosition { track_id: "/org/videolan/vlc/playlist/8".into(), position_us: 60_000_000 }]
        );
    }

    #[tokio::test]
    async fn mpris_seek_without_trackid_moves_by_offset_capped_at_duration() {
        let no_track = with_metadata(
            playing(),
            vec![
                ("mpris:trackid", Value::from(ObjectPath::try_from(NO_TRACK).unwrap())),
                ("mpris:length", Value::from(215_000_000_i64)),
                ("xesam:title", Value::from("Faixa")),
            ],
        );
        let bus = vlc_bus(no_track);
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        let vlc = PlayerId("vlc".into());
        players.send(&vlc, &Command::Seek { position_ms: 300_000 }).await.unwrap();

        let untracked = with_metadata(playing(), vec![("xesam:title", Value::from("Faixa"))]);
        bus.players.lock().unwrap().insert("org.mpris.MediaPlayer2.vlc".into(), answers("VLC media player", untracked));
        players.send(&vlc, &Command::Seek { position_ms: 60_000 }).await.unwrap();

        // Posição lida: 30 s. Sem duração conhecida, o deslocamento vai inteiro.
        assert_eq!(calls(&bus), [Call::Seek { offset_us: 185_000_000 }, Call::Seek { offset_us: 30_000_000 }]);
    }

    #[tokio::test]
    async fn mpris_volume_writes_the_property() {
        let bus = vlc_bus(playing());
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        let vlc = PlayerId("vlc".into());
        players.send(&vlc, &Command::Volume { percent: 40 }).await.unwrap();
        assert_eq!(calls(&bus), [Call::SetVolume(0.4)]);
    }

    #[tokio::test]
    async fn mpris_command_the_player_cannot_take_is_unsupported_without_calling() {
        let mut player = playing();
        player.insert("CanPause".into(), Value::from(false).try_to_owned().unwrap());
        player.remove("Volume");
        let bus = vlc_bus(player);
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        let vlc = PlayerId("vlc".into());
        for command in [Command::Previous, Command::Pause, Command::Toggle, Command::Volume { percent: 10 }] {
            let error = players.send(&vlc, &command).await.unwrap_err();
            assert_eq!(error.code, "music_unsupported", "{command:?}");
        }
        assert_eq!(calls(&bus), []);
    }

    #[tokio::test]
    async fn mpris_toggle_sends_the_call_the_state_allows() {
        let mut player = playing();
        player.insert("PlaybackStatus".into(), Value::from("Paused").try_to_owned().unwrap());
        player.insert("CanPause".into(), Value::from(false).try_to_owned().unwrap());
        let bus = vlc_bus(player);
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        players.send(&PlayerId("vlc".into()), &Command::Toggle).await.unwrap();
        assert_eq!(calls(&bus), [Call::Play]);
    }

    #[tokio::test]
    async fn mpris_player_without_control_takes_no_command() {
        let mut player = playing();
        player.insert("CanControl".into(), Value::from(false).try_to_owned().unwrap());
        assert!(!to_player(PlayerId("vlc".into()), vlc(), &player).can.play, "CanPlay vale só com CanControl");
        let bus = vlc_bus(player);
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        let error = players.send(&PlayerId("vlc".into()), &Command::Play).await.unwrap_err();
        assert_eq!(error.code, "music_unsupported");
        assert_eq!(calls(&bus), []);
    }

    #[test]
    fn mpris_stuck_player_command_is_unavailable_at_the_limit() {
        let bus = Arc::new(FakeBus::with(vec![("org.mpris.MediaPlayer2.vlc", Fake::Hangs)]));
        let clock = Arc::new(FakeClock::new(0));
        let players = players(&bus, clock.clone());
        let mut cx = Context::from_waker(Waker::noop());
        let vlc = PlayerId("vlc".into());
        let mut send = players.send(&vlc, &Command::Play);
        assert!(send.as_mut().poll(&mut cx).is_pending());
        assert_eq!(clock.sleepers(), 1, "o comando não armou o prazo");

        clock.advance(COMMAND_LIMIT);
        let Poll::Ready(Err(error)) = send.as_mut().poll(&mut cx) else { panic!("o comando não desistiu no prazo") };
        assert_eq!(error.code, "music_unavailable");
    }

    #[tokio::test]
    async fn mpris_command_to_name_without_owner_is_no_player() {
        let bus = vlc_bus(playing());
        let players = players(&bus, Arc::new(FakeClock::new(0)));
        let error = players.send(&PlayerId("spotify".into()), &Command::Play).await.unwrap_err();
        assert_eq!(error.code, "music_no_player");
        // O proxy do playerctl nunca é player: pedir a ele o ativaria.
        bus.asked.lock().unwrap().clear();
        let error = players.send(&PlayerId("playerctld".into()), &Command::Play).await.unwrap_err();
        assert_eq!(error.code, "music_no_player");
        assert_eq!(*bus.asked.lock().unwrap(), Vec::<String>::new());
        assert_eq!(calls(&bus), []);
    }

    fn art_bus(url: &str) -> Arc<FakeBus> {
        vlc_bus(with_metadata(playing(), vec![("xesam:title", Value::from("Faixa")), ("mpris:artUrl", Value::from(url.to_owned()))]))
    }

    async fn art_of(url: &str) -> Option<Art> {
        players(&art_bus(url), Arc::new(FakeClock::new(0))).art(&PlayerId("vlc".into()), None).await.unwrap()
    }

    fn file_url(path: &std::path::Path) -> String {
        reqwest::Url::from_file_path(path).unwrap().to_string()
    }

    #[tokio::test]
    async fn mpris_art_reads_a_small_png_file() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("capa da faixa.png");
        std::fs::write(&png, PNG).unwrap();
        assert_eq!(art_of(&file_url(&png)).await, Some(Art { mime: "image/png", bytes: PNG.into() }));
    }

    #[tokio::test]
    async fn mpris_art_that_is_not_an_image_is_no_art() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("capa.png");
        std::fs::write(&text, "não é imagem").unwrap();
        assert_eq!(art_of(&file_url(&text)).await, None);
    }

    #[tokio::test]
    async fn mpris_art_over_http_or_another_scheme_is_no_art() {
        for url in ["http://exemplo.com/capa.png", "data:image/png;base64,iVBORw0KGgo=", "capa.png"] {
            let bus = art_bus(url);
            let fetch = Arc::new(FakeFetch { bodies: HashMap::from([(url.to_owned(), PNG.to_vec())]), ..FakeFetch::default() });
            let players = MprisPlayers::with(bus, fetch.clone(), Arc::new(FakeClock::new(0)));
            assert_eq!(players.art(&PlayerId("vlc".into()), None).await.unwrap(), None, "{url}");
            assert_eq!(*fetch.asked.lock().unwrap(), Vec::<String>::new(), "{url}");
        }
    }

    #[tokio::test]
    async fn mpris_art_over_https_comes_from_the_fetcher() {
        let url = "https://i.scdn.co/image/capa";
        let fetch = Arc::new(FakeFetch { bodies: HashMap::from([(url.to_owned(), PNG.to_vec())]), ..FakeFetch::default() });
        let players = MprisPlayers::with(art_bus(url), fetch.clone(), Arc::new(FakeClock::new(0)));
        let art = players.art(&PlayerId("vlc".into()), None).await.unwrap();
        assert_eq!(art, Some(Art { mime: "image/png", bytes: PNG.into() }));
        assert_eq!(*fetch.asked.lock().unwrap(), [url]);

        let players = MprisPlayers::with(art_bus("https://i.scdn.co/image/sumiu"), fetch, Arc::new(FakeClock::new(0)));
        assert_eq!(players.art(&PlayerId("vlc".into()), None).await.unwrap(), None);
    }

    #[tokio::test]
    async fn mpris_art_of_a_player_that_closed_is_no_player() {
        let players = players(&art_bus("file:///tmp/capa.png"), Arc::new(FakeClock::new(0)));
        let error = players.art(&PlayerId("spotify".into()), None).await.unwrap_err();
        assert_eq!(error.code, "music_no_player");
    }
}
