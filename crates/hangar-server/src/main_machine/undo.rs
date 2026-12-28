//! Desfazer uma confirmação. Antes de um lote mexer numa entrada, o que havia aqui fica no diário dele; a principal devolve o
//! dela primeiro e só então avisa as outras, que devolvem o delas antes de comparar de novo.
use std::{collections::{BTreeMap, BTreeSet}, io, path::{Path, PathBuf}, sync::Arc};

use hangar_core::ids::sha256_hex;
use hangar_main_machine::{Batch, Content, Entry, Failed, Record, Role, Side, State, edit_batch, is_automatic, list_batches, load_batch, load_state, note, prune, reopen, update_state, write_pack};
use serde_json::{Value, json};

use super::{
    blocking,
    cycle::{CHANGED, FAILED, MISSING},
    differences::{self, Failure, PATIENCE, brings, erasing, local},
    now_ms, snapshot, standing,
};
use crate::{
    accounts::claude_config::accounts_with,
    config_sync::{
        apply_http::{BUSY, apply_entries, put_back},
        bundle::{Bundle, Error, Outcome},
        entries,
        export::{already_installed, marketplace_hash, read_blob},
        files::backup_path,
        http::full_context,
        source::{Context, read_json},
    },
    routes::AppState,
};

pub(super) const UNKNOWN: &str = "main_machine_batch_unknown";
/// O lote já foi desfeito, ou está sendo: nada mais dele vale.
pub(super) const UNDONE: &str = "main_machine_batch_undone";
/// A máquina já não guarda o que havia antes.
const EXPIRED: &str = "main_machine_undo_expired";
const UNREADABLE: &str = "config_sync_unreadable";
const MARKETPLACE: &str = "claude_plugins/marketplace:";
/// Quantas rodadas uma entrada tenta voltar antes de a falha aparecer.
const TRIES: u32 = 3;

/// A falha pode ser do momento (arquivo preso, rede, programa): vale tentar de novo.
fn passing(code: &str) -> bool {
    ![CHANGED, EXPIRED].contains(&code)
}

/// De qual principal são os lotes desta máquina. Fora da trava do estado: a da escolha vem antes dela.
fn store(st: &Arc<AppState>, state: &State) -> io::Result<String> {
    let leads = standing(st)?.is_some_and(|standing| standing.role == Role::Main);
    Ok(if leads { &state.store_id } else { &state.main_store }.clone())
}

/// Antes de um lote mexer no acerto de `entries`. `store` é da principal dele. `false`: ele já foi desfeito.
pub(super) fn noted(st: &AppState, state: &State, store: &str, batch: &str, entries: &[Entry]) -> io::Result<bool> {
    if state.closed(batch) {
        return Ok(false);
    }
    note(&st.accounts.env.home, batch, now_ms(), store, state, entries)?;
    Ok(true)
}

