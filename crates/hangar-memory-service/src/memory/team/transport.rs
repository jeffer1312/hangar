//! A conta da máquina que pede acesso precisa responder pelo próprio host do Connect.
mod directory;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hangar_connect::config::is_guest_host;
use hangar_core::ids::{random_hex, sha256_hex};
use hangar_memory::{Error, settings};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

use hangar_peer_store::client::PeerError;
use crate::host::MemoryState;

pub(super) use directory::{Directory, directory, open, orgs};

pub(super) const EXCHANGE: &str = "/api/team-memory/exchange";
pub(super) const PROOF: &str = "/api/team-memory/proof";
pub(super) const LIMIT: usize = 512 * 1024;
pub(super) const PROOF_LIMIT: usize = 2048;
pub(super) const LIFETIME: Duration = Duration::from_secs(30);
const PROOF_WAIT: Duration = Duration::from_secs(8);
pub(super) const DIRECTORY_WAIT: Duration = Duration::from_secs(5);
const MAX_PENDING: usize = 64;

#[derive(Default)]
pub struct Service {
    pending: Mutex<HashMap<String, Intent>>,
    #[cfg(test)]
    simulation: Mutex<Option<Simulation>>,
    #[cfg(test)]
    pub(super) pause_directory: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
}

#[cfg(test)]
type Post = std::sync::Arc<
    dyn Fn(String, String, Value) -> futures_util::future::BoxFuture<'static, Result<Value, Error>>
        + Send
        + Sync,
>;

#[cfg(test)]
#[derive(Clone)]
struct Simulation {
    directory: Directory,
    post: Post,
}

struct Intent {
    consumed: Arc<AtomicBool>,
    generation: u64,
    deadline: Instant,
    expected: String,
    secret: Zeroizing<String>,
}

