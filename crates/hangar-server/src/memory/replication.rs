//! Vínculos privados por projeto. O token da frota só permite transportar envelopes.
mod depot;
mod protocol;
mod worker;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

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
/// A mesma rota, dizendo que esta máquina entende a contagem de recusadas no recibo. O recibo da versão
/// anterior não aceita campo novo, e a rota dela ignora a consulta.
const COUNTED_EXCHANGE: &str = "/api/memory/exchange?refused=1";
pub(super) const DEPOSIT: &str = "/api/memory/deposit";
pub(super) const LINK: &str = "/api/memory/link";
const LIMIT: usize = 512 * 1024;

#[derive(Default)]
pub(crate) struct Service {
    pub(crate) wake: Notify,
    /// Une a gravação das escolhas da memória ao carimbo delas: a escolha feita aqui e a que
    /// chega de outra máquina não se cruzam.
    pub(super) choices: tokio::sync::Mutex<()>,
    /// Tamanho da lista de esquecidos já limpa aqui, e em qual pasta da memória: a volta só varre quando a lista
    /// cresce, a pasta muda ou a última limpeza falhou.
    pub(super) forgotten_clean: std::sync::Mutex<Option<(usize, std::path::PathBuf)>>,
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
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    generation: u64,
    hosting: bool,
    links: Vec<Link>,
    /// Vínculos trocados nesta leitura, com lotes que o depósito ainda guarda para apagar.
    #[serde(skip)]
    retired: Vec<Link>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Link {
    local: Card,
    remote: Option<Card>,
    relay: Option<String>,
    /// Sempre falso: a pausa saiu do vínculo, mas a versão anterior exige o campo.
    #[serde(default)]
    paused: bool,
    epoch: u64,
    confirmed: Cursor,
    pending: Vec<Pending>,
    cleanup: Vec<String>,
    problem: Option<String>,
    /// Quantas notas daqui a outra máquina disse que não entraram lá.
    #[serde(default)]
    refused: usize,
    /// Se a outra máquina entende essa contagem no recibo que recebe daqui.
    #[serde(default)]
    counts: bool,
    /// Quando o depósito foi usado, ou a posição mudou, pela última vez.
    #[serde(default)]
    probed: i64,
}

impl Link {
    fn new(local: Card, relay: Option<String>) -> Self {
        Self {
            local,
            remote: None,
            relay,
            paused: false,
            epoch: 0,
            confirmed: Cursor::default(),
            pending: vec![],
            cleanup: vec![],
            problem: None,
            refused: 0,
            counts: false,
            probed: 0,
        }
    }

