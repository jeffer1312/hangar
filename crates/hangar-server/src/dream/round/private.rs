//! Consolidação do acervo privado da máquina escolhida, sem tocar nas pastas do Claude.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hangar_dream::config::Config;
use hangar_dream::run::{
    Model,
    review::{Analysis, CatalogEntry, ConsolidationAction, Source},
};
use hangar_memory::{
    Error,
    layer::{self, Layer},
    project, replica, semantic, settings,
    store::{Draft, Kind, Note, REVIEW_SOURCES, Store, Validity, category_dir, relative_link, slug_id},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{
    AppState, Auth, Ctx, Limits, NoteCounts, Plan, ProjectState, Recorder, RunRecord, State, Status, budget,
    progress, run,
};

pub(in crate::dream) const PREFIX: &str = "memory:";
const NOTE_PREFIX: &str = "dream-";
const SESSION_DREAM_PREFIX: &str = "sessions/dream-";
const INPUT_BYTES: usize = 192 * 1024;
// Mesmo teto do corpo que o Store aceita (`sanitize`).
const NOTE_BODY_BYTES: usize = 64 * 1024;
const CATALOG_ENTRIES: usize = 64;
const CATALOG_BYTES: usize = 16 * 1024;
/// Parte da rodada guardada para a faxina do acervo antigo: as pendentes não ocupam tudo.
const SWEEP_SOURCES: usize = 32;
const SWEEP_BYTES: usize = 48 * 1024;
/// Parecidas que entram com cada pendente e com cada nota da faxina.
const NEIGHBORS: usize = 3;
const SWEEP_NEIGHBORS: usize = 2;
/// Mesmo piso de cosseno da consulta automática da memória.
const NEIGHBOR_SCORE: f64 = 0.65;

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
    /// Notas que a faxina já leu nesta revisão: a passada seguinte não paga para relê-las.
    swept: BTreeSet<String>,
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

/// Camada revisada como projeto, pelo ID fixo dela.
pub(in crate::dream) fn layer_of(pid: &str) -> Option<Layer> {
    Layer::from_id(project_id(pid)?)
}

/// ID de camada que uma ação usa como destino de link ou substituição.
fn layer_target(action: &ConsolidationAction) -> Option<&str> {
    let to = match action {
        ConsolidationAction::Supersede { new_id, .. } => new_id,
        ConsolidationAction::Link { to_id, .. } => to_id,
        _ => return None,
    };
    (layer::split(to).0 != Layer::Project).then_some(to.as_str())
}

/// As camadas são revisadas antes dos projetos: a nota que um projeto eleva nesta rodada só passa
/// pela revisão da camada na próxima, e o Desfazer da elevação encontra a cópia como foi gravada.
fn layers_first(list: &mut [(String, String)]) {
    list.sort_by_key(|(id, _)| layer_of(id).is_none());
}

/// Os projetos do acervo e a pasta que o registro lembra de cada um.
pub(in crate::dream) type Listed = BTreeMap<String, Option<String>>;

/// Sem escolha gravada, a camada segue o padrão dela e o projeto, a escolha dos projetos novos, que só
/// vale dentro das pastas escolhidas.
pub(in crate::dream) fn unsaved(config: &Config, pid: &str, listed: &Listed) -> ProjectState {
    if layer_of(pid).is_some() {
        ProjectState::default()
    } else {
        config.new_project(listed.get(pid).and_then(Option::as_deref))
    }
}

/// A entrada gravada de `pid`, criada com a escolha de partida quando ainda não existe.
fn entry_for<'a>(state: &'a mut State, pid: &str, start: &ProjectState) -> &'a mut ProjectState {
    state
        .projects
        .entry(pid.into())
        .or_insert_with(|| start.clone())
}

/// Projeto com o Sonho ligado: o gravado ou, sem escolha, o dos projetos novos. As camadas
/// acompanham a beta: são revisadas enquanto algum projeto de `listed` (sem os pausados) for, salvo
/// se o dono as desligou. O pausado congelado ligado não conta: ele não sonha.
fn dreaming(state: &State, config: &Config, pid: &str, listed: &Listed) -> bool {
    let on = |id: &str| state.projects.get(id).map_or_else(|| unsaved(config, id, listed).enabled, |p| p.enabled);
    on(pid) && (layer_of(pid).is_none() || listed.keys().filter(|id| layer_of(id).is_none()).any(|id| on(id)))
}

/// Tudo o que o acervo lista, camadas e pausados incluídos: o congelamento dos projetos novos não pode
/// pular quem volta da pausa.
pub(in crate::dream) fn all_listed(dir: &Path, generation: u64) -> Result<Listed, String> {
    listing(dir, generation, true).map(|list| listed_of(&list))
}

fn listed_of(list: &[(String, String, Option<String>)]) -> Listed {
    list.iter().map(|(id, _, path)| (id.clone(), path.clone())).collect()
}

/// Antes de trocar a escolha dos projetos novos ou as pastas, os listados sem escolha ficam com a que
/// valia: só o que aparecer depois segue a nova. As camadas têm regra própria e ficam de fora.
pub(in crate::dream) fn freeze_new(state: &mut State, previous: &Config, listed: &Listed) -> bool {
    let mut frozen = false;
    for id in listed.keys().filter(|id| layer_of(id).is_none()) {
        if !state.projects.contains_key(id) {
            state.projects.insert(id.clone(), unsaved(previous, id, listed));
            frozen = true;
        }
    }
    frozen
}

