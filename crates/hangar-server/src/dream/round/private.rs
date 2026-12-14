//! Consolidação do acervo privado da máquina escolhida, sem tocar nas pastas do Claude.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hangar_dream::run::{
    Model,
    review::{Analysis, ConsolidationAction, Source},
};
use hangar_memory::{
    Error, project, replica, settings,
    store::{Draft, Kind, Note, REVIEW_SOURCES, Store, Validity, relative_link, slug_id},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Auth, Ctx, Limits, NoteCounts, Plan, Recorder, RunRecord, State, Status, budget, progress, run,
};

const PREFIX: &str = "memory:";
const NOTE_PREFIX: &str = "dream-";
const SESSION_DREAM_PREFIX: &str = "sessions/dream-";
const INPUT_BYTES: usize = 192 * 1024;
// Mesmo teto do corpo que o Store aceita (`sanitize`).
const NOTE_BODY_BYTES: usize = 64 * 1024;

/// O conteúdo de antes fica no histórico da nota: o registro guarda só revisões, e esquecer a nota
/// não deixa cópia dela no Sonho.
#[derive(Deserialize, Serialize)]
struct UndoSnapshot {
    expected_after_revision: u64,
    before_revision: u64,
}

struct Inputs {
    notes: Vec<Note>,
    pending: BTreeSet<String>,
}

