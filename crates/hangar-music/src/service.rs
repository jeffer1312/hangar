//! Serviço da música: configuração em memória, leitores do sistema, escolha do ativo e comandos.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use crate::active::pick_active;
use crate::clock::Clock;
use crate::config::{ConfigFile, MusicConfig};
use crate::feed::Report;
use crate::lock;
use crate::model::{Art, Command, MusicError, MusicState, Playback, Player, PlayerId};
use crate::system::SystemPlayers;

pub struct MusicService {
    /// `None` onde não há leitor (macOS): estado vazio e comandos indisponíveis.
    system: Option<Arc<dyn SystemPlayers>>,
    clock: Arc<dyn Clock>,
    file: ConfigFile,
    /// Lida uma vez e regravada só pelo serviço; em `Arc` porque toda leitura a consulta.
    config: tokio::sync::Mutex<Option<Arc<MusicConfig>>>,
    /// Última leitura que deu certo: a capa só se pede de player que está nela, e o produtor publica a
    /// que um comando acabou de fazer.
    last: Mutex<Option<Arc<MusicState>>>,
    /// Reprodução de cada player na última leitura que deu certo; `None` antes da primeira, para a
    /// subida com algo tocando não soltar a escolha manual guardada.
    seen: Mutex<Option<HashMap<PlayerId, Seen>>>,
    /// Uma leitura por vez: a que começou antes e terminou depois daria por parado quem já tocava, e a volta
    /// dele soltaria a escolha manual.
    reading: tokio::sync::Mutex<()>,
    /// Um comando por vez: clique duplo, agente e dono juntos não se cruzam no mesmo app.
    turn: tokio::sync::Mutex<()>,
    /// Acorda o produtor depois de um comando ou da troca do player, sem esperar a cadência.
    wake: Notify,
    art: Mutex<Option<CachedArt>>,
    /// Falha que não volta como erro: gravação de `music.json` e o que vem depois de um comando já enviado.
    report: Report,
}

/// Um player na última leitura: o leitor deixa de fora quem estourou o prazo ou deu erro, e essa falta
/// não é "parou de tocar". A entrada dura uma leitura de carência; duas faltas seguidas a apagam.
#[derive(Clone, Copy)]
struct Seen {
    playback: Playback,
    missed: bool,
}

/// A última capa servida; a chave é o `art_key` do player na leitura em que ela foi pedida.
struct CachedArt {
    player: PlayerId,
    key: String,
    art: Art,
}