/// Quanto quem pede a varredura espera por ela: abaixo do prazo dos clientes.
pub(in crate::dream) const FOLDER_SCAN_WAIT: Duration = Duration::from_secs(5);
static FOLDER_SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Descobre em `folders` onde moram os projetos que o registro guardou sem pasta e diz como acabou:
/// `done`, `partial` (algo não foi lido) ou `running` (segue sozinha depois de `deadline`); sem pastas,
/// nada. Falha só atrasa a descoberta até a próxima rodada, por isso não sobe como erro.
pub(in crate::dream) async fn learn_paths(st: &Arc<AppState>, folders: Vec<String>, deadline: Instant) -> Option<&'static str> {
    if folders.is_empty() {
        return None;
    }
    let app = st.clone();
    let scan = tokio::spawn(async move {
        // Uma varredura por vez: a seguinte espera aqui, sem ocupar thread de bloqueio.
        let _turn = FOLDER_SCAN.lock().await;
        let worker = app.clone();
        tokio::task::spawn_blocking(move || scan_paths(&worker, &folders)).await.unwrap_or_else(|_| {
            app.diag.record_line(json!({"evento": "dream.folder_scan_failed", "nivel": "aviso", "codigo": "dream_io"}));
            false
        })
    });
    Some(match tokio::time::timeout_at(deadline, scan).await {
        Ok(Ok(true)) => "done",
        Ok(_) => "partial",
        Err(_) => "running",
    })
}

/// Antes de gravar a escolha de partida de projetos sem escolha (`ids`; sem lista, todos), procura nas
/// pastas que valem agora os que ainda não têm pasta conhecida: sem isso, o de dentro ficaria gravado desligado.
pub(in crate::dream) async fn learn_unsaved(st: &Arc<AppState>, ids: Option<Vec<String>>, deadline: Instant) {
    let app = st.clone();
    let folders = tokio::task::spawn_blocking(move || folders_to_search(&app, ids.as_deref())).await;
    // A gravação que vem a seguir lê tudo de novo e é ela que devolve a falha de leitura.
    if let Ok(Ok(folders)) = folders {
        learn_paths(st, folders, deadline).await;
    }
}

fn folders_to_search(st: &AppState, ids: Option<&[String]>) -> Result<Vec<String>, String> {
    let config = crate::dream::load_config(st)?;
    // Com os projetos novos desligados, a escolha de partida é a mesma dentro e fora.
    if !config.new_projects_enabled || config.project_folders.is_empty() {
        return Ok(Vec::new());
    }
    let generation = settings::read(&st.hangar_dir).map_err(failure)?.generation;
    let listed = all_listed(&st.hangar_dir, generation)?;
    let state = crate::dream::load_state(st)?;
    let lost = |id: &String| {
        layer_of(id).is_none() && !state.projects.contains_key(id) && listed.get(id).is_some_and(Option::is_none)
    };
    let search = match ids {
        Some(ids) => ids.iter().any(lost),
        None => listed.keys().any(lost),
    };
    Ok(if search { config.project_folders } else { Vec::new() })
}

/// `true` quando leu tudo.
fn scan_paths(st: &AppState, folders: &[String]) -> bool {
    let dir = &st.hangar_dir;
    let learn = || {
        let generation = settings::read(dir)?.generation;
        let missing = settings::with_enabled(dir, generation, project::unlocated)?;
        if missing.ids.is_empty() {
            return Ok(project::FolderScan::default());
        }
        let scan = project::scan_folders(&dir.join("memory"), folders, &missing);
        if !scan.paths.is_empty() {
            settings::with_enabled(dir, generation, |root| project::fill_paths(root, &scan.paths))?;
        }
        Ok::<_, Error>(scan)
    };
    match learn() {
        Ok(scan) => {
            for (path, cause) in &scan.failed {
                tracing::warn!(code = "dream_folder_unreadable", path = %path.display(), %cause, "Pasta ou repositório pulado ao procurar projetos");
            }
            let complete = scan.failed.is_empty() && !scan.truncated;
            if !complete {
                st.diag.record_line(json!({"evento": "dream.folder_scan_partial", "nivel": "aviso", "codigo": "dream_folder_unreadable", "pastas": scan.failed.len(), "truncated": scan.truncated}));
            }
            complete
        }
        Err(error) => {
            st.diag.record_line(json!({"evento": "dream.folder_scan_failed", "nivel": "aviso", "codigo": failure(error)}));
            false
        }
    }
}

fn name(dir: &Path, id: &str) -> String {
    if let Some(key) = project_id(id) {
        return project::label(&dir.join("memory"), key);
    }
    "Projeto".to_owned()
}

/// `(id, nome, pasta do projeto)`; a pasta é a que o registro lembra, quando lembra.
fn projects(
    dir: &Path,
    generation: u64,
) -> Result<Vec<(String, String, Option<String>)>, String> {
    listing(dir, generation, false)
}

