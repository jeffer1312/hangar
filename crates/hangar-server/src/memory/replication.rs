//! Vínculos privados por projeto. O token da frota só permite transportar envelopes.
mod depot;
mod protocol;
mod worker;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::ConnectInfo;
use axum::http::request::Parts;
use hangar_core::fs::{atomic_write, read_replaced};
use hangar_memory::{
    Error,
    replica::{self, Cursor},
    seal::{self, Card, Identity},
    settings,
    store::Store,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::routes::AppState;

pub(super) use depot::deposit;
pub(super) use protocol::exchange;
pub(super) use protocol::{call, link, parse};
pub(crate) use worker::spawn;

pub(super) const EXCHANGE: &str = "/api/memory/exchange";
pub(super) const DEPOSIT: &str = "/api/memory/deposit";
pub(super) const LINK: &str = "/api/memory/link";
const LIMIT: usize = 512 * 1024;

#[derive(Default)]
pub(crate) struct Service {
    pub(crate) wake: Notify,
    #[cfg(test)]
    key: Option<Arc<Identity>>,
}

impl Service {
    async fn key(&self, create: bool) -> Result<Arc<Identity>, Error> {
        #[cfg(test)]
        return self.key.clone().ok_or(if create {
            Error::Unavailable
        } else {
            Error::Disabled
        });
        #[cfg(not(test))]
        Identity::load(create).await.map(Arc::new)
    }
}

pub(super) fn owner_device(st: &AppState, parts: &Parts) -> bool {
    if let Some(device) = parts.extensions.get::<crate::connect::gate::DeviceCaller>() {
        return st.connect_devices.approved_app(&device.id);
    }
    parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| {
            peer.0.ip().is_loopback()
                && !parts
                    .headers
                    .keys()
                    .any(|name| name == "forwarded" || name.as_str().starts_with("x-forwarded-"))
        })
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Command {
    Status,
    Retry {
        peer: String,
        local_card: String,
    },
    Relay {
        peer: String,
        local_card: String,
        relay: Option<String>,
    },
    Host {
        enabled: bool,
    },
    Resolve {
        id: String,
        hash: String,
    },
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    generation: u64,
    hosting: bool,
    links: Vec<Link>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Link {
    local: Card,
    remote: Option<Card>,
    relay: Option<String>,
    epoch: u64,
    confirmed: Cursor,
    pending: Vec<Pending>,
    cleanup: Vec<String>,
    problem: Option<String>,
}

impl Link {
    fn new(local: Card) -> Self {
        Self {
            local,
            remote: None,
            relay: None,
            epoch: 0,
            confirmed: Cursor::default(),
            pending: vec![],
            cleanup: vec![],
            problem: None,
        }
    }

    fn retire_pending(&mut self) {
        self.cleanup
            .extend(self.pending.drain(..).map(|item| item.ticket));
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    ticket: String,
    end: Cursor,
    attempt: Option<Attempt>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Attempt {
    envelope: seal::Envelope,
    more: bool,
}

// Restaurar o diretório de notas não restaura autorizações revogadas.
fn authorization(root: &Path, link: &Link) -> Result<PathBuf, Error> {
    let dir = root
        .parent()
        .ok_or(Error::Unavailable)?
        .join("memory-approvals");
    if dir.is_symlink() {
        return Err(Error::Unavailable);
    }
    let name = hangar_core::ids::sha256_hex(&encode(&(link.local.scope(), link.local.peer()))?);
    let path = dir.join(name);
    if path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

fn approved(root: &Path, link: &Link) -> Result<bool, Error> {
    if link.remote.is_none() {
        return Ok(true);
    }
    match read_replaced(&authorization(root, link)?) {
        Ok(bytes) => Ok(bytes == link.channel()?.as_bytes()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

impl Book {
    fn read(root: &Path, generation: u64) -> Result<Self, Error> {
        let path = root.join("sync.json");
        if path.is_symlink() {
            return Err(Error::Unavailable);
        }
        match read_replaced(&path) {
            Ok(data) => {
                let mut result: Self =
                    serde_json::from_slice(&data).map_err(|_| Error::Unavailable)?;
                if result.generation <= generation {
                    let mut valid = Vec::new();
                    for link in result.links {
                        if approved(root, &link)? {
                            valid.push(link)
                        }
                    }
                    result.links = valid;
                    return Ok(result);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        Ok(Self {
            generation,
            ..Self::default()
        })
    }

    fn save(&self, root: &Path) -> Result<(), Error> {
        atomic_write(&root.join("sync.json"), &encode(self)?)?;
        Ok(())
    }

    /// O cartão local fica gravado antes de ir para a outra máquina: quando as duas oferecem
    /// o mesmo escopo ao mesmo tempo, cada uma responde com o cartão que já mandou.
    fn offer(
        &mut self,
        key: &Identity,
        machine: &str,
        peer: &str,
        scope: &str,
    ) -> Result<Card, Error> {
        if let Some(link) = self
            .links
            .iter()
            .find(|v| v.local.scope() == scope && v.local.peer() == peer)
        {
            key.verify_local(&link.local)?;
            return Ok(link.local.clone());
        }
        let local = key.card(machine, peer, scope)?;
        self.links.push(Link::new(local.clone()));
        Ok(local)
    }

    /// Aprova o cartão da outra máquina da frota para o mesmo escopo. Um cartão novo dela
    /// (identidade refeita, backup restaurado) substitui o anterior e recomeça o envio.
    fn settle(
        &mut self,
        root: &Path,
        key: &Identity,
        machine: &str,
        remote: Card,
    ) -> Result<Card, Error> {
        let local = self.offer(key, machine, remote.machine(), remote.scope())?;
        let link = self
            .links
            .iter_mut()
            .find(|v| v.local == local)
            .ok_or(Error::Conflict)?;
        if link.remote.as_ref() == Some(&remote) {
            return Ok(local);
        }
        key.mailbox(&link.local, &remote)?;
        if link.remote.is_some() {
            link.epoch = link.epoch.checked_add(1).ok_or(Error::Unavailable)?;
            link.confirmed = Cursor::default();
            link.retire_pending();
        }
        link.remote = Some(remote);
        let file = authorization(root, link)?;
        std::fs::create_dir_all(file.parent().ok_or(Error::Unavailable)?)?;
        atomic_write(&file, link.channel()?.as_bytes())?;
        Ok(local)
    }

    fn find(&mut self, scope: &str, peer: &str, card: &str) -> Result<&mut Link, Error> {
        let link = self
            .links
            .iter_mut()
            .find(|v| v.local.scope() == scope && v.local.peer() == peer)
            .ok_or(Error::Conflict)?;
        if link.local.encode()? != card {
            return Err(Error::Conflict);
        }
        Ok(link)
    }
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::Invalid)
}

async fn locked<T: Send + 'static>(
    st: &AppState,
    generation: u64,
    work: impl FnOnce(&Path, &mut Book) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let dir = st.hangar_dir.clone();
    tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, generation, |root| {
            work(root, &mut Book::read(root, generation)?)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

fn display_code(card: &Card) -> String {
    let hash = card.fingerprint();
    format!(
        "{} {} {} {}",
        &hash[..8],
        &hash[8..16],
        &hash[16..24],
        &hash[24..32]
    )
}

fn validate_relay(peers: &[String], peer: &str, relay: &Option<String>) -> Result<(), Error> {
    if relay
        .as_ref()
        .is_some_and(|id| id == peer || !peers.contains(id))
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub(super) fn manage(
    st: &Arc<AppState>,
    root: &Path,
    generation: u64,
    store: &Store,
    command: Command,
) -> Result<Value, Error> {
    let mut book = Book::read(root, generation)?;
    let scope = store.project_id()?;
    let machine = st.current_server_id();
    let mut peers = st.peers.enabled_ids();
    peers.retain(|id| id != &machine);
    let blocked = |link: &Link| {
        if settings::paused(root, scope) {
            Some("capture")
        } else if link.local.machine() != machine || !peers.iter().any(|id| id == link.local.peer())
        {
            Some("peer")
        } else {
            None
        }
    };
    let mut purge = None;
    let changed = !matches!(command, Command::Status);
    let stop_hosting = matches!(command, Command::Host { enabled: false });
    match command {
        Command::Status => (),
        Command::Host { enabled } => {
            if enabled && !book.hosting {
                // Uma limpeza interrompida não pode reabrir a fila anterior.
                depot::clear(root)?;
            }
            book.hosting = enabled;
        }
        Command::Retry { peer, local_card } => {
            let link = book.find(scope, &peer, &local_card)?;
            if link.remote.is_none() || blocked(link).is_some() {
                return Err(Error::Disabled);
            }
            link.problem = None;
            // Uma máquina restaurada pode ter perdido até o último recibo confirmado.
            link.epoch = link.epoch.checked_add(1).ok_or(Error::Unavailable)?;
            link.confirmed = Cursor::default();
            link.retire_pending();
        }
        Command::Relay {
            peer,
            local_card,
            relay,
        } => {
            validate_relay(&peers, &peer, &relay)?;
            let link = book.find(scope, &peer, &local_card)?;
            if link.relay != relay {
                purge = Some(link.clone());
                link.epoch = link.epoch.checked_add(1).ok_or(Error::Unavailable)?;
                link.relay = relay;
                link.pending.clear();
                link.cleanup.clear();
            }
        }
        Command::Resolve { id, hash } => {
            replica::resolve(store, &id, &hash)?;
            st.embeddings.changed();
        }
    }
    if changed {
        book.save(root)?;
        if stop_hosting {
            depot::clear(root)?;
        }
        if let Some(old) = purge
            && old.remote.is_some()
            && old.relay.is_some()
        {
            worker::purge(st.clone(), old);
        }
        st.memory_sync.wake.notify_one();
    }
    let stats = replica::status(store)?;
    let mut links = Vec::new();
    for link in book.links.iter().filter(|v| v.local.scope() == scope) {
        let received = match &link.remote {
            Some(remote) => replica::received(store, &seal::channel(&link.local, remote)?)?.seq,
            None => 0,
        };
        let confirmed = if replica::is_current(store, &link.confirmed)? {
            link.confirmed.seq
        } else {
            0
        };
        let deposited = link
            .pending
            .iter()
            .rev()
            .find(|item| item.attempt.is_none())
            .map_or(0, |item| item.end.seq);
        links.push(json!({
            "peer":link.local.peer(),"card":link.local.encode()?,"fingerprint":display_code(&link.local),
            "approved":link.remote.is_some(),"blocked":blocked(link),"relay":link.relay,
            "confirmed":confirmed,"deposited":deposited,"pending":stats.head.seq.saturating_sub(confirmed),
            "received":received,"problem":link.problem
        }));
    }
    Ok(
        json!({"machine":machine,"peers":peers,"hosting":book.hosting,"notes":stats.notes,
        "head":stats.head.seq,"links":links,"conflicts":stats.conflicts}),
    )
}