fn is_dream_note(id: &str) -> bool {
    id.starts_with(NOTE_PREFIX) || id.starts_with(SESSION_DREAM_PREFIX)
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

fn name(dir: &Path, id: &str) -> String {
    if let Some(key) = project_id(id) {
        return project::label(&dir.join("memory"), key);
    }
    "Projeto".to_owned()
}

fn projects(dir: &Path, generation: u64) -> Result<Vec<(String, String)>, String> {
    settings::with_enabled(dir, generation, |root| {
        let private = settings::private_root(root)?;
        if private.is_symlink() {
            return Err(Error::Unavailable);
        }
        if !private.try_exists()? {
            return Ok(Vec::new());
        }
        let mut projects = Vec::new();
        for info in project::list_projects(root)? {
            let pid = format!("{PREFIX}{}", info.id);
            if project_id(&pid).is_some_and(|key| !settings::paused(root, key)) {
                projects.push((pid, info.label));
            }
        }
        projects.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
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
        let private = settings::private_root(root)?;
        let key = project_id(pid).ok_or(Error::UnknownProject)?;
        if !allow_paused && settings::paused(root, key) {
            return Err(Error::Disabled);
        }
        let path = project::project_dir(root, key, None)?;
        if private.is_symlink() || path.is_symlink() || !path.is_dir() {
            return Err(Error::UnknownProject);
        }
        let store = project::open_store(root, key, None)?;
        action(&store)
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
    for (id, label) in projects(dir, generation)? {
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
        result.push(json!({
            "id": id,
            "name": label,
            "machines": [machine],
            "enabled": enabled,
            "mode": info.mode,
            "new_sessions": pending,
            "last_dream_at": info.last_dream_at,
            "last_cost_usd": info.last_cost_usd,
            "last_run_id": info.last_run_id,
            "last_error": info.last_error,
            "needs_confirm": false,
        }));
    }
    Ok(result)
}

fn inputs(store: &Store, state: &State, pid: &str) -> Result<Inputs, Error> {
    let mut notes = store.current_notes()?;
    let mut reviewed = BTreeSet::new();
    notes.retain(|note| {
        if is_dream_note(&note.id)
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

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Note => "note",
        Kind::Summary => "summary",
        Kind::Decision => "decision",
        Kind::Solution => "solution",
        Kind::Inbox => "inbox",
    }
}

fn select(inputs: Inputs) -> (BTreeMap<String, Source>, BTreeSet<String>) {
    let Inputs {
        mut notes,
        mut pending,
    } = inputs;
    if pending.is_empty() {
        return (BTreeMap::new(), pending);
    }
    // Notas em inbox e pendentes saem primeiro; a folga contextualiza com notas fixadas.
    notes.sort_by_key(|n| {
        (
            !pending.contains(&n.id),
            n.kind != Kind::Inbox,
            !n.pinned,
            n.updated_at,
        )
    });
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
                kind: kind_label(note.kind).to_owned(),
                title: note.title,
                body: note.body,
                evidence: note.evidence,
                updated_at: note.updated_at.to_rfc3339(),
                links: note.links,
                backlinks: note.backlinks,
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
    let mut list = projects(&st.hangar_dir, generation)?;
    list.retain(|(id, _)| {
        opts.project.as_ref().is_none_or(|p| p == id)
            && state.projects.get(id).is_some_and(|p| p.enabled)
    });
    progress::begin(ctx.run_id, list.clone());
    let model = ctx.model();
    let initial = if list.is_empty() {
        Vec::new()
    } else {
        super::weekly(st).await
    };
    for (idx, (id, _)) in list.into_iter().enumerate() {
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
        // Absorve arquivos .md soltos em inbox/ antes de montar o lote de consolidação.
        store.ingest_inbox()?;
        inputs(store, state, pid).map(select)
    })?;
    if sources.is_empty() {
        return Ok(None);
    }

    progress::project(idx, |p| p.calls_total = 1);
    with_store(dir, generation, pid, false, |_| Ok(()))?;
    if progress::stopping() {
        return Err("dream_stopped".into());
    }

    // Tenta primeiro o provedor configurado na Memória. A chave do Sonho (DreamApi) só passa pelo
    // pagador do Sonho, que respeita o modo do projeto, os tetos e a cobrança.
    // A mesma leitura escolhe o provedor e o pagador: uma troca para DreamApi no meio da rodada
    // não chega ao executor inline.
    let inline = settings::read(dir)
        .ok()
        .filter(|s| s.summary != settings::SummaryMode::DreamApi);
    let unified = match (serde_json::to_string(&sources), &inline) {
        (Ok(payload), Some(configured)) => {
            let mut stop = progress::STOP.subscribe();
            tokio::select! {
                unified = crate::memory::summary::run_configured_prompt(ctx.st, configured, run::review::INLINE_PROMPT, &payload) => unified,
                _ = stop.wait_for(|stop| *stop) => return Err("dream_stopped".into()),
            }
        }
        _ => None,
    };
    if progress::stopping() {
        return Err("dream_stopped".into());
    }
    let (analysis, cost) = match unified {
        Some(Ok(raw)) => {
            let parsed = run::review::parse_reply(&sources, &raw).map_err(|e| e.to_string())?;
            (parsed, 0.0)
        }
        Some(Err(_)) | None => run_via_dream_payer(ctx, state, pid, idx, &ps, &sources, model).await?,
    };
    // Só aqui se sabe que a promoção pode reaproveitar uma nota lida, que entra nas cadeias.
    let chains = with_store(dir, generation, pid, false, |store| {
        // A mesma regra do aplicador: só a nota que ele reaproveitaria entra na cadeia.
        Ok(run::review::check_chains(&sources, &analysis.actions, |target_kind, slug| {
            reusable_target(store, &sources, promoted_kind(target_kind), slug)
                .ok()
                .flatten()
                .map(|note| note.id)
        }))
    })?;
    chains.map_err(|e| e.to_string())?;

    let mut cursors: BTreeMap<_, _> = sources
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
    let (counts, updated_revisions, partial) = with_store(dir, generation, pid, false, |store| {
        if progress::stopping() {
            return Err(Error::Disabled);
        }
        let current = inputs(store, state, pid)?;
        // Outra máquina pode ter concluído a mesma revisão enquanto o modelo trabalhava.
        if !pending.is_subset(&current.pending) {
            return Err(Error::Conflict);
        }
        let mut live: BTreeMap<String, Note> = current
            .notes
            .into_iter()
            .map(|n| (n.id.clone(), n))
            .collect();
        for (id, read) in &sources {
            let note = live.get(id).ok_or(Error::Conflict)?;
            if note.revision != read.revision
                || note.title != read.title
                || note.body != read.body
                || note.pinned != read.pinned
                || note.evidence != read.evidence
            {
                return Err(Error::Conflict);
            }
        }
        let versions = pending
            .iter()
            .map(|id| replica::version_hash(&live[id]))
            .collect::<Result<Vec<_>, _>>()?;

        let mut counts = NoteCounts::default();
        let mut updated_revisions: BTreeMap<String, u64> = BTreeMap::new();
        let mut change = super::place(ctx.me, pid, None, BTreeMap::new());
        let evidence_tag = format!("Sonho {}", ctx.run_id);

        if !analysis.summary_markdown.is_empty() || !analysis.actions.is_empty() {
            let review_id = format!("{SESSION_DREAM_PREFIX}{}", hangar_core::ids::random_hex(12));
            change.after.insert(review_id.clone(), "v1".into());
            change.written = true;

            // Pré-grava o registro antes das mutações para garantir referência de desfazer.
            record.places.push(change.clone());
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;

            let mut unsettled = false;
            let applied = apply_actions(
                store,
                &analysis.actions,
                &sources,
                &evidence_tag,
                &mut live,
                &mut change,
                &mut counts,
                &mut updated_revisions,
            )
            .and_then(|refused| {
                let mut body = if analysis.summary_markdown.is_empty() {
                    "Consolidação aplicada pelo Sonho.".to_owned()
                } else {
                    analysis.summary_markdown.clone()
                };
                if !refused.is_empty() {
                    // A síntese lista o que o modelo propôs; o que o teto barrou não pode parecer feito.
                    body.push_str("\n\nNão aplicadas (a nota passaria do tamanho máximo):");
                    for id in &refused {
                        body.push_str(&format!("\n- [{id}](/{id}.md)"));
                    }
                }
                let saved = store.save_review(
                    Draft {
                        id: Some(review_id.clone()),
                        title: format!("Revisão do Sonho — {}", name(dir, pid)),
                        body,
                        kind: Kind::Summary,
                        evidence: Some(evidence_tag.clone()),
                        ..Draft::default()
                    },
                    versions,
                );
                reconciled(store, &review_id, 1, &evidence_tag, saved, || {
                    unsettled = true;
                })
                .map(|_| ())
            });
            if let Err(error) = applied {
                // O que já foi gravado fica no registro para o Desfazer alcançar a rodada que falhou;
                // a síntese só sai dele quando a releitura mostra que ela não foi publicada.
                if unsettled {
                    change.after.insert(review_id.clone(), "v1?".into());
                } else {
                    change.after.remove(&review_id);
                }
                change.written = !change.after.is_empty();
                let written = change.written;
                record.places = vec![change];
                super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
                return Ok((counts, updated_revisions, Some((failure(error), written))));
            }
            counts.new += 1;

            // Atualiza o registro final com todos os snapshots de desfazer das ações aplicadas.
            record.places = vec![change];
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
        } else {
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
        }
        Ok((counts, updated_revisions, None))
    })?;
    if let Some((code, written)) = partial {
        if written {
            // Sem cursor novo: a próxima rodada relê, e o Desfazer desta continua possível.
            state.projects.entry(pid.into()).or_default().last_run_id = Some(ctx.run_id.into());
            ctx.st.embeddings.changed();
            ctx.st.memory_sync.wake.notify_one();
        }
        return Err(code);
    }

    for (id, rev) in updated_revisions {
        if let Ok(r) = usize::try_from(rev) {
            cursors.insert(cursor(pid, &id), r);
        }
    }
    state.cursors.extend(cursors);
    let entry = state.projects.entry(pid.into()).or_default();
    entry.last_dream_at = Some(ctx.now);
    // Revisão sem alterações não tem o que desfazer: o Desfazer continua na última que gravou.
    if record.places.iter().any(|p| p.written) {
        entry.last_run_id = Some(ctx.run_id.into());
    }
    entry.last_error = None;
    entry.last_cost_usd = cost;
    ctx.st.embeddings.changed();
    ctx.st.memory_sync.wake.notify_one();
    Ok(Some(counts))
}

async fn run_via_dream_payer(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    idx: usize,
    ps: &hangar_dream::state::ProjectState,
    sources: &BTreeMap<String, Source>,
    model: &dyn Model,
) -> Result<(Analysis, f64), String> {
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
    let result = run::review::analyze_full(sources, tmp.path(), &payer, cap, model).await;
    let spent = payer.spent();
    super::charge(ctx, state, &spent);
    let analysis = result.map_err(|e| e.to_string())?;
    let cost = spent.account_usd + spent.key_usd;
    Ok((analysis, cost))
}

fn record_before_snapshot(
    change: &mut super::PlaceChange,
    note: &Note,
    after_revision: u64,
) {
    let before_revision = match change.before.get(&note.id) {
        // Mantém a revisão de antes da primeira modificação desta rodada.
        Some(raw) => match serde_json::from_str::<UndoSnapshot>(raw) {
            Ok(snap) => snap.before_revision,
            Err(_) => return,
        },
        // Criada nesta rodada: o Desfazer apaga a nota na revisão final, sem restaurar nada.
        None if change.after.contains_key(&note.id) => return,
        None => note.revision,
    };
    let snap = UndoSnapshot {
        expected_after_revision: after_revision,
        before_revision,
    };
    if let Ok(text) = serde_json::to_string(&snap) {
        change.before.insert(note.id.clone(), text);
    }
}

/// ID livre para a nota promovida: ocupado ou esquecido ganha sufixo, sem sobrescrever outra.
fn free_id(store: &Store, kind: Kind, slug: &str) -> Result<String, Error> {
    for n in 1..=32u32 {
        let suffix = (n > 1).then(|| n.to_string());
        let id = slug_id(kind, slug, suffix.as_deref());
        if store.is_deleted(&id)? {
            continue;
        }
        match store.get(&id) {
            Err(Error::NotFound) => return Ok(id),
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let random = hangar_core::ids::random_hex(8);
    Ok(slug_id(kind, slug, Some(random.as_str())))
}

/// A correção pela tela preserva a evidência: só a revisão que trocou a evidência para a de uma
/// rodada foi escrita pelo Sonho.
/// Nota que a promoção do tema atualiza no lugar: só a versão que o modelo leu, vigente, não
/// fixada e escrita pelo próprio Sonho.
fn reusable_target(
    store: &Store,
    sources: &BTreeMap<String, Source>,
    kind: Kind,
    slug: &str,
) -> Result<Option<Note>, Error> {
    let base_id = slug_id(kind, slug, None);
    let seen = sources.get(&base_id).map(|source| source.revision);
    let note = match store.get(&base_id) {
        Ok(note)
            if seen == Some(note.revision)
                && note.kind == kind
                && !note.pinned
                && note.validity == Validity::Current =>
        {
            note
        }
        _ => return Ok(None),
    };
    Ok(written_by_dream(store, &note)?.then_some(note))
}

fn written_by_dream(store: &Store, note: &Note) -> Result<bool, Error> {
    if !note
        .evidence
        .as_deref()
        .is_some_and(|text| text.starts_with("Sonho "))
    {
        return Ok(false);
    }
    if note.revision == 1 {
        return Ok(true);
    }
    Ok(store
        .history(&note.id)?
        .into_iter()
        .find(|old| old.revision + 1 == note.revision)
        .is_some_and(|old| old.evidence != note.evidence))
}

/// Mesmo teto do corpo no Store: a anotação que passaria dele recusa a ação antes de gravar.
fn fits(body: &str) -> bool {
    body.len() <= NOTE_BODY_BYTES
}

/// Rótulo que o Store ainda reconhece como link: colchete no título quebraria a relação.
fn link_label(title: &str, id: &str) -> String {
    let label = title
        .replace(['\r', '\n', '[', ']'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if label.is_empty() { id.to_owned() } else { label }
}

/// Uma gravação que falhou depois de deixar a operação pendente pode ser concluída pela
/// recuperação do Store; a releitura conclui a pendência e a gravação reconhecida entra no
/// registro do Desfazer. Sem ela, vale o erro original. Se nem a releitura responde, a revisão
/// pode sair na próxima recuperação: `unsettled` avisa para a referência ficar no registro.
fn reconciled(
    store: &Store,
    id: &str,
    revision: u64,
    evidence: &str,
    saved: Result<Note, Error>,
    unsettled: impl FnOnce(),
) -> Result<Note, Error> {
    saved.or_else(|error| match store.history(id) {
        Ok(history) => history
            .into_iter()
            .find(|note| note.revision == revision && note.evidence.as_deref() == Some(evidence))
            .ok_or(error),
        Err(Error::NotFound | Error::Invalid) => Err(error),
        Err(_) => {
            unsettled();
            Err(error)
        }
    })
}

/// Grava e põe a revisão no registro do Desfazer, também quando a falha deixa incerto se ela saiu.
fn save_recorded(
    store: &Store,
    change: &mut super::PlaceChange,
    before: Option<&Note>,
    draft: Draft,
    evidence: &str,
) -> Result<Note, Error> {
    let id = draft.id.clone().ok_or(Error::Invalid)?;
    let revision = draft.expected_revision.saturating_add(1);
    let mut unsettled = false;
    let saved = reconciled(store, &id, revision, evidence, store.save(draft), || {
        unsettled = true;
    });
    let written = match &saved {
        Ok(note) => Some(note.revision),
        Err(_) => unsettled.then_some(revision),
    };
    if let Some(written) = written {
        if let Some(note) = before {
            record_before_snapshot(change, note, written);
        }
        let tag = if unsettled {
            format!("v{written}?")
        } else {
            format!("v{written}")
        };
        change.after.insert(id, tag);
    }
    saved
}

fn promoted_kind(target_kind: &str) -> Kind {
    match target_kind {
        "decision" => Kind::Decision,
        "solution" => Kind::Solution,
        _ => Kind::Note,
    }
}

fn recorded_revision(text: &str) -> Option<(u64, bool)> {
    let (body, unsettled) = match text.strip_suffix('?') {
        Some(stripped) => (stripped, true),
        None => (text, false),
    };
    Some((body.strip_prefix('v')?.parse().ok()?, unsettled))
}

fn apply_actions(
    store: &Store,
    actions: &[ConsolidationAction],
    sources: &BTreeMap<String, Source>,
    evidence_tag: &str,
    live: &mut BTreeMap<String, Note>,
    change: &mut super::PlaceChange,
    counts: &mut NoteCounts,
    updated_revisions: &mut BTreeMap<String, u64>,
) -> Result<Vec<String>, Error> {
    // Notas cuja anotação passaria do teto: a ação não é aplicada, e a revisão diz isso.
    let mut refused = Vec::new();
    // Links que o lote acrescentou: a mesclagem que troca o corpo os leva junto.
    let mut linked: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for action in actions {
        match action {
            ConsolidationAction::Promote {
                source_id,
                target_kind,
                topic,
                title,
                body,
            } => {
                let Some(src) = live.get(source_id).cloned() else {
                    continue;
                };
                let kind = promoted_kind(target_kind);
                let target_slug = if topic.is_empty() { title } else { topic };
                // Promover o mesmo tema de novo atualiza a nota que o Sonho criou, sem acumular
                // cópias com sufixo; nota fixada ou escrita por outra pessoa nunca é sobrescrita.
                let reuse = reusable_target(store, sources, kind, target_slug)?;
                let target_id = match &reuse {
                    Some(note) => note.id.clone(),
                    None => free_id(store, kind, target_slug)?,
                };
                let link_back = relative_link(&target_id, source_id);
                let mut full_body = body.clone();
                if !full_body.contains(&link_back) {
                    full_body.push_str(&format!(
                        "\n\nOrigem: [{}]({link_back})",
                        link_label(&src.title, &src.id)
                    ));
                }
                // Se a nota de origem veio de `inbox/` e não é fixada, marca como superada apontando para a promovida.
                let retire = src.kind == Kind::Inbox && !src.pinned && src.id != target_id;
                let note_body = format!(
                    "{}\n\nPromovida para [{}]({}) pelo Sonho.",
                    src.body,
                    link_label(title, &target_id),
                    relative_link(&src.id, &target_id)
                );
                if !fits(&full_body) || (retire && !fits(&note_body)) {
                    refused.push(source_id.clone());
                    continue;
                }
                let saved = save_recorded(
                    store,
                    change,
                    reuse.as_ref(),
                    Draft {
                        id: Some(target_id.clone()),
                        expected_revision: reuse.as_ref().map_or(0, |note| note.revision),
                        title: title.clone(),
                        body: full_body,
                        kind,
                        evidence: Some(evidence_tag.to_owned()),
                        ..Draft::default()
                    },
                    evidence_tag,
                )?;
                if reuse.is_some() {
                    counts.changed += 1;
                } else {
                    counts.new += 1;
                }
                updated_revisions.insert(saved.id.clone(), saved.revision);
                live.insert(saved.id.clone(), saved);
                if retire {
                    let saved = save_recorded(
                        store,
                        change,
                        Some(&src),
                        Draft {
                            id: Some(src.id.clone()),
                            expected_revision: src.revision,
                            title: src.title.clone(),
                            body: note_body,
                            kind: src.kind,
                            pinned: src.pinned,
                            validity: Validity::Superseded,
                            evidence: Some(evidence_tag.to_owned()),
                        },
                        evidence_tag,
                    )?;
                    updated_revisions.insert(saved.id.clone(), saved.revision);
                    live.insert(saved.id.clone(), saved);
                    counts.changed += 1;
                }
            }
            ConsolidationAction::Merge {
                keep_id,
                absorb_ids,
                title,
                body,
            } => {
                let Some(keep) = live.get(keep_id).cloned() else {
                    continue;
                };
                if keep.pinned || keep.validity != Validity::Current {
                    continue;
                }
                let mut absorbed = Vec::new();
                for aid in absorb_ids {
                    let Some(old) = live.get(aid).cloned() else {
                        continue;
                    };
                    if old.pinned || old.validity != Validity::Current {
                        continue;
                    }
                    let href = relative_link(&old.id, keep_id);
                    let merged_body = format!(
                        "{}\n\nMesclada em [{}]({href}) pelo Sonho.",
                        old.body,
                        link_label(title, keep_id)
                    );
                    absorbed.push((old, merged_body));
                }
                let mut keep_body = body.clone();
                for (href, line) in linked.get(keep_id).into_iter().flatten() {
                    if !keep_body.contains(href.as_str()) {
                        keep_body.push_str("\n\n");
                        keep_body.push_str(line);
                    }
                }
                if !fits(&keep_body) || absorbed.iter().any(|(_, merged)| !fits(merged)) {
                    refused.push(keep_id.clone());
                    continue;
                }
                let saved_keep = save_recorded(
                    store,
                    change,
                    Some(&keep),
                    Draft {
                        id: Some(keep.id.clone()),
                        expected_revision: keep.revision,
                        title: title.clone(),
                        body: keep_body,
                        kind: keep.kind,
                        pinned: keep.pinned,
                        validity: Validity::Current,
                        evidence: Some(evidence_tag.to_owned()),
                    },
                    evidence_tag,
                )?;
                updated_revisions.insert(saved_keep.id.clone(), saved_keep.revision);
                live.insert(saved_keep.id.clone(), saved_keep);
                counts.changed += 1;

                for (old, merged_body) in absorbed {
                    let saved_old = save_recorded(
                        store,
                        change,
                        Some(&old),
                        Draft {
                            id: Some(old.id.clone()),
                            expected_revision: old.revision,
                            title: old.title.clone(),
                            body: merged_body,
                            kind: old.kind,
                            pinned: old.pinned,
                            validity: Validity::Superseded,
                            evidence: Some(evidence_tag.to_owned()),
                        },
                        evidence_tag,
                    )?;
                    updated_revisions.insert(saved_old.id.clone(), saved_old.revision);
                    live.insert(saved_old.id.clone(), saved_old);
                    counts.changed += 1;
                }
            }
            ConsolidationAction::Supersede {
                old_id,
                new_id,
                reason,
            } => {
                let Some(old) = live.get(old_id).cloned() else {
                    continue;
                };
                let Some(newer) = live.get(new_id).cloned() else {
                    continue;
                };
                if old.pinned || old.validity != Validity::Current {
                    continue;
                }
                let href = relative_link(&old.id, &newer.id);
                let next_body = format!(
                    "{}\n\nSuperada por [{}]({href}): {reason}",
                    old.body,
                    link_label(&newer.title, &newer.id)
                );
                if !fits(&next_body) {
                    refused.push(old_id.clone());
                    continue;
                }
                let saved = save_recorded(
                    store,
                    change,
                    Some(&old),
                    Draft {
                        id: Some(old.id.clone()),
                        expected_revision: old.revision,
                        title: old.title.clone(),
                        body: next_body,
                        kind: old.kind,
                        pinned: old.pinned,
                        validity: Validity::Superseded,
                        evidence: Some(evidence_tag.to_owned()),
                    },
                    evidence_tag,
                )?;
                updated_revisions.insert(saved.id.clone(), saved.revision);
                live.insert(saved.id.clone(), saved);
                counts.changed += 1;
            }
            ConsolidationAction::Link {
                from_id,
                to_id,
                reason: _,
            } => {
                let Some(from) = live.get(from_id).cloned() else {
                    continue;
                };
                let Some(to) = live.get(to_id).cloned() else {
                    continue;
                };
                if from.pinned || from.validity != Validity::Current || from.links.contains(&to.id) {
                    continue;
                }
                let href = relative_link(&from.id, &to.id);
                if from.body.contains(&href) {
                    continue;
                }
                let line = format!("Relacionado: [{}]({href})", link_label(&to.title, &to.id));
                let next_body = format!("{}\n\n{line}", from.body);
                if !fits(&next_body) {
                    refused.push(from_id.clone());
                    continue;
                }
                let saved = save_recorded(
                    store,
                    change,
                    Some(&from),
                    Draft {
                        id: Some(from.id.clone()),
                        expected_revision: from.revision,
                        title: from.title.clone(),
                        body: next_body,
                        kind: from.kind,
                        pinned: from.pinned,
                        validity: from.validity,
                        evidence: Some(evidence_tag.to_owned()),
                    },
                    evidence_tag,
                )?;
                updated_revisions.insert(saved.id.clone(), saved.revision);
                live.insert(saved.id.clone(), saved);
                counts.changed += 1;
                linked.entry(from.id.clone()).or_default().push((href, line));
            }
        }
    }
    Ok(refused)
}

/// O registro guarda só os IDs e revisões, para o Desfazer ou Esquecer não deixar conteúdo privado órfão.
pub(in crate::dream) fn show_review(
    dir: &Path,
    generation: u64,
    record: &mut RunRecord,
) -> Result<(), String> {
    with_store(dir, generation, &record.project, true, |store| {
        for place in &mut record.places {
            // A tela recebe só os corpos, lidos do histórico; nota esquecida sai dos dois lados.
            let mut before = BTreeMap::new();
            let mut after = BTreeMap::new();
            for (id, text) in &place.after {
                let history = match store.history(id) {
                    Ok(history) => history,
                    Err(Error::NotFound) => continue,
                    Err(error) => return Err(error),
                };
                let snap = place
                    .before
                    .get(id)
                    .and_then(|raw| serde_json::from_str::<UndoSnapshot>(raw).ok());
                // A síntese é a nota do Sonho criada pela rodada; nota comum com o mesmo prefixo tem retrato de antes.
                if is_dream_note(id) && !place.before.contains_key(id) {
                    let original = history
                        .into_iter()
                        .find(|note| {
                            note.revision == 1
                                && note.evidence == Some(format!("Sonho {}", record.run_id))
                        })
                        .ok_or(Error::Conflict)?;
                    after.insert(id.clone(), original.body);
                    continue;
                }
                let (revision, unsettled) =
                    recorded_revision(text).map_or((None, false), |(r, u)| (Some(r), u));
                for note in history {
                    // Revisão incerta pode ter sido ocupada por outra edição: só vale a da rodada.
                    let ours = !unsettled || note.evidence == Some(format!("Sonho {}", record.run_id));
                    if revision.is_none_or(|r| r == note.revision) && ours && !after.contains_key(id) {
                        after.insert(id.clone(), note.body);
                    } else if snap.as_ref().is_some_and(|s| s.before_revision == note.revision) {
                        before.insert(id.clone(), note.body);
                    }
                }
                if !after.contains_key(id) {
                    before.remove(id);
                }
            }
            place.before = before;
            place.after = after;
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
    if change.after.is_empty() {
        return Err("dream_run_not_found".into());
    }
    let expected_evidence = format!("Sonho {}", record.run_id);
    with_store(dir, generation, &record.project, true, |store| {
        // 1) Valida primeiro que nenhuma nota tocada pelo Sonho foi alterada manualmente depois.
        // O que um Desfazer interrompido já devolveu é reconhecido e pulado na nova tentativa.
        let mut to_delete = Vec::new();
        let mut to_restore: Vec<(String, u64, Note)> = Vec::new();
        for (id, text) in &change.after {
            let (expected_rev, is_unsettled) = recorded_revision(text).unwrap_or((1, false));
            if let Some(raw_before) = change.before.get(id) {
                let snap: UndoSnapshot =
                    serde_json::from_str(raw_before).map_err(|_| Error::Unavailable)?;
                let before = store
                    .history(id)?
                    .into_iter()
                    .find(|note| note.revision == snap.before_revision)
                    .ok_or(Error::Conflict)?;
                let note = store.get(id)?;
                if note.revision == snap.expected_after_revision
                    && note.evidence.as_deref() == Some(expected_evidence.as_str())
                {
                    to_restore.push((id.clone(), snap.expected_after_revision, before));
                } else if is_unsettled && note.revision == snap.before_revision {
                    continue;
                } else if is_unsettled
                    && note.revision > snap.before_revision
                    && note.revision < snap.expected_after_revision
                    && note.evidence.as_deref() == Some(expected_evidence.as_str())
                {
                    to_restore.push((id.clone(), note.revision, before));
                } else if !(note.revision == snap.expected_after_revision + 1
                    // Restauração interrompida feita sobre uma revisão intermediária da gravação incerta.
                    || (is_unsettled
                        && note.revision > snap.before_revision + 1
                        && note.revision <= snap.expected_after_revision))
                    || note.title != before.title
                    || note.body != before.body
                    || note.kind != before.kind
                    || note.pinned != before.pinned
                    || note.validity != before.validity
                    || note.evidence != before.evidence
                {
                    return Err(Error::Conflict);
                }
            } else {
                let note = match store.get(id) {
                    Ok(note) => note,
                    Err(Error::NotFound) => {
                        if store.is_deleted(id)? || is_unsettled {
                            continue;
                        }
                        return Err(Error::NotFound);
                    }
                    Err(error) => return Err(error),
                };
                if note.revision != expected_rev
                    || note.evidence.as_deref() != Some(expected_evidence.as_str())
                {
                    return Err(Error::Conflict);
                }
                to_delete.push((id.clone(), expected_rev));
            }
        }
        // 2) Reverte restaurações e apaga notas criadas pelo Sonho.
        for (id, expected_revision, before) in to_restore {
            store.save(Draft {
                id: Some(id),
                expected_revision,
                title: before.title,
                body: before.body,
                kind: before.kind,
                pinned: before.pinned,
                validity: before.validity,
                evidence: before.evidence,
            })?;
        }
        for (id, revision) in to_delete {
            store.delete(&id, revision)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;
