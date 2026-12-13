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
pub(crate) use worker::spawn;

pub(super) const EXCHANGE: &str = "/api/memory/exchange";
pub(super) const DEPOSIT: &str = "/api/memory/deposit";
const LIMIT: usize = 512 * 1024;

#[derive(Default)]
pub(crate) struct Service {
    pub(super) wake: Notify,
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
    Offer {
        peer: String,
    },
    Inspect {
        peer: String,
        card: String,
    },
    Approve {
        peer: String,
        local_card: String,
        card: String,
        relay: Option<String>,
    },
    Pause {
        peer: String,
        local_card: String,
        paused: bool,
    },
    Revoke {
        peer: String,
        local_card: String,
    },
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
    paused: bool,
    epoch: u64,
    confirmed: Cursor,
    pending: Vec<Pending>,
    cleanup: Vec<String>,
    problem: Option<String>,
}

impl Link {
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

pub(super) async fn command_key(
    st: &AppState,
    command: &Command,
    generation: u64,
) -> Result<Option<Arc<Identity>>, Error> {
    let create = match command {
        Command::Offer { .. } => {
            locked(st, generation, |_, book| Ok(book.links.is_empty())).await?
        }
        Command::Approve { .. } => false,
        _ => return Ok(None),
    };
    st.memory_sync.key(create).await.map(Some)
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
    key: Option<&Identity>,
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
    let mut preview = Value::Null;
    let mut purge = None;
    let changed = !matches!(command, Command::Status | Command::Inspect { .. });
    let stop_hosting = matches!(command, Command::Host { enabled: false });
    let remote_card = |peer: &str, card: &str| {
        let remote = Card::decode(card.trim())?;
        if remote.machine() != peer
            || remote.peer() != machine
            || !peers.iter().any(|id| id == peer)
        {
            return Err(Error::Invalid);
        }
        Ok(remote)
    };
    match command {
        Command::Status => (),
        Command::Host { enabled } => {
            if enabled && !book.hosting {
                // Uma limpeza interrompida não pode reabrir a fila anterior.
                depot::clear(root)?;
            }
            book.hosting = enabled;
        }
        Command::Offer { peer } => {
            if machine.is_empty() || !peers.contains(&peer) {
                return Err(Error::Invalid);
            }
            if book
                .links
                .iter()
                .any(|v| v.local.scope() == scope && v.local.peer() == peer)
            {
                return Err(Error::Conflict);
            }
            let key = key.ok_or(Error::Unavailable)?;
            for existing in &book.links {
                key.verify_local(&existing.local)?
            }
            let local = key.card(&machine, &peer, scope)?;
            book.links.push(Link {
                local,
                remote: None,
                relay: None,
                paused: false,
                epoch: 0,
                confirmed: Cursor::default(),
                pending: vec![],
                cleanup: vec![],
                problem: None,
            });
        }
        Command::Inspect { peer, card } => {
            let remote = remote_card(&peer, &card)?;
            preview = json!({"machine":remote.machine(),"scope":remote.scope(),"fingerprint":display_code(&remote)});
        }
        Command::Approve {
            peer,
            local_card,
            card,
            relay,
        } => {
            validate_relay(&peers, &peer, &relay)?;
            let remote = remote_card(&peer, &card)?;
            let link = book.find(scope, &peer, &local_card)?;
            if link.remote.is_some() || link.local.machine() != machine {
                return Err(Error::Conflict);
            }
            key.ok_or(Error::Unavailable)?
                .mailbox(&link.local, &remote)?;
            link.remote = Some(remote);
            link.relay = relay;
            let file = authorization(root, link)?;
            std::fs::create_dir_all(file.parent().ok_or(Error::Unavailable)?)?;
            atomic_write(&file, link.channel()?.as_bytes())?;
        }
        Command::Pause {
            peer,
            local_card,
            paused,
        } => {
            let link = book.find(scope, &peer, &local_card)?;
            link.epoch = link.epoch.checked_add(1).ok_or(Error::Unavailable)?;
            link.paused = paused;
        }
        Command::Revoke { peer, local_card } => {
            let target = book.find(scope, &peer, &local_card)?.clone();
            match std::fs::remove_file(authorization(root, &target)?) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            book.links.retain(|v| v.local != target.local);
            purge = Some(target);
        }
        Command::Retry { peer, local_card } => {
            let link = book.find(scope, &peer, &local_card)?;
            if link.paused || link.remote.is_none() || blocked(link).is_some() {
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
            "approved":link.remote.is_some(),"paused":link.paused,"blocked":blocked(link),"relay":link.relay,
            "confirmed":confirmed,"deposited":deposited,"pending":stats.head.seq.saturating_sub(confirmed),
            "received":received,"problem":link.problem
        }));
    }
    Ok(
        json!({"machine":machine,"peers":peers,"hosting":book.hosting,"notes":stats.notes,
        "head":stats.head.seq,"links":links,"conflicts":stats.conflicts,"preview":preview}),
    )
}
