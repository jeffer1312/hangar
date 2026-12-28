//! Consolidação do acervo privado da máquina escolhida, sem tocar nas pastas do Claude.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hangar_dream::config::Config;
use hangar_dream::run::{
    DreamError, Model,
    review::{Analysis, CRITERIA_VERSION, CatalogEntry, ConsolidationAction, REREAD_VERSION, Source},
};
use hangar_memory::{
    Error,
    layer::{self, Layer},
    project, replica, semantic, settings, summary::in_use,
    store::{Draft, Kind, Moved, Note, REVIEW_SOURCES, Store, Validity, category_dir, relative_link, slug_id},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::memory::summary::CallError;

use super::{
    MemoryState, Auth, Ctx, Drops, Limits, NoteCounts, Plan, ProjectState, Recorder, RunRecord, State, Status, budget,
    progress, run,
};

mod counts;
pub(in crate::dream) use counts::{COUNTS, Counts, STATUS_WAIT};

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
/// As revisões do Sonho são relatório da noite; passado este prazo, saem do acervo.
const REVIEWS_KEPT_DAYS: i64 = 7;
/// Rodadas em que só itens recusados citam a nota até ela contar como lida.
const DROP_ROUNDS: u32 = 3;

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

fn listed_of(list: &[ListedProject]) -> Listed {
    list.iter().map(|p| (p.id.clone(), p.path.clone())).collect()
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
pub(in crate::dream) async fn learn_paths(st: &Arc<MemoryState>, folders: Vec<String>, deadline: Instant) -> Option<&'static str> {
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
pub(in crate::dream) async fn learn_unsaved(st: &Arc<MemoryState>, ids: Option<Vec<String>>, deadline: Instant) {
    let app = st.clone();
    let folders = tokio::task::spawn_blocking(move || folders_to_search(&app, ids.as_deref())).await;
    match folders {
        Ok(Ok(folders)) => {
            learn_paths(st, folders, deadline).await;
        }
        // A gravação que vem a seguir lê tudo de novo; se a falha passar até lá, só este aviso conta dela.
        Ok(Err(error)) => tracing::warn!(code = "dream_folder_scan_failed", %error, "Projetos sem pasta não foram procurados antes de gravar a escolha"),
        Err(error) => tracing::warn!(code = "dream_folder_scan_failed", %error, "Projetos sem pasta não foram procurados antes de gravar a escolha"),
    }
}

fn folders_to_search(st: &MemoryState, ids: Option<&[String]>) -> Result<Vec<String>, String> {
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
fn scan_paths(st: &MemoryState, folders: &[String]) -> bool {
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
            tracing::warn!(code = "dream_folder_scan_failed", %error, "A procura dos projetos nas pastas não terminou");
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

struct ListedProject {
    id: String,
    name: String,
    /// A pasta do projeto, quando o registro a lembra.
    path: Option<String>,
    /// Onde ficam as notas dele.
    notes: PathBuf,
}

fn projects(dir: &Path, generation: u64) -> Result<Vec<ListedProject>, String> {
    listing(dir, generation, false)
}

fn listing(
    dir: &Path,
    generation: u64,
    with_paused: bool,
) -> Result<Vec<ListedProject>, String> {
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
                projects.push(ListedProject { id: pid, name: info.label, path: info.path, notes: info.dir });
            }
        }
        projects.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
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

/// Os projetos e o que cada um tem a rever. Sob a trava da memória só a lista: ler as notas seguraria a
/// memória dos agentes. A contagem que não chega em `wait` sai `null` e vem numa leitura seguinte.
pub(in crate::dream) fn status(
    counts: &Arc<Counts>,
    wait: Duration,
    dir: &Path,
    generation: u64,
    state: &State,
    config: &Config,
    machine: &str,
) -> Result<Vec<Value>, String> {
    let until = std::time::Instant::now() + wait;
    let list = projects(dir, generation)?;
    let listed = listed_of(&list);
    let jobs = list
        .iter()
        .filter(|p| dreaming(state, config, &p.id, &listed))
        .map(|p| {
            let key = project_id(&p.id).unwrap_or_default();
            counts::Job::new(Store::with_project(&p.notes, key, None), &p.id, state)
        })
        .collect();
    let mut counted = counts.of(jobs, until);
    let mut result = Vec::new();
    for ListedProject { id, name, path, .. } in list {
        let enabled = dreaming(state, config, &id, &listed);
        let info = state
            .projects
            .get(&id)
            .cloned()
            .unwrap_or_else(|| unsaved(config, &id, &listed));
        let (pending, count_error) = match counted.remove(&id).flatten() {
            Some(Ok(pending)) => (Some(pending), None),
            Some(Err(code)) => (None, Some(code)),
            None => (None, None),
        };
        result.push(json!({
            "id": id,
            "name": name,
            "path": path,
            "folder": config.folder_of(path.as_deref()),
            "outside": layer_of(&id).is_none() && !config.in_scope(path.as_deref()),
            "machines": [machine],
            "enabled": enabled,
            "mode": info.mode,
            "new_sessions": pending,
            "count_error": count_error,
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
        if is_dream_review(note) {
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

/// O relatório que o Sonho deixa de cada rodada.
fn is_dream_review(note: &Note) -> bool {
    is_dream_note(&note.id) && note.kind == Kind::Summary && note.evidence.as_deref().is_some_and(|text| text.starts_with("Sonho "))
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
/// cabe na rodada fica para a próxima.
fn source_of(note: &Note) -> Source {
    Source {
        in_use: in_use(note),
        revision: note.revision,
        pinned: note.pinned,
        kind: kind_label(note.kind).to_owned(),
        title: note.title.clone(),
        body: note.body.clone(),
        evidence: note.evidence.clone(),
        updated_at: note.updated_at.to_rfc3339(),
        links: note.links.clone(),
        backlinks: note.backlinks.clone(),
    }
}

/// A nota segue como o modelo a leu.
fn same_reading(note: &Note, read: &Source) -> bool {
    note.revision == read.revision
        && note.title == read.title
        && note.body == read.body
        && note.pinned == read.pinned
        && note.evidence == read.evidence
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
        .filter(|n| !in_use(n) && n.id.as_str() > start && !swept.contains(&n.id))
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
        .filter(|p| {
            opts.project.as_ref().is_none_or(|id| *id == p.id)
                && dreaming(state, ctx.config, &p.id, &listed)
        })
        .map(|p| (p.id, p.name))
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
        match night(ctx, &initial, state, &id, &listed, generation, idx, &model).await {
            Ok(done) => progress::project(idx, |p| p.status = if done { Status::Done } else { Status::Skipped }),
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

/// Código que os apps traduzem (`dream_memory_ai_*`).
fn memory_ai_failure(error: CallError) -> &'static str {
    match error {
        CallError::Provider => "provider",
        CallError::Cut => "cut",
        CallError::Refused => "refused",
    }
}

/// O erro do pagador do Sonho com o motivo da primeira falha: só o segundo esconderia a causa.
fn after_memory_ai(error: String, why: Option<&str>) -> String {
    match why {
        Some(why) if error != "dream_stopped" => {
            let code = crate::dream::code_of(&error);
            let sep = if code.contains(':') { ";" } else { ":" };
            format!("{code}{sep} {} {why}", crate::dream::MEMORY_AI_MARK)
        }
        _ => error,
    }
}

/// Soma a rodada às notas que só itens recusados citaram e zera a conta das lidas; devolve o que muda em
/// `State.dropped` e as notas de que a revisão desiste, que saem de `cut` e contam como lidas. Desistir
/// de alguma aceita a resposta recusada inteira: senão as notas do lote seriam pagas de novo com ela.
fn count_drops(
    state: &State,
    pid: &str,
    sources: &BTreeMap<String, Source>,
    changed: &BTreeSet<String>,
    analysis: &mut Analysis,
) -> (BTreeMap<String, Option<Drops>>, Vec<String>) {
    let mut next = BTreeMap::new();
    let mut given_up = Vec::new();
    let misjudged = analysis.misjudged();
    // Resposta recusada que não cita nota lida conta para o lote todo: ele seria pago de novo sem fim.
    let whole = analysis.refused.is_some() && !sources.keys().any(|id| misjudged.contains(id));
    for (id, read) in sources.iter().filter(|(id, _)| !changed.contains(*id)) {
        if !whole && !(analysis.cut.contains(id) && misjudged.contains(id)) {
            continue;
        }
        let key = cursor(pid, id);
        let before = state.dropped.get(&key).filter(|d| d.revision == read.revision);
        let rounds = before.map_or(0, |d| d.rounds) + 1;
        if rounds < DROP_ROUNDS {
            // No lote inteiro, a nota que ainda não chegou ao teto segue pendente quando outra chega.
            analysis.cut.insert(id.clone());
            next.insert(key, Some(Drops { revision: read.revision, rounds }));
        } else {
            analysis.cut.remove(id);
            given_up.push(id.clone());
        }
    }
    if !given_up.is_empty() {
        analysis.refused = None;
    }
    if analysis.refused.is_none() {
        for id in sources.keys().filter(|id| !changed.contains(*id) && !analysis.cut.contains(*id)) {
            let key = cursor(pid, id);
            if state.dropped.contains_key(&key) {
                next.insert(key, None);
            }
        }
    }
    (next, given_up)
}

fn keep_drops(state: &mut State, drops: BTreeMap<String, Option<Drops>>) {
    for (key, count) in drops {
        match count {
            Some(count) => state.dropped.insert(key, count),
            None => state.dropped.remove(&key),
        };
    }
}

/// Marcas e recusas feitas com critérios antigos não valem: a faxina recomeça e relê o acervo no teto de
/// cada rodada. A versão é gravada junto, então cada mudança de critério reabre uma vez só.
fn reopen_sweep(state: &mut State, config: &Config, pid: &str, listed: &Listed) {
    let entry = entry_for(state, pid, &unsaved(config, pid, listed));
    if entry.criteria_version >= CRITERIA_VERSION {
        return;
    }
    // O resumo de sessão ganhava a marca sem poder sair: ele é relido de qualquer jeito.
    let reread = if entry.criteria_version >= REREAD_VERSION { "sessions/" } else { "" };
    entry.criteria_version = CRITERIA_VERSION;
    entry.sweep = Some(String::new());
    let prefix = cursor(pid, reread);
    state.swept.retain(|key, _| !key.starts_with(&prefix));
    state.dropped.retain(|key, _| !key.starts_with(&prefix));
}

/// O que uma rodada deixou para a decisão de abrir outra na mesma noite.
struct Round {
    counts: NoteCounts,
    cost: f64,
    /// Deu por lida alguma nota que não estava: sem isso, outra rodada releria e pagaria o mesmo.
    advanced: bool,
    /// O provedor da assinatura que respondeu no lugar do pagador do Sonho.
    subscription: Option<String>,
}

/// As rodadas da noite num projeto: seguem enquanto houver nota sem ler, até o limite de rodadas ou o teto
/// de gasto do projeto. Todas entram num registro só, para o Desfazer devolver a noite inteira.
#[allow(clippy::too_many_arguments, reason = "o contexto da rodada mais as contas do começo da noite")]
async fn night(
    ctx: &Ctx<'_>,
    start: &[(PathBuf, f64)],
    state: &mut State,
    pid: &str,
    listed: &Listed,
    generation: u64,
    idx: usize,
    model: &dyn Model,
) -> Result<bool, String> {
    if !dreaming(state, ctx.config, pid, listed) {
        return Ok(false);
    }
    drop_old_reviews(ctx, generation, pid)?;
    let held = held_by_projects(ctx, generation, pid);
    let mut record = night_record(ctx, state, pid);
    let mut total = NoteCounts::default();
    let mut rounds = 0_u32;
    while ctx.config.rounds_per_night.is_none_or(|limit| rounds < limit) && !progress::stopping() {
        // As contas são relidas a cada rodada: a foto do começo deixaria a noite passar da folga delas.
        let (accounts, fallback) = super::night(ctx.st, start).await;
        let active = Ctx { accounts: &accounts, fallback: &fallback, ..*ctx };
        let round = match review(&active, state, pid, listed, generation, idx, model, &mut record, &held).await {
            Ok(Some(round)) => round,
            Ok(None) => break,
            // O orçamento acabou depois de rodadas que valeram: a noite termina, não falha.
            Err(error) if rounds > 0 && (error.starts_with("dream_no_budget") || error.starts_with("dream_budget_exhausted")) => break,
            Err(error) => return Err(error),
        };
        rounds += 1;
        total += round.counts;
        progress::project(idx, |p| p.notes = Some(total));
        // Gravado a cada rodada: a queda do servidor no meio da noite não faz pagar de novo o que já foi lido.
        state.save(&ctx.paths.state()).map_err(|_| "dream_state_unwritable")?;
        if !round.advanced || record.cost_usd + round.cost > ctx.config.project_cap_usd {
            break;
        }
        // A assinatura não informa custo: sem folga na semana, a próxima rodada fica para outra noite.
        if let Some(provider) = &round.subscription
            && !super::provider_room(ctx.st, provider).await
        {
            break;
        }
    }
    Ok(rounds > 0)
}

fn night_record(ctx: &Ctx<'_>, state: &State, pid: &str) -> RunRecord {
    RunRecord {
        run_id: ctx.run_id.into(),
        project: pid.into(),
        at: ctx.now,
        cost_usd: 0.0,
        places: Vec::new(),
        cursors_before: BTreeMap::new(),
        last_dream_before: state.projects.get(pid).and_then(|p| p.last_dream_at),
        deferred_before: BTreeMap::new(),
        swept: Vec::new(),
        dropped_before: BTreeMap::new(),
        dropped: Vec::new(),
        criteria_version: CRITERIA_VERSION,
    }
}

#[allow(clippy::too_many_arguments, reason = "o contexto da rodada mais o registro da noite")]
async fn review(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    listed: &Listed,
    generation: u64,
    idx: usize,
    model: &dyn Model,
    record: &mut RunRecord,
    held: &Held,
) -> Result<Option<Round>, String> {
    let dir = &ctx.st.hangar_dir;
    if !dreaming(state, ctx.config, pid, listed) {
        return Ok(None);
    }
    reopen_sweep(state, ctx.config, pid, listed);
    let ps = state
        .projects
        .get(pid)
        .cloned()
        .unwrap_or_else(|| unsaved(ctx.config, pid, listed));
    // Sob a trava da memória só o que grava. Ler o acervo e comparar as notas leva segundos num projeto
    // grande e pararia as conversas; o que mudar no meio é conferido na gravação, por revisão.
    let (root, store) = with_root_store(dir, generation, pid, false, |root, store| {
        // Absorve arquivos .md soltos em inbox/ antes de montar o lote de consolidação.
        store.ingest_inbox()?;
        Ok((root.to_path_buf(), open_checked(root, pid, false)?))
    })?;
    let read = || -> Result<_, Error> {
        let current = inputs(&store, state, pid)?;
        // As notas vigentes do projeto: a marca de faxina de nota que saiu do acervo é podada. A
        // ilegível continua no acervo e volta com a marca dela.
        let mut known: BTreeSet<String> = current.notes.iter().map(|n| cursor(pid, &n.id)).collect();
        known.extend(store.unreadable_notes()?.iter().map(|n| cursor(pid, &n.id)));
        // A fixada não é reescrita: a que ela cita também não sai, senão o link dela ficaria apontando para nada.
        let mut pinned = BTreeSet::new();
        for note in current.notes.iter().filter(|n| n.pinned) {
            pinned.extend(store.read_hit(&note.id)?.note.links);
        }
        let Selection { mut sources, pending, sweep } = select(&store, current, ps.sweep.as_deref())?;
        for (id, source) in &mut sources {
            source.in_use |= pinned.contains(id) || held.has(id);
        }
        // Só a revisão de um projeto recebe o catálogo e pode elevar; a de uma camada, não.
        let catalog = match layer_of(pid) {
            None if !sources.is_empty() => Some(catalog(&root, &sources)),
            _ => None,
        };
        Ok((sources, pending, sweep, catalog, known))
    };
    let (sources, pending, sweep, catalog, known) = read().map_err(failure)?;
    if sources.is_empty() {
        // A faxina que chegou ao fim sem nada a ler encerra a passada.
        if ps.sweep.is_some() {
            entry_for(state, pid, &ps).sweep = sweep;
        }
        return Ok(None);
    }

    progress::project(idx, |p| p.calls_total += 1);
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
    let mut subscription = None;
    let (mut analysis, cost, memory_ai) = match unified {
        Some(Ok(raw)) => {
            let parsed = run::review::parse_reply_with(&sources, catalog.as_ref(), &raw)
                .map_err(|e| e.to_string())?;
            subscription = inline.as_ref().and_then(|s| match &s.summary {
                settings::SummaryMode::Harness { provider } | settings::SummaryMode::Account { provider, .. } => Some(provider.clone()),
                _ => None,
            });
            (parsed, 0.0, None)
        }
        failed => {
            let why = failed.and_then(Result::err).map(memory_ai_failure);
            if let Some(why) = why {
                tracing::warn!(code = "dream_memory_ai_failed", project = %pid, run = %ctx.run_id, reason = why, "a IA da Memória não respondeu à revisão; o Sonho segue pelo pagador dele");
            }
            let reading = Reading { sources: &sources, catalog: catalog.as_ref() };
            let (parsed, cost) = run_via_dream_payer(ctx, state, pid, idx, &ps, reading, model, record.cost_usd)
                .await
                .map_err(|error| after_memory_ai(error, why))?;
            (parsed, cost, why)
        }
    };
    record.cost_usd += cost;
    progress::project(idx, |p| p.status = Status::Writing);
    let mut cursors: BTreeMap<String, usize> = BTreeMap::new();
    let mut drops: BTreeMap<String, Option<Drops>> = BTreeMap::new();
    let mut advanced = false;
    let mut relinked: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let (counts, updated_revisions, partial) = with_root_store(dir, generation, pid, false, |root, store| {
        if progress::stopping() {
            return Err(Error::Disabled);
        }
        let current = inputs(store, state, pid)?;
        let still_pending = current.pending;
        let unread: BTreeSet<&String> = sources.keys().filter(|id| !current.swept.contains(*id)).collect();
        let mut live: BTreeMap<String, Note> = current
            .notes
            .into_iter()
            .map(|n| (n.id.clone(), n))
            .collect();
        // A nota que mudou, sumiu ou outra máquina já reviu enquanto o modelo trabalhava leva junto só
        // o que a cita; o resto da resposta, já paga, vale.
        let mut changed: BTreeSet<String> = sources
            .iter()
            .filter(|(id, read)| {
                live.get(*id).is_none_or(|note| !same_reading(note, read))
                    || (pending.contains(*id) && !still_pending.contains(*id))
            })
            .map(|(id, _)| id.clone())
            .collect();
        // O destino de camada citado pelo modelo ainda é a versão que o catálogo mostrou.
        for target in analysis.actions.iter().filter_map(layer_target) {
            let Some(read) = catalog.as_ref().and_then(|c| c.get(target)) else {
                changed.insert(target.to_owned());
                continue;
            };
            let (which, local) = layer::split(target);
            // Camada que não abre agora conta como mudada: a ação volta na próxima rodada.
            let unchanged = layer::open(root, which)
                .and_then(|store| store.get(local))
                .is_ok_and(|note| note.revision == read.revision && note.validity == Validity::Current);
            if !unchanged {
                changed.insert(target.to_owned());
            }
        }
        let mut layers = Layers {
            root,
            me: ctx.me,
            label: name(dir, pid),
            reviewing: layer_of(pid),
            changes: Layer::EXTRA
                .iter()
                .filter_map(|which| {
                    let root = format!("{PREFIX}{}", which.id().unwrap_or_default());
                    record.places.iter().find(|p| p.root == root && p.root != pid).map(|p| (*which, p.clone()))
                })
                .collect(),
            opened: BTreeMap::new(),
        };
        // A camada que não abre leva junto só as elevações para ela; a que abre já fica para o aplicador.
        let mut closed: BTreeSet<String> = BTreeSet::new();
        for action in &analysis.actions {
            if let ConsolidationAction::Elevate { layer: name, .. } = action
                && let Some(which) = Layer::parse(name)
                && layers.open(which).is_err()
            {
                closed.insert(name.clone());
            }
        }
        if !closed.is_empty() {
            analysis.drop_elevations(&closed);
        }
        if !changed.is_empty() {
            analysis.drop_citing(&changed);
        }
        // Só aqui se sabe que a promoção pode reaproveitar uma nota lida, que entra nas cadeias. A
        // mesma regra do aplicador: só a nota que ele reaproveitaria conta.
        let promoted_to = |target_kind: &str, slug: &str| {
            reusable_target(store, &sources, promoted_kind(target_kind), slug)
                .map(|note| note.id)
        };
        analysis.drop_cycles(&sources, promoted_to);
        analysis.drop_overwriting(promoted_to);
        analysis.keep_unpromoted();
        if !analysis.dropped.is_empty() {
            tracing::warn!(code = "dream_items_dropped", project = %pid, run = %ctx.run_id, reasons = ?analysis.drop_counts(), items = ?analysis.dropped_lines(), "itens da resposta do Sonho ficaram de fora");
        }
        // Depois do último corte: a nota de que se desiste sai de `cut` e conta como lida abaixo.
        let given_up;
        (drops, given_up) = count_drops(state, pid, &sources, &changed, &mut analysis);
        if !given_up.is_empty() {
            tracing::warn!(code = "dream_notes_given_up", project = %pid, run = %ctx.run_id, notes = ?given_up, rounds = DROP_ROUNDS, "notas citadas só em itens recusados rodada após rodada contam como lidas");
        }
        if analysis.refused.is_some() {
            return Ok((NoteCounts::default(), BTreeMap::new(), None));
        }
        let read: Vec<&String> = pending.iter().filter(|id| !analysis.cut.contains(*id)).collect();
        advanced = !read.is_empty() || unread.iter().any(|id| !analysis.cut.contains(*id));
        // Nada sobrou para aplicar nem para dar por lido: a rodada inteira volta na próxima.
        if !changed.is_empty() && analysis.keeps_nothing() && read.is_empty() {
            return Err(Error::Conflict);
        }
        // A pendente que só o descartado citava, ou que mudou, continua pendente na próxima rodada.
        let mut versions = Vec::new();
        for id in read {
            versions.push(replica::version_hash(&live[id])?);
            let revision = usize::try_from(live[id].revision).map_err(|_| Error::Unavailable)?;
            cursors.insert(cursor(pid, id), revision);
        }
        // Vale o de antes da primeira rodada da noite.
        for key in cursors.keys() {
            record.cursors_before.entry(key.clone()).or_insert_with(|| state.cursors.get(key).copied());
        }
        for key in drops.keys() {
            record.dropped_before.entry(key.clone()).or_insert_with(|| state.dropped.get(key).copied());
        }
        record.dropped.extend(analysis.dropped_lines());

        let mut counts = NoteCounts::default();
        let mut updated_revisions: BTreeMap<String, u64> = BTreeMap::new();
        let mut change = record
            .places
            .iter()
            .find(|p| p.root == pid)
            .cloned()
            .unwrap_or_else(|| super::place(ctx.me, pid, None, BTreeMap::new()));
        let evidence_tag = format!("Sonho {}", ctx.run_id);

        // Síntese só com recusas não vira nota: o motivo já está no registro.
        if !analysis.keeps_nothing() {
            let review_id = format!("{SESSION_DREAM_PREFIX}{}", hangar_core::ids::random_hex(12));
            // Incerta até ser gravada: a rodada que cair antes dela ainda se desfaz.
            change.after.insert(review_id.clone(), "v1?".into());
            change.written = true;

            // Pré-grava o registro antes das mutações para garantir referência de desfazer.
            record.places = layers.places(change.clone());
            super::save_record(ctx.paths, record).map_err(|_| Error::Unavailable)?;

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
                &mut relinked,
                // Com o registro completo e o projeto apontando para ele, a queda durante a exclusão ainda se desfaz.
                &mut |change, layers| {
                    record.places = layers.places(change.clone());
                    super::save_record(ctx.paths, record).map_err(|_| Error::Unavailable)?;
                    entry_for(state, pid, &ps).last_run_id = Some(ctx.run_id.into());
                    state.save(&ctx.paths.state()).map_err(|_| Error::Unavailable)
                },
            )
            .and_then(|refused| {
                let mut body = if analysis.summary_markdown.is_empty() {
                    "Consolidação aplicada pelo Sonho.".to_owned()
                } else {
                    analysis.summary_markdown.clone()
                };
                // A nota apagada fica no relatório pelo nome, sem link para o que não existe mais.
                let mut gone = Moved::default();
                for id in &change.retired {
                    gone.insert(id, id, None);
                }
                body = gone.retarget("", &body);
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
                reconciled(store, &review_id, 1, Some(&evidence_tag), saved, || {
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
                super::save_record(ctx.paths, record).map_err(|_| Error::Unavailable)?;
                return Ok((counts, updated_revisions, Some((failure(error), written))));
            }
            counts.new += 1;
            change.after.insert(review_id, "v1".into());

            // Atualiza o registro final com todos os snapshots de desfazer das ações aplicadas.
            record.places = layers.places(change);
            super::save_record(ctx.paths, record).map_err(|_| Error::Unavailable)?;
        } else {
            super::save_record(ctx.paths, record).map_err(|_| Error::Unavailable)?;
        }
        Ok((counts, updated_revisions, None))
    })?;
    if let Some(why) = analysis.refused.take() {
        // A rodada falha, mas a conta fica: é ela que tira o projeto da mesma falha paga toda noite.
        keep_drops(state, drops);
        record.dropped.extend(analysis.dropped_lines());
        if let Err(error) = super::save_record(ctx.paths, record) {
            tracing::warn!(code = "dream_record_unwritable", project = %pid, run = %ctx.run_id, %error, "o registro da rodada recusada não foi gravado");
        }
        return Err(after_memory_ai(DreamError::Rejected(why).to_string(), memory_ai));
    }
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
    // Só o endereço de um link mudou: a nota continua lida, ou por ler, como estava.
    let kept = |marks: &BTreeMap<String, usize>, key: &str, old: u64| marks.get(key).is_some_and(|rev| usize::try_from(old).ok() == Some(*rev));
    let mut still_swept = Vec::new();
    for (id, (old, new)) in &relinked {
        let (key, Ok(new)) = (cursor(pid, id), usize::try_from(*new)) else { continue };
        // Lida agora: vale como lida na revisão que o link novo deixou.
        if sources.contains_key(id) && !analysis.cut.contains(id) {
            record.cursors_before.entry(key.clone()).or_insert_with(|| state.cursors.get(&key).copied());
            cursors.insert(key.clone(), new);
            still_swept.push((key, new));
            continue;
        }
        if kept(&state.cursors, &key, *old) {
            record.cursors_before.entry(key.clone()).or_insert_with(|| state.cursors.get(&key).copied());
            cursors.insert(key.clone(), new);
        }
        if kept(&state.swept, &key, *old) {
            still_swept.push((key, new));
        }
    }
    // Tudo o que a rodada leu ou gravou conta como varrido nessa revisão, menos o que só as ações
    // descartadas pelo teto citavam.
    // O resumo em uso não podia sair: sem marca, a faxina o pega quando a conversa parar.
    let read = sources
        .iter()
        .filter(|(id, read)| !analysis.cut.contains(*id) && !(read.in_use && read.kind == "summary"))
        .map(|(id, read)| (id, read.revision));
    let mut swept = Vec::new();
    for (id, revision) in read.chain(updated_revisions.iter().map(|(id, rev)| (id, *rev))) {
        if let Ok(revision) = usize::try_from(revision) {
            swept.push((cursor(pid, id), revision));
        }
    }
    // Por último: a revisão do link novo vale sobre a que foi lida.
    swept.extend(still_swept);
    // O Desfazer tira estas marcas, e a faxina relê o que a rodada desfeita tinha lido; sem o
    // registro gravado, nenhuma marca entra.
    if record.places.iter().any(|p| p.written) {
        record.swept.extend(swept.iter().map(|(key, _)| key.clone()));
        if super::save_record(ctx.paths, record).is_err() {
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
    state.dropped.retain(|key, _| !key.starts_with(&prefix) || known.contains(key));
    keep_drops(state, drops);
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
    entry.last_cost_usd = record.cost_usd;
    ctx.st.embeddings.changed();
    ctx.st.memory_sync.wake.notify_one();
    Ok(Some(Round { counts, cost, advanced, subscription }))
}

/// O que a revisão lê: as notas do lote e, num projeto, o catálogo das camadas.
struct Reading<'a> {
    sources: &'a BTreeMap<String, Source>,
    catalog: Option<&'a BTreeMap<String, CatalogEntry>>,
}

#[allow(clippy::too_many_arguments, reason = "o contexto da rodada mais o gasto da noite")]
async fn run_via_dream_payer(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    idx: usize,
    ps: &hangar_dream::state::ProjectState,
    reading: Reading<'_>,
    model: &dyn Model,
    spent_tonight: f64,
) -> Result<(Analysis, f64), String> {
    let limits = Limits {
        project_cap_usd: ctx.config.project_cap_usd - spent_tonight,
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
/// Camada que não abre ou não lê fica de fora: ela não pode parar a revisão dos projetos.
fn catalog(root: &Path, sources: &BTreeMap<String, Source>) -> BTreeMap<String, CatalogEntry> {
    let words: BTreeSet<String> = sources.values().flat_map(|s| terms(&s.title)).collect();
    let mut found = Vec::new();
    for (which, store) in layer::available(root) {
        let notes = layer::or_left_out(which, store.path(), store.current_notes());
        for note in notes.unwrap_or_default() {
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
    out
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
    // A revisão que a noite deixou por último; outra quer dizer que alguém editou a nota entre as rodadas, e é
    // essa edição que o Desfazer devolve.
    let ours = change.after.get(&note.id).and_then(|text| recorded_revision(text)).is_some_and(|(revision, _)| revision == note.revision);
    let before_revision = match change.before.get(&note.id) {
        // Mantém a revisão de antes da primeira modificação da noite.
        Some(raw) if ours => match serde_json::from_str::<UndoSnapshot>(raw) {
            Ok(snap) => snap.before_revision,
            Err(_) => return,
        },
        // Criada nesta noite: o Desfazer apaga a nota na revisão final, sem restaurar nada.
        None if ours => return,
        _ => note.revision,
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
fn free_id(store: &Store, kind: Kind, slug: &str) -> String {
    for n in 1..=32u32 {
        let suffix = (n > 1).then(|| n.to_string());
        let id = slug_id(kind, slug, suffix.as_deref());
        // O ID que não deu para ler também está ocupado: falhar aqui perderia a rodada já paga.
        if store.is_deleted(&id).unwrap_or(true) {
            continue;
        }
        if matches!(store.get(&id), Err(Error::NotFound)) {
            return id;
        }
    }
    let random = hangar_core::ids::random_hex(8);
    slug_id(kind, slug, Some(random.as_str()))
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
) -> Option<Note> {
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
        _ => return None,
    };
    written_by_dream(store, &note).then_some(note)
}

/// Sem ler a versão anterior não dá para saber quem escreveu: a nota não é reaproveitada, e a promoção
/// cria outra.
fn written_by_dream(store: &Store, note: &Note) -> bool {
    if !note
        .evidence
        .as_deref()
        .is_some_and(|text| text.starts_with("Sonho "))
    {
        return false;
    }
    if note.revision == 1 {
        return true;
    }
    let previous = note.revision - 1;
    match store.history_view(&note.id) {
        Ok(view) if !view.unreadable.contains(&previous) => view
            .notes
            .into_iter()
            .find(|old| old.revision == previous)
            .is_some_and(|old| old.evidence != note.evidence),
        _ => {
            tracing::warn!(code = "dream_note_not_reused", project = store.project_id().unwrap_or_default(), "a versão anterior de uma nota do Sonho não pôde ser lida; a promoção cria outra nota");
            false
        }
    }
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
    evidence: Option<&str>,
    saved: Result<Note, Error>,
    unsettled: impl FnOnce(),
) -> Result<Note, Error> {
    saved.or_else(|error| match store.history(id) {
        Ok(history) => history
            .into_iter()
            .find(|note| note.revision == revision && note.evidence.as_deref() == evidence)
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
) -> Result<Note, Error> {
    let evidence = draft.evidence.clone();
    let id = draft.id.clone().ok_or(Error::Invalid)?;
    let revision = draft.expected_revision.saturating_add(1);
    let mut unsettled = false;
    let saved = reconciled(store, &id, revision, evidence.as_deref(), store.save(draft), || {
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

/// Marca do registro para a nota que a rodada apagou.
const DELETED: &str = "x";

/// Notas que as ações tiraram do acervo: saem todas juntas no fim, com quem as citava já religado.
#[derive(Default)]
struct Leaving {
    versions: Vec<(String, u64)>,
    moved: Moved,
}

impl Leaving {
    /// `to` é o ID, qualificado se for de camada, da nota que ficou no lugar. O registro guarda a revisão que o
    /// Desfazer recria a partir do histórico.
    fn add(&mut self, change: &mut super::PlaceChange, live: &mut BTreeMap<String, Note>, old: &Note, to: Option<String>) {
        record_before_snapshot(change, old, old.revision);
        change.after.insert(old.id.clone(), DELETED.into());
        change.retired.insert(old.id.clone());
        live.remove(&old.id);
        self.versions.push((old.id.clone(), old.revision));
        self.moved.insert(&old.id, &old.title, to);
    }
}

/// Regrava só o corpo de `note`.
fn rewrite(store: &Store, change: &mut super::PlaceChange, note: &Note, body: String, evidence: Option<&str>) -> Result<Note, Error> {
    save_recorded(
        store,
        change,
        Some(note),
        Draft {
            id: Some(note.id.clone()),
            expected_revision: note.revision,
            title: note.title.clone(),
            body,
            kind: note.kind,
            pinned: note.pinned,
            validity: note.validity,
            evidence: evidence.map(str::to_owned),
        },
    )
}

/// Leva os links das notas vigentes para as substitutas e apaga as que saíram. Fixada e resumo de sessão não
/// são reescritos: a origem do resumo mora na evidência dele.
fn settle(
    store: &Store,
    change: &mut super::PlaceChange,
    live: &mut BTreeMap<String, Note>,
    leaving: &Leaving,
    evidence: &str,
    updated_revisions: &mut BTreeMap<String, u64>,
    relinked: &mut BTreeMap<String, (u64, u64)>,
) -> Result<(), Error> {
    for note in live.values_mut().filter(|n| !n.pinned && n.kind != Kind::Summary) {
        let body = leaving.moved.retarget(&note.id, &note.body);
        if body == note.body || body.trim().is_empty() || !fits(&body) {
            continue;
        }
        // Só o endereço do link muda: a nota continua de quem a escreveu.
        let own = note.evidence.clone();
        if !by_run(own.as_deref(), evidence) {
            change.relinked.insert(note.id.clone());
        }
        let saved = rewrite(store, change, note, body, own.as_deref())?;
        match updated_revisions.get_mut(&saved.id) {
            Some(revision) => *revision = saved.revision,
            None => _ = relinked.insert(saved.id.clone(), (note.revision, saved.revision)),
        }
        *note = saved;
    }
    Ok(())
}

/// As notas de camada que algum projeto cita; `None` = um projeto não pôde ser lido, então pode citar qualquer uma.
struct Held(Option<BTreeSet<String>>);

impl Held {
    fn has(&self, id: &str) -> bool {
        self.0.as_ref().is_none_or(|ids| ids.contains(id))
    }
}

/// Na revisão de uma camada, a nota que um projeto cita não sai: a rodada não reescreve os projetos, e o link deles
/// ficaria apontando para nada. O projeto ilegível só segura as notas; a revisão da camada segue.
fn held_by_projects(ctx: &Ctx<'_>, generation: u64, pid: &str) -> Held {
    let Some(which) = layer_of(pid) else { return Held(Some(BTreeSet::new())) };
    let read = || -> Result<BTreeSet<String>, Error> {
        let (root, listed) = settings::with_enabled(&ctx.st.hangar_dir, generation, |root| Ok((root.to_path_buf(), project::list_projects(root)?)))?;
        let mut cited = BTreeSet::new();
        for info in listed {
            // O projeto esquecido não abre, e não tem nota que cite nada.
            let Ok(store) = project::open_store(&root, &info.id, None) else { continue };
            for note in store.current_notes()? {
                cited.extend(note.links.iter().map(|to| layer::split(to)).filter(|(layer, _)| *layer == which).map(|(_, id)| id.to_owned()));
            }
        }
        Ok(cited)
    };
    Held(read()
        .inspect_err(|error| tracing::warn!(code = "dream_layer_held", project = %pid, %error, "um projeto não pôde ser lido; nenhuma nota da camada sai nesta noite"))
        .ok())
}

/// O relatório de cada noite sai do acervo depois do prazo: sem isso, eles viram o maior volume dele.
fn drop_old_reviews(ctx: &Ctx<'_>, generation: u64, pid: &str) -> Result<(), String> {
    let dir = &ctx.st.hangar_dir;
    let store = with_root_store(dir, generation, pid, false, |root, _| open_checked(root, pid, false))?;
    let limit = chrono::Utc::now() - chrono::Duration::days(REVIEWS_KEPT_DAYS);
    // Ler o acervo fica fora da trava, como na revisão.
    let (reviews, notes): (Vec<Note>, Vec<Note>) = store.current_notes().map_err(failure)?.into_iter().partition(is_dream_review);
    let (old, kept): (Vec<Note>, Vec<Note>) = reviews.into_iter().partition(|n| !n.pinned && n.updated_at < limit);
    if old.is_empty() {
        return Ok(());
    }
    // Outra máquina que passe a sonhar sabe pelos relatórios o que já foi lido: a lista do que segue vigente passa a
    // um relatório novo, que não cresce com as noites.
    let mut read: BTreeSet<&String> = old.iter().flat_map(Note::reviewed_versions).collect();
    for version in kept.iter().flat_map(Note::reviewed_versions) {
        read.remove(version);
    }
    let mut live = Vec::new();
    for note in &notes {
        let version = replica::version_hash(note).map_err(failure)?;
        if read.contains(&version) {
            live.push(version);
        }
    }
    let gone: Vec<(String, u64)> = old.iter().map(|n| (n.id.clone(), n.revision)).collect();
    with_store(dir, generation, pid, false, |store| {
        for versions in live.chunks(REVIEW_SOURCES) {
            let draft = Draft {
                id: Some(format!("{SESSION_DREAM_PREFIX}{}", hangar_core::ids::random_hex(12))),
                title: "Notas já lidas pelo Sonho".into(),
                body: "Guarda quais notas vigentes o Sonho já leu, no lugar dos relatórios com mais de uma semana.".into(),
                kind: Kind::Summary,
                evidence: Some("Sonho notas já lidas".into()),
                ..Draft::default()
            };
            store.save_review(draft, versions.to_vec())?;
        }
        store.delete_batch(&gone)
    })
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
    relinked: &mut BTreeMap<String, (u64, u64)>,
    before_delete: &mut dyn FnMut(&super::PlaceChange, &Layers<'_>) -> Result<(), Error>,
) -> Result<Vec<String>, Error> {
    // Notas cuja anotação passaria do teto: a ação não é aplicada, e a revisão diz isso.
    let mut refused = Vec::new();
    // Links que o lote acrescentou: a mesclagem que troca o corpo os leva junto.
    let mut linked: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut leaving = Leaving::default();
    // As exclusões por último: o resumo só sai depois que o que ele ensina foi guardado.
    let (last, first): (Vec<_>, Vec<_>) = actions.iter().partition(|a| matches!(a, ConsolidationAction::Retire { .. }));
    for action in first.into_iter().chain(last) {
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
                let reuse = if knowledge { None } else { reusable_target(store, sources, kind, target_slug) };
                let target_id = match &reuse {
                    Some(note) => note.id.clone(),
                    None if knowledge => {
                        let topic = src.id.split_once('/').map(|(t, _)| t).filter(|t| layer::valid_topic(t));
                        store.allocate_id_in(topic.unwrap_or("geral"), target_slug)?
                    }
                    None => free_id(store, kind, target_slug),
                };
                let link_back = relative_link(&target_id, source_id);
                let mut full_body = body.clone();
                if src.kind != Kind::Inbox && !full_body.contains(&link_back) {
                    full_body.push_str(&format!(
                        "\n\nOrigem: [{}]({link_back})",
                        link_label(&src.title, &src.id)
                    ));
                }
                // A nota de `inbox/` que não é fixada sai: o conteúdo dela está na promovida.
                let kept = src.pinned || sources.get(source_id).is_some_and(|s| s.in_use);
                let retire = src.kind == Kind::Inbox && !kept && src.id != target_id;
                if !fits(&full_body) {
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
                )?;
                if reuse.is_some() {
                    counts.changed += 1;
                } else {
                    counts.new += 1;
                }
                updated_revisions.insert(saved.id.clone(), saved.revision);
                live.insert(saved.id.clone(), saved);
                if retire {
                    leaving.add(change, live, &src, Some(target_id));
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
                    absorbed.push(old);
                }
                let mut into_keep = Moved::default();
                for old in &absorbed {
                    into_keep.insert(&old.id, &old.title, Some(keep_id.clone()));
                }
                into_keep.spare(live.values().filter(|n| !absorb_ids.contains(&n.id)));
                let mut keep_body = into_keep.retarget(keep_id, body);
                for (href, line) in linked.get(keep_id).into_iter().flatten() {
                    if !keep_body.contains(href.as_str()) {
                        keep_body.push_str("\n\n");
                        keep_body.push_str(line);
                    }
                }
                if !fits(&keep_body) {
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
                )?;
                updated_revisions.insert(saved_keep.id.clone(), saved_keep.revision);
                live.insert(saved_keep.id.clone(), saved_keep);
                counts.changed += 1;

                for old in absorbed {
                    leaving.add(change, live, &old, Some(keep_id.clone()));
                }
            }
            ConsolidationAction::Supersede {
                old_id,
                new_id,
                reason: _,
            } => {
                let Some(old) = live.get(old_id).cloned() else {
                    continue;
                };
                let Some((newer, _, _)) = target_of(layers, live, &old.id, new_id)? else {
                    continue;
                };
                if old.pinned || old.validity != Validity::Current {
                    continue;
                }
                leaving.add(change, live, &old, Some(newer));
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
                let saved = rewrite(store, change, &from, next_body, Some(evidence_tag))?;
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
                let local = match target.titles.get(&src.title).cloned() {
                    // A camada já tem o mesmo texto: a cópia do projeto sai do mesmo jeito.
                    Some(present) if target.store.get(&present)?.body.trim() == src.body.trim() => present,
                    // Mesmo título e texto diferente: apagar perderia conteúdo. O projeto só liga a ela.
                    Some(present) => {
                        let href = layer::link(Layer::Project, &src.id, which, &present).ok_or(Error::Invalid)?;
                        let qualified = layer::qualify(which, &present);
                        let body = format!("{}\n\nRelacionado: [{}]({href})", src.body, link_label(&src.title, &qualified));
                        if src.links.contains(&qualified) || src.body.contains(&href) {
                            continue;
                        }
                        if !fits(&body) {
                            refused.push(id.clone());
                            continue;
                        }
                        let saved = rewrite(store, change, &src, body, Some(evidence_tag))?;
                        updated_revisions.insert(saved.id.clone(), saved.revision);
                        live.insert(saved.id.clone(), saved);
                        counts.changed += 1;
                        continue;
                    }
                    None => {
                        let local = target.store.allocate_id_in(folder, &src.title)?;
                        save_recorded(
                            &target.store,
                            target_change,
                            None,
                            Draft {
                                id: Some(local.clone()),
                                title: src.title.clone(),
                                body: src.body.clone(),
                                kind: src.kind,
                                evidence: Some(origin),
                                ..Draft::default()
                            },
                        )?;
                        target.titles.insert(src.title.clone(), local.clone());
                        counts.new += 1;
                        local
                    }
                };
                leaving.add(change, live, &src, Some(layer::qualify(which, &local)));
            }
            ConsolidationAction::Retire { id, reason: _ } => {
                let Some(old) = live.get(id).cloned() else {
                    continue;
                };
                if refused.contains(id) || old.pinned || in_use(&old) || old.validity != Validity::Current {
                    continue;
                }
                leaving.add(change, live, &old, None);
            }
        }
    }
    if !leaving.versions.is_empty() {
        leaving.moved.spare(live.values());
        settle(store, change, live, &leaving, evidence_tag, updated_revisions, relinked)?;
        before_delete(change, layers)?;
        store.delete_batch(&leaving.versions)?;
        counts.removed += leaving.versions.len();
    }
    Ok(refused)
}

/// O registro guarda só os IDs e revisões, para o Desfazer ou Esquecer não deixar conteúdo privado órfão.
/// Lugar que não pôde ser lido fica na resposta vazio e com o motivo.
pub(in crate::dream) fn show_review(dir: &Path, generation: u64, record: &mut RunRecord) {
    let run_id = record.run_id.clone();
    for place in &mut record.places {
        if place.after.is_empty() {
            place.before.clear();
            continue;
        }
        // Cada lugar é um store: o projeto ou uma camada que a rodada gravou.
        let shown = settings::with_enabled(dir, generation, |root| {
            let store = open_checked(root, &place.root, true)?;
            Ok(shown_notes(&store, &run_id, place))
        });
        match shown {
            Ok((before, after, skipped, passing)) => {
                place.retired.retain(|id| after.contains_key(id));
                (place.before, place.after) = (before, after);
                if skipped > 0 {
                    // Com `written`, o `dream_io` é desta leitura: o gravado na noite vem sem ele.
                    let code = if passing { "dream_io" } else { "dream_note_unreadable" };
                    if hangar_core::warn_limit::allow(Some(&place.root), "dream_note_unreadable") {
                        tracing::warn!(code = "dream_note_unreadable", project = %place.root, run = %run_id, notes = skipped, reason = code, "notas da noite que não puderam ser lidas ficaram fora do detalhe");
                    }
                    place.error.get_or_insert_with(|| code.into());
                }
            }
            Err(error) => {
                let code = match error {
                    Error::UnknownProject => "dream_project_gone".to_owned(),
                    error => failure(error),
                };
                if hangar_core::warn_limit::allow(Some(&place.root), "dream_place_unreadable") {
                    tracing::warn!(code = "dream_place_unreadable", project = %place.root, run = %run_id, reason = %code, "um projeto da noite ficou sem detalhe; os outros seguem");
                }
                place.before.clear();
                place.after.clear();
                place.retired.clear();
                place.written = false;
                place.error = Some(code);
            }
        }
    }
}

/// Os corpos de antes e de depois, lidos do histórico, quantas notas não puderam ser lidas e se alguma
/// caiu numa falha que reler pode resolver (trava, Git). Nota esquecida sai dos dois lados.
fn shown_notes(
    store: &Store,
    run_id: &str,
    place: &super::PlaceChange,
) -> (BTreeMap<String, String>, BTreeMap<String, String>, usize, bool) {
    let mut before = BTreeMap::new();
    let mut after = BTreeMap::new();
    let mut skipped = 0;
    let mut passing = false;
    for (id, text) in &place.after {
        if text == DELETED {
            // Apagada pela rodada: o texto de antes vem do histórico, e o de depois é vazio.
            let Some(snap) = place.before.get(id).and_then(|raw| serde_json::from_str::<UndoSnapshot>(raw).ok()) else { continue };
            match store.deleted_version(id, snap.before_revision) {
                Ok(note) => {
                    before.insert(id.clone(), note.body);
                    after.insert(id.clone(), String::new());
                }
                // Anotada e não apagada: a rodada parou antes.
                Err(Error::NotFound) => {}
                Err(error) => {
                    skipped += 1;
                    passing |= !matches!(error, Error::Unreadable(_) | Error::Invalid);
                }
            }
            continue;
        }
        let history = match store.history_view(id) {
            Ok(history) => history,
            Err(Error::NotFound) => continue,
            Err(error) => {
                skipped += 1;
                passing |= !matches!(error, Error::Unreadable(_) | Error::Invalid);
                continue;
            }
        };
        let snap = place
            .before
            .get(id)
            .and_then(|raw| serde_json::from_str::<UndoSnapshot>(raw).ok());
        // A síntese é a nota do Sonho criada pela rodada; nota comum com o mesmo prefixo tem retrato de antes.
        if is_dream_note(id) && !place.before.contains_key(id) {
            let original = history
                .notes
                .into_iter()
                .find(|note| note.revision == 1 && note.evidence == Some(format!("Sonho {run_id}")));
            match original {
                Some(note) => {
                    after.insert(id.clone(), note.body);
                }
                None => skipped += 1,
            }
            continue;
        }
        let (revision, unsettled) =
            recorded_revision(text).map_or((None, false), |(r, u)| (Some(r), u));
        // Sem o texto de antes, a nota alterada pareceria nova; sem o de depois, removida.
        let wanted = [revision, snap.as_ref().map(|s| s.before_revision)];
        if wanted.into_iter().flatten().any(|r| history.unreadable.contains(&r)) {
            skipped += 1;
            continue;
        }
        for note in history.notes {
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
    (before, after, skipped, passing)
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
        for (place, store, UndoPlan { to_restore, to_delete, to_recreate }) in plans {
            // O ID apagado não volta a valer em máquina nenhuma: a nota renasce com outro, e quem a citava segue.
            let mut moved = Moved::default();
            for note in to_recreate {
                // O ID novo sai do antigo: a repetição de um Desfazer interrompido acha a que já voltou.
                let back = returned_id(&note);
                if store.is_deleted(&back)? {
                    continue;
                }
                let id = match store.get(&back) {
                    Ok(there) if there.title == note.title && there.kind == note.kind => {
                        moved.insert(&note.id, &note.title, Some(back));
                        continue;
                    }
                    Err(Error::NotFound) => back,
                    Ok(_) | Err(_) => store.allocate_id_in(folder_of(&note), &note.title)?,
                };
                store.save(Draft {
                    id: Some(id.clone()),
                    expected_revision: 0,
                    title: note.title.clone(),
                    body: note.body,
                    kind: note.kind,
                    pinned: note.pinned,
                    validity: note.validity,
                    evidence: note.evidence,
                })?;
                moved.insert(&note.id, &note.title, Some(id));
            }
            for (id, expected_revision, before) in to_restore {
                let body = if moved.is_empty() { before.body } else { moved.retarget(&id, &before.body) };
                store.save(Draft {
                    id: Some(id),
                    expected_revision,
                    title: before.title,
                    body,
                    kind: before.kind,
                    pinned: before.pinned,
                    validity: before.validity,
                    evidence: before.evidence,
                })?;
            }
            // As recriadas citam umas às outras, e a fixada ou o resumo que citava uma delas nunca foi reescrito.
            if !moved.is_empty() {
                let notes = store.current_notes()?;
                moved.spare(&notes);
                for note in notes {
                    let body = moved.retarget(&note.id, &note.body);
                    if body == note.body || !fits(&body) || to_delete.iter().any(|(id, _)| *id == note.id) {
                        continue;
                    }
                    store.save(Draft {
                        id: Some(note.id),
                        expected_revision: note.revision,
                        title: note.title,
                        body,
                        kind: note.kind,
                        pinned: note.pinned,
                        validity: note.validity,
                        evidence: note.evidence,
                    })?;
                }
            }
            if !to_delete.is_empty() {
                store.delete_batch(&to_delete)?;
                let ids = to_delete.into_iter().map(|(id, _)| id).collect();
                removed.push((project_id(place).unwrap_or_default().to_owned(), ids));
            }
        }
        Ok(removed)
    })
    .map_err(failure)
}

fn folder_of(note: &Note) -> &str {
    note.id.split_once('/').map_or_else(|| category_dir(note.kind), |(folder, _)| folder)
}

/// O ID com que a nota apagada volta.
fn returned_id(note: &Note) -> String {
    let name = note.id.split_once('/').map_or(note.id.as_str(), |(_, name)| name);
    let folder = folder_of(note);
    let room = 120_usize.saturating_sub(folder.len());
    format!("{folder}/{}-volta", name[..name.floor_char_boundary(room)].trim_end_matches('-'))
}

/// Gravada pela rodada: a marca dela, sozinha ou seguida da origem de uma nota elevada.
fn by_run(evidence: Option<&str>, expected: &str) -> bool {
    evidence.is_some_and(|text| {
        text == expected || text.strip_prefix(expected).is_some_and(|rest| rest.starts_with(" ("))
    })
}

#[derive(Default)]
struct UndoPlan {
    to_restore: Vec<(String, u64, Note)>,
    to_delete: Vec<(String, u64)>,
    to_recreate: Vec<Note>,
}

/// O que desfazer num store, validando que nenhuma nota tocada pelo Sonho foi alterada depois.
/// O que um Desfazer interrompido já devolveu é reconhecido e pulado na nova tentativa; as apagadas entram sempre, e
/// quem as recria confere pelo ID de volta.
fn undo_plan(store: &Store, change: &super::PlaceChange, expected_evidence: &str) -> Result<UndoPlan, Error> {
    let mut to_delete = Vec::new();
    let mut to_restore: Vec<(String, u64, Note)> = Vec::new();
    let mut to_recreate: Vec<Note> = Vec::new();
    let deletes = change.after.values().any(|text| text == DELETED);
    for (id, text) in &change.after {
        if text == DELETED {
            let snap = change
                .before
                .get(id)
                .map(|raw| serde_json::from_str::<UndoSnapshot>(raw).map_err(|_| Error::Unavailable))
                .transpose()?;
            if !store.is_deleted(id)? {
                // A rodada parou antes de apagar: só o que ela já tinha gravado na nota volta.
                let note = store.get(id)?;
                if by_run(note.evidence.as_deref(), expected_evidence) || change.relinked.contains(id) {
                    match snap {
                        Some(snap) if snap.before_revision == note.revision => {}
                        Some(snap) => {
                            let before = store.history_view(id)?.notes.into_iter().find(|n| n.revision == snap.before_revision);
                            to_restore.push((id.clone(), note.revision, before.ok_or(Error::Unavailable)?));
                        }
                        None => to_delete.push((id.clone(), note.revision)),
                    }
                }
                continue;
            }
            // Criada e apagada na mesma noite: nada a devolver.
            let Some(snap) = snap else { continue };
            to_recreate.push(store.deleted_version(id, snap.before_revision)?);
            continue;
        }
        let (expected_rev, is_unsettled) = recorded_revision(text).unwrap_or((1, false));
        if let Some(raw_before) = change.before.get(id) {
            let snap: UndoSnapshot =
                serde_json::from_str(raw_before).map_err(|_| Error::Unavailable)?;
            // Só o texto de antes é preciso: outra versão ilegível não segura o Desfazer.
            let view = store.history_view(id)?;
            let before = match view.notes.into_iter().find(|note| note.revision == snap.before_revision) {
                Some(before) => before,
                None if view.unreadable.contains(&snap.before_revision) => return Err(Error::Unavailable),
                None => return Err(Error::Conflict),
            };
            let note = store.get(id)?;
            // A que só teve o link trocado guarda a evidência de quem a escreveu.
            let ours = note.evidence.as_deref() == Some(expected_evidence)
                || (change.relinked.contains(id) && note.evidence == before.evidence);
            if note.revision == snap.expected_after_revision && ours {
                to_restore.push((id.clone(), snap.expected_after_revision, before));
            } else if is_unsettled && note.revision == snap.before_revision {
                continue;
            } else if is_unsettled
                && note.revision > snap.before_revision
                && note.revision < snap.expected_after_revision
                && ours
            {
                to_restore.push((id.clone(), note.revision, before));
            } else if !(note.revision == snap.expected_after_revision + 1
                // Restauração interrompida feita sobre uma revisão intermediária da gravação incerta.
                || (is_unsettled
                    && note.revision > snap.before_revision + 1
                    && note.revision <= snap.expected_after_revision))
                || note.title != before.title
                // Com notas recriadas em outro ID, o corpo devolvido já aponta para o novo.
                || (!deletes && note.body != before.body)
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
    Ok(UndoPlan { to_restore, to_delete, to_recreate })
}

#[cfg(test)]
mod tests;
