//! Consolidação do acervo privado da máquina escolhida, sem tocar nas pastas do Claude.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hangar_dream::run::{Model, review::Source};
use hangar_memory::{
    Error, replica, settings,
    store::{Draft, Kind, Note, REVIEW_SOURCES, Store},
};
use serde_json::{Value, json};

use super::{
    Auth, Ctx, Limits, NoteCounts, Plan, Recorder, RunRecord, State, Status, budget, progress, run,
};

const PREFIX: &str = "memory:";
const NOTE_PREFIX: &str = "dream-";
const INPUT_BYTES: usize = 192 * 1024;

struct Inputs {
    notes: Vec<Note>,
    pending: BTreeSet<String>,
}

fn failure(error: Error) -> String {
    match error {
        Error::Disabled => "dream_stopped",
        Error::NotFound | Error::Conflict => "dream_memory_changed",
        _ => "dream_io",
    }
    .into()
}

pub(in crate::dream) fn project_id(value: &str) -> Option<&str> {
    value
        .strip_prefix(PREFIX)
        .filter(|key| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn name(id: &str) -> String {
    let short = project_id(id).map(|key| &key[..8]).unwrap_or_default();
    format!("Projeto {short}")
}

fn projects(dir: &Path, generation: u64) -> Result<Vec<String>, String> {
    settings::with_enabled(dir, generation, |root| {
        let private = root.join("private");
        if private.is_symlink() {
            return Err(Error::Unavailable);
        }
        if !private.try_exists()? {
            return Ok(Vec::new());
        }
        let mut projects = Vec::new();
        for item in std::fs::read_dir(private)? {
            let item = item?;
            let pid = format!("{PREFIX}{}", item.file_name().to_string_lossy());
            if item.file_type()?.is_dir()
                && project_id(&pid).is_some_and(|key| !settings::paused(root, key))
            {
                projects.push(pid);
            }
        }
        projects.sort();
        Ok(projects)
    })
    .map_err(failure)
}

fn with_store<T>(
    dir: &Path,
    generation: u64,
    pid: &str,
    allow_paused: bool,
    action: impl FnOnce(&Store) -> Result<T, Error>,
) -> Result<T, String> {
    settings::with_enabled(dir, generation, |root| {
        let private = root.join("private");
        let key = project_id(pid).ok_or(Error::UnknownProject)?;
        if !allow_paused && settings::paused(root, key) {
            return Err(Error::Disabled);
        }
        let path = private.join(key);
        if private.is_symlink() || path.is_symlink() || !path.is_dir() {
            return Err(Error::UnknownProject);
        }
        action(&Store::new(&path))
    })
    .map_err(failure)
}

pub(in crate::dream) fn status(
    dir: &Path,
    generation: u64,
    state: &State,
    machine: &str,
) -> Result<Vec<Value>, String> {
    let mut result = Vec::new();
    for id in projects(dir, generation)? {
        let saved = state.projects.get(&id);
        let enabled = saved.is_some_and(|p| p.enabled);
        let info = saved.cloned().unwrap_or_default();
        let pending = enabled
            .then(|| {
                with_store(dir, generation, &id, false, |store| {
                    Ok(inputs(store, state, &id)?.pending.len())
                })
            })
            .transpose()?;
        result.push(json!({"id":id, "name":name(&id), "machines":[machine], "enabled":enabled, "mode":info.mode,
            "new_sessions":pending, "last_dream_at":info.last_dream_at,"last_cost_usd":info.last_cost_usd,
            "last_run_id":info.last_run_id,"last_error":info.last_error,"needs_confirm":false}));
    }
    Ok(result)
}

fn inputs(store: &Store, state: &State, pid: &str) -> Result<Inputs, Error> {
    let mut notes = store.current_notes()?;
    let mut reviewed = BTreeSet::new();
    notes.retain(|note| {
        if note.id.starts_with(NOTE_PREFIX)
            && note.kind == Kind::Summary
            && note
                .evidence
                .as_deref()
                .is_some_and(|text| text.starts_with("Sonho "))
        {
            reviewed.extend(note.reviewed_versions().iter().cloned());
            false
        } else {
            true
        }
    });
    let mut pending = BTreeSet::new();
    for note in &notes {
        let revision = usize::try_from(note.revision).map_err(|_| Error::Unavailable)?;
        if state.cursors.get(&cursor(pid, &note.id)) != Some(&revision)
            && (reviewed.is_empty() || !reviewed.contains(&replica::version_hash(note)?))
        {
            pending.insert(note.id.clone());
        }
    }
    Ok(Inputs { notes, pending })
}

fn cursor(pid: &str, id: &str) -> String {
    format!("{pid}/{id}")
}

fn select(inputs: Inputs) -> (BTreeMap<String, Source>, BTreeSet<String>) {
    let Inputs {
        mut notes,
        mut pending,
    } = inputs;
    if pending.is_empty() {
        return (BTreeMap::new(), pending);
    }
    // As mudanças antigas saem primeiro. A folga contextualiza o lote com as notas fixadas.
    notes.sort_by_key(|n| (!pending.contains(&n.id), !n.pinned, n.updated_at));
    let mut available = INPUT_BYTES;
    let mut sources = BTreeMap::new();
    for note in notes {
        if sources.len() == REVIEW_SOURCES {
            break;
        }
        let bytes =
            note.title.len() + note.body.len() + note.evidence.as_deref().map_or(0, str::len);
        if bytes > available {
            continue;
        }
        available -= bytes;
        sources.insert(
            note.id,
            Source {
                revision: note.revision,
                pinned: note.pinned,
                title: note.title,
                body: note.body,
                evidence: note.evidence,
            },
        );
    }
    // Uma fonte usada só como contexto não ganha cursor que sobreviva ao desfazer remoto.
    pending.retain(|id| sources.contains_key(id));
    (sources, pending)
}

pub(super) async fn execute(
    ctx: &Ctx<'_>,
    state: &mut State,
    opts: &super::Options,
    generation: u64,
) -> Result<(), String> {
    let st = ctx.st;
    let mut ids = projects(&st.hangar_dir, generation)?;
    ids.retain(|id| {
        opts.project.as_ref().is_none_or(|p| p == id)
            && state.projects.get(id).is_some_and(|p| p.enabled)
    });
    progress::begin(
        ctx.run_id,
        ids.iter().map(|id| (id.clone(), name(id))).collect(),
    );
    let model = ctx.model();
    let initial = if ids.is_empty() {
        Vec::new()
    } else {
        super::weekly(st).await
    };
    for (idx, id) in ids.into_iter().enumerate() {
        if progress::stopping() {
            break;
        }
        progress::project(idx, |p| p.status = Status::Reading);
        let accounts = super::night(st, &initial).await;
        let active = Ctx {
            accounts: &accounts,
            ..*ctx
        };
        match review(&active, state, &id, generation, idx, &model).await {
            Ok(notes) => progress::project(idx, |p| {
                p.status = if notes.is_some() {
                    Status::Done
                } else {
                    Status::Skipped
                };
                p.notes = notes;
            }),
            Err(error) => {
                let code = crate::dream::code_of(&error);
                state.projects.entry(id).or_default().last_error = Some(code.clone());
                progress::project(idx, |p| {
                    p.status = if code == "dream_stopped" {
                        Status::Stopped
                    } else {
                        Status::Failed
                    };
                    p.error = Some(code);
                });
            }
        }
        state
            .save(&ctx.paths.state())
            .map_err(|_| "dream_state_unwritable")?;
    }
    if !opts.forced && !progress::stopping() {
        state.last_round_at = Some(ctx.now);
    }
    state
        .save(&ctx.paths.state())
        .map_err(|_| "dream_state_unwritable".into())
}

async fn review(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    generation: u64,
    idx: usize,
    model: &dyn Model,
) -> Result<Option<NoteCounts>, String> {
    let Some(ps) = state.projects.get(pid).filter(|p| p.enabled).cloned() else {
        return Ok(None);
    };
    let dir = &ctx.st.hangar_dir;
    let (sources, pending) = with_store(dir, generation, pid, false, |store| {
        inputs(store, state, pid).map(select)
    })?;
    if sources.is_empty() {
        return Ok(None);
    }
    let limits = Limits {
        project_cap_usd: ctx.config.project_cap_usd,
        month_cap_usd: ctx.config.month_cap_usd,
    };
    let month = state.month_at(ctx.now).clone();
    let (auth, cap) = match budget::decide(
        ps.mode,
        super::key_usable(ctx, state),
        &month,
        &limits,
        ctx.accounts,
    ) {
        Plan::Key { cap_usd } => (Auth::Key, cap_usd),
        Plan::Account { dir, cap_usd } => (Auth::Account(dir), cap_usd),
        Plan::Skip(_) => return Err("dream_no_budget".into()),
    };
    std::fs::create_dir_all(ctx.paths.work()).map_err(|_| "dream_io")?;
    let tmp = tempfile::tempdir_in(ctx.paths.work()).map_err(|_| "dream_io")?;
    let fallback = |refused: &[std::path::PathBuf]| super::next_account(ctx.accounts, refused);
    let recorder = Recorder::new(
        progress::calls_dir(&ctx.paths.runs(), ctx.run_id, pid),
        tmp.path(),
        idx,
    )
    .private();
    let payer = run::Payer::new(auth, &fallback).observed(&recorder);
    progress::project(idx, |p| p.calls_total = 1);
    with_store(dir, generation, pid, false, |_| Ok(()))?;
    if progress::stopping() {
        return Err("dream_stopped".into());
    }
    let result = run::review::analyze(&sources, tmp.path(), &payer, cap, model).await;
    let spent = payer.spent();
    super::charge(ctx, state, &spent);
    let text = result.map_err(|e| e.to_string())?;
    let cost = spent.account_usd + spent.key_usd;
    let cursors: BTreeMap<_, _> = sources
        .iter()
        .filter(|(id, _)| pending.contains(*id))
        .map(|(id, n)| {
            Ok((
                cursor(pid, id),
                usize::try_from(n.revision).map_err(|_| "dream_io")?,
            ))
        })
        .collect::<Result<_, &str>>()?;
    let mut record = RunRecord {
        run_id: ctx.run_id.into(),
        project: pid.into(),
        at: ctx.now,
        cost_usd: cost,
        places: Vec::new(),
        cursors_before: cursors
            .keys()
            .map(|k| (k.clone(), state.cursors.get(k).copied()))
            .collect(),
        last_dream_before: ps.last_dream_at,
        deferred_before: Default::default(),
    };
    progress::project(idx, |p| p.status = Status::Writing);
    let counts = with_store(dir, generation, pid, false, |store| {
        if progress::stopping() {
            return Err(Error::Disabled);
        }
        let current = inputs(store, state, pid)?;
        // Outra máquina pode ter concluído a mesma revisão enquanto o modelo trabalhava.
        if !pending.is_subset(&current.pending) {
            return Err(Error::Conflict);
        }
        let current: BTreeMap<_, _> = current
            .notes
            .into_iter()
            .map(|n| (n.id.clone(), n))
            .collect();
        for (id, read) in &sources {
            let note = current.get(id).ok_or(Error::Conflict)?;
            if note.revision != read.revision
                || note.title != read.title
                || note.body != read.body
                || note.pinned != read.pinned
                || note.evidence != read.evidence
            {
                return Err(Error::Conflict);
            }
        }
        let mut counts = NoteCounts::default();
        if !text.is_empty() {
            let versions = pending
                .iter()
                .map(|id| replica::version_hash(&current[id]))
                .collect::<Result<Vec<_>, _>>()?;
            let id = format!("{NOTE_PREFIX}{}", hangar_core::ids::random_hex(16));
            let mut change = super::place(ctx.me, pid, None, BTreeMap::new());
            change.after.insert(id.clone(), "v1".into());
            change.written = true;
            record.places.push(change);
            // A referência de desfazer precisa existir antes da gravação irreversível no acervo.
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
            store.save_review(
                Draft {
                    id: Some(id),
                    title: "Revisão do Sonho".into(),
                    body: text,
                    kind: Kind::Summary,
                    evidence: Some(format!("Sonho {}", ctx.run_id)),
                    ..Draft::default()
                },
                versions,
            )?;
            counts.new = 1;
        } else {
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
        }
        Ok(counts)
    })?;
    state.cursors.extend(cursors);
    let entry = state.projects.entry(pid.into()).or_default();
    entry.last_dream_at = Some(ctx.now);
    entry.last_run_id = Some(ctx.run_id.into());
    entry.last_error = None;
    entry.last_cost_usd = cost;
    Ok(Some(counts))
}

/// O registro guarda só o ID, para o Desfazer ou Esquecer também remover o conteúdo daqui.
pub(in crate::dream) fn show_review(
    dir: &Path,
    generation: u64,
    record: &mut RunRecord,
) -> Result<(), String> {
    with_store(dir, generation, &record.project, true, |store| {
        for place in &mut record.places {
            for (id, text) in &mut place.after {
                let history = match store.history(id) {
                    Ok(history) => history,
                    Err(Error::NotFound) => {
                        text.clear();
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let original = history
                    .into_iter()
                    .find(|note| {
                        note.revision == 1
                            && note.evidence == Some(format!("Sonho {}", record.run_id))
                    })
                    .ok_or(Error::Conflict)?;
                *text = original.body;
            }
            place.after.retain(|_, text| !text.is_empty());
        }
        Ok(())
    })
}

pub(in crate::dream) fn undo(
    dir: &Path,
    generation: u64,
    record: &RunRecord,
    state: &State,
) -> Result<(), String> {
    if state
        .projects
        .get(&record.project)
        .and_then(|ps| ps.last_run_id.as_deref())
        != Some(record.run_id.as_str())
    {
        return Err("dream_memory_changed".into());
    }
    let [change] = record.places.as_slice() else {
        return Err("dream_run_not_found".into());
    };
    let id = change
        .after
        .keys()
        .next()
        .filter(|id| id.starts_with(NOTE_PREFIX))
        .ok_or("dream_run_not_found")?;
    with_store(dir, generation, &record.project, true, |store| {
        let note = store.get(id)?;
        if note.evidence != Some(format!("Sonho {}", record.run_id)) {
            return Err(Error::Conflict);
        }
        store.delete(id, 1)
    })
}

#[cfg(test)]
mod tests;