fn listing(
    dir: &Path,
    generation: u64,
    with_paused: bool,
) -> Result<Vec<(String, String, Option<String>)>, String> {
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
            if project_id(&pid).is_some_and(|key| with_paused || !settings::paused(root, key)) {
                projects.push((pid, info.label, info.path));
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
    with_root_store(dir, generation, pid, allow_paused, |_, store| action(store))
}

/// Como [with_store], com a raiz da memória para abrir as camadas sob a mesma trava.
fn with_root_store<T>(
    dir: &Path,
    generation: u64,
    pid: &str,
    allow_paused: bool,
    action: impl FnOnce(&Path, &Store) -> Result<T, Error>,
) -> Result<T, String> {
    settings::with_enabled(dir, generation, |root| {
        let store = open_checked(root, pid, allow_paused)?;
        action(root, &store)
    })
    .map_err(failure)
}

/// O store de `pid` (projeto ou camada), já sob a trava da memória.
fn open_checked(root: &Path, pid: &str, allow_paused: bool) -> Result<Store, Error> {
    let private = settings::private_root(root)?;
    let key = project_id(pid).ok_or(Error::UnknownProject)?;
    if !allow_paused && settings::paused(root, key) {
        return Err(Error::Disabled);
    }
    let path = project::project_dir(root, key, None)?;
    if private.is_symlink() || path.is_symlink() || !path.is_dir() {
        return Err(Error::UnknownProject);
    }
    project::open_store(root, key, None)
}

pub(in crate::dream) fn status(
    dir: &Path,
    generation: u64,
    state: &State,
    config: &Config,
    machine: &str,
) -> Result<Vec<Value>, String> {
    let mut result = Vec::new();
    let list = projects(dir, generation)?;
    let listed = listed_of(&list);
    for (id, label, path) in list {
        let enabled = dreaming(state, config, &id, &listed);
        let info = state
            .projects
            .get(&id)
            .cloned()
            .unwrap_or_else(|| unsaved(config, &id, &listed));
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
            "path": path,
            "folder": config.folder_of(path.as_deref()),
            "outside": layer_of(&id).is_none() && !config.in_scope(path.as_deref()),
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
    let mut swept = BTreeSet::new();
    for note in &notes {
        let revision = usize::try_from(note.revision).map_err(|_| Error::Unavailable)?;
        let key = cursor(pid, &note.id);
        if state.cursors.get(&key) != Some(&revision)
            && (reviewed.is_empty() || !reviewed.contains(&replica::version_hash(note)?))
        {
            pending.insert(note.id.clone());
        }
        if state.swept.get(&key) == Some(&revision) {
            swept.insert(note.id.clone());
        }
    }
    Ok(Inputs { notes, pending, swept })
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

/// Notas da rodada: as pendentes, as parecidas com cada uma e a faxina, e até onde a faxina chegou.
#[derive(Default)]
struct Selection {
    sources: BTreeMap<String, Source>,
    pending: BTreeSet<String>,
    sweep: Option<String>,
}

fn weight(source: &Source) -> usize {
    source.title.len() + source.body.len() + source.evidence.as_deref().map_or(0, str::len)
}

/// A nota entra inteira: o cursor de uma pendente só avança sobre o que o modelo leu. A que não
/// cabe na rodada fica para a próxima. A faxina não lê resumos de sessão, então nada entra cortado.
fn source_of(note: &Note) -> Source {
    Source {
        revision: note.revision,
        pinned: note.pinned,
        kind: kind_label(note.kind).to_owned(),
        title: note.title.clone(),
        body: note.body.clone(),
        evidence: note.evidence.clone(),
        updated_at: note.updated_at.to_rfc3339(),
        links: note.links.clone(),
        backlinks: note.backlinks.clone(),
        truncated: false,
    }
}

/// O corpo lido ainda é o da nota: inteiro ou, cortado, o começo dela.
fn same_body(note: &Note, read: &Source) -> bool {
    if read.truncated {
        note.body.starts_with(&read.body)
    } else {
        note.body == read.body
    }
}

/// Notas parecidas pelo título, para a duplicata antiga entrar na mesma rodada que a nova.
fn similar(store: &Store, note: &Note, limit: usize) -> Result<Vec<String>, Error> {
    if note.kind == Kind::Summary {
        return Ok(Vec::new());
    }
    Ok(store
        .search(&note.title, limit + 1)?
        .into_iter()
        .map(|hit| hit.id)
        .filter(|id| *id != note.id)
        .take(limit)
        .collect())
}

struct Picker<'a> {
    notes: &'a BTreeMap<String, Note>,
    sources: BTreeMap<String, Source>,
    bytes: usize,
}

impl Picker<'_> {
    /// Põe o grupo dentro dos tetos. A primeira nota é a âncora: sem ela, o grupo não entra; as
    /// parecidas que não cabem ficam de fora.
    fn group(&mut self, ids: &[String], count: usize, bytes: usize) -> bool {
        for (n, id) in ids.iter().enumerate() {
            if self.sources.contains_key(id) {
                continue;
            }
            let Some(note) = self.notes.get(id) else {
                if n == 0 {
                    return false;
                }
                continue;
            };
            if n > 0 && note.kind == Kind::Summary {
                continue;
            }
            let source = source_of(note);
            let size = weight(&source);
            if self.sources.len() >= count || self.bytes + size > bytes {
                if n == 0 {
                    return false;
                }
                continue;
            }
            self.bytes += size;
            self.sources.insert(id.clone(), source);
        }
        true
    }
}

/// Pendentes mais novas primeiro, cada uma com as parecidas (busca de texto e, com o índice por
/// significado completo, os vetores já gravados). O que sobra varre o acervo a partir de `sweep`,
/// em grupos de parecidas, para rodadas seguidas cobrirem as notas antigas.
fn select(store: &Store, inputs: Inputs, sweep: Option<&str>) -> Result<Selection, Error> {
    let Inputs { notes, mut pending, swept } = inputs;
    // Sem pendentes, só uma faxina já começada continua: o acervo parado não paga rodada toda noite.
    if pending.is_empty() && sweep.is_none() {
        return Ok(Selection::default());
    }
    let notes: BTreeMap<String, Note> = notes.into_iter().map(|n| (n.id.clone(), n)).collect();
    let mut order: Vec<&Note> = notes.values().filter(|n| pending.contains(&n.id)).collect();
    order.sort_by(|a, b| {
        (a.kind != Kind::Inbox)
            .cmp(&(b.kind != Kind::Inbox))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    order.truncate(REVIEW_SOURCES);
    let anchors: Vec<String> = order
        .iter()
        .filter(|n| n.kind != Kind::Summary)
        .map(|n| n.id.clone())
        .collect();
    // Sem índice completo e compatível, as parecidas vêm só da busca de texto.
    let vectors = semantic::neighbors(store, &anchors, NEIGHBORS, NEIGHBOR_SCORE).unwrap_or_default();
    let mut picker = Picker {
        notes: &notes,
        sources: BTreeMap::new(),
        bytes: 0,
    };
    for note in order {
        let mut group = vec![note.id.clone()];
        group.extend(similar(store, note, NEIGHBORS)?);
        group.extend(vectors.get(&note.id).into_iter().flatten().cloned());
        picker.group(&group, REVIEW_SOURCES - SWEEP_SOURCES, INPUT_BYTES - SWEEP_BYTES);
    }

    let start = sweep.unwrap_or_default();
    let mut reached: Option<String> = None;
    let mut finished = true;
    for note in notes
        .values()
        .filter(|n| n.kind != Kind::Summary && n.id.as_str() > start && !swept.contains(&n.id))
    {
        if picker.sources.len() >= REVIEW_SOURCES {
            finished = false;
            break;
        }
        if !picker.sources.contains_key(&note.id) {
            let mut group = vec![note.id.clone()];
            group.extend(similar(store, note, SWEEP_NEIGHBORS)?);
            // Nota maior que a parte da faxina passa adiante: esperar por ela pararia a varredura.
            if !picker.group(&group, REVIEW_SOURCES, INPUT_BYTES) && weight(&source_of(note)) <= SWEEP_BYTES {
                finished = false;
                break;
            }
        }
        reached = Some(note.id.clone());
    }
    let sweep = if finished {
        None
    } else {
        reached.or_else(|| sweep.map(str::to_owned))
    };
    // Uma fonte usada só como contexto não ganha cursor que sobreviva ao desfazer remoto.
    let sources = picker.sources;
    pending.retain(|id| sources.contains_key(id));
    Ok(Selection {
        sources,
        pending,
        sweep,
    })
}

pub(super) async fn execute(
    ctx: &Ctx<'_>,
    state: &mut State,
    opts: &super::Options,
    generation: u64,
) -> Result<(), String> {
    let st = ctx.st;
    // Projeto novo de pasta ainda desconhecida fica desligado até ser achado; o que já tem escolha não depende disso.
    if opts.project.as_ref().is_none_or(|id| !state.projects.contains_key(id)) {
        learn_paths(st, ctx.config.project_folders.clone(), Instant::now() + FOLDER_SCAN_WAIT).await;
    }
    let all = projects(&st.hangar_dir, generation)?;
    let listed = listed_of(&all);
    let mut list: Vec<(String, String)> = all
        .into_iter()
        .filter(|(id, ..)| {
            opts.project.as_ref().is_none_or(|p| p == id)
                && dreaming(state, ctx.config, id, &listed)
        })
        .map(|(id, label, _)| (id, label))
        .collect();
    layers_first(&mut list);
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
        let (accounts, fallback) = super::night(st, &initial).await;
        let active = Ctx {
            accounts: &accounts,
            fallback: &fallback,
            ..*ctx
        };
        match review(&active, state, &id, &listed, generation, idx, &model).await {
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
                entry_for(state, &id, &unsaved(ctx.config, &id, &listed)).last_error = Some(code.clone());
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
    listed: &Listed,
    generation: u64,
    idx: usize,
    model: &dyn Model,
) -> Result<Option<NoteCounts>, String> {
    let dir = &ctx.st.hangar_dir;
    if !dreaming(state, ctx.config, pid, listed) {
        return Ok(None);
    }
    let ps = state
        .projects
        .get(pid)
        .cloned()
        .unwrap_or_else(|| unsaved(ctx.config, pid, listed));
    let (sources, pending, sweep, catalog, known) = with_root_store(dir, generation, pid, false, |root, store| {
        // Absorve arquivos .md soltos em inbox/ antes de montar o lote de consolidação.
        store.ingest_inbox()?;
        let current = inputs(store, state, pid)?;
        // As notas vigentes do projeto: a marca de faxina de nota que saiu do acervo é podada.
        let known: BTreeSet<String> = current.notes.iter().map(|n| cursor(pid, &n.id)).collect();
        let Selection { sources, pending, sweep } = select(store, current, ps.sweep.as_deref())?;
        // Só a revisão de um projeto recebe o catálogo e pode elevar; a de uma camada, não.
        let catalog = match layer_of(pid) {
            None if !sources.is_empty() => Some(catalog(root, &sources)?),
            _ => None,
        };
        Ok((sources, pending, sweep, catalog, known))
    })?;
    if sources.is_empty() {
        // A faxina que chegou ao fim sem nada a ler encerra a passada.
        if ps.sweep.is_some() {
            entry_for(state, pid, &ps).sweep = sweep;
        }
        return Ok(None);
    }

    progress::project(idx, |p| p.calls_total = 1);
    with_store(dir, generation, pid, false, |_| Ok(()))?;
    if progress::stopping() {
        return Err("dream_stopped".into());
    }

    // Tenta primeiro o provedor configurado na Memória; sendo o Claude, com o modelo e o esforço do Sonho. A chave do Sonho (DreamApi) só passa pelo
    // pagador do Sonho, que respeita o modo do projeto, os tetos e a cobrança.
    // A mesma leitura escolhe o provedor e o pagador: uma troca para DreamApi no meio da rodada
    // não chega ao executor inline.
    let inline = settings::read(dir)
        .ok()
        .filter(|s| s.summary != settings::SummaryMode::DreamApi);
    let payload = serde_json::to_string(&json!({"notes": &sources, "layers": &catalog}));
    let unified = match (payload, &inline) {
        (Ok(payload), Some(configured)) => {
            let mut stop = progress::STOP.subscribe();
            tokio::select! {
                unified = crate::memory::summary::run_configured_prompt(ctx.st, configured, ctx.config, run::review::INLINE_PROMPT, &payload) => unified,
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
            let parsed = run::review::parse_reply_with(&sources, catalog.as_ref(), &raw)
                .map_err(|e| e.to_string())?;
            (parsed, 0.0)
        }
        Some(Err(_)) | None => {
            let reading = Reading { sources: &sources, catalog: catalog.as_ref() };
            run_via_dream_payer(ctx, state, pid, idx, &ps, reading, model).await?
        }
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
        .filter(|(id, _)| pending.contains(*id) && !analysis.cut.contains(*id))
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
        swept: Vec::new(),
    };
    progress::project(idx, |p| p.status = Status::Writing);
    let (counts, updated_revisions, partial) = with_root_store(dir, generation, pid, false, |root, store| {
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
                || !same_body(note, read)
                || note.pinned != read.pinned
                || note.evidence != read.evidence
            {
                return Err(Error::Conflict);
            }
        }
        // O destino de camada citado pelo modelo ainda é a versão que o catálogo mostrou.
        for target in analysis.actions.iter().filter_map(layer_target) {
            let Some(read) = catalog.as_ref().and_then(|c| c.get(target)) else {
                return Err(Error::Conflict);
            };
            let (which, local) = layer::split(target);
            match layer::open(root, which)?.get(local) {
                Ok(note) if note.revision == read.revision && note.validity == Validity::Current => {}
                Ok(_) | Err(Error::NotFound) => return Err(Error::Conflict),
                Err(error) => return Err(error),
            }
        }
        // A pendente que só as ações descartadas citavam continua pendente na próxima rodada.
        let versions = pending
            .iter()
            .filter(|id| !analysis.cut.contains(*id))
            .map(|id| replica::version_hash(&live[id]))
            .collect::<Result<Vec<_>, _>>()?;

        let mut counts = NoteCounts::default();
        let mut updated_revisions: BTreeMap<String, u64> = BTreeMap::new();
        let mut change = super::place(ctx.me, pid, None, BTreeMap::new());
        let evidence_tag = format!("Sonho {}", ctx.run_id);
        let mut layers = Layers {
            root,
            me: ctx.me,
            label: name(dir, pid),
            reviewing: layer_of(pid),
            changes: BTreeMap::new(),
            opened: BTreeMap::new(),
        };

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
                &mut layers,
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
                let review = Draft {
                    id: Some(review_id.clone()),
                    title: format!("Revisão do Sonho — {}", name(dir, pid)),
                    body,
                    kind: Kind::Summary,
                    evidence: Some(evidence_tag.clone()),
                    ..Draft::default()
                };
                // Rodada só da faxina não tem pendente a marcar como revista.
                let saved = if versions.is_empty() {
                    store.save(review)
                } else {
                    store.save_review(review, versions)
                };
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
                let places = layers.places(change);
                let written = places.iter().any(|p| p.written);
                record.places = places;
                super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
                return Ok((counts, updated_revisions, Some((failure(error), written))));
            }
            counts.new += 1;

            // Atualiza o registro final com todos os snapshots de desfazer das ações aplicadas.
            record.places = layers.places(change);
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
        } else {
            super::save_record(ctx.paths, &record).map_err(|_| Error::Unavailable)?;
        }
        Ok((counts, updated_revisions, None))
    })?;
    if let Some((code, written)) = partial {
        if written {
            // Sem cursor novo: a próxima rodada relê, e o Desfazer desta continua possível.
            entry_for(state, pid, &ps).last_run_id = Some(ctx.run_id.into());
            ctx.st.embeddings.changed();
            ctx.st.memory_sync.wake.notify_one();
        }
        return Err(code);
    }

    for (id, rev) in &updated_revisions {
        if let Ok(r) = usize::try_from(*rev) {
            cursors.insert(cursor(pid, id), r);
        }
    }
    // Tudo o que a rodada leu ou gravou conta como varrido nessa revisão, menos o que só as ações
    // descartadas pelo teto citavam.
    let read = sources
        .iter()
        .filter(|(id, _)| !analysis.cut.contains(*id))
        .map(|(id, read)| (id, read.revision));
    let mut swept = Vec::new();
    for (id, revision) in read.chain(updated_revisions.iter().map(|(id, rev)| (id, *rev))) {
        if let Ok(revision) = usize::try_from(revision) {
            swept.push((cursor(pid, id), revision));
        }
    }
    // O Desfazer tira estas marcas, e a faxina relê o que a rodada desfeita tinha lido; sem o
    // registro gravado, nenhuma marca entra.
    if record.places.iter().any(|p| p.written) {
        record.swept = swept.iter().map(|(key, _)| key.clone()).collect();
        if super::save_record(ctx.paths, &record).is_err() {
            // O registro gravado antes já cobre as mudanças: o Desfazer segue valendo, a faxina não avança.
            entry_for(state, pid, &ps).last_run_id = Some(ctx.run_id.into());
            ctx.st.embeddings.changed();
            ctx.st.memory_sync.wake.notify_one();
            return Err("dream_io".into());
        }
    }
    state.cursors.extend(cursors);
    let prefix = format!("{pid}/");
    state.swept.retain(|key, _| !key.starts_with(&prefix) || known.contains(key));
    state.swept.extend(swept);
    let entry = entry_for(state, pid, &ps);
    entry.last_dream_at = Some(ctx.now);
    // Nota antiga que só as ações descartadas citavam ficou sem marca: a passada recomeça do início,
    // e as marcas de varrida pulam o que já foi lido.
    entry.sweep = if analysis
        .cut
        .iter()
        .any(|id| sources.contains_key(id) && !pending.contains(id))
    {
        Some(String::new())
    } else {
        sweep
    };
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

/// O que a revisão lê: as notas do lote e, num projeto, o catálogo das camadas.
struct Reading<'a> {
    sources: &'a BTreeMap<String, Source>,
    catalog: Option<&'a BTreeMap<String, CatalogEntry>>,
}

async fn run_via_dream_payer(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    idx: usize,
    ps: &hangar_dream::state::ProjectState,
    reading: Reading<'_>,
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
    let fallback = |refused: &[std::path::PathBuf]| {
        super::next_account(ctx.accounts, refused).or_else(|| super::next_account(ctx.fallback, refused))
    };
    let recorder = Recorder::new(
        progress::calls_dir(&ctx.paths.runs(), ctx.run_id, pid),
        tmp.path(),
        idx,
    )
    .private();
    let payer = run::Payer::new(auth, &fallback)
        .observed(&recorder)
        .organizing(&ctx.config.model, ctx.effort());
    let result = run::review::analyze_full(reading.sources, reading.catalog, tmp.path(), &payer, cap, model).await;
    let spent = payer.spent();
    super::charge(ctx, state, &spent);
    let analysis = result.map_err(|e| e.to_string())?;
    let cost = spent.account_usd + spent.key_usd;
    Ok((analysis, cost))
}

/// Camadas que a revisão de um projeto alcança: cada uma grava num store próprio, com o registro
/// do Desfazer dela.
struct Layers<'a> {
    root: &'a Path,
    me: &'a str,
    /// Nome do projeto revisado, para a origem da nota elevada.
    label: String,
    /// A camada em revisão, quando não é um projeto.
    reviewing: Option<Layer>,
    changes: BTreeMap<Layer, super::PlaceChange>,
    /// Store e títulos das notas vigentes de cada camada, lidos uma vez por rodada.
    opened: BTreeMap<Layer, Opened>,
}

struct Opened {
    store: Store,
    /// Título para o ID local da primeira nota vigente com ele.
    titles: BTreeMap<String, String>,
}

impl Layers<'_> {
    /// A camada aberta e o registro do Desfazer dela.
    fn open(&mut self, which: Layer) -> Result<(&mut Opened, &mut super::PlaceChange), Error> {
        let opened = match self.opened.entry(which) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let store = layer::open(self.root, which)?;
                let mut titles = BTreeMap::new();
                for note in layer::current_notes(&store)? {
                    titles.entry(note.title).or_insert(note.id);
                }
                entry.insert(Opened { store, titles })
            }
        };
        let (me, root) = (self.me, format!("{PREFIX}{}", which.id().unwrap_or_default()));
        let change = self
            .changes
            .entry(which)
            .or_insert_with(|| super::place(me, &root, None, BTreeMap::new()));
        Ok((opened, change))
    }

    /// O registro da rodada: o projeto e cada camada que recebeu gravação.
    fn places(&self, project: super::PlaceChange) -> Vec<super::PlaceChange> {
        let mut places = vec![project];
        for change in self.changes.values().filter(|c| !c.after.is_empty()) {
            places.push(super::PlaceChange {
                written: true,
                ..change.clone()
            });
        }
        places
    }
}