    /// Só pelo depósito ninguém pergunta se há algo a reenviar: um lote vazio de hora em hora dá à outra
    /// máquina a vez de pedir de novo o que recusou.
    fn probe_due(&self) -> bool {
        let now = chrono::Utc::now().timestamp();
        self.confirmed.seq > 0 && !(self.probed..self.probed.saturating_add(3600)).contains(&now)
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

/// Freio do aviso de um mesmo item que segue com defeito: o livro é lido várias vezes por volta.
fn warn_due(key: String) -> bool {
    static WARNED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
    let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
    warned.retain(|_, at| at.elapsed() < worker::UNAVAILABLE_REPEAT);
    if warned.contains_key(&key) {
        return false;
    }
    warned.insert(key, Instant::now());
    true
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
        let mut book = Self::read_all(root, generation)?;
        book.drop_unapproved(root);
        Ok(book)
    }

    fn read_all(root: &Path, generation: u64) -> Result<Self, Error> {
        let path = root.join("sync.json");
        if path.is_symlink() {
            return Err(Error::Unavailable);
        }
        match read_replaced(&path) {
            Ok(data) => {
                let result: Self =
                    serde_json::from_slice(&data).map_err(|_| Error::Unavailable)?;
                if result.generation <= generation {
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

    /// Só a aprovação ausente ou trocada tira o vínculo. A que não pôde ser lida o deixa no livro,
    /// sem liberar o uso: quem troca lotes confere a aprovação de novo e recusa.
    fn drop_unapproved(&mut self, root: &Path) {
        self.links.retain(|link| match approved(root, link) {
            Ok(keep) => keep,
            Err(error) => {
                let (scope, peer) = (link.local.scope(), link.local.peer());
                if warn_due(format!("approval/{scope}/{peer}")) {
                    tracing::warn!(code = "memory_sync_approval_unreadable", scope, ?error, "aprovação de um vínculo ilegível; ele fica parado e os outros seguem");
                }
                true
            }
        });
    }

    fn save(&self, root: &Path) -> Result<(), Error> {
        atomic_write(&root.join("sync.json"), &encode(self)?)?;
        Ok(())
    }

    /// O cartão local fica gravado antes de ir para a outra máquina: quando as duas oferecem
    /// o mesmo escopo ao mesmo tempo, cada uma responde com o cartão que já mandou. Diz também
    /// se o vínculo é novo e precisa ser gravado.
    fn offer(
        &mut self,
        key: &Identity,
        machine: &str,
        peer: &str,
        scope: &str,
    ) -> Result<(Card, bool), Error> {
        let (index, created) = self.slot(key, machine, peer, scope)?;
        Ok((self.links[index].local.clone(), created))
    }

    fn slot(
        &mut self,
        key: &Identity,
        machine: &str,
        peer: &str,
        scope: &str,
    ) -> Result<(usize, bool), Error> {
        if let Some(index) = self.links.iter().position(|v| {
            v.local.scope() == scope && v.local.peer() == peer && v.local.machine() == machine
        }) {
            key.verify_local(&self.links[index].local)?;
            return Ok((index, false));
        }
        // O depósito é escolhido por máquina: o projeto novo usa o mesmo dos outros com ela.
        let relay = self
            .links
            .iter()
            .find(|v| v.local.peer() == peer)
            .and_then(|v| v.relay.clone());
        // O cartão emitido com o nome anterior desta máquina dá lugar a um novo, e o que o
        // vínculo antigo deixou no depósito se apaga.
        let (stale, kept) = std::mem::take(&mut self.links).into_iter().partition(|v| {
            v.local.scope() == scope && v.local.peer() == peer && v.local.machine() != machine
        });
        self.links = kept;
        self.retired.extend::<Vec<Link>>(stale);
        self.links
            .push(Link::new(key.card(machine, peer, scope)?, relay));
        Ok((self.links.len() - 1, true))
    }

    /// Os vínculos trocados que deixaram lotes num depósito.
    fn take_retired(&mut self) -> Vec<Link> {
        std::mem::take(&mut self.retired)
            .into_iter()
            .filter(|old| old.remote.is_some() && old.relay.is_some())
            .collect()
    }

    /// Aprova o cartão da outra máquina da frota para o mesmo escopo. Um cartão novo dela
    /// (identidade refeita, backup restaurado) substitui o anterior e recomeça o envio.
    fn approve(
        &mut self,
        root: &Path,
        key: &Identity,
        machine: &str,
        remote: Card,
    ) -> Result<Card, Error> {
        let (index, _) = self.slot(key, machine, remote.machine(), remote.scope())?;
        let link = &mut self.links[index];
        let local = link.local.clone();
        if link.remote.as_ref() == Some(&remote) {
            return Ok(local);
        }
        key.mailbox(&link.local, &remote)?;
        let file = authorization(root, link)?;
        // Nunca grava por cima de uma aprovação que não se leu.
        if let Err(e) = read_replaced(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e.into());
        }
        if link.remote.is_some() {
            link.epoch = link.epoch.checked_add(1).ok_or(Error::Unavailable)?;
            link.confirmed = Cursor::default();
            link.refused = 0;
            link.counts = false;
            link.retire_pending();
        }
        link.remote = Some(remote);
        std::fs::create_dir_all(file.parent().ok_or(Error::Unavailable)?)?;
        atomic_write(&file, link.channel()?.as_bytes())?;
        Ok(local)
    }

    /// Tira os vínculos do escopo esquecido e as aprovações deles; os que deixaram lote num depósito
    /// saem por [Book::take_retired]. Devolve quantas aprovações não saíram.
    fn forget(&mut self, root: &Path, scope: &str) -> usize {
        let (gone, kept): (Vec<Link>, Vec<Link>) = std::mem::take(&mut self.links)
            .into_iter()
            .partition(|link| link.local.scope() == scope);
        self.links = kept;
        let mut failed = 0;
        for link in gone {
            let removed = match link.remote {
                None => Ok(()),
                Some(_) => authorization(root, &link).and_then(|file| match std::fs::remove_file(file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                    _ => Ok(()),
                }),
            };
            match removed {
                Ok(()) => self.retired.push(link),
                // O vínculo fica no livro e a próxima volta tenta apagar a aprovação de novo.
                Err(error) => {
                    tracing::warn!(code = "memory_forget_approval_kept", scope, ?error, "Aprovação de projeto esquecido ficou no disco");
                    self.links.push(link);
                    failed += 1;
                }
            }
        }
        failed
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
    locked_unchecked(st, generation, move |root, book| {
        book.drop_unapproved(root);
        work(root, book)
    })
    .await
}

/// O livro sem conferir as autorizações: quem o usa confere a do vínculo que tocar.
async fn locked_unchecked<T: Send + 'static>(
    st: &AppState,
    generation: u64,
    work: impl FnOnce(&Path, &mut Book) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let dir = st.hangar_dir.clone();
    tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, generation, |root| {
            work(root, &mut Book::read_all(root, generation)?)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

/// Apaga nesta máquina as pastas, o registro, os vínculos e as aprovações dos projetos esquecidos que
/// ainda deixaram algo aqui; devolve quantos falharam. Os lotes de um depósito saem depois, fora da trava.
pub(super) async fn forget(st: &Arc<AppState>, generation: u64) -> Result<usize, Error> {
    let dir = st.hangar_dir.clone();
    let (failed, retired) = tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, generation, |root| {
            let listed = hangar_memory::forget::read(root)?.ids;
            let mut ids: std::collections::BTreeSet<String> =
                hangar_memory::forget::leftovers(root)?.into_iter().collect();
            // Com o livro ilegível, as pastas saem mesmo assim e os vínculos esperam.
            let mut book = match Book::read(root, generation) {
                Ok(book) => Some(book),
                Err(error) => {
                    tracing::warn!(code = "memory_forget_links_unreadable", ?error, "Vínculos de projeto esquecido ficam para a próxima volta");
                    None
                }
            };
            let mut failed = usize::from(book.is_none());
            if let Some(book) = &book {
                ids.extend(
                    book.links
                        .iter()
                        .map(|link| link.local.scope())
                        .filter(|scope| listed.contains(*scope))
                        .map(str::to_owned),
                );
            }
            // Cada id por si: um que falha sempre (link simbólico, registro torto) não segura os outros.
            for id in &ids {
                if let Some(book) = book.as_mut() {
                    failed += book.forget(root, id);
                }
                if let Err(error) = hangar_memory::forget::forget_local(root, id) {
                    tracing::warn!(code = "memory_forget_failed", %id, ?error, "Projeto esquecido ainda não saiu desta máquina");
                    failed += 1;
                }
            }
            let retired = match book.as_mut() {
                Some(book) if !ids.is_empty() => {
                    book.save(root)?;
                    book.take_retired()
                }
                _ => Vec::new(),
            };
            Ok((failed, retired))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    for old in retired {
        worker::purge(st.clone(), old);
    }
    Ok(failed)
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

/// Os canais em uso de cada escopo. Sem ler o livro devolve `None`: quem lista recusas não esconde nenhuma.
pub(super) fn open_channels(st: &AppState, root: &Path, generation: u64) -> Option<HashMap<String, Vec<String>>> {
    let book = Book::read(root, generation).ok()?;
    let (machine, peers) = fleet(st);
    let mut open: HashMap<String, Vec<String>> = HashMap::new();
    for link in book.links.iter().filter(|link| link.active(&machine, &peers)) {
        if let Ok(channel) = link.channel() {
            open.entry(link.local.scope().to_owned()).or_default().push(channel);
        }
    }
    Some(open)
}

/// Esta máquina e as outras máquinas ativas da frota.
pub(in crate::memory) fn fleet(st: &AppState) -> (String, Vec<String>) {
    let machine = st.current_server_id();
    let mut peers = st.peers.enabled_ids();
    peers.retain(|id| id != &machine);
    (machine, peers)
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
    let (machine, peers) = fleet(st);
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
    let mut purge = Vec::new();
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
            if link.remote.is_none() || !approved(root, link)? || blocked(link).is_some() {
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
            book.find(scope, &peer, &local_card)?;
            // Vale para todos os projetos e camadas ligados a essa máquina.
            for link in book
                .links
                .iter_mut()
                .filter(|v| v.local.peer() == peer && v.relay != relay)
            {
                purge.push(link.clone());
                link.epoch = link.epoch.checked_add(1).ok_or(Error::Unavailable)?;
                link.relay.clone_from(&relay);
                link.pending.clear();
                link.cleanup.clear();
            }
        }
    }
    if changed {
        book.save(root)?;
        if stop_hosting {
            depot::clear(root)?;
        }
        for old in purge {
            if old.remote.is_some() && old.relay.is_some() {
                worker::purge(st.clone(), old);
            }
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
        let unread = approved(root, link).is_err();
        links.push(json!({
            "peer":link.local.peer(),"card":link.local.encode()?,
            "approved":link.remote.is_some() && !unread,"blocked":blocked(link),"relay":link.relay,
            "confirmed":confirmed,"deposited":deposited,"pending":stats.head.seq.saturating_sub(confirmed),
            "received":received,"refused":link.refused,"problem":if unread { Some("approval") } else { link.problem.as_deref() }
        }));
    }
    Ok(
        json!({"machine":machine,"peers":peers,"hosting":book.hosting,"notes":stats.notes,
        "head":stats.head.seq,"links":links}),
    )
}
