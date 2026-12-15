use std::sync::Arc;

use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::StatusCode,
    response::Response,
};
use hangar_core::{http::json_response, ids::sha256_hex};
use hangar_memory::{
    Error,
    replica::{self, Batch, Cursor},
    seal::{self, Card, Envelope, Identity},
    settings,
    store::Store,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::super::{denied, failure, identity};
use super::{AppState, Book, LIMIT, Link, encode, locked};

pub(super) const BATCH: &str = "batch";
pub(super) const RECEIPT: &str = "receipt";
pub(super) const RETENTION: i64 = 7 * 24 * 60 * 60;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    sent: i64,
    batch: Batch,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    ticket: String,
    cursor: Cursor,
}

pub(super) fn ticket(envelope: &Envelope) -> Result<String, Error> {
    Ok(sha256_hex(&encode(envelope)?))
}

pub(super) async fn parse<T: DeserializeOwned>(req: Request) -> Result<T, Response> {
    if identity::presented(req.headers()) {
        return Err(denied());
    }
    let bytes = to_bytes(req.into_body(), LIMIT)
        .await
        .map_err(|_| failure(Error::Invalid))?;
    serde_json::from_slice(&bytes).map_err(|_| failure(Error::Invalid))
}

pub(in crate::memory) async fn exchange(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let input = match parse::<Envelope>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    match receive(&st, input, None).await {
        Ok(ack) => json_response(StatusCode::OK, serde_json::json!(ack)),
        Err(error) => failure(error),
    }
}

pub(super) async fn receive(
    st: &AppState,
    envelope: Envelope,
    expected: Option<&str>,
) -> Result<Envelope, Error> {
    if expected.is_some_and(|channel| channel != envelope.channel) {
        return Err(Error::Invalid);
    }
    let state = settings::read(&st.hangar_dir)?;
    if !state.enabled {
        return Err(Error::Disabled);
    }
    let peers = st.peers.enabled_ids();
    let machine = st.current_server_id();
    let channel = envelope.channel.clone();
    let generation = state.generation;
    let pair = locked(st, generation, move |root, book| {
        let link = book
            .links
            .iter()
            .find(|link| {
                link.active(&machine, &peers) && link.channel().is_ok_and(|id| id == channel)
            })
            .ok_or(Error::UnknownProject)?;
        if settings::paused(root, link.local.scope()) {
            return Err(Error::Disabled);
        }
        Ok(link.clone())
    })
    .await?;
    let key = st.memory_sync.key(false).await?;
    let payload = key.open(&pair.local, pair.other()?, BATCH, &envelope)?;
    let transfer: Transfer = serde_json::from_slice(&payload).map_err(|_| Error::Invalid)?;
    let age = chrono::Utc::now().timestamp().saturating_sub(transfer.sent);
    if !(-300..RETENTION).contains(&age) {
        return Err(Error::Invalid);
    }
    let ticket = ticket(&envelope)?;

    let cursor = pair
        .access(st, generation, move |store, _| {
            replica::apply(store, &envelope.channel, transfer.batch)
        })
        .await?;
    st.embeddings.changed();
    key.seal(
        &pair.local,
        pair.other()?,
        RECEIPT,
        &encode(&Receipt { ticket, cursor })?,
    )
}

impl Link {
    pub(super) fn active(&self, machine: &str, peers: &[String]) -> bool {
        !self.paused
            && self.local.machine() == machine
            && self.remote.is_some()
            && peers.iter().any(|peer| peer == self.local.peer())
    }
    pub(super) fn other(&self) -> Result<&Card, Error> {
        self.remote.as_ref().ok_or(Error::UnknownProject)
    }
    pub(super) fn channel(&self) -> Result<String, Error> {
        seal::channel(&self.local, self.other()?)
    }

    // Revalida geração, identidade, pausa e vínculo ao voltar de cada operação de rede.
    pub(super) async fn access<T: Send + 'static>(
        &self,
        st: &AppState,
        generation: u64,
        work: impl FnOnce(&Store, &mut Link) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let peers = st.peers.enabled_ids();
        let machine = st.current_server_id();
        let pair = self.clone();
        locked(st, generation, move |root, book: &mut Book| {
            let live = book
                .links
                .iter_mut()
                .find(|link| {
                    link.local == pair.local
                        && link.remote == pair.remote
                        && link.relay == pair.relay
                        && link.epoch == pair.epoch
                        && link.active(&machine, &peers)
                })
                .ok_or(Error::Disabled)?;
            let scope = live.local.scope();
            let private = settings::private_root(root)?;
            let dir = hangar_memory::project::project_dir(root, scope, None)?;
            if scope.len() != 64
                || !scope.bytes().all(|b| b.is_ascii_hexdigit())
                || settings::paused(root, scope)
                || private.is_symlink()
                || dir.is_symlink()
            {
                return Err(Error::Disabled);
            }
            let before = encode(live)?;
            let store = hangar_memory::project::open_store(root, scope, None)?;
            let result = work(&store, live)?;
            if before != encode(live)? {
                book.save(root)?
            }
            Ok(result)
        })
        .await
    }

    pub(super) async fn prepare(
        &self,
        st: &AppState,
        generation: u64,
        key: &Identity,
        depot: bool,
    ) -> Result<(Envelope, Cursor, bool), Error> {
        let batch = self
            .access(st, generation, move |store, link| {
                let cursor = link
                    .pending
                    .last()
                    .filter(|_| depot)
                    .map_or(&link.confirmed, |v| &v.end);
                replica::batch(store, cursor, 180 * 1024)
            })
            .await?;
        let end = batch.end.clone();
        let more = batch.more;
        let bytes = encode(&Transfer {
            sent: chrono::Utc::now().timestamp(),
            batch,
        })?;
        Ok((
            key.seal(&self.local, self.other()?, BATCH, &bytes)?,
            end,
            more,
        ))
    }

    pub(super) fn receipt(
        &self,
        key: &Identity,
        expected: &str,
        envelope: Envelope,
    ) -> Result<Cursor, Error> {
        let decoded = key.open(&self.local, self.other()?, RECEIPT, &envelope)?;
        let receipt: Receipt = serde_json::from_slice(&decoded).map_err(|_| Error::Invalid)?;
        if receipt.ticket != expected {
            return Err(Error::Conflict);
        }
        Ok(receipt.cursor)
    }
}

pub(super) async fn call<T: DeserializeOwned>(
    st: &AppState,
    peer: &str,
    path: &str,
    request: &impl Serialize,
) -> Result<T, Error> {
    if !st.peers.enabled_ids().iter().any(|id| id == peer) {
        return Err(Error::UnknownProject);
    }
    let raw = encode(request)?;
    if raw.len() > LIMIT {
        return Err(Error::Invalid);
    }
    let value: Value = {
        let body = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
        st.peers
            .call(peer, reqwest::Method::POST, path, Some(&body))
            .await
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Unavailable)?
    };
    if encode(&value)?.len() > LIMIT {
        return Err(Error::Invalid);
    }
    serde_json::from_value(value).map_err(|_| Error::Invalid)
}