/// Catálogo das camadas para a revisão de um projeto: as notas que mais dividem palavras com os
/// títulos do lote vêm primeiro, dentro do teto de entradas e de bytes.
fn catalog(root: &Path, sources: &BTreeMap<String, Source>) -> Result<BTreeMap<String, CatalogEntry>, Error> {
    let words: BTreeSet<String> = sources.values().flat_map(|s| terms(&s.title)).collect();
    let mut found = Vec::new();
    for (which, store) in layer::existing(root)? {
        for note in store.current_notes()? {
            if !matches!(note.kind, Kind::Decision | Kind::Solution | Kind::Note) {
                continue;
            }
            let description = hangar_memory::brief::summary(&note.body, 160);
            let shared = terms(&note.title)
                .chain(terms(&description))
                .filter(|word| words.contains(word))
                .count();
            let entry = CatalogEntry {
                kind: kind_label(note.kind).to_owned(),
                title: note.title,
                description,
                revision: note.revision,
            };
            found.push((shared, layer::qualify(which, &note.id), entry));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut out = BTreeMap::new();
    let mut bytes = 0;
    for (_, id, entry) in found {
        if out.len() == CATALOG_ENTRIES {
            break;
        }
        let size = id.len() + entry.kind.len() + entry.title.len() + entry.description.len();
        if bytes + size > CATALOG_BYTES {
            continue;
        }
        bytes += size;
        out.insert(id, entry);
    }
    Ok(out)
}

fn terms(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() > 3)
        .map(str::to_lowercase)
}

/// Destino de link ou substituição: nota lida do projeto ou nota vigente de uma camada, com o
/// título e o caminho relativo a partir de `from`.
fn target_of(
    layers: &mut Layers<'_>,
    live: &BTreeMap<String, Note>,
    from: &str,
    to: &str,
) -> Result<Option<(String, String, String)>, Error> {
    match layer::split(to) {
        (Layer::Project, _) => Ok(live
            .get(to)
            .map(|note| (note.id.clone(), note.title.clone(), relative_link(from, &note.id)))),
        (which, local) => {
            let note = match layers.open(which)?.0.store.get(local) {
                Ok(note) if note.validity == Validity::Current => note,
                Ok(_) | Err(Error::NotFound) => return Ok(None),
                Err(error) => return Err(error),
            };
            let href = layer::link(Layer::Project, from, which, local).ok_or(Error::Invalid)?;
            Ok(Some((to.to_owned(), note.title, href)))
        }
    }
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
    layers: &mut Layers<'_>,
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
                // No Conhecimento a nota promovida fica no tema da origem: fora de um tema, ela não
                // teria lugar na camada.
                let knowledge = layers.reviewing == Some(Layer::Knowledge);
                let reuse = if knowledge { None } else { reusable_target(store, sources, kind, target_slug)? };
                let target_id = match &reuse {
                    Some(note) => note.id.clone(),
                    None if knowledge => {
                        let topic = src.id.split_once('/').map(|(t, _)| t).filter(|t| layer::valid_topic(t));
                        store.allocate_id_in(topic.unwrap_or("geral"), target_slug)?
                    }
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
                let Some((newer, title, href)) = target_of(layers, live, &old.id, new_id)? else {
                    continue;
                };
                if old.pinned || old.validity != Validity::Current {
                    continue;
                }
                let next_body = format!(
                    "{}\n\nSuperada por [{}]({href}): {reason}",
                    old.body,
                    link_label(&title, &newer)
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
                let Some((to, title, href)) = target_of(layers, live, &from.id, to_id)? else {
                    continue;
                };
                if from.pinned || from.validity != Validity::Current || from.links.contains(&to) {
                    continue;
                }
                if from.body.contains(&href) {
                    continue;
                }
                let line = format!("Relacionado: [{}]({href})", link_label(&title, &to));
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
            ConsolidationAction::Elevate { id, layer: name, topic } => {
                let Some(src) = live.get(id).cloned() else {
                    continue;
                };
                if src.pinned || src.validity != Validity::Current {
                    continue;
                }
                let (which, folder) = match (Layer::parse(name), topic.as_deref()) {
                    (Some(Layer::Personal), _) => (Layer::Personal, category_dir(src.kind)),
                    (Some(Layer::Knowledge), Some(topic)) if layer::valid_topic(topic) => (Layer::Knowledge, topic),
                    // Conhecimento sem tema não tem onde ficar: a nota segue no projeto.
                    _ => continue,
                };
                // A origem fica no `evidence`, depois da marca da rodada que o Desfazer confere.
                let origin = format!("{evidence_tag} (de {}: {id})", layers.label);
                let (target, target_change) = layers.open(which)?;
                // A camada já tem a nota: o projeto liga a ela em vez de criar outra cópia.
                let (local, line, retire) = match target.titles.get(&src.title) {
                    Some(present) => {
                        let href = layer::link(Layer::Project, &src.id, which, present).ok_or(Error::Invalid)?;
                        let qualified = layer::qualify(which, present);
                        if src.links.contains(&qualified) || src.body.contains(&href) {
                            continue;
                        }
                        let line = format!("Relacionado: [{}]({href})", link_label(&src.title, &qualified));
                        (present.clone(), line, false)
                    }
                    None => {
                        let local = target.store.allocate_id_in(folder, &src.title)?;
                        let href = layer::link(Layer::Project, &src.id, which, &local).ok_or(Error::Invalid)?;
                        let line = format!(
                            "Elevada para [{}]({href}), na camada {}, pelo Sonho.",
                            link_label(&src.title, &local),
                            which.label()
                        );
                        (local, line, true)
                    }
                };
                let next_body = format!("{}\n\n{line}", src.body);
                if !fits(&next_body) {
                    refused.push(id.clone());
                    continue;
                }
                if retire {
                    save_recorded(
                        &target.store,
                        target_change,
                        None,
                        Draft {
                            id: Some(local.clone()),
                            title: src.title.clone(),
                            body: src.body.clone(),
                            kind: src.kind,
                            evidence: Some(origin.clone()),
                            ..Draft::default()
                        },
                        &origin,
                    )?;
                    target.titles.insert(src.title.clone(), local);
                    counts.new += 1;
                }
                let saved = save_recorded(
                    store,
                    change,
                    Some(&src),
                    Draft {
                        id: Some(src.id.clone()),
                        expected_revision: src.revision,
                        title: src.title.clone(),
                        body: next_body,
                        kind: src.kind,
                        pinned: src.pinned,
                        validity: if retire { Validity::Superseded } else { src.validity },
                        evidence: Some(evidence_tag.to_owned()),
                    },
                    evidence_tag,
                )?;
                updated_revisions.insert(saved.id.clone(), saved.revision);
                live.insert(saved.id.clone(), saved);
                counts.changed += 1;
            }
            ConsolidationAction::Retire { id, reason } => {
                let Some(old) = live.get(id).cloned() else {
                    continue;
                };
                // Superada sai da busca e da abertura, e o Desfazer da rodada a devolve.
                if old.pinned || old.kind == Kind::Summary || old.validity != Validity::Current {
                    continue;
                }
                let next_body = format!("{}\n\nAposentada pelo Sonho: {reason}", old.body);
                if !fits(&next_body) {
                    refused.push(id.clone());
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
    let run_id = record.run_id.clone();
    for place in &mut record.places {
        // Cada lugar é um store: o projeto ou uma camada que a rodada gravou.
        let root = place.root.clone();
        with_store(dir, generation, &root, true, |store| {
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
                                && note.evidence == Some(format!("Sonho {}", run_id))
                        })
                        .ok_or(Error::Conflict)?;
                    after.insert(id.clone(), original.body);
                    continue;
                }
                let (revision, unsettled) =
                    recorded_revision(text).map_or((None, false), |(r, u)| (Some(r), u));
                for note in history {
                    // Revisão incerta pode ter sido ocupada por outra edição: só vale a da rodada.
                    let ours = !unsettled || by_run(note.evidence.as_deref(), &format!("Sonho {run_id}"));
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
            Ok(())
        })?;
    }
    Ok(())
}

/// Devolve, por lugar (projeto ou camada), as notas criadas pela rodada que o Desfazer apagou.
pub(in crate::dream) fn undo(
    dir: &Path,
    generation: u64,
    record: &RunRecord,
    state: &State,
) -> Result<Vec<(String, Vec<String>)>, String> {
    if state
        .projects
        .get(&record.project)
        .and_then(|ps| ps.last_run_id.as_deref())
        != Some(record.run_id.as_str())
    {
        return Err("dream_memory_changed".into());
    }
    // O projeto e cada camada em que a rodada gravou; a rodada que falhou depois de elevar pode ter
    // gravado só na camada.
    let places: Vec<&super::PlaceChange> = record.places.iter().filter(|p| !p.after.is_empty()).collect();
    let ours = |root: &str| root == record.project || Layer::EXTRA.iter().any(|l| *root == format!("{PREFIX}{}", l.id().unwrap_or_default()));
    if places.is_empty() || !places.iter().all(|p| ours(&p.root)) {
        return Err("dream_run_not_found".into());
    }
    let expected_evidence = format!("Sonho {}", record.run_id);
    // Uma trava só, da conferência à última gravação: edição de fora entra antes ou depois.
    settings::with_enabled(dir, generation, |root| {
        // 1) Confere todos os stores antes de gravar em qualquer um.
        let mut plans = Vec::new();
        for change in places {
            let store = open_checked(root, &change.root, true)?;
            let plan = undo_plan(&store, change, &expected_evidence)?;
            plans.push((change.root.as_str(), store, plan));
        }
        // 2) Reverte restaurações e apaga notas criadas pelo Sonho.
        let mut removed = Vec::new();
        for (place, store, (to_restore, to_delete)) in plans {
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
            let mut ids = Vec::new();
            for (id, revision) in to_delete {
                store.delete(&id, revision)?;
                ids.push(id);
            }
            if !ids.is_empty() {
                removed.push((project_id(place).unwrap_or_default().to_owned(), ids));
            }
        }
        Ok(removed)
    })
    .map_err(failure)
}

/// Gravada pela rodada: a marca dela, sozinha ou seguida da origem de uma nota elevada.
fn by_run(evidence: Option<&str>, expected: &str) -> bool {
    evidence.is_some_and(|text| {
        text == expected || text.strip_prefix(expected).is_some_and(|rest| rest.starts_with(" ("))
    })
}

type UndoPlan = (Vec<(String, u64, Note)>, Vec<(String, u64)>);

/// O que desfazer num store, validando que nenhuma nota tocada pelo Sonho foi alterada depois.
/// O que um Desfazer interrompido já devolveu é reconhecido e pulado na nova tentativa.
fn undo_plan(store: &Store, change: &super::PlaceChange, expected_evidence: &str) -> Result<UndoPlan, Error> {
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
                && note.evidence.as_deref() == Some(expected_evidence)
            {
                to_restore.push((id.clone(), snap.expected_after_revision, before));
            } else if is_unsettled && note.revision == snap.before_revision {
                continue;
            } else if is_unsettled
                && note.revision > snap.before_revision
                && note.revision < snap.expected_after_revision
                && note.evidence.as_deref() == Some(expected_evidence)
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
            if note.revision != expected_rev || !by_run(note.evidence.as_deref(), expected_evidence) {
                return Err(Error::Conflict);
            }
            to_delete.push((id.clone(), expected_rev));
        }
    }
    Ok((to_restore, to_delete))
}

#[cfg(test)]
mod tests;