struct Pending<'a> {
    service: &'a Service,
    consumed: Arc<AtomicBool>,
    id: String,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.service
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Exchange {
    pub(super) account: String,
    pub(super) org: String,
    pub(super) project: String,
    pub(super) origin: String,
    pub(super) destination: String,
    pub(super) request: Value,
    id: String,
    challenge: String,
    commitment: String,
    membership: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Challenge {
    id: String,
    challenge: String,
    digest: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    secret: String,
}

fn host_account(address: &str) -> Option<&str> {
    let host = address.strip_prefix("https://")?;
    if !is_guest_host(host) {
        return None;
    }
    let account = host.split_once('.')?.1.strip_suffix(".hangar.dev.br")?;
    (!account.contains("--")).then_some(account)
}

pub(super) fn valid_address(address: &str, account: &str) -> bool {
    host_account(address) == Some(account)
}

fn valid_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn bounded(value: &Value, limit: usize) -> Result<(), Error> {
    if serde_json::to_vec(value).map_err(|_| Error::Invalid)?.len() > limit {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn digest<T: Serialize>(value: &T) -> Result<String, Error> {
    let mut canonical = serde_json::to_value(value).map_err(|_| Error::Invalid)?;
    canonical.sort_all_objects();
    Ok(sha256_hex(
        &serde_json::to_vec(&canonical).map_err(|_| Error::Invalid)?,
    ))
}

// Os dois lados precisam observar os mesmos vínculos, mesmo após saída e retorno à empresa.
fn membership(
    directory: &Directory,
    actor: &str,
    owner: &str,
    nonce: &str,
) -> Result<String, Error> {
    let id = |account: &str| {
        directory
            .memberships
            .get(account)
            .filter(|id| valid_hash(id))
            .ok_or(Error::UnknownProject)
    };
    digest(&(
        "team-membership-v1",
        &directory.org,
        actor,
        id(actor)?,
        owner,
        id(owner)?,
        nonce,
    ))
}

impl Exchange {
    fn challenge(&self) -> Result<Challenge, Error> {
        Ok(Challenge {
            id: self.id.clone(),
            challenge: self.challenge.clone(),
            digest: digest(&("team-memory-v1", self))?,
        })
    }

    pub(super) fn check(&self, authority: &Directory) -> Result<(), Error> {
        if !valid_address(&self.origin, &self.account)
            || !valid_address(&self.destination, &authority.account)
            || self.origin == self.destination
            || self.destination != authority.address
            || self.org != authority.org
            || !authority.members.contains(&self.account)
            || !valid_hash(&self.project)
            || !valid_hash(&self.id)
            || !valid_hash(&self.challenge)
            || !valid_hash(&self.commitment)
            || self.membership
                != membership(authority, &self.account, &authority.account, &self.id)?
        {
            return Err(Error::UnknownProject);
        }
        Ok(())
    }
}

impl Service {
    fn reserve(
        &self,
        exchange: &Exchange,
        secret: Zeroizing<String>,
        generation: u64,
    ) -> Result<Pending<'_>, Error> {
        let expected = digest(&exchange.challenge()?)?;
        let mut pending = self.pending.lock().map_err(|_| Error::Unavailable)?;
        let now = Instant::now();
        pending.retain(|_, intent| intent.deadline > now);
        if pending.len() >= MAX_PENDING || pending.contains_key(&exchange.id) {
            return Err(Error::Unavailable);
        }
        let consumed = Arc::new(AtomicBool::new(false));
        pending.insert(
            exchange.id.clone(),
            Intent {
                consumed: consumed.clone(),
                generation,
                deadline: now + LIFETIME,
                expected,
                secret,
            },
        );
        Ok(Pending {
            service: self,
            id: exchange.id.clone(),
            consumed,
        })
    }

    fn answer(&self, challenge: Challenge, generation: u64, now: Instant) -> Result<Answer, Error> {
        let received = digest(&challenge)?;
        let mut pending = self.pending.lock().map_err(|_| Error::Unavailable)?;
        let intent = pending.get(&challenge.id).ok_or(Error::UnknownProject)?;
        if intent.deadline <= now || intent.generation != generation || intent.expected != received
        {
            return Err(Error::UnknownProject);
        }
        let intent = pending.remove(&challenge.id).ok_or(Error::UnknownProject)?;
        intent.consumed.store(true, Ordering::Release);
        Ok(Answer {
            secret: intent.secret.as_str().to_owned(),
        })
    }

    #[cfg(test)]
    pub(super) fn mock(
        &self,
        directory: Directory,
        post: impl Fn(
            String,
            String,
            Value,
        ) -> futures_util::future::BoxFuture<'static, Result<Value, Error>>
        + Send
        + Sync
        + 'static,
    ) {
        *self.simulation.lock().unwrap() = Some(Simulation {
            directory,
            post: std::sync::Arc::new(post),
        });
    }

    #[cfg(test)]
    fn simulation(&self) -> Result<Simulation, Error> {
        self.simulation
            .lock()
            .unwrap()
            .clone()
            .ok_or(Error::Unavailable)
    }

    async fn post(&self, address: &str, path: &str, body: Value) -> Result<Value, Error> {
        let (limit, wait) = match path {
            EXCHANGE => (LIMIT, LIFETIME),
            PROOF => (PROOF_LIMIT, PROOF_WAIT),
            _ => return Err(Error::Invalid),
        };
        if host_account(address).is_none() {
            return Err(Error::Invalid);
        }
        bounded(&body, limit)?;
        let response = timeout(wait, async {
            #[cfg(test)]
            {
                let simulation = self.simulation()?;
                (simulation.post)(address.to_owned(), path.to_owned(), body).await
            }
            #[cfg(not(test))]
            {
                let client = http_client(path, wait)?;
                hangar_peer_store::client::request(
                    client,
                    address,
                    &format!("{address}{path}"),
                    None,
                    reqwest::Method::POST,
                    Some(&body),
                )
                .await
                .map_err(peer_error)?
                .1
                .ok_or(Error::Unavailable)
            }
        })
        .await
        .map_err(|_| Error::Unavailable)??;
        bounded(&response, limit)?;
        Ok(response)
    }
}

// A autoridade só envia os cabeçalhos depois das duas conferências do diretório e da prova.
fn build_http(builder: reqwest::ClientBuilder, wait: Duration) -> Result<reqwest::Client, Error> {
    builder
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(wait.min(PROOF_WAIT))
        .read_timeout(wait)
        .timeout(wait)
        .build()
        .map_err(|_| Error::Unavailable)
}

#[cfg(not(test))]
fn http_client(path: &str, wait: Duration) -> Result<&'static reqwest::Client, Error> {
    use std::sync::OnceLock;
    static EXCHANGE_CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    static PROOF_CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let slot = if path == EXCHANGE {
        &EXCHANGE_CLIENT
    } else {
        &PROOF_CLIENT
    };
    slot.get_or_init(|| build_http(hangar_core::net::http_client().https_only(true), wait).ok())
        .as_ref()
        .ok_or(Error::Unavailable)
}

fn peer_error(error: PeerError) -> Error {
    match error {
        PeerError::Refused {
            status: 400 | 422, ..
        } => Error::Invalid,
        PeerError::Refused {
            status: 401 | 403, ..
        } => Error::UnknownProject,
        PeerError::Refused { status: 404, .. } => Error::NotFound,
        PeerError::Refused { status: 409, .. } => Error::Conflict,
        _ => Error::Unavailable,
    }
}

fn generation(st: &MemoryState) -> Result<u64, Error> {
    let state = settings::read(&st.hangar_dir)?;
    state
        .enabled
        .then_some(state.generation)
        .ok_or(Error::Disabled)
}

pub(super) async fn call(
    st: &MemoryState,
    origin: &Directory,
    destination: &str,
    project: &str,
    request: Value,
) -> Result<Value, Error> {
    let epoch = generation(st)?;
    let owner = host_account(destination).ok_or(Error::Invalid)?;
    if !valid_address(&origin.address, &origin.account)
        || origin.address == destination
        || !origin.members.iter().any(|v| v == owner)
        || !origin.members.contains(&origin.account)
        || !valid_hash(project)
    {
        return Err(Error::UnknownProject);
    }
    let secret = Zeroizing::new(random_hex(32));
    let id = random_hex(32);
    let exchange = Exchange {
        account: origin.account.clone(),
        org: origin.org.clone(),
        project: project.to_owned(),
        origin: origin.address.clone(),
        destination: destination.to_owned(),
        request,
        membership: membership(origin, &origin.account, owner, &id)?,
        id,
        challenge: random_hex(32),
        commitment: sha256_hex(secret.as_bytes()),
    };
    let guard = st.team_transport.reserve(&exchange, secret, epoch)?;
    let payload = serde_json::to_value(exchange).map_err(|_| Error::Invalid)?;
    let result = st
        .team_transport
        .post(destination, EXCHANGE, payload)
        .await?;
    // Uma autoridade antiga pode responder com sucesso sem ter conferido a origem.
    if !guard.consumed.load(Ordering::Acquire) || generation(st)? != epoch {
        return Err(Error::UnknownProject);
    }
    Ok(result)
}

pub(super) async fn verify(
    st: &MemoryState,
    authority: &Directory,
    exchange: &Exchange,
) -> Result<(), Error> {
    let epoch = generation(st)?;
    exchange.check(authority)?;
    let challenge = serde_json::to_value(exchange.challenge()?).map_err(|_| Error::Invalid)?;
    let response = st
        .team_transport
        .post(&exchange.origin, PROOF, challenge)
        .await?;
    let answer: Answer = serde_json::from_value(response).map_err(|_| Error::UnknownProject)?;
    if !valid_hash(&answer.secret)
        || sha256_hex(answer.secret.as_bytes()) != exchange.commitment
        || generation(st)? != epoch
    {
        return Err(Error::UnknownProject);
    }
    Ok(())
}

pub(super) async fn proof(st: &MemoryState, input: Value) -> Result<Value, Error> {
    bounded(&input, PROOF_LIMIT)?;
    let challenge: Challenge = serde_json::from_value(input).map_err(|_| Error::Invalid)?;
    let answer = st
        .team_transport
        .answer(challenge, generation(st)?, Instant::now())?;
    serde_json::to_value(answer).map_err(|_| Error::Invalid)
}

#[cfg(test)]
mod tests;