impl MusicService {
    pub fn new(system: Option<Arc<dyn SystemPlayers>>, clock: Arc<dyn Clock>, file: ConfigFile, report: Report) -> Self {
        Self {
            system,
            clock,
            file,
            config: tokio::sync::Mutex::new(None),
            last: Mutex::new(None),
            seen: Mutex::new(None),
            reading: tokio::sync::Mutex::new(()),
            turn: tokio::sync::Mutex::new(()),
            wake: Notify::new(),
            art: Mutex::new(None),
            report,
        }
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// O sinal que o produtor espera junto da cadência.
    pub(crate) fn woken(&self) -> &Notify {
        &self.wake
    }

    /// A última leitura que deu certo.
    pub(crate) fn last(&self) -> Option<Arc<MusicState>> {
        lock(&self.last).clone()
    }

    /// A configuração da vaga, lida do arquivo na primeira vez.
    async fn loaded(&self, slot: &mut Option<Arc<MusicConfig>>) -> Result<Arc<MusicConfig>, MusicError> {
        if let Some(config) = slot.as_ref() {
            return Ok(config.clone());
        }
        let config = Arc::new(self.file.load().await?);
        *slot = Some(config.clone());
        Ok(config)
    }

    /// Aplica a mudança e grava só se algo mudou. Gravação que falha vai para o diário e a mudança vale em
    /// memória: disco cheio não tira o player da tela nem recusa comando.
    async fn update_config(&self, change: impl FnOnce(&mut MusicConfig)) -> Result<Arc<MusicConfig>, MusicError> {
        let mut slot = self.config.lock().await;
        let current = self.loaded(&mut *slot).await?;
        let mut next = (*current).clone();
        change(&mut next);
        if next == *current {
            return Ok(current);
        }
        if let Err(error) = self.file.save(&next).await {
            (self.report)(&error);
        }
        let next = Arc::new(next);
        *slot = Some(next.clone());
        Ok(next)
    }

    /// Lê o sistema agora.
    ///
    /// # Errors
    ///
    /// `music_config_unreadable` (503); a falha do leitor (`music_unavailable`).
    pub async fn state(&self) -> Result<Arc<MusicState>, MusicError> {
        let Some(system) = &self.system else {
            let empty = MusicState { active: None, players: Vec::new(), at_ms: self.clock.now_ms() };
            return Ok(Arc::new(empty));
        };
        let _reading = self.reading.lock().await;
        let players = system.list().await?;
        let state = Arc::new(self.settle(players).await?);
        *lock(&self.last) = Some(state.clone());
        Ok(state)
    }

    /// Guarda o que foi visto, solta a escolha manual quando outro player passa a tocar, grava o
    /// último usado quando muda e escolhe o ativo.
    async fn settle(&self, players: Vec<Player>) -> Result<MusicState, MusicError> {
        let started: Vec<PlayerId> = {
            let mut seen = lock(&self.seen);
            let before = seen.take();
            let started = before.as_ref().map_or_else(Vec::new, |before| {
                players
                    .iter()
                    .filter(|p| p.playback == Playback::Playing && before.get(&p.id).map(|s| s.playback) != Some(Playback::Playing))
                    .map(|p| p.id.clone())
                    .collect()
            });
            // O invisível entra como lido: parado e sem faixa é um "não tocando" de fato.
            let mut next: HashMap<PlayerId, Seen> =
                players.iter().map(|p| (p.id.clone(), Seen { playback: p.playback, missed: false })).collect();
            for (id, was) in before.into_iter().flatten().filter(|(_, was)| !was.missed) {
                next.entry(id).or_insert(Seen { missed: true, ..was });
            }
            *seen = Some(next);
            started
        };
        let players: Vec<Player> = players.into_iter().filter(Player::is_visible).collect();
        let mut active = None;
        self.update_config(|config| {
            if let Some(first) = started.first() {
                if config.manual.as_ref().is_some_and(|manual| started.iter().any(|s| s != manual)) {
                    config.manual = None;
                }
                config.last_used = Some(first.clone());
            }
            active = pick_active(&players, config.manual.as_ref(), config.last_used.as_ref());
            if active.as_ref().is_some_and(|id| players.iter().any(|p| p.id == *id && p.playback == Playback::Playing)) {
                config.last_used = active.clone();
            }
        })
        .await?;
        Ok(MusicState { active, players, at_ms: self.clock.now_ms() })
    }

    /// Manda o comando ao player pedido ou, sem ele, ao ativo de uma leitura feita agora (sem lista
    /// aberta não há produtor, e a última leitura pode ser de muito antes).
    ///
    /// # Errors
    ///
    /// - `music_invalid_command` (422) com volume acima de 100.
    /// - `music_no_player` (409) sem player ou com o pedido fora da leitura.
    /// - `music_unsupported` (409) quando o `can` do player não aceita o comando.
    /// - `music_unavailable` (503) sem leitor; as falhas do leitor e da configuração.
    pub async fn command(&self, player: Option<PlayerId>, command: Command) -> Result<Arc<MusicState>, MusicError> {
        if let Command::Volume { percent } = command
            && percent > 100
        {
            return Err(MusicError::invalid("o volume vai de 0 a 100"));
        }
        let system = self.system.as_ref().ok_or_else(no_reader)?;
        // O prazo de cada pedido é do leitor: player travado não prende a vez para sempre.
        let _turn = self.turn.lock().await;
        // O player que a última leitura já dá por apto dispensa reler todos antes: um app travado atrasaria o
        // clique em outro. Quem confere o estado desta hora é o `send`.
        let known = player.as_ref().filter(|id| {
            self.last().is_some_and(|state| state.players.iter().any(|p| p.id == **id && p.accepts(&command)))
        });
        let target = match known {
            Some(id) => id.clone(),
            None => {
                let state = self.state().await?;
                let target = match player {
                    Some(id) => id,
                    None => state.active.clone().ok_or_else(|| MusicError::no_player("nenhum player tocando ou pausado"))?,
                };
                let current =
                    state.players.iter().find(|p| p.id == target).ok_or_else(|| MusicError::no_player("o player pedido não existe"))?;
                if !current.accepts(&command) {
                    return Err(MusicError::unsupported(format!("{} não aceita esse comando", current.name)));
                }
                target
            }
        };
        system.send(&target, &command).await?;
        // O comando já foi: responder erro faria quem repete um toggle desfazer o primeiro.
        if let Err(error) = self.update_config(|config| config.last_used = Some(target)).await {
            (self.report)(&error);
        }
        let after = self.state().await;
        // Acordado só depois da releitura gravada em `last`: o produtor a publica sem ler de novo.
        self.wake.notify_one();
        after.or_else(|error| {
            (self.report)(&error);
            self.last().ok_or(error)
        })
    }

    /// Escolha do seletor do cartão; vale até outro player passar a tocar.
    ///
    /// # Errors
    ///
    /// `music_no_player` (409) com player fora da leitura; os de [`MusicService::state`].
    pub async fn set_manual(&self, player: PlayerId) -> Result<Arc<MusicState>, MusicError> {
        let read = self.state().await?;
        if !read.players.iter().any(|p| p.id == player) {
            return Err(MusicError::no_player("o player pedido não existe"));
        }
        let config = self.update_config(|config| config.manual = Some(player)).await?;
        let active = pick_active(&read.players, config.manual.as_ref(), config.last_used.as_ref());
        let state = Arc::new(MusicState { active, ..(*read).clone() });
        *lock(&self.last) = Some(state.clone());
        self.wake.notify_one();
        Ok(state)
    }

    /// A capa do player, que precisa estar na última leitura. Guarda a última servida pelo `art_key`:
    /// o cartão a pede de novo a cada abertura, e o leitor relê arquivo ou baixa a URL. `version`: o `art_key` que quem
    /// pede tem na tela; capa de outra versão não sai, para não ficar guardada na chave errada.
    ///
    /// # Errors
    ///
    /// `music_no_player` (409) com player fora da última leitura ou que fechou; `music_unavailable`
    /// (503) sem leitor ou com o leitor fora.
    pub async fn art(&self, player: &PlayerId, version: Option<&str>) -> Result<Option<Art>, MusicError> {
        let system = self.system.as_ref().ok_or_else(no_reader)?;
        let key = lock(&self.last)
            .as_ref()
            .and_then(|state| state.players.iter().find(|p| p.id == *player))
            .map(|p| p.art_key.clone())
            .ok_or_else(|| MusicError::no_player("o player pedido não está na última leitura"))?;
        if version.is_some_and(|version| key.as_deref() != Some(version)) {
            return Ok(None);
        }
        if let Some(key) = &key
            && let Some(cached) = lock(&self.art).as_ref().filter(|c| c.player == *player && c.key == *key)
        {
            return Ok(Some(cached.art.clone()));
        }
        let art = system.art(player, key.clone()).await?;
        if let (Some(key), Some(art)) = (key, &art) {
            *lock(&self.art) = Some(CachedArt { player: player.clone(), key, art: art.clone() });
        }
        Ok(art)
    }
}

fn no_reader() -> MusicError {
    MusicError::unavailable("este sistema não tem leitor do controle de mídia")
}

#[cfg(test)]
pub(crate) mod fixtures;

#[cfg(test)]
mod tests;