/// Os scripts e as origens que vêm no pacote sem serem pedidos e ainda não existem aqui.
fn along(ctx: &Context, item: &str, bundle: &Bundle) -> Vec<(Entry, Content)> {
    let Some(data) = bundle.items.get(item) else { return Vec::new() };
    let scripts = data["refs"].as_object().into_iter().flatten().filter_map(|(marked, _)| {
        let key = format!("ref:{marked}");
        let entry = format!("{item}/{key}");
        let at = entries::place(&ctx.roots, &entry)?;
        let left = data["hashes"][&key].as_str()?.to_owned();
        let new = at.symlink_metadata().is_err();
        new.then(|| (entry, Content { left: [left].into(), place: Some(text(&at)), ..Content::default() }))
    });
    let mut all: Vec<_> = scripts.collect();
    if item == "claude_plugins" {
        let claude = Path::new(&ctx.roots.claude);
        // Sem ler o que já havia, nenhuma origem é tirada depois.
        let (Ok(known), Ok(settings)) = (read_json(&claude.join("plugins/known_marketplaces.json")), read_json(&claude.join("settings.json"))) else { return all };
        let origins = data["sources"].as_object().into_iter().flatten().map(|(name, _)| name);
        let new = origins.filter(|name| known.get(name.as_str()).is_none() && settings["extraKnownMarketplaces"].get(name.as_str()).is_none());
        // O programa registra a origem do jeito dele: o hash vale até ele terminar e a daqui ser lida.
        all.extend(new.map(|name| {
            let left = data["hashes"][format!("marketplace:{name}")].as_str().map(str::to_owned);
            (format!("{MARKETPLACE}{name}"), Content { left: left.into_iter().collect(), ..Content::default() })
        }));
    }
    all
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Uma gravação de lote que está para começar.
pub(super) struct Held {
    pub batch: String,
    /// É a primeira do lote nesta entrada: se nada for gravado, o registro do que havia não vale.
    first: bool,
    /// O que vem junto e não existia aqui.
    coming: Vec<(Entry, Content)>,
}

/// Guarda o que a gravação de `bundle` vai trocar em `entry`. `stamp`: a pasta do backup dela.
pub(super) async fn hold(st: &Arc<AppState>, batch: &str, entry: &str, bundle: Bundle, expected: Option<String>, stamp: &str) -> Result<(Held, Bundle), Failure> {
    let (batch, entry, stamp) = (batch.to_owned(), entry.to_owned(), stamp.to_owned());
    let held = blocking(st, move |st| {
        let ctx = full_context(st);
        let home = &st.accounts.env.home;
        let (item, key) = entry.split_once('/').unwrap_or((entry.as_str(), ""));
        let mut coming = along(&ctx, item, &bundle);
        coming.retain(|(other, _)| *other != entry);
        let names: Vec<Entry> = coming.iter().map(|(other, _)| other.clone()).chain([entry.clone()]).collect();
        let state = load_state(home)?;
        if !noted(st, &state, &store(st, &state)?, &batch, &names)? {
            return Ok(Err(UNDONE.into()));
        }
        let known = load_batch(home, &batch)?.and_then(|batch| batch.record(&entry)?.content.clone());
        let first = known.is_none();
        // Um reinício entre anotar e gravar: a cópia anotada nunca foi feita, e a desta gravação vai para outra pasta.
        let unwritten = known.is_some_and(|known| {
            known.backup.is_some_and(|backup| Path::new(&backup).symlink_metadata().is_err())
                && current(st, &ctx, &entry).is_ok_and(|now| is(&now, known.before.as_deref()))
        });
        let intended = bundle.items.get(item).and_then(|data| data["hashes"][key].as_str()).map(str::to_owned);
        let mut content = Content { before: expected, left: intended.iter().cloned().collect(), ..Content::default() };
        if first || unwritten {
            let place = entries::landing(&ctx.roots, &entry, &bundle);
            match &place {
                // Também o que o retrato não mostra, como o atalho para um arquivo do Hangar.
                Some(place) if content.before.is_some() || place.symlink_metadata().is_ok() => {
                    let backups = home.join(".hangar/config-sync/backups").join(&stamp);
                    content.backup = Some(text(&backup_path(place, &ctx.roots, &backups)?));
                }
                None if first && content.before.is_some() => match entries::keep(&ctx, &entry).and_then(|bundle| bundle.pack()) {
                    Ok(raw) => content.pack = Some(write_pack(home, &batch, &raw)?),
                    Err(error) => return Ok(Err(Failure::from(error.code))),
                },
                _ => {}
            }
            content.place = place.as_deref().map(text);
        }
        if first && content.before.is_none() {
            content.installed = item == "claude_plugins" && already_installed(&ctx.roots, key);
            content.accounts = holders(&ctx, home, &entry);
        }
        edit_batch(home, &batch, |batch| {
            for (other, content) in &coming {
                if let Some(record) = batch.record_mut(other) {
                    record.content.get_or_insert_with(|| content.clone());
                }
            }
            if let Some(record) = batch.record_mut(&entry) {
                let copy = (content.place.clone(), content.backup.clone());
                // O "antes" do primeiro registro vence; até a gravação terminar, vale também o que ela vai deixar.
                let kept = record.content.get_or_insert(content);
                kept.left.extend(intended);
                if unwritten {
                    (kept.place, kept.backup) = copy;
                }
            }
        })?;
        Ok(Ok((Held { batch, first, coming }, bundle)))
    });
    held.await.map_err(local)?
}

/// As contas que já tinham o valor da entrada antes do lote.
fn holders(ctx: &Context, home: &Path, entry: &str) -> BTreeSet<String> {
    let Some((file, path)) = entries::mirrored(entry) else { return BTreeSet::new() };
    let settings = Path::new(&ctx.roots.claude).join("settings.json");
    let principal = if file == "settings.json" { &settings } else { &ctx.claude_json };
    accounts_with(home, principal, file, &path)
}

/// A gravação terminou: o que ficou aqui é do lote.
pub(super) async fn left(st: &Arc<AppState>, held: Held, entry: &str, stored: Option<String>) -> Result<(), Failure> {
    let entry = entry.to_owned();
    let edited = blocking(st, move |st| {
        let along = arrived(st, held.coming, true);
        edit_batch(&st.accounts.env.home, &held.batch, |batch| {
            if let Some(content) = batch.record_mut(&entry).and_then(|record| record.content.as_mut()) {
                content.left = stored.into_iter().collect();
            }
            settle(batch, along);
        })
    });
    edited.await.map(drop).map_err(local)
}

/// A gravação não foi feita: se nada daqui mudou, o lote não tem o que devolver.
pub(super) async fn dropped(st: &Arc<AppState>, held: Held, entry: &str, code: &str) {
    let (entry, untouched) = (entry.to_owned(), [CHANGED, BUSY].contains(&code));
    let edited = blocking(st, move |st| {
        let along = arrived(st, held.coming, !untouched);
        let now = if untouched || !held.first { Ok(Vec::new()) } else { current(st, &full_context(st), &entry) };
        edit_batch(&st.accounts.env.home, &held.batch, |batch| {
            settle(batch, along);
            let Some(record) = batch.record_mut(&entry).filter(|_| held.first) else { return };
            let before = record.content.as_ref().and_then(|content| content.before.clone());
            if untouched || now.is_ok_and(|now| is(&now, before.as_deref())) {
                record.content = None;
            }
        })
    });
    if let Err(error) = edited.await {
        super::unavailable(&error);
    }
}

/// O que veio junto, como ficou: `None` no que não chegou, porque o que aparecer lá depois é da pessoa. `ran`: a gravação
/// chegou a rodar.
fn arrived(st: &Arc<AppState>, coming: Vec<(Entry, Content)>, ran: bool) -> Vec<(Entry, Option<Content>)> {
    let ctx = full_context(st);
    coming.into_iter().map(|(entry, mut content)| {
        let shop = entry.starts_with(MARKETPLACE);
        let ours = match current(st, &ctx, &entry) {
            Ok(now) if now.is_empty() => false,
            Ok(now) if shop && ran => {
                content.left = now.into_iter().collect();
                true
            }
            Ok(now) => now.iter().any(|hash| content.left.contains(hash)),
            // Sem ler, a volta confere de novo.
            Err(_) => true,
        };
        (entry, ours.then_some(content))
    }).collect()
}

fn settle(batch: &mut Batch, along: Vec<(Entry, Option<Content>)>) {
    for (entry, content) in along {
        if let Some(record) = batch.record_mut(&entry) {
            record.content = content;
        }
    }
}

/// Os hashes do que está aqui agora, nas duas formas; nenhum: não existe.
fn current(st: &Arc<AppState>, ctx: &Context, entry: &str) -> Result<Vec<String>, Failure> {
    let (item, key) = entry.split_once('/').unwrap_or((entry, ""));
    // O script só está no retrato enquanto alguém o usa, e a loja, enquanto um plugin é dela.
    if key.starts_with("ref:") {
        let Some(at) = entries::place(&ctx.roots, entry).filter(|at| at.symlink_metadata().is_ok()) else { return Ok(Vec::new()) };
        return read_blob(&at, &ctx.roots).map(|(blob, _)| vec![sha256_hex(&blob.data)]).map_err(|_| UNREADABLE.into());
    }
    if let Some(name) = entry.strip_prefix(MARKETPLACE) {
        return marketplace_hash(&ctx.roots, name).map(|hash| hash.into_iter().collect()).map_err(|_| UNREADABLE.into());
    }
    let now = snapshot::fresh(st);
    if now.unread.contains_key(item) {
        return Err(UNREADABLE.into());
    }
    match now.sides.get(entry) {
        Some(Side::Present(hash)) => Ok(std::iter::once(hash).chain(now.plain.get(entry)).cloned().collect()),
        Some(Side::Unread) => Err(UNREADABLE.into()),
        Some(Side::Retained) | None => Ok(Vec::new()),
    }
}

fn is(now: &[String], hash: Option<&str>) -> bool {
    hash.map_or(now.is_empty(), |hash| now.iter().any(|now| now == hash))
}

/// A ordem da volta: o que os outros usam volta antes deles e sai depois. Plugin leva minutos, e nada espera por ele.
fn rank(record: &Record) -> u8 {
    let entry = record.entry.as_str();
    let existed = record.content.as_ref().is_some_and(|content| content.before.is_some());
    let used = entry.starts_with("api_keys/") || brings(entry);
    if entry.starts_with(MARKETPLACE) {
        4
    } else if entry.starts_with("claude_plugins/") {
        3
    } else if used {
        if existed { 0 } else { 2 }
    } else {
        1
    }
}

/// O pedido da pessoa, na principal: o lote passa a ser desfeito na próxima rodada, mesmo que ela reinicie. `false`: ele não
/// é daqui, ou já venceu. Pedido de novo, tenta outra vez o que não voltou, aqui e nas outras.
pub(super) fn start(st: &Arc<AppState>, batch: &str) -> io::Result<bool> {
    let home = &st.accounts.env.home;
    let state = load_state(home)?;
    let store = store(st, &state)?;
    // Conferido e aceito na mesma trava que a limpeza dos vencidos pega: aceito, o lote já não vence.
    let accepted = update_state(home, |state| -> io::Result<bool> {
        if state.undoing.contains(batch) {
            return Ok(true);
        }
        if state.closed(batch) {
            let again = reopen(home, batch, passing)?;
            state.ask_again(batch);
            if again {
                state.reopen(batch);
            }
        } else if load_batch(home, batch)?.is_some_and(|batch| !batch.expired && batch.store == store) {
            state.undoing.insert(batch.to_owned());
        } else {
            return Ok(false);
        }
        Ok(true)
    })??;
    if !accepted {
        return Ok(false);
    }
    st.main_machine.wake();
    st.main_machine.touch();
    Ok(true)
}

/// Numa que segue: os lotes que a principal `of` desfez e esta máquina ainda não, e os que lá pediram de novo.
pub(super) async fn learn(st: &Arc<AppState>, of: &str, undone: &[String], asked: &BTreeMap<String, u64>) -> io::Result<()> {
    let (of, undone, asked) = (of.to_owned(), undone.to_vec(), asked.clone());
    if undone.is_empty() {
        return Ok(());
    }
    blocking(st, move |st| {
        let home = &st.accounts.env.home;
        // Na mesma trava que a limpeza dos vencidos pega, como em `start`.
        update_state(home, |state| -> io::Result<()> {
            for id in undone {
                let told = asked.get(&id).filter(|told| state.asked.get(&id) < Some(*told)).copied();
                if (state.closed(&id) && told.is_none()) || state.main_store != of {
                    continue;
                }
                let Some(batch) = load_batch(home, &id)?.filter(|batch| batch.store == of) else { continue };
                // A principal acaba de voltar ao que tinha antes do lote, e isso não é edição para vir sozinha.
                state.rewound.extend(batch.records.into_iter().map(|record| record.entry).filter(|entry| !is_automatic(entry)));
                if !state.closed(&id) || (!state.undoing.contains(&id) && reopen(home, &id, passing)?) {
                    state.reopen(&id);
                }
                state.asked.extend(told.map(|told| (id, told)));
            }
            Ok(())
        })?
    }).await
}

/// Devolve o que falta dos lotes que estão sendo desfeitos, do mais novo ao mais velho. `false`: outra gravação está em
/// andamento, ou algo falhou e ainda se tenta de novo; o resto fica para a próxima vez.
pub(super) async fn run(st: &Arc<AppState>) -> io::Result<bool> {
    let pending = blocking(st, |st| {
        let home = &st.accounts.env.home;
        let undoing = load_state(home)?.undoing;
        if undoing.is_empty() {
            return Ok(Vec::new());
        }
        let mut ids: Vec<String> = list_batches(home)?.into_iter().map(|batch| batch.id).filter(|id| undoing.contains(id)).collect();
        // Sem o diário não há o que devolver, e a principal não pode ficar ocupada para sempre.
        let lost: Vec<String> = undoing.into_iter().filter(|id| !ids.contains(id)).collect();
        ids.extend(lost);
        Ok(ids)
    });
    for id in pending.await? {
        if !revert(st, &id).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn revert(st: &Arc<AppState>, id: &str) -> io::Result<bool> {
    let _turn = st.main_machine.ordering.lock().await;
    let name = id.to_owned();
    let batch = blocking(st, move |st| load_batch(&st.accounts.env.home, &name)).await?.unwrap_or_default();
    let mut records: Vec<&Record> = batch.records.iter().rev().filter(|record| !record.done).collect();
    records.sort_by_key(|record| rank(record));
    let mut again = false;
    for record in records {
        let given = if batch.expired { Err(EXPIRED.into()) } else { give_back(st, id, record).await };
        let failure = match given {
            Err(failure) if failure.code == BUSY => return Ok(false),
            given => given.err(),
        };
        if let Some(Failure { code, .. }) = &failure {
            tracing::warn!(code = "main_machine_sync_failed", entry = record.entry.as_str(), cause = code.as_str(), "máquina principal: uma entrada não voltou ao que era");
        }
        let retry = failure.as_ref().is_some_and(|failure| passing(&failure.code)) && record.tries + 1 < TRIES;
        again |= retry;
        let (id, entry) = (id.to_owned(), record.entry.clone());
        blocking(st, move |st| {
            edit_batch(&st.accounts.env.home, &id, |batch| {
                let Some(record) = batch.record_mut(&entry) else { return };
                if retry {
                    record.tries += 1;
                } else {
                    record.done = true;
                    record.failure = failure.map(|Failure { code, detail }| Failed { code, detail });
                }
            })
        }).await?;
    }
    if again {
        return Ok(false);
    }
    let name = id.to_owned();
    let entries = blocking(st, move |st| {
        let home = &st.accounts.env.home;
        let mut batch = load_batch(home, &name)?.unwrap_or_default();
        batch.records.retain(|record| !record.settled);
        // Numa gravação só: quem perguntar depois vê o de antes, sem as liberações e com o lote desfeito.
        update_state(home, |state| {
            for record in &batch.records {
                if record.failure.is_none() { state.restore(&record.entry, &record.settlement) } else { state.doubt(&record.entry) }
            }
            state.finish_undo(&name);
        })?;
        Ok(batch.records.into_iter().map(|record| record.entry).collect::<Vec<Entry>>())
    }).await?;
    differences::forget(st, &entries);
    st.main_machine.remeasure();
    st.main_machine.touch();
    Ok(true)
}

/// Marca que a volta de `entry` está trocando o que há no lugar dela, para um reinício a retomar.
fn restoring(st: &AppState, batch: &str, entry: &str, now: bool) -> io::Result<()> {
    let marked = edit_batch(&st.accounts.env.home, batch, |batch| {
        if let Some(content) = batch.record_mut(entry).and_then(|record| record.content.as_mut()) {
            content.restoring = now;
        }
    });
    marked.map(drop)
}

async fn give_back(st: &Arc<AppState>, batch: &str, record: &Record) -> Result<(), Failure> {
    let Some(content) = record.content.clone() else { return Ok(()) };
    let entry = record.entry.clone();
    let (name, backup) = (entry.clone(), content.backup.map(PathBuf::from));
    let read = blocking(st, move |st| {
        let script = name.split_once('/').map(|(_, key)| key).filter(|key| key.starts_with("ref:"));
        let used = script.is_some_and(|script| {
            let now = snapshot::fresh(st);
            now.carries.values().flatten().filter_map(|entry| entry.split_once('/')).any(|(_, key)| key == script)
        });
        let kept = backup.filter(|backup| backup.symlink_metadata().is_ok());
        Ok(current(st, &full_context(st), &name).map(|now| (now, used, kept)))
    });
    let (now, used, backup) = read.await.map_err(local)??;
    // O lugar pode estar vazio porque a volta parou no meio.
    let halfway = content.restoring && now.is_empty();
    if is(&now, content.before.as_deref()) && !(halfway && backup.is_some()) {
        return Ok(());
    }
    let left = if content.left.is_empty() { now.is_empty() } else { now.iter().any(|hash| content.left.contains(hash)) };
    if !left && !halfway {
        return Err(CHANGED.into());
    }
    if content.before.is_none() && used {
        return Ok(());
    }
    if let Some(at) = content.place {
        // O que o retrato não mostrava também foi para o backup, e volta.
        if content.before.is_some() && backup.is_none() {
            return Err(MISSING.into());
        }
        let at = PathBuf::from(at);
        let (batch, name, lot) = (batch.to_owned(), entry.clone(), batch.to_owned());
        let still = {
            let entry = entry.clone();
            // A marca só entra na vez da gravação: sem a vez, nada saiu do lugar.
            move |st: &Arc<AppState>| match current(st, &full_context(st), &entry) {
                Ok(seen) if seen == now => restoring(st, &lot, &entry, true).map_err(Error::from),
                Ok(_) => Err(Error::new(CHANGED, "a entrada mudou enquanto a volta esperava a vez", json!({}))),
                Err(_) => Err(Error::new(UNREADABLE, "entrada ilegível", json!({}))),
            }
        };
        let moved = put_back(st.clone(), entry, at.clone(), backup, PATIENCE, still).await;
        st.main_machine.remeasure();
        if moved.is_err() {
            // O que estava no lugar continua lá: não há volta para retomar.
            let cleared = blocking(st, move |st| if at.symlink_metadata().is_ok() { restoring(st, &batch, &name, false) } else { Ok(()) });
            if let Err(error) = cleared.await {
                super::unavailable(&error);
            }
        }
        return moved.map_err(|error| error.code.into());
    }
    let mut bundle = match (&content.before, content.pack) {
        (None, _) => erasing(&entry),
        (Some(_), Some(pack)) => {
            let batch = batch.to_owned();
            let opened = blocking(st, move |st| {
                let raw = std::fs::read(hangar_main_machine::batch_file(&st.accounts.env.home, &batch, &pack))?;
                Ok(Bundle::unpack(&raw).map_err(|error: Error| Failure::from(error.code)))
            });
            opened.await.map_err(local)??
        }
        _ => return Err(MISSING.into()),
    };
    (bundle.restoring, bundle.installed, bundle.spared) = (true, content.installed, content.accounts);
    let expected = [(entry.clone(), now.first().cloned())].into();
    let applied = apply_entries(st.clone(), bundle, expected, PATIENCE).await;
    st.main_machine.remeasure();
    match applied.map_err(|error| Failure::from(error.code))?.0.remove(&entry) {
        Some(Outcome::Applied { .. }) => Ok(()),
        Some(Outcome::Stale) => Err(CHANGED.into()),
        Some(Outcome::Refused { code, detail }) => Err(Failure { code, detail }),
        None => Err(FAILED.into()),
    }
}

/// Depois de saber da principal `of` o que foi desfeito, o que venceu sai do disco.
pub(super) async fn tidy(st: &Arc<AppState>, of: String) {
    let pruned = blocking(st, move |st| {
        prune(&st.accounts.env.home, now_ms(), &of)
    });
    if let Err(error) = pruned.await {
        super::unavailable(&error);
    }
}

/// O que esta máquina fez em cada lote, do mais novo ao mais velho: o estado dele e as entradas que não voltaram.
pub(super) fn batches(st: &Arc<AppState>, state: &State) -> io::Result<Vec<(Batch, &'static str)>> {
    let store = store(st, state)?;
    let own = list_batches(&st.accounts.env.home)?.into_iter().filter(|batch| batch.store == store && !store.is_empty());
    Ok(own.filter_map(|batch| {
        let now = if state.undoing.contains(&batch.id) {
            "undoing"
        } else if !state.closed(&batch.id) {
            // O que venceu já não tem volta.
            if batch.expired {
                return None;
            }
            "applied"
        } else if batch.records.iter().any(|record| record.failure.is_some()) {
            "partial"
        } else {
            "undone"
        };
        Some((batch, now))
    }).collect())
}

/// As falhas de um lote como a visão as mostra.
pub(super) fn failures(batch: &Batch) -> impl Iterator<Item = (&Entry, Value)> {
    batch.records.iter().filter_map(|record| Some((&record.entry, serde_json::to_value(record.failure.as_ref()?).ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts::{AccountService, environment::AccountEnvironment},
        config::test_config,
        config_sync::apply_http::{APPLYING, TESTS},
    };

    const SKILL: &str = "claude_skills/skills/x";
    const FILE: &str = ".claude/skills/x/SKILL.md";
    const PLUGIN: &str = "claude_plugins/plugin:p@loja";
    const SHOP: &str = "claude_plugins/marketplace:loja";
    const KNOWN: &str = ".claude/plugins/known_marketplaces.json";

    fn machine(home: &Path) -> Arc<AppState> {
        let mut st = AppState::new(test_config("fixture-internal", "fixture-owner"));
        st.accounts = AccountService::new(AccountEnvironment::for_home(home));
        st.hangar_dir = home.join(".hangar");
        st.origins_home = home.to_path_buf();
        Arc::new(st)
    }

    fn save(home: &Path, path: &str, text: impl ToString) {
        std::fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
        std::fs::write(home.join(path), text.to_string()).unwrap();
    }

    fn noted_in(home: &Path, entry: &str) -> Record {
        load_batch(home, "l1").unwrap().unwrap().record(entry).unwrap().clone()
    }

    /// O pacote do plugin `p` com a loja dele.
    fn plugin() -> Bundle {
        let mut bundle = Bundle::default();
        let source = json!({"source": "github", "repo": "dona/loja"});
        let hashes = json!({"plugin:p@loja": "1", "marketplace:loja": "do pacote"});
        bundle.items.insert("claude_plugins".into(), json!({"enabledPlugins": {"p@loja": true}, "sources": {"loja": source}, "hashes": hashes}));
        bundle
    }

    #[tokio::test]
    async fn a_restart_between_the_note_and_the_write_points_to_the_copy_that_was_made() {
        let home = tempfile::tempdir().unwrap();
        let st = machine(home.path());
        save(home.path(), FILE, "de antes");
        let now = current(&st, &full_context(&st), SKILL).unwrap();
        let backups = home.path().join(".hangar/config-sync/backups");
        for (stamp, points) in [("um", "um"), ("dois", "dois"), ("tres", "dois")] {
            hold(&st, "l1", SKILL, erasing(SKILL), now.first().cloned(), stamp).await.unwrap();
            let content = noted_in(home.path(), SKILL).content.unwrap();
            let backup = PathBuf::from(content.backup.unwrap());
            assert!(backup.starts_with(backups.join(points)), "{stamp}: {backup:?}");
            assert_eq!(content.before.as_ref(), now.first());
            if stamp == "dois" {
                // Esta gravação aconteceu: a cópia existe e não se troca mais.
                std::fs::create_dir_all(backup).unwrap();
            }
        }
    }

    /// Com o relógio parado, o prazo só vence quando não resta nada a fazer: a volta já está na fila da gravação.
    #[tokio::test(start_paused = true)]
    async fn what_was_written_while_the_undo_waited_its_turn_is_not_replaced() {
        let _test = TESTS.lock().await;
        let home = tempfile::tempdir().unwrap();
        let st = machine(home.path());
        save(home.path(), FILE, "do lote");
        let left = current(&st, &full_context(&st), SKILL).unwrap().into_iter().collect();
        let place = Some(text(&home.path().join(".claude/skills/x")));
        let record = Record { entry: SKILL.into(), content: Some(Content { left, place, ..Content::default() }), ..Record::default() };
        let guard = APPLYING.lock().await;
        let mut giving = std::pin::pin!(give_back(&st, "l1", &record));
        assert!(tokio::time::timeout(PATIENCE / 2, &mut giving).await.is_err());
        save(home.path(), FILE, "gravado por outra máquina");
        drop(guard);
        assert_eq!(giving.await.unwrap_err().code, CHANGED);
        assert_eq!(std::fs::read_to_string(home.path().join(FILE)).unwrap(), "gravado por outra máquina");
    }

    #[tokio::test(start_paused = true)]
    async fn a_return_that_never_got_its_turn_is_not_taken_for_an_interrupted_one() {
        let _test = TESTS.lock().await;
        let home = tempfile::tempdir().unwrap();
        let st = machine(home.path());
        save(home.path(), FILE, "do lote");
        save(home.path(), "guardado/SKILL.md", "de antes");
        let content = Content {
            before: Some("o hash de antes".into()),
            left: current(&st, &full_context(&st), SKILL).unwrap().into_iter().collect(),
            place: Some(text(&home.path().join(".claude/skills/x"))),
            backup: Some(text(&home.path().join("guardado"))),
            ..Content::default()
        };
        note(home.path(), "l1", 1, "", &State::default(), [&SKILL.to_owned()]).unwrap();
        edit_batch(home.path(), "l1", |batch| batch.record_mut(SKILL).unwrap().content = Some(content)).unwrap().unwrap();
        let guard = APPLYING.lock().await;
        assert_eq!(give_back(&st, "l1", &noted_in(home.path(), SKILL)).await.unwrap_err().code, BUSY);
        drop(guard);
        // A pessoa apagou a skill enquanto isso.
        std::fs::remove_dir_all(home.path().join(".claude/skills/x")).unwrap();
        assert_eq!(give_back(&st, "l1", &noted_in(home.path(), SKILL)).await.unwrap_err().code, CHANGED);
        assert!(!home.path().join(FILE).exists());
    }

    #[tokio::test]
    async fn a_batch_that_expired_is_not_accepted_and_an_accepted_one_does_not_expire() {
        let home = tempfile::tempdir().unwrap();
        let st = machine(home.path());
        update_state(home.path(), |state| state.main_store = "a".into()).unwrap();
        for id in ["aceito", "velho"] {
            note(home.path(), id, 1, "a", &State::default(), [&SKILL.to_owned()]).unwrap();
        }
        assert!(start(&st, "aceito").unwrap());
        // Muito depois do prazo dos dois.
        prune(home.path(), i64::MAX, "a").unwrap();
        assert!(!load_batch(home.path(), "aceito").unwrap().unwrap().expired);
        assert!(load_batch(home.path(), "velho").unwrap().unwrap().expired && !start(&st, "velho").unwrap());
        assert!(!load_state(home.path()).unwrap().undoing.contains("velho"));
    }

    #[tokio::test]
    async fn a_marketplace_that_did_not_arrive_or_was_changed_since_is_not_of_the_batch() {
        let home = tempfile::tempdir().unwrap();
        let st = machine(home.path());
        let registry = |repo: &str| json!({"loja": {"source": {"source": "git", "url": repo}}});
        let (held, _) = hold(&st, "l1", PLUGIN, plugin(), None, "um").await.unwrap();
        assert!(noted_in(home.path(), SHOP).content.is_some());
        dropped(&st, held, PLUGIN, "config_sync_plugin_failed").await;
        assert_eq!((noted_in(home.path(), PLUGIN).content, noted_in(home.path(), SHOP).content), (None, None));
        save(home.path(), KNOWN, registry("https://da.pessoa/loja"));
        give_back(&st, "l1", &noted_in(home.path(), SHOP)).await.unwrap();
        assert!(marketplace_hash(&full_context(&st).roots, "loja").unwrap().is_some(), "a que a pessoa adicionou depois fica");
        std::fs::remove_file(home.path().join(KNOWN)).unwrap();
        let (held, _) = hold(&st, "l1", PLUGIN, plugin(), None, "dois").await.unwrap();
        // O programa a registra do jeito dele, e não como veio no pacote.
        save(home.path(), KNOWN, registry("https://github.com/dona/loja"));
        left(&st, held, PLUGIN, Some("1".into())).await.unwrap();
        let hash = marketplace_hash(&full_context(&st).roots, "loja").unwrap().unwrap();
        assert_eq!(noted_in(home.path(), SHOP).content.unwrap().left, BTreeSet::from([hash]));
        save(home.path(), KNOWN, registry("https://da.pessoa/loja"));
        assert_eq!(give_back(&st, "l1", &noted_in(home.path(), SHOP)).await.unwrap_err().code, CHANGED);
    }

    #[tokio::test]
    async fn what_was_installed_or_in_an_account_before_the_batch_is_noted() {
        let home = tempfile::tempdir().unwrap();
        let st = machine(home.path());
        save(home.path(), ".claude/plugins/installed_plugins.json", json!({"plugins": {"p@loja": [{"scope": "user"}]}}));
        for (name, settings) in [("dona", json!({"enabledPlugins": {"p@loja": true}})), ("nova", json!({}))] {
            save(home.path(), &format!(".claude-{name}/.hangar-conta"), "");
            save(home.path(), &format!(".claude-{name}/settings.json"), settings);
        }
        hold(&st, "l1", PLUGIN, plugin(), None, "um").await.unwrap();
        let content = noted_in(home.path(), PLUGIN).content.unwrap();
        assert_eq!((content.installed, content.accounts), (true, BTreeSet::from(["dona".to_owned()])));
    }

    #[test]
    fn what_others_use_returns_before_them_and_leaves_after_them() {
        let record = |entry: &str, before: Option<&str>| Record {
            entry: entry.to_owned(),
            content: Some(Content { before: before.map(str::to_owned), ..Content::default() }),
            ..Record::default()
        };
        let mut all = [
            record("claude_plugins/marketplace:loja", None),
            record("claude_plugins/plugin:p@loja", None),
            record("claude_hooks/ref:novo", None),
            record("api_keys/nova", None),
            record("claude_hooks/hooks:Stop", None),
            record("hangar_prefs/service:llm", Some("1")),
            record("api_keys/velha", Some("1")),
            record("claude_skills/skills/x", Some("1")),
        ];
        all.sort_by_key(rank);
        let order: Vec<&str> = all.iter().map(|record| record.entry.as_str()).collect();
        assert_eq!(order, [
            "api_keys/velha", "claude_skills/skills/x", "claude_hooks/hooks:Stop", "hangar_prefs/service:llm", "claude_hooks/ref:novo", "api_keys/nova",
            "claude_plugins/plugin:p@loja", "claude_plugins/marketplace:loja",
        ]);
    }
}
