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
use hangar_peer_store::client::PeerError;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::super::{denied, failure, identity};
use super::{AppState, Book, LIMIT, Link, approved, encode, locked, locked_unchecked};

/// Cartão de um escopo oferecido por outra máquina da frota, com o nome legível do projeto.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Offer {
    pub(super) card: String,
    pub(super) label: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Answer {
    pub(super) card: String,
}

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
    /// Quantas notas do remetente não entraram. Só vai a quem disse que entende o campo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refused: Option<usize>,
}

/// O recibo de um lote aplicado.
pub(super) struct Received {
    pub(super) ack: Envelope,
    /// Algo do lote falhou por um motivo que costuma passar logo: o depósito deve guardá-lo.
    pub(super) again: bool,
}

pub(super) fn ticket(envelope: &Envelope) -> Result<String, Error> {
    Ok(sha256_hex(&encode(envelope)?))
}

pub(in crate::memory) async fn parse<T: DeserializeOwned>(req: Request) -> Result<T, Response> {
    if identity::presented(req.headers()) {
        return Err(denied());
    }
    let bytes = to_bytes(req.into_body(), LIMIT)
        .await
        .map_err(|_| failure(Error::Invalid))?;
    serde_json::from_slice(&bytes).map_err(|_| failure(Error::Invalid))
}

pub(in crate::memory) async fn exchange(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let counts = req.uri().query().is_some_and(|query| query.split('&').any(|part| part == "refused=1"));
    let input = match parse::<Envelope>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    match receive(&st, input, None, Some(counts)).await {
        Ok(received) => json_response(StatusCode::OK, serde_json::json!(received.ack)),
        Err(error) => failure(error),
    }
}

/// A frota é das máquinas do dono: o cartão de uma delas é aprovado sem conferência manual.
pub(in crate::memory) async fn link(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let input = match parse::<Offer>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    match accept(&st, input).await {
        Ok(card) => json_response(StatusCode::OK, serde_json::json!(Answer { card })),
        Err(error) => failure(error),
    }
}

pub(super) async fn accept(st: &Arc<AppState>, offer: Offer) -> Result<String, Error> {
    let state = settings::read(&st.hangar_dir)?;
    if !state.enabled {
        return Err(Error::Disabled);
    }
    let remote = Card::decode(offer.card.trim())?;
    let (machine, peers) = super::fleet(st);
    if machine.is_empty()
        || remote.peer() != machine
        || !peers.iter().any(|peer| peer == remote.machine())
        || offer.label.len() > 256
        || offer.label.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    let key = link_key(st, state.generation).await?;
    let card = locked(st, state.generation, move |root, book| {
        open_scope(root, remote.scope(), &offer.label)?;
        if settings::paused(root, remote.scope()) {
            return Err(Error::Disabled);
        }
        let local = book.approve(root, &key, &machine, remote)?;
        book.save(root)?;
        Ok((local.encode()?, book.take_retired()))
    })
    .await?;
    let (card, retired) = card;
    for old in retired {
        super::worker::purge(st.clone(), old);
    }
    st.memory_sync.wake.notify_one();
    Ok(card)
}

/// A chave nasce só antes do primeiro vínculo: sem ela, os vínculos gravados ficariam órfãos.
pub(super) async fn link_key(st: &AppState, generation: u64) -> Result<Arc<Identity>, Error> {
    let create = locked(st, generation, |_, book| Ok(book.links.is_empty())).await?;
    st.memory_sync.key(create).await
}

/// Abre o escopo recebido, criando o projeto com o nome da outra máquina ou a camada fixa.
pub(super) fn open_scope(root: &std::path::Path, scope: &str, label: &str) -> Result<Store, Error> {
    if let Some(layer) = hangar_memory::layer::Layer::from_id(scope) {
        return hangar_memory::layer::open(root, layer);
    }
    let label = label.trim();
    hangar_memory::project::open_store_with_label(root, scope, (!label.is_empty()).then_some(label))
}

/// `counts` diz se o remetente entende a contagem de recusadas; `None` usa o que ele disse no último
/// contato direto.
pub(super) async fn receive(
    st: &AppState,
    envelope: Envelope,
    expected: Option<&str>,
    counts: Option<bool>,
) -> Result<Received, Error> {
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
    let pair = locked_unchecked(st, generation, move |root, book| {
        let link = book
            .links
            .iter()
            .find(|link| {
                link.active(&machine, &peers) && link.channel().is_ok_and(|id| id == channel)
            })
            .ok_or(Error::UnknownProject)?;
        if !approved(root, link)? {
            return Err(Error::UnknownProject);
        }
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

    let usage_root = st.hangar_dir.join("memory");
    let (applied, refused, forgotten) = pair
        .access(st, generation, move |store, link| {
            let applied = replica::apply_reporting(store, &envelope.channel, transfer.batch)?;
            // A nota excluída na outra máquina não deixa o uso para um ID reaproveitado aqui.
            let forgotten = hangar_memory::usage::forget_notes(&usage_root, link.local.scope(), &applied.deleted).is_ok();
            link.counts = counts.unwrap_or(link.counts);
            let refused = Some(applied.refused).filter(|count| link.counts && *count > 0);
            Ok((applied, refused, forgotten))
        })
        .await?;
    if !forgotten {
        super::super::usage::unrecorded(st);
    }
    st.embeddings.changed();
    let receipt = Receipt { ticket, cursor: applied.cursor, refused };
    Ok(Received {
        ack: key.seal(&pair.local, pair.other()?, RECEIPT, &encode(&receipt)?)?,
        again: applied.again,
    })
}

impl Link {
    pub(super) fn active(&self, machine: &str, peers: &[String]) -> bool {
        self.local.machine() == machine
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
        locked_unchecked(st, generation, move |root, book: &mut Book| {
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
            if !approved(root, live)? {
                return Err(Error::Disabled);
            }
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
                // Aprovação ilegível de outro vínculo não desfaz o lote que a outra máquina já aplicou:
                // ao gravar sai só o vínculo revogado de fato.
                book.drop_unapproved(root);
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

    /// Até onde a outra máquina recebeu e quantas notas não entraram lá.
    pub(super) fn receipt(
        &self,
        key: &Identity,
        expected: &str,
        envelope: Envelope,
    ) -> Result<(Cursor, usize), Error> {
        let decoded = key.open(&self.local, self.other()?, RECEIPT, &envelope)?;
        let receipt: Receipt = serde_json::from_slice(&decoded).map_err(|_| Error::Invalid)?;
        if receipt.ticket != expected {
            return Err(Error::Conflict);
        }
        Ok((receipt.cursor, receipt.refused.unwrap_or_default()))
    }
}

pub(in crate::memory) async fn call<T: DeserializeOwned>(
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
            .map_err(|error| match error {
                PeerError::Refused { status: 400, .. } => Error::Invalid,
                // Sem o código do Hangar, quem respondeu foi só o proxy na frente dele.
                PeerError::Refused { status: 502..=504, detail } if detail.get("code").is_none() => {
                    Error::Unavailable
                }
                // A máquina respondeu e recusou: está no ar, só não aceita este pedido.
                PeerError::Refused { .. } => Error::Disabled,
                _ => Error::Unavailable,
            })?
            .ok_or(Error::Unavailable)?
    };
    if encode(&value)?.len() > LIMIT {
        return Err(Error::Invalid);
    }
    serde_json::from_value(value).map_err(|_| Error::Invalid)
}
