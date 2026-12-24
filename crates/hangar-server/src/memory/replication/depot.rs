//! O nome da caixa é uma capacidade por sentido. No disco fica apenas seu hash.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::StatusCode,
    response::Response,
};
use hangar_core::{
    fs::{atomic_write, read_replaced},
    http::json_response,
    ids::sha256_hex,
};
use hangar_memory::{Error, seal::Envelope, settings};
use serde::{Deserialize, Serialize};

use super::super::failure;
use super::{
    MemoryState, encode, locked,
    protocol::{self, BATCH, RECEIPT, RETENTION, ticket},
    warn_due,
};

const QUOTA: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestBox {
    pub(super) mailbox: String,
    pub(super) operation: Operation,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Operation {
    Put { envelope: Envelope },
    Next,
    Check { ticket: String },
    Ack { ticket: String, envelope: Envelope },
    Drop { ticket: String },
    Clear,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Reply {
    pub(super) ticket: Option<String>,
    pub(super) envelope: Option<Envelope>,
}

#[derive(Serialize, Deserialize)]
struct Item {
    generation: u64,
    expires: i64,
    envelope: Envelope,
}

struct Slot {
    position: u64,
    name: String,
}

pub(in crate::memory) async fn deposit(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    let input = match protocol::parse::<RequestBox>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Ok(state) = settings::read(&st.hangar_dir) else {
        return failure(Error::Unavailable);
    };
    let generation = state.generation;
    let result = locked(&st, generation, move |root, book| {
        if !book.hosting {
            return Err(Error::Disabled);
        }
        process(
            root,
            book.generation,
            input,
            chrono::Utc::now().timestamp(),
            QUOTA,
        )
    })
    .await;
    match result {
        Ok(value) => json_response(StatusCode::OK, serde_json::json!(value)),
        Err(e) => failure(e),
    }
}

fn valid(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn directory(root: &Path) -> Result<PathBuf, Error> {
    let path = root.join("depot");
    if path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

pub(super) fn clear(root: &Path) -> Result<(), Error> {
    let dir = directory(root)?;
    if dir.try_exists()? {
        fs::remove_dir_all(dir)?
    }
    Ok(())
}

fn collect(root: &Path, generation: u64, now: i64) -> Result<(Vec<Slot>, u64), Error> {
    let dir = directory(root)?;
    let mut keys = Vec::new();
    let mut bytes = 0;
    let mut strange = 0u64;
    if dir.try_exists()? {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                strange += 1;
                continue;
            };
            let Some((stamp, key)) = name.split_once('-') else {
                continue;
            };
            let Some((epoch, deadline)) = stamp.split_once('_') else {
                continue;
            };
            let Some((position, key)) = key.split_once('-') else {
                continue;
            };
            let Ok(position) = position.parse::<u64>() else {
                strange += 1;
                continue;
            };
            let Some((mail, id)) = key.split_once('-') else {
                continue;
            };
            if !valid(mail) || !valid(id) || !entry.file_type()?.is_file() {
                strange += 1;
                continue;
            }
            if epoch.parse::<u64>() != Ok(generation)
                || !deadline.parse::<i64>().is_ok_and(|v| v > now)
            {
                fs::remove_file(entry.path())?;
            } else {
                bytes += entry.metadata()?.len();
                keys.push(Slot { position, name });
            }
        }
    }
    // Um arquivo que não é lote não pode parar a entrega dos que são.
    if strange > 0 && warn_due("depot/strange".to_owned()) {
        tracing::warn!(code = "memory_depot_file_skipped", files = strange, "arquivos que não são lotes ignorados no depósito");
    }
    // O prazo no nome do arquivo pode recuar quando o relógio é corrigido.
    keys.sort_unstable_by_key(|slot| slot.position);
    Ok((keys, bytes))
}

pub(super) fn expire(root: &Path, generation: u64) -> Result<(), Error> {
    collect(root, generation, chrono::Utc::now().timestamp()).map(|_| ())
}

fn process(
    root: &Path,
    generation: u64,
    input: RequestBox,
    now: i64,
    quota: u64,
) -> Result<Reply, Error> {
    if !valid(&input.mailbox) {
        return Err(Error::Invalid);
    }
    let mailbox = sha256_hex(input.mailbox.as_bytes());
    let dir = directory(root)?;
    let (keys, bytes) = collect(root, generation, now)?;
    let bucket = format!("-{mailbox}-");
    let list = || {
        keys.iter().filter_map(|slot| {
            slot.name
                .split_once(bucket.as_str())
                .map(|(_, id)| (dir.join(&slot.name), id))
        })
    };
    let find = |id: &str| list().find(|(_, key)| *key == id).map(|(path, _)| path);
    let mut reply = Reply::default();
    let load = |path: &Path| -> Result<Item, Error> {
        serde_json::from_slice(&read_replaced(path)?).map_err(|_| Error::Unavailable)
    };
    match input.operation {
        Operation::Put { envelope } => {
            if envelope.purpose != BATCH {
                return Err(Error::Invalid);
            }
            let id = ticket(&envelope)?;
            if find(&id).is_none() {
                let expires = now.checked_add(RETENTION).ok_or(Error::Invalid)?;
                let data = encode(&Item {
                    generation,
                    expires,
                    envelope,
                })?;
                if keys.len() >= MAX_FILES
                    || list().count() >= 32
                    || bytes + data.len() as u64 > quota
                {
                    return Err(Error::Unavailable);
                }
                fs::create_dir_all(&dir)?;
                // Vários lotes podem entrar no mesmo segundo.
                let position = keys
                    .last()
                    .map_or(0, |slot| slot.position)
                    .checked_add(1)
                    .ok_or(Error::Unavailable)?;
                atomic_write(
                    &dir.join(format!(
                        "{generation}_{expires}-{position:020}-{mailbox}-{id}"
                    )),
                    &data,
                )?;
            }
            reply.ticket = Some(id);
        }
        Operation::Next => {
            for (path, id) in list() {
                let item = load(&path)?;
                if item.envelope.purpose == BATCH {
                    reply.ticket = Some(id.to_owned());
                    reply.envelope = Some(item.envelope);
                    break;
                }
            }
        }
        Operation::Check { ticket } => {
            if let Some(path) = find(&ticket) {
                let item = load(&path)?;
                reply.ticket = Some(ticket);
                if item.envelope.purpose == RECEIPT {
                    reply.envelope = Some(item.envelope)
                }
            }
        }
        Operation::Ack { ticket, envelope } => {
            if envelope.purpose != RECEIPT {
                return Err(Error::Invalid);
            }
            let path = find(&ticket).ok_or(Error::NotFound)?;
            let mut item = load(&path)?;
            if item.envelope.channel != envelope.channel {
                return Err(Error::Conflict);
            }
            item.envelope = envelope;
            let data = encode(&item)?;
            if bytes - fs::metadata(&path)?.len() + data.len() as u64 > quota {
                return Err(Error::Unavailable);
            }
            atomic_write(&path, &data)?;
            reply.ticket = Some(ticket);
        }
        Operation::Drop { ticket } => {
            if let Some(path) = find(&ticket) {
                fs::remove_file(path)?
            }
        }
        Operation::Clear => {
            for (path, _) in list() {
                fs::remove_file(path)?
            }
        }
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_memory::seal::Identity;

    #[test]
    fn retries_preserve_order_expiry_and_quota() {
        let root = tempfile::tempdir().unwrap();
        let a = Identity::generate().unwrap();
        let b = Identity::generate().unwrap();
        let left = a.card("a", "b", &"1".repeat(64)).unwrap();
        let right = b.card("b", "a", &"2".repeat(64)).unwrap();
        let put = || Operation::Put {
            envelope: a.seal(&left, &right, BATCH, b"segredo").unwrap(),
        };
        let run = |op, now, quota| {
            process(
                root.path(),
                1,
                RequestBox {
                    mailbox: a.mailbox(&left, &right).unwrap(),
                    operation: op,
                },
                now,
                quota,
            )
        };
        let request = put();
        assert!(matches!(run(put(), 0, 1), Err(Error::Unavailable)));
        let duplicate = serde_json::from_slice(&encode(&request).unwrap()).unwrap();
        let first = run(request, 1, QUOTA).unwrap().ticket;
        let second = run(put(), 1, QUOTA).unwrap().ticket;
        assert_ne!(first, second);
        assert_eq!(run(duplicate, 2, QUOTA).unwrap().ticket, first);
        assert_eq!(
            run(Operation::Next, RETENTION, QUOTA).unwrap().ticket,
            first
        );
        assert_eq!(collect(root.path(), 1, RETENTION).unwrap().0.len(), 2);
        assert!(
            run(Operation::Next, 1 + RETENTION, QUOTA)
                .unwrap()
                .ticket
                .is_none()
        );
        assert_eq!(collect(root.path(), 1, 1 + RETENTION).unwrap().1, 0);

        let earlier = run(put(), RETENTION + 30, QUOTA).unwrap().ticket.unwrap();
        let later = run(put(), RETENTION + 20, QUOTA).unwrap().ticket.unwrap();
        let next = run(Operation::Next, RETENTION + 21, QUOTA).unwrap();
        assert_eq!(next.ticket.as_ref(), Some(&earlier));
        run(Operation::Drop { ticket: earlier }, RETENTION + 21, QUOTA).unwrap();
        assert_eq!(
            run(Operation::Next, RETENTION + 21, QUOTA).unwrap().ticket,
            Some(later)
        );
    }

    #[test]
    fn a_strange_file_is_ignored_but_a_corrupt_batch_is_not_skipped() {
        let root = tempfile::tempdir().unwrap();
        let a = Identity::generate().unwrap();
        let b = Identity::generate().unwrap();
        let left = a.card("a", "b", &"1".repeat(64)).unwrap();
        let right = b.card("b", "a", &"2".repeat(64)).unwrap();
        let run = |operation| {
            let mailbox = a.mailbox(&left, &right).unwrap();
            process(root.path(), 1, RequestBox { mailbox, operation }, 1, QUOTA)
        };
        let put = || Operation::Put {
            envelope: a.seal(&left, &right, BATCH, b"segredo").unwrap(),
        };
        let first = run(put()).unwrap().ticket;
        let dir = root.path().join("depot");
        let batch = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        for name in ["1_99-posicao-a-b", "1_99-7-curto-b"] {
            fs::write(dir.join(name), "solto").unwrap();
        }
        assert_eq!(collect(root.path(), 1, 1).unwrap().0.len(), 1);
        assert_eq!(run(Operation::Next).unwrap().ticket, first);
        run(put()).unwrap();
        fs::write(batch, "cortado").unwrap();
        assert!(matches!(run(Operation::Next), Err(Error::Unavailable)));
    }
}
